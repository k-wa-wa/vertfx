use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};

use vertfx::app;
use vertfx::audio_io::list_devices;
use vertfx::offline::params::PARAMS;
use vertfx::realtime::{AudioRtConfig, CpuSet, MAX_BUFFER_SIZE};
use vertfx::storage::{DEFAULT_DEV_STATE_DIR, nams_dir};
use vertfx::system::{SystemConfig, ops};
use vertfx::wifi::{DEFAULT_IFACE, DEFAULT_RUN_DIR, watch};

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
        /// 同梱の NAM モデル（.nam）を置いたディレクトリ
        #[arg(
            long,
            env = "VERTFX_BUNDLED_NAMS",
            default_value = "resources/nams/bundled"
        )]
        bundled_nams: PathBuf,
        /// 状態ファイル（library.json・settings.json・nams/ 等）を置くディレクトリ
        #[arg(
            long,
            env = "VERTFX_STATE_DIR",
            default_value = DEFAULT_DEV_STATE_DIR
        )]
        state_dir: PathBuf,
        /// オーディオインターフェースのバッファサイズ（サンプル数。0 でデバイスの既定値、未指定時は設定ファイルの値または 128）
        #[arg(
            long,
            env = "VERTFX_BUFFER_SIZE",
            value_parser = clap::value_parser!(u32).range(..=MAX_BUFFER_SIZE as i64)
        )]
        buffer_size: Option<u32>,
        /// 音声スレッドを固定する CPU コア（例: 2）
        #[arg(long, env = "VERTFX_AUDIO_CPUS")]
        audio_cpus: Option<String>,
        /// 音声以外のスレッドを固定する CPU コア（例: 0-1）
        #[arg(long, env = "VERTFX_OTHER_CPUS")]
        other_cpus: Option<String>,
        /// 後半の音声処理を任せる補助コア（例: 3、未指定なら 1 コアで処理する）
        #[arg(long, env = "VERTFX_HELPER_CPU")]
        helper_cpu: Option<String>,
    },
    /// WAV をオフラインで処理する（48kHz・モノラル・32bit float で書き出す）
    Render {
        input: PathBuf,
        output: PathBuf,
        #[arg(long, env = "VERTFX_IRS", default_value = "resources/irs")]
        irs: PathBuf,
        #[arg(
            long,
            env = "VERTFX_BUNDLED_NAMS",
            default_value = "resources/nams/bundled"
        )]
        bundled_nams: PathBuf,
        #[arg(
            long,
            env = "VERTFX_STATE_DIR",
            default_value = DEFAULT_DEV_STATE_DIR
        )]
        state_dir: PathBuf,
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
        #[arg(
            long,
            env = "VERTFX_BUNDLED_NAMS",
            default_value = "resources/nams/bundled"
        )]
        bundled_nams: PathBuf,
        #[arg(
            long,
            env = "VERTFX_STATE_DIR",
            default_value = DEFAULT_DEV_STATE_DIR
        )]
        state_dir: PathBuf,
        #[arg(long = "set", value_name = "ID=VALUE")]
        sets: Vec<String>,
    },
    /// 各機材を 1 つずつ実測し、2 コア分割の重み表へ写す負荷率（%）を出す
    MeasureWeights {
        /// WAV を置いたディレクトリ
        #[arg(long, env = "VERTFX_SAMPLES", default_value = "resources/samples")]
        samples: PathBuf,
        #[arg(long, env = "VERTFX_IRS", default_value = "resources/irs")]
        irs: PathBuf,
        #[arg(
            long,
            env = "VERTFX_BUNDLED_NAMS",
            default_value = "resources/nams/bundled"
        )]
        bundled_nams: PathBuf,
        #[arg(
            long,
            env = "VERTFX_STATE_DIR",
            default_value = DEFAULT_DEV_STATE_DIR
        )]
        state_dir: PathBuf,
        /// 各設定（既定 / 重い側）を測る長さ（秒）
        #[arg(long, default_value_t = 1.5)]
        seconds: f64,
        /// 計測前のウォームアップ長（秒）
        #[arg(long, default_value_t = 0.3)]
        warmup_seconds: f64,
        /// 処理ブロック長（フレーム数。serve の標準と同じ 32）
        #[arg(long, default_value_t = 32)]
        block: usize,
        /// ブロックの合間に触るメモリ量（KiB）。他の機材にキャッシュを追い出される状態を再現する。0 で単体だけの速さ
        #[arg(long, default_value_t = 1024)]
        evict_kib: usize,
        /// 測る機材を絞る（複数指定・カンマ区切り可。例: --only bd2,ts808 --only nam:wavenet_a2）
        #[arg(long)]
        only: Vec<String>,
        /// 測定スレッドを固定する CPU コア（例: 2）
        #[arg(long)]
        cpu: Option<String>,
    },
    /// オーディオインターフェースの一覧を表示する
    Devices,
    /// パラメータの一覧を表示する
    Params,
    /// Wi-Fi の接続状態を監視し、つながらないときに AP を出す（Raspberry Pi 用）
    WifiWatch {
        /// Wi-Fi デバイス名
        #[arg(long, env = "VERTFX_WIFI_IFACE", default_value = DEFAULT_IFACE)]
        iface: String,
        /// 状態ファイルを置くディレクトリ
        #[arg(long, env = "VERTFX_WIFI_RUN_DIR", default_value = DEFAULT_RUN_DIR)]
        run_dir: PathBuf,
        /// AP モードのパスフレーズ（必須。8〜63 文字）
        #[arg(long, env = "VERTFX_AP_PASSPHRASE")]
        ap_passphrase: String,
        /// 起動・切断後に保存済み Wi-Fi の接続を待つ秒数
        #[arg(long, env = "VERTFX_WIFI_BOOT_WAIT_SECS", default_value_t = 30)]
        boot_wait_secs: u64,
        /// AP に端末がつながっていない状態が続いてから再探索する秒数
        #[arg(long, env = "VERTFX_WIFI_AP_IDLE_SECS", default_value_t = 120)]
        ap_idle_secs: u64,
        /// 監視のポーリング間隔（秒）
        #[arg(long, default_value_t = 2)]
        poll_secs: u64,
        /// クライアント接続中に既定ゲートウェイの ARP 疎通を確認する間隔（秒）
        #[arg(long, env = "VERTFX_WIFI_GW_PROBE_SECS", default_value_t = 30)]
        gw_probe_secs: u64,
    },
    /// 開発者モードの SSH 設定を sshd.service へ反映する（systemd 用）
    #[command(hide = true)]
    SystemSshSync,
    /// ホスト名設定をカーネルと avahi-daemon へ反映する（systemd 用）
    #[command(hide = true)]
    SystemHostnameSync {
        /// 起動時に avahi-daemon より前に実行する場合に再起動を省く
        #[arg(long)]
        no_restart_avahi: bool,
    },
    /// 終了要求を処理し、状態を書き出してから電源を切る（systemd 用）
    #[command(hide = true)]
    SystemPoweroff,
    /// /dev/vcio の get_throttled 値だけを /run/vertfx-system/throttled へ書き出す（systemd 用）
    #[command(hide = true)]
    SystemThrottledSync,
    /// OTA 更新要求を処理し、新しい世代へ切り替えて再起動する（systemd 用）
    #[command(hide = true)]
    OtaApply,
    /// 更新後の初回起動で HTTP 応答を確認し、無応答なら前の世代へ戻す（systemd 用）
    #[command(hide = true)]
    OtaBootGuard,
    /// 同梱 CC0 IR のみから組み立てたカタログ JSON を標準出力へ出す（Storybook 用）
    #[command(hide = true)]
    Catalog {
        #[arg(long, env = "VERTFX_IRS", default_value = "resources/irs")]
        irs: PathBuf,
    },
}

