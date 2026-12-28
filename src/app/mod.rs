//! CLI サブコマンド（serve / render / bench / measure-weights）の組み立て。

mod measure;

pub use measure::{MeasureOptions, measure_weights};

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicU16;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use tokio::sync::broadcast;
use vertfx_dsp::core::BASE_RATE;
use vertfx_dsp::core::convolver::Ir;

use crate::assets::{ir::load_ir, load_irs, load_nams, nampack::load_nam_packs, wav};
use crate::audio_io::{
    AudioManager, DEFAULT_BUFFER_SIZE, alsa_topology_signature, fake, list_devices,
};
use crate::control::{GraphStore, NO_INTERFACE, Shared, demo};
use crate::nodes::{GENRES, Resources};
use crate::offline::chain::Chain;
use crate::offline::params::{self, PARAMS, SharedParams};
use crate::realtime::{AudioRtConfig, MAX_BLOCK, apply_process_affinity};
use crate::server::{self, App};
use crate::storage::{library_path, nams_dir};
use crate::system::{SystemConfig, SystemManager};
use crate::wifi::WifiConfig;

fn apply_sets(params: &SharedParams, sets: &[String]) -> Result<()> {
    for s in sets {
        let (id, v) = s
            .split_once('=')
            .with_context(|| format!("id=値 の形でない: {s}"))?;
        let i = params::find(id).with_context(|| format!("知らないパラメータ: {id}"))?;
        let v: f64 = v.parse().with_context(|| format!("数値でない: {v}"))?;
        let applied = params.set(i, v);
        if applied != v {
            bail!(
                "{id} の値 {v} は範囲外（{}..{}）",
                PARAMS[i].min,
                PARAMS[i].max
            );
        }
    }
    Ok(())
}

/// NAM があれば最初の NAM を、無ければ OFF を既定のアンプにする
fn fit_amp_type(params: &SharedParams, nam_count: usize) {
    let i = params::find("amp_type").expect("amp_type はある");
    params.set(i, if nam_count > 0 { 1.0 } else { 0.0 });
}

fn log_selected_ir(params: &SharedParams, irs: &[Arc<Ir>]) {
    let cab_i = params::find("cab").expect("cab はある");
    if params.get(cab_i) >= 0.5 {
        let type_i = params::find("cab_type").expect("cab_type はある");
        let idx = params.get(type_i).round().max(0.0) as usize;
        if let Some(ir) = irs.get(idx) {
            tracing::info!("IR 選択: [{idx}] {}", ir.name);
        }
    }
}

/// 足元のスイッチが無くてもライブ運用を試せるモードか。知らない値はエラーにする
fn live_demo() -> Result<bool> {
    match std::env::var("VERTFX_LIVE_DEMO").as_deref() {
        Ok("1") => Ok(true),
        Ok("" | "0") | Err(std::env::VarError::NotPresent) => Ok(false),
        Ok(v) => bail!("VERTFX_LIVE_DEMO の値が不正: {v}（1 を指定する）"),
        Err(e) => bail!("VERTFX_LIVE_DEMO を読めない: {e}"),
    }
}

/// `serve` が読む素材の置き場。
pub struct AssetDirs<'a> {
    pub samples: &'a Path,
    pub irs: &'a Path,
    /// 同梱の NAM。
    pub bundled_nams: &'a Path,
}

