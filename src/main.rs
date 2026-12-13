use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

use vertfx::app;
use vertfx::audio_io::list_devices;
use vertfx::offline::params::PARAMS;
use vertfx::realtime::MAX_BUFFER_SIZE;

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
            value_parser = clap::value_parser!(u32).range(..=MAX_BUFFER_SIZE as i64)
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
        } => app::serve(listen, &samples, &irs, &nams, &graph, buffer_size),
        Cmd::Render {
            input,
            output,
            irs,
            nams,
            sets,
        } => app::render(&input, &output, &irs, &nams, &sets),
        Cmd::Bench {
            seconds,
            irs,
            nams,
            sets,
        } => app::bench(seconds, &irs, &nams, &sets),
        Cmd::Devices => {
            for d in list_devices() {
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
