//! dsp/*.dsp を `faust -lang rust` で Rust に変換し、OUT_DIR に置く。
//! .dsp が唯一の原本であり、生成物はコミットしない。
//! また、Web UI のビルド成果物 (web/dist) が無ければビルドを止める（バイナリに埋め込むため）。

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

/// (dsp ファイル, 生成する構造体名)
const MODULES: &[(&str, &str)] = &[
    ("dsp/bd2_core.dsp", "Bd2Core"),
    ("dsp/bd2_post.dsp", "Bd2Post"),
    ("dsp/cab.dsp", "Cab"),
    ("dsp/reverb.dsp", "Reverb"),
    ("dsp/delay.dsp", "Delay"),
];

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let faust = env::var("FAUST").unwrap_or_else(|_| "faust".to_string());

    println!("cargo:rerun-if-env-changed=FAUST");
    println!("cargo:rerun-if-changed=dsp");

    for (dsp, class) in MODULES {
        let stem = Path::new(dsp)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let out = out_dir.join(format!("{stem}.rs"));
        let status = Command::new(&faust)
            .args(["-double", "-lang", "rust", "-cn", class, "-I", "dsp", dsp, "-o"])
            .arg(&out)
            .status()
            .unwrap_or_else(|e| {
                panic!(
                    "faust を起動できない ({faust}): {e}\n`nix develop` の中でビルドするか、FAUST 環境変数で faust の場所を指定する"
                )
            });
        if !status.success() {
            panic!("faust が {dsp} の変換に失敗した ({status})");
        }
    }

    println!("cargo:rerun-if-changed=web/dist");
    let index = Path::new("web/dist/index.html");
    if !index.exists() {
        panic!(
            "web/dist/index.html が無い。先に Web UI をビルドする: `npm --prefix web ci && npm --prefix web run build`（または scripts/build.sh）"
        );
    }
}