pub fn serve(
    listen: SocketAddr,
    dirs: &AssetDirs<'_>,
    state_dir: &Path,
    buffer_size: Option<u32>,
    rt_config: AudioRtConfig,
) -> Result<()> {
    // 他のスレッド（tokio・音声スレッド）を作る前に、音声以外のスレッドが引き継ぐコアを固定する
    if let Some(cpus) = rt_config.other_cpus() {
        apply_process_affinity(cpus)?;
        tracing::info!("音声以外のスレッドをコア {cpus} に固定した");
    }
    let t0 = Instant::now();
    let samples = wav::load_dir(dirs.samples)?;
    if samples.is_empty() {
        bail!(
            "{} に WAV が無い（scripts/fetch_samples.sh で取得できる）",
            dirs.samples.display()
        );
    }
    for s in &samples {
        tracing::info!(
            "音源: {}（{:.1} 秒, 元 {}Hz/{}ch）",
            s.name,
            s.duration_sec(),
            s.source_rate,
            s.source_channels
        );
    }
    tracing::info!("音源の読み込み: {:.1} 秒", t0.elapsed().as_secs_f64());

    let user_nams_dir = nams_dir(state_dir);
    let lib_path = library_path(state_dir);
    let irs = load_irs(dirs.irs)?;
    let nams = load_nams(dirs.bundled_nams, &user_nams_dir, MAX_BLOCK)?;
    let nam_packs = load_nam_packs(&user_nams_dir);
    let res = Arc::new(Resources {
        nams,
        irs: irs.into_iter().map(Arc::new).collect(),
        nam_packs,
    });
    let samples = Arc::new(samples.into_iter().map(Arc::new).collect());
    let live_demo = live_demo()?;
    let system = SystemManager::load(SystemConfig::from_state_dir(state_dir));
    if live_demo {
        // 試用モードでは足元スイッチ（試用）を最初から出す。消すのは開発者設定から
        system.default_foot_demo_on()?;
    }
    let graph = if live_demo {
        tracing::info!("ライブ運用を試すモード（VERTFX_LIVE_DEMO）で起動する");
        GraphStore::load_or(Some(&lib_path), res, samples, MAX_BLOCK, demo::library())?
    } else {
        GraphStore::load(Some(&lib_path), res, samples, MAX_BLOCK)?
    };
    tracing::info!("状態ディレクトリ: {}", state_dir.display());
    let initial_topology = alsa_topology_signature();
    let devices = list_devices(graph.required_device().as_deref());
    let interface = graph
        .required_device()
        .unwrap_or_else(|| NO_INTERFACE.to_string());
    let initial_buffer_size = buffer_size
        .or_else(|| system.buffer_size())
        .unwrap_or(DEFAULT_BUFFER_SIZE);
    let shared = Arc::new(Shared::with_rt(graph, rt_config));
    let (audio_tx, _) = broadcast::channel(256);
    let (events_tx, _) = broadcast::channel(256);
    let (audio, fail_rx) = AudioManager::new(shared.clone(), audio_tx.clone(), initial_buffer_size);
    if fake::enabled()? {
        tracing::info!("オーディオインターフェースの擬似モード（VERTFX_AUDIO_FAKE）で起動する");
    }
    let wifi = WifiConfig::from_env()?;
    let (foot_tx, foot_rx) = std::sync::mpsc::channel();
    let app = Arc::new(App {
        shared,
        audio,
        audio_tx,
        events_tx,
        devices: std::sync::RwLock::new(devices),
        wifi,
        system,
        listen_port: AtomicU16::new(listen.port()),
        midi: Arc::default(),
        foot_tx,
        publishing: std::sync::Mutex::new(()),
        nams_dir: user_nams_dir,
        nam_upload_lock: tokio::sync::Mutex::new(()),
    });
    // 開けなければ「なし」で回し、数秒ごとに再試行して見えたら開く（箱の選択は書き換えない）
    if let Err(e) = app.audio.select(&interface) {
        tracing::warn!("{e:#}");
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(server::serve(
        app,
        listen,
        fail_rx,
        foot_rx,
        initial_topology,
    ))
}

pub fn render(
    input: &Path,
    out_path: &Path,
    irs_dir: &Path,
    bundled_nams_dir: &Path,
    nams_dir: &Path,
    sets: &[String],
) -> Result<()> {
    let sample = wav::load(input)?;
    let irs: Vec<Arc<Ir>> = load_irs(irs_dir)?.into_iter().map(Arc::new).collect();
    let nams = load_nams(bundled_nams_dir, nams_dir, MAX_BLOCK)?;
    let params = SharedParams::new();
    fit_amp_type(&params, nams.len());
    apply_sets(&params, sets)?;
    let mut chain = Chain::new(MAX_BLOCK, &irs, &nams);
    chain.apply_params(&params)?;
    log_selected_ir(&params, &irs);

    // 末尾に 0.5 秒の無音を足して、余韻まで書き出す
    let mut src = sample.frames.clone();
    src.extend(std::iter::repeat_n(0.0, BASE_RATE as usize / 2));
    let mut out = vec![0f32; src.len()];
    let t0 = Instant::now();
    for (i, o) in src.chunks(MAX_BLOCK).zip(out.chunks_mut(MAX_BLOCK)) {
        chain.process(i, o);
    }
    let secs = t0.elapsed().as_secs_f64();
    wav::write_f32(out_path, BASE_RATE, &out)?;

    let stats = |v: &[f32]| {
        let peak = v.iter().fold(0f32, |a, x| a.max(x.abs()));
        let rms =
            (v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / v.len().max(1) as f64).sqrt();
        (
            20.0 * (peak as f64).max(1e-9).log10(),
            20.0 * rms.max(1e-9).log10(),
        )
    };
    let (ip, ir) = stats(&src);
    let (op, or) = stats(&out);
    println!("入力: peak {ip:.1} dBFS, rms {ir:.1} dBFS");
    println!("出力: peak {op:.1} dBFS, rms {or:.1} dBFS");
    println!(
        "処理: {:.2} 秒の音を {:.2} 秒で処理した（実時間の {:.1} 倍）",
        src.len() as f64 / BASE_RATE as f64,
        secs,
        src.len() as f64 / BASE_RATE as f64 / secs
    );
    println!("書き出し: {}", out_path.display());
    Ok(())
}

pub fn bench(
    seconds: f64,
    irs_dir: &Path,
    bundled_nams_dir: &Path,
    nams_dir: &Path,
    sets: &[String],
) -> Result<()> {
    let irs: Vec<Arc<Ir>> = load_irs(irs_dir)?.into_iter().map(Arc::new).collect();
    let nams = load_nams(bundled_nams_dir, nams_dir, MAX_BLOCK)?;
    let params = SharedParams::new();
    fit_amp_type(&params, nams.len());
    apply_sets(&params, sets)?;
    let mut chain = Chain::new(MAX_BLOCK, &irs, &nams);
    chain.apply_params(&params)?;
    log_selected_ir(&params, &irs);
    let n = (seconds * BASE_RATE as f64) as usize;
    // 220Hz の正弦波＋少しの倍音（ギターの単音に近い負荷）
    let input: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f64 / BASE_RATE as f64;
            (0.3 * (2.0 * std::f64::consts::PI * 220.0 * t).sin()
                + 0.1 * (2.0 * std::f64::consts::PI * 660.0 * t).sin()) as f32
        })
        .collect();
    let mut out = vec![0f32; n];
    for block in [64usize, MAX_BLOCK] {
        let t0 = Instant::now();
        for (i, o) in input.chunks(block).zip(out.chunks_mut(block)) {
            chain.process(i, o);
        }
        let secs = t0.elapsed().as_secs_f64();
        println!(
            "ブロック {block:4}: {seconds:.1} 秒の音を {secs:.3} 秒で処理（実時間の {:.1} 倍）",
            seconds / secs
        );
    }
    Ok(())
}

/// 同梱対象の固定 CC0 IR ファイル名（開発者の私用 WAV 混入を防ぐためこれだけを読む）。
pub const BUNDLED_CC0_IRS: &[&str] = &["01-greenback-sm57-a.wav", "04-greenback-e606.wav"];

/// 同梱 CC0 IR のみ（NAM 空）で組み立てた製品カタログ JSON を返す。
pub fn catalog_json(irs_dir: &Path) -> Result<String> {
    let mut irs = Vec::with_capacity(BUNDLED_CC0_IRS.len());
    for file in BUNDLED_CC0_IRS {
        let ir = load_ir(&irs_dir.join(file), BASE_RATE)?;
        irs.push(Arc::new(ir));
    }
    let res = Resources {
        nams: Vec::new(),
        irs,
        nam_packs: Vec::new(),
    };
    let payload = serde_json::json!({
        "genres": GENRES,
        "products": res.catalog(),
    });
    let mut json = serde_json::to_string_pretty(&payload)?;
    json.push('\n');
    Ok(json)
}
