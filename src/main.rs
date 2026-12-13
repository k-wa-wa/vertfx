use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use tokio::sync::broadcast;

use vertfx::dsp::bd2::BASE_RATE;
use vertfx::dsp::chain::Chain;
use vertfx::dsp::convolver::Ir;
use vertfx::dsp::nam::{self, NamModel};
use vertfx::dsp::nodes::Resources;
use vertfx::engine::{MAX_BLOCK, Shared};
use vertfx::graph::{self, GraphStore};
use vertfx::output::{self, AudioManager};
use vertfx::params::{self, PARAMS, SharedParams};
use vertfx::server::{self, App};
use vertfx::wav;

#[derive(Parser)]
#[command(name = "vertfx", about = "WDF ギタープロセッサー（BD-2）")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Web サーバーを起動する
    Serve {
        /// 待ち受けるアドレス
        #[arg(long, env = "VERTFX_LISTEN", default_value = "0.0.0.0:8787")]
        listen: SocketAddr,
        /// WAV を置いたディレクトリ
        #[arg(long, env = "VERTFX_SAMPLES", default_value = "resources/samples")]
        samples: PathBuf,
        /// キャビの IR（48kHz の WAV）を置いたディレクトリ
        #[arg(long, env = "VERTFX_IRS", default_value = "resources/irs")]
        irs: PathBuf,
        /// NAM のモデル（.nam）を置いたディレクトリ
        #[arg(long, env = "VERTFX_NAMS", default_value = "resources/nams")]
        nams: PathBuf,
        /// 配線を保存するファイル（無ければ WAV の入力とブラウザの出力だけから始める）
        #[arg(long, env = "VERTFX_GRAPH", default_value = "graph.json")]
        graph: PathBuf,
        /// オーディオインターフェースのバッファサイズ（サンプル数。0 でデバイスの既定値、未指定時は配線ファイルの値または 128）
        #[arg(
            long,
            env = "VERTFX_BUFFER_SIZE",
            value_parser = clap::value_parser!(u32).range(..=output::MAX_BUFFER_SIZE as i64)
        )]
        buffer_size: Option<u32>,
    },
    /// WAV をオフラインで処理する（48kHz・モノラル・32bit float で書き出す）
    Render {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, env = "VERTFX_IRS", default_value = "resources/irs")]
        irs: PathBuf,
        #[arg(long, env = "VERTFX_NAMS", default_value = "resources/nams")]
        nams: PathBuf,
        /// パラメータを id=値 で指定する（複数可）。id は `vertfx params` で見る
        #[arg(long = "set", value_name = "ID=VALUE")]
        sets: Vec<String>,
    },
    /// 処理速度を測る（実時間の何倍で処理できるか）
    Bench {
        /// 処理する長さ（秒）
        #[arg(long, default_value_t = 10.0)]
        seconds: f64,
        #[arg(long, env = "VERTFX_IRS", default_value = "resources/irs")]
        irs: PathBuf,
        #[arg(long, env = "VERTFX_NAMS", default_value = "resources/nams")]
        nams: PathBuf,
        #[arg(long = "set", value_name = "ID=VALUE")]
        sets: Vec<String>,
    },
    /// オーディオインターフェースの一覧を表示する
    Devices,
    /// パラメータの一覧を表示する
    Params,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt().with_target(false).init();
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Serve {
            listen,
            samples,
            irs,
            nams,
            graph,
            buffer_size,
        } => serve(listen, samples, irs, nams, graph, buffer_size),
        Cmd::Render {
            input,
            output,
            irs,
            nams,
            sets,
        } => render(input, output, irs, nams, sets),
        Cmd::Bench {
            seconds,
            irs,
            nams,
            sets,
        } => bench(seconds, irs, nams, sets),
        Cmd::Devices => {
            for d in output::list_devices() {
                println!(
                    "{}\t{}\t入力 {}・出力 {}",
                    d.id, d.label, d.inputs, d.outputs
                );
            }
            Ok(())
        }
        Cmd::Params => {
            for p in PARAMS {
                println!(
                    "{}\t{}\t{}..{} {}\t既定 {}",
                    p.id, p.label, p.min, p.max, p.unit, p.default
                );
            }
            Ok(())
        }
    }
}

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

/// IR を読み込む。ディレクトリが無ければ警告して空を返す（キャビは簡易 EQ だけになる）
fn load_irs(dir: &Path) -> Result<Vec<Ir>> {
    if !dir.is_dir() {
        tracing::warn!(
            "IR のディレクトリ {} が無い。キャビは簡易 EQ だけになる（scripts/fetch_irs.sh で取得できる）",
            dir.display()
        );
        return Ok(Vec::new());
    }
    let irs = Ir::load_dir(dir, BASE_RATE)?;
    for ir in &irs {
        tracing::info!("IR: {}", ir.name);
    }
    if irs.is_empty() {
        tracing::warn!(
            "{} に IR が無い。キャビは簡易 EQ だけになる（scripts/fetch_irs.sh で取得できる）",
            dir.display()
        );
    }
    Ok(irs)
}

