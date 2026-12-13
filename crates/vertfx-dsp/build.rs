//! リポジトリ直下の `resources/gear/*/*.dsp` を `faust -lang rust` で Rust に変換し、OUT_DIR に置く。
//! `.dsp` が唯一の原本であり、生成物はコミットしない。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn to_pascal_case(stem: &str) -> String {
    stem.split('_')
        .filter(|s| !s.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut out = first.to_uppercase().to_string();
                    out.push_str(chars.as_str());
                    out
                }
                None => String::new(),
            }
        })
        .collect()
}

fn compile_faust_dsps(dsp_inc: &Path, gear_dirs: &[PathBuf], out_dir: &Path) {
    let faust = env::var("FAUST").unwrap_or_else(|_| "faust".to_string());
    println!("cargo:rerun-if-env-changed=FAUST");
    println!("cargo:rerun-if-changed={}", dsp_inc.display());

    let mut dsp_files = Vec::new();
    for dir in gear_dirs {
        let entries =
            fs::read_dir(dir).unwrap_or_else(|e| panic!("{} を読めない: {e}", dir.display()));
        for entry in entries {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "dsp") {
                dsp_files.push(path);
            }
        }
    }
    dsp_files.sort();

    for dsp in dsp_files {
        println!("cargo:rerun-if-changed={}", dsp.display());
        let stem = dsp
            .file_stem()
            .expect("dsp file stem")
            .to_string_lossy()
            .to_string();
        let class = to_pascal_case(&stem);
        let out = out_dir.join(format!("{stem}.rs"));
        let status = Command::new(&faust)
            .args(["-double", "-lang", "rust", "-cn", &class, "-I"])
            .arg(dsp_inc)
            .arg(&dsp)
            .arg("-o")
            .arg(&out)
            .status()
            .unwrap_or_else(|e| {
                panic!(
                    "faust を起動できない ({faust}): {e}\n`nix develop` の中でビルドするか、FAUST 環境変数で faust の場所を指定する"
                )
            });
        if !status.success() {
            panic!("faust が {} の変換に失敗した ({status})", dsp.display());
        }
    }
}

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf();
    let dsp_inc = repo_root.join("dsp");
    let gear_root = repo_root.join("resources/gear");
    println!("cargo:rerun-if-changed={}", gear_root.display());

    let mut gear_dirs: Vec<PathBuf> = fs::read_dir(&gear_root)
        .unwrap_or_else(|e| panic!("{} を読めない: {e}", gear_root.display()))
        .filter_map(|e| {
            let p = e.ok()?.path();
            p.is_dir().then_some(p)
        })
        .collect();
    gear_dirs.sort();
    for dir in &gear_dirs {
        println!("cargo:rerun-if-changed={}", dir.display());
    }

    compile_faust_dsps(&dsp_inc, &gear_dirs, &out_dir);
}
