//! resources/gear/*/*.dsp を `faust -lang rust` で Rust に変換し、OUT_DIR に置く。
//! .dsp が唯一の原本であり、生成物はコミットしない。
//! また、resources/gear/*/gear.toml から製品カタログのメタデータを生成し、
//! Web UI のビルド成果物 (web/dist) が無ければビルドを止める（バイナリに埋め込むため）。

use std::collections::BTreeMap;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GearFile {
    product: Vec<GearProductToml>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GearProductToml {
    id: String,
    name: String,
    subtitle: String,
    genre: String,
    order: Option<i64>,
    knob_order: Option<Vec<String>>,
    knob_layout: Option<String>,
    knob_ticks: Option<String>,
    face_title: Option<String>,
    preview_size: Option<[u16; 2]>,
    #[serde(default)]
    dk_solver: bool,
}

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

fn compile_faust_dsps(gear_dirs: &[PathBuf], out_dir: &Path) {
    let faust = env::var("FAUST").unwrap_or_else(|_| "faust".to_string());
    println!("cargo:rerun-if-env-changed=FAUST");
    println!("cargo:rerun-if-changed=dsp");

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
            .args(["-double", "-lang", "rust", "-cn", &class, "-I", "dsp"])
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

fn opt_str(v: Option<&str>) -> String {
    match v {
        Some(s) => format!("Some({s:?})"),
        None => "None".to_string(),
    }
}

fn validate_product(
    path: &Path,
    idx: usize,
    item: &GearProductToml,
    seen_ids: &mut BTreeMap<String, PathBuf>,
) {
    let fail = |msg: &str| -> ! {
        panic!(
            "gear.toml エラー ({} product[{idx}]): {msg}",
            path.display()
        );
    };

    for (field, val) in [
        ("id", item.id.as_str()),
        ("name", item.name.as_str()),
        ("subtitle", item.subtitle.as_str()),
        ("genre", item.genre.as_str()),
    ] {
        if val.is_empty() {
            fail(&format!("{field} は空でない文字列である必要がある"));
        }
    }

    if let Some(prev) = seen_ids.insert(item.id.clone(), path.to_path_buf()) {
        fail(&format!(
            "製品 id {:?} が重複している（既出: {}）",
            item.id,
            prev.display()
        ));
    }

    if !matches!(item.genre.as_str(), "drive" | "amp" | "cab" | "space") {
        fail(&format!(
            "genre={:?} が不正（drive / amp / cab / space のいずれか）",
            item.genre
        ));
    }

    if let Some(order) = &item.knob_order
        && (order.is_empty() || order.iter().any(String::is_empty))
    {
        fail("knob_order は空でない文字列の配列である必要がある");
    }

    if let Some(layout) = &item.knob_layout
        && layout != "tri"
    {
        fail(&format!("knob_layout={layout:?} が不正（tri のみ可）"));
    }

    if let Some(ticks) = &item.knob_ticks
        && !matches!(ticks.as_str(), "none" | "dots" | "numbers")
    {
        fail(&format!(
            "knob_ticks={ticks:?} が不正（none / dots / numbers のいずれか）"
        ));
    }

    if let Some(title) = &item.face_title
        && title.is_empty()
    {
        fail("face_title は空でない文字列である必要がある");
    }

    if let Some([w, h]) = item.preview_size
        && (w == 0 || h == 0)
    {
        fail("preview_size は正の整数 2 つの配列 [w, h] である必要がある");
    }
}

fn generate_gear_catalog(gear_dirs: &[PathBuf], out_dir: &Path) {
    let mut seen_ids = BTreeMap::new();
    let mut products: Vec<(i64, String, GearProductToml)> = Vec::new();

    for dir in gear_dirs {
        let toml_path = dir.join("gear.toml");
        if !toml_path.is_file() {
            panic!("{} に gear.toml が無い", dir.display());
        }
        println!("cargo:rerun-if-changed={}", toml_path.display());

        let raw = fs::read_to_string(&toml_path)
            .unwrap_or_else(|e| panic!("{} を読めない: {e}", toml_path.display()));
        let file: GearFile = toml::from_str(&raw)
            .unwrap_or_else(|e| panic!("gear.toml の解析に失敗 ({}): {e}", toml_path.display()));
        if file.product.is_empty() {
            panic!(
                "gear.toml エラー ({}): [[product]] が 1 つ以上必要である",
                toml_path.display()
            );
        }

        for (idx, item) in file.product.into_iter().enumerate() {
            validate_product(&toml_path, idx, &item, &mut seen_ids);
            let order = item.order.unwrap_or(10_000);
            let id = item.id.clone();
            products.push((order, id, item));
        }
    }

    products.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut code = String::from(
        "// build.rs が resources/gear/*/gear.toml から生成する。手で編集しない。\n\
         #[derive(Copy, Clone)]\n\
         pub struct GearProductMeta {\n\
         \x20   pub id: &'static str,\n\
         \x20   pub genre: &'static str,\n\
         \x20   pub name: &'static str,\n\
         \x20   pub subtitle: &'static str,\n\
         \x20   pub face_title: Option<&'static str>,\n\
         \x20   pub knob_order: Option<&'static [&'static str]>,\n\
         \x20   pub knob_layout: Option<&'static str>,\n\
         \x20   pub knob_ticks: Option<&'static str>,\n\
         \x20   pub preview_size: Option<[u16; 2]>,\n\
         \x20   pub dk_solver: bool,\n\
         }\n\n\
         pub const GEAR_PRODUCTS: &[GearProductMeta] = &[\n",
    );

    for (_, _, p) in &products {
        let knob_order = match &p.knob_order {
            Some(keys) => {
                let items: Vec<String> = keys.iter().map(|k| format!("{k:?}")).collect();
                format!("Some(&[{}])", items.join(", "))
            }
            None => "None".to_string(),
        };
        let preview_size = match p.preview_size {
            Some([w, h]) => format!("Some([{w}, {h}])"),
            None => "None".to_string(),
        };
        writeln!(
            code,
            "    GearProductMeta {{\n\
             \x20       id: {:?},\n\
             \x20       genre: {:?},\n\
             \x20       name: {:?},\n\
             \x20       subtitle: {:?},\n\
             \x20       face_title: {},\n\
             \x20       knob_order: {knob_order},\n\
             \x20       knob_layout: {},\n\
             \x20       knob_ticks: {},\n\
             \x20       preview_size: {preview_size},\n\
             \x20       dk_solver: {},\n\
             \x20   }},",
            p.id,
            p.genre,
            p.name,
            p.subtitle,
            opt_str(p.face_title.as_deref()),
            opt_str(p.knob_layout.as_deref()),
            opt_str(p.knob_ticks.as_deref()),
            p.dk_solver,
        )
        .unwrap();
    }
    code.push_str("];\n");

    fs::write(out_dir.join("gear_catalog.rs"), code).expect("gear_catalog.rs を書けない");
}

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let gear_root = Path::new("resources/gear");
    println!("cargo:rerun-if-changed={}", gear_root.display());

    let mut gear_dirs: Vec<PathBuf> = fs::read_dir(gear_root)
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

    compile_faust_dsps(&gear_dirs, &out_dir);
    generate_gear_catalog(&gear_dirs, &out_dir);

    println!("cargo:rerun-if-changed=web/dist");
    let index = Path::new("web/dist/index.html");
    if !index.exists() {
        panic!(
            "web/dist/index.html が無い。先に Web UI をビルドする: `npm --prefix web ci && npm --prefix web run build`（または scripts/build.sh）"
        );
    }
}