/// NAM を読み込む。ディレクトリが無ければ警告して空を返す。
/// 読めないモデルと 48kHz でないモデルは、警告して一覧から外す
fn load_nams(dir: &Path) -> Result<Vec<NamModel>> {
    if !dir.is_dir() {
        tracing::warn!(
            "NAM のディレクトリ {} が無い。アンプは OFF と回路モデルだけになる（.nam を置くと選べる）",
            dir.display()
        );
        return Ok(Vec::new());
    }
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("{} を読めない", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("nam")))
        .collect();
    paths.sort();
    let mut models = Vec::new();
    for path in paths {
        let m = match NamModel::load(&path, MAX_BLOCK) {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!("NAM を外す: {e:#}");
                continue;
            }
        };
        match m.info.sample_rate {
            Some(sr) if (sr - BASE_RATE as f64).abs() > 0.5 => {
                tracing::warn!(
                    "NAM を外す: {} は {sr}Hz のモデル（{}Hz のものだけを使う）",
                    path.display(),
                    BASE_RATE
                );
                continue;
            }
            Some(_) => {}
            None => tracing::info!(
                "{} にサンプリング周波数が書かれていない。{}Hz とみなす",
                path.display(),
                nam::DEFAULT_SAMPLE_RATE
            ),
        }
        tracing::info!(
            "NAM: {}（{}、入力 {}）",
            m.name,
            m.info.architecture,
            match m.info.input_level_dbu {
                Some(d) => format!("{d} dBu"),
                None => "レベルの記載なし。1V をフルスケールとする".to_string(),
            }
        );
        models.push(m);
    }
    if models.is_empty() {
        tracing::warn!(
            "{} に使える NAM が無い。アンプは OFF と回路モデルだけになる",
            dir.display()
        );
    }
    Ok(models)
}

/// NAM があれば最初の NAM を、無ければ OFF を既定のアンプにする
fn fit_amp_type(params: &SharedParams, nam_count: usize) {
    let i = params::find("amp_type").expect("amp_type はある");
    params.set(i, if nam_count > 0 { 1.0 } else { 0.0 });
}

/// IR が無いときは、キャビの種類を簡易 EQ にしておく
fn fit_cab_type(params: &SharedParams, ir_count: usize) {
    let i = params::find("cab_type").expect("cab_type はある");
    if params.get(i).round() as usize > ir_count {
        params.set(i, 0.0);
    }
}

fn serve(
    listen: SocketAddr,
    samples_dir: PathBuf,
    irs_dir: PathBuf,
    nams_dir: PathBuf,
    graph_path: PathBuf,
    buffer_size: Option<u32>,
) -> Result<()> {
    let t0 = Instant::now();
    let samples = wav::load_dir(&samples_dir)?;
    if samples.is_empty() {
        bail!(
            "{} に WAV が無い（scripts/fetch_samples.sh で取得できる）",
            samples_dir.display()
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

    let irs = load_irs(&irs_dir)?;
    let nams = load_nams(&nams_dir)?;
    let res = Arc::new(Resources {
        nams,
        irs: irs.into_iter().map(Arc::new).collect(),
    });
    let samples = Arc::new(samples.into_iter().map(Arc::new).collect());
    let graph = GraphStore::load(Some(&graph_path), res, samples, MAX_BLOCK)?;
    tracing::info!("配線: {}", graph_path.display());
    let interface = graph
        .required_device()
        .unwrap_or_else(|| graph::NO_INTERFACE.to_string());
    let initial_buffer_size = buffer_size
        .or_else(|| graph.buffer_size())
        .unwrap_or(output::DEFAULT_BUFFER_SIZE);
    let shared = Arc::new(Shared::new(graph));
    let (audio_tx, _) = broadcast::channel(256);
    let (events_tx, _) = broadcast::channel(256);
    let app = Arc::new(App {
        shared: shared.clone(),
        audio: AudioManager::new(shared, audio_tx.clone(), initial_buffer_size),
        audio_tx,
        events_tx,
        devices: output::list_devices(),
    });
    // 開けなければ「なし」で回して知らせる（箱の選択は書き換えない。挿し直してサーバーを起動し直せばよい）
    if let Err(e) = app.audio.select(&interface) {
        tracing::warn!("{e:#}");
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    rt.block_on(server::serve(app, listen))
}

fn render(
    input: PathBuf,
    out_path: PathBuf,
    irs_dir: PathBuf,
    nams_dir: PathBuf,
    sets: Vec<String>,
) -> Result<()> {
    let sample = wav::load(&input)?;
    let irs: Vec<Arc<Ir>> = load_irs(&irs_dir)?.into_iter().map(Arc::new).collect();
    let nams = load_nams(&nams_dir)?;
    let params = SharedParams::new();
    fit_cab_type(&params, irs.len());
    fit_amp_type(&params, nams.len());
    apply_sets(&params, &sets)?;
    let mut chain = Chain::new(MAX_BLOCK, &irs, &nams);
    chain.apply_params(&params);

    // 末尾に 0.5 秒の無音を足して、余韻まで書き出す
    let mut src = sample.frames.clone();
    src.extend(std::iter::repeat_n(0.0, BASE_RATE as usize / 2));
    let mut out = vec![0f32; src.len()];
    let t0 = Instant::now();
    for (i, o) in src.chunks(MAX_BLOCK).zip(out.chunks_mut(MAX_BLOCK)) {
        chain.process(i, o);
    }
    let secs = t0.elapsed().as_secs_f64();
    wav::write_f32(&out_path, BASE_RATE, &out)?;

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

fn bench(seconds: f64, irs_dir: PathBuf, nams_dir: PathBuf, sets: Vec<String>) -> Result<()> {
    let irs: Vec<Arc<Ir>> = load_irs(&irs_dir)?.into_iter().map(Arc::new).collect();
    let nams = load_nams(&nams_dir)?;
    let params = SharedParams::new();
    fit_cab_type(&params, irs.len());
    fit_amp_type(&params, nams.len());
    apply_sets(&params, &sets)?;
    let mut chain = Chain::new(MAX_BLOCK, &irs, &nams);
    chain.apply_params(&params);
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
