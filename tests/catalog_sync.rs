use std::path::Path;

#[test]
fn storybook_catalog_matches_rust_catalog() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let irs_dir = manifest_dir.join("resources/irs");
    let expected = vertfx::app::catalog_json(&irs_dir)
        .expect("同梱 CC0 IR からカタログ JSON を組み立てられること");
    let generated_path = manifest_dir.join("web/src/stories/catalog.generated.json");
    let actual = std::fs::read_to_string(&generated_path).unwrap_or_else(|e| {
        panic!(
            "{} を読めない ({e})。`./scripts/gen_catalog.sh` を実行して再生成すること",
            generated_path.display()
        )
    });

    let expected_val: serde_json::Value =
        serde_json::from_str(&expected).expect("生成した JSON を解釈できること");
    let actual_val: serde_json::Value = serde_json::from_str(&actual).unwrap_or_else(|e| {
        panic!(
            "{} の JSON が壊れている ({e})。`./scripts/gen_catalog.sh` を実行して更新すること",
            generated_path.display()
        )
    });

    assert_eq!(
        actual_val, expected_val,
        "web/src/stories/catalog.generated.json が Rust 側のカタログ（GENRES / Resources::catalog）と一致しない。`./scripts/gen_catalog.sh` を実行して更新すること"
    );
    assert_eq!(
        actual, expected,
        "web/src/stories/catalog.generated.json の整形が `vertfx catalog` の出力と一致しない。`./scripts/gen_catalog.sh` を実行して更新すること"
    );
}

/// 説明文の無い機材が混ざると、面板と機材一覧の見た目が揃わなくなる
#[test]
fn every_product_has_a_subtitle() {
    let irs_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources/irs");
    let catalog = vertfx::app::catalog_json(&irs_dir).expect("カタログ JSON を組み立てられること");
    let catalog: serde_json::Value =
        serde_json::from_str(&catalog).expect("生成した JSON を解釈できること");
    let products = catalog["products"]
        .as_array()
        .expect("製品の一覧があること");
    assert!(!products.is_empty());
    for p in products {
        let subtitle = p["subtitle"].as_str().unwrap_or_default();
        assert!(!subtitle.trim().is_empty(), "{} に説明文が無い", p["id"]);
    }
}