fn main() -> Result<()> {
    tracing_subscriber::fmt().with_target(false).init();
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Serve {
            listen,
            samples,
            irs,
            bundled_nams,
            state_dir,
            buffer_size,
            audio_cpus,
            other_cpus,
            helper_cpu,
        } => {
            let rt_config = AudioRtConfig::new(
                audio_cpus.as_deref().map(CpuSet::parse).transpose()?,
                other_cpus.as_deref().map(CpuSet::parse).transpose()?,
                helper_cpu,
            )?;
            app::serve(
                listen,
                &app::AssetDirs {
                    samples: &samples,
                    irs: &irs,
                    bundled_nams: &bundled_nams,
                },
                &state_dir,
                buffer_size,
                rt_config,
            )
        }
        Cmd::Render {
            input,
            output,
            irs,
            bundled_nams,
            state_dir,
            sets,
        } => app::render(
            &input,
            &output,
            &irs,
            &bundled_nams,
            &nams_dir(&state_dir),
            &sets,
        ),
        Cmd::Bench {
            seconds,
            irs,
            bundled_nams,
            state_dir,
            sets,
        } => app::bench(seconds, &irs, &bundled_nams, &nams_dir(&state_dir), &sets),
        Cmd::MeasureWeights {
            samples,
            irs,
            bundled_nams,
            state_dir,
            seconds,
            warmup_seconds,
            block,
            evict_kib,
            only,
            cpu,
        } => app::measure_weights(&app::MeasureOptions {
            samples_dir: &samples,
            irs_dir: &irs,
            bundled_nams_dir: &bundled_nams,
            user_nams_dir: &nams_dir(&state_dir),
            seconds,
            warmup_seconds,
            block,
            evict_kib,
            only: &only,
            cpu: cpu.as_deref(),
        }),
        Cmd::Devices => {
            for d in list_devices(None) {
                println!(
                    "{}\t{}\t入力 {}・出力 {}",
                    d.id, d.label, d.inputs, d.outputs
                );
                for a in &d.aliases {
                    println!("\t同じ機器: {a}");
                }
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
        Cmd::WifiWatch {
            iface,
            run_dir,
            ap_passphrase,
            boot_wait_secs,
            ap_idle_secs,
            poll_secs,
            gw_probe_secs,
        } => watch::run(watch::WatchOptions {
            iface,
            run_dir,
            ap_passphrase,
            boot_wait: Duration::from_secs(boot_wait_secs),
            ap_idle: Duration::from_secs(ap_idle_secs),
            poll_interval: Duration::from_secs(poll_secs.max(1)),
            gw_probe_interval: Duration::from_secs(gw_probe_secs.max(1)),
        }),
        Cmd::SystemSshSync => ops::run_ssh_sync(&SystemConfig::from_env()),
        Cmd::SystemHostnameSync { no_restart_avahi } => {
            ops::run_hostname_sync(&SystemConfig::from_env(), !no_restart_avahi)
        }
        Cmd::SystemPoweroff => ops::run_poweroff(&SystemConfig::from_env()),
        Cmd::SystemThrottledSync => ops::run_throttled_sync(&SystemConfig::from_env()),
        Cmd::OtaApply => ops::run_ota_apply(&SystemConfig::from_env()),
        Cmd::OtaBootGuard => ops::run_ota_boot_guard(&SystemConfig::from_env()),
        Cmd::Catalog { irs } => {
            print!("{}", app::catalog_json(&irs)?);
            Ok(())
        }
    }
}
