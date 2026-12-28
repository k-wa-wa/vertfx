//! 2 コア分割の重み表の網羅性と、実行中の実測上書き（パッチ切替時の引き継ぎ・NAM ファイル別分離）を確かめる。

use std::collections::{BTreeSet, HashSet};
use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::Arc;
use vertfx::assets::nam::load_nam;
use vertfx::assets::nampack::import_nam_pack_zip;
use vertfx::assets::wav::Sample;
use vertfx::control::{Engine, GraphStore, LiveOp, Shared};
use vertfx::nodes::Resources;
use vertfx::nodes::catalog::gear_product_ids;
use vertfx::realtime::MAX_BLOCK;
use vertfx::realtime::rig::weights::{
    CONFIRM_WINDOWS, EFFECT_WEIGHTS, MIN_SAMPLES, PLAYING_MIN_SAMPLES, WARMUP_BLOCKS, base_weight,
    nam_pack_weight_key, nam_profile_weight,
};
use vertfx_dsp::core::convolver::Ir;
use vertfx_dsp::nam::NamProfile;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

fn sample() -> Arc<Sample> {
    Arc::new(Sample {
        name: "riff".into(),
        path: "riff".into(),
        frames: (0..4800)
            .map(|i| ((i as f32) * 0.041).sin() * 0.25)
            .collect(),
        source_rate: 48000,
        source_channels: 1,
    })
}

#[test]
fn weight_table_covers_every_catalog_product_and_gear_toml() {
    let ir_h: Vec<f64> = (0..128).map(|i| if i == 0 { 1.0 } else { 0.0 }).collect();
    let ir = Arc::new(Ir::from_samples("test-ir", &ir_h, 48000.0).unwrap());
    let nam = load_nam(Path::new("tests/fixtures/nam/wavenet.nam"), MAX_BLOCK).unwrap();
    let res = Resources {
        nams: vec![nam],
        irs: vec![ir],
        nam_packs: vec![],
    };

    // gear.toml から生成された全固定製品が EFFECT_WEIGHTS に過不足なく載っていること
    let gear_fixed: BTreeSet<&str> = gear_product_ids()
        .into_iter()
        .filter(|id| !id.ends_with(":*"))
        .collect();
    let table_fixed: BTreeSet<&str> = EFFECT_WEIGHTS.iter().map(|(k, _)| *k).collect();
    assert_eq!(
        gear_fixed, table_fixed,
        "EFFECT_WEIGHTS と gear.toml の固定製品一覧が一致していない"
    );

    // カタログ上の全エフェクト製品に土台の重みが定義されていること
    for product in res.catalog() {
        if matches!(
            product.id.as_str(),
            "input" | "output" | "switcher" | "looper"
        ) {
            continue;
        }
        if let Some(name) = product.id.strip_prefix("nam:") {
            let model = res.nam_model(name).expect("NAM モデルが一覧にある");
            assert!(nam_profile_weight(model.profile()).weight >= 1);
        } else {
            assert!(
                base_weight(&product.id).is_some(),
                "カタログ製品 {} が重み表に無い",
                product.id
            );
        }
    }

    // 未知の機材で黙って既定値（20 など）を返さないこと
    assert_eq!(base_weight("unknown_pedal"), None);
    for &p in NamProfile::ALL {
        assert!(nam_profile_weight(p).weight >= 1);
    }
}

#[test]
fn measured_weights_persist_across_patch_switch_and_skip_bypassed_nodes() {
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![],
    });
    let g = GraphStore::load(None, res, Arc::new(vec![sample()]), MAX_BLOCK).unwrap();
    g.set_bypass("n1", false).unwrap();
    let d1 = g.add_node("delay", 0.0, 0.0).unwrap();
    let r1 = g.add_node("reverb", 0.0, 0.0).unwrap();
    g.connect("n1", &d1).unwrap();
    g.connect(&d1, &r1).unwrap();
    g.connect(&r1, "n2").unwrap();
    // reverb は OFF にしておく
    g.set_bypass(&r1, true).unwrap();

    let sh = Arc::new(Shared::new(g));
    let mut engine = Engine::new(sh.clone(), None);

    // ウォームアップ + 十分な演奏量を処理し（周期的に吸い上げ）、実際に表の値が上書きされることを確かめる
    for _ in 0..WARMUP_BLOCKS {
        engine.render(32, None);
    }
    let mut done = 0u64;
    while done < PLAYING_MIN_SAMPLES + MIN_SAMPLES * 2 {
        for _ in 0..MIN_SAMPLES {
            engine.render(32, None);
        }
        sh.graph.poll_weights();
        done += MIN_SAMPLES;
    }

    let delay_st = sh.graph.weight_status("delay").expect("delay の記録がある");
    assert!(
        delay_st.overridden,
        "ON の delay は実測値で上書きされる: {delay_st:?}"
    );
    assert!(delay_st.confirmed.is_some());
    assert!(delay_st.samples >= PLAYING_MIN_SAMPLES);
    let expected_effective = delay_st.effective;

    // OFF の reverb は 1 サンプルも記録されない
    let reverb_st = sh
        .graph
        .weight_status("reverb")
        .expect("reverb の記録がある");
    assert_eq!(reverb_st.samples, 0, "OFF の間は計測を汚さない");
    assert!(!reverb_st.overridden);

    // 別パッチを追加して切り替え、部品を作り直しても delay の覚えた値が引き継がれる
    let before = delay_st.samples;
    sh.graph
        .live_op(LiveOp::PatchAdd {
            name: "Patch 2".into(),
            from: None,
            setlist: None,
        })
        .unwrap();
    let view = sh.graph.live_view();
    let patch2 = view["patches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Patch 2")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    sh.graph
        .live_op(LiveOp::GotoPatch { patch: patch2 })
        .unwrap();
    let d2 = sh.graph.add_node("delay", 0.0, 0.0).unwrap();
    let gview = sh.graph.view();
    let nodes = gview["nodes"].as_array().unwrap();
    let in2 = nodes.iter().find(|n| n["kind"] == "input").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let out2 = nodes.iter().find(|n| n["kind"] == "output").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    sh.graph.connect(&in2, &d2).unwrap();
    sh.graph.connect(&d2, &out2).unwrap();
    sh.graph.set_bypass(&in2, false).unwrap();

    for _ in 0..(WARMUP_BLOCKS as usize + 16) {
        engine.render(32, None);
    }
    sh.graph.poll_weights();

    let after = sh.graph.weight_status("delay").expect("delay の記録がある");
    assert!(
        after.overridden,
        "パッチ切替後も上書き状態が保たれる: {after:?}"
    );
    assert_eq!(after.effective, expected_effective);
    assert!(
        after.samples > before,
        "パッチ切替後の新部品も同じキーに追記される: {before} -> {}",
        after.samples
    );
}

#[test]
fn different_nam_files_of_same_profile_are_tracked_separately() {
    let dir = std::env::temp_dir().join(format!("vertfx-weights-nam-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // 同じ WaveNetSmall 種別になる 2 つのファイルを別々の単体 NAM として用意する
    let wavenet_bytes = std::fs::read("tests/fixtures/nam/wavenet.nam").unwrap();
    let path_a = dir.join("tiny_a.nam");
    let path_b = dir.join("tiny_b.nam");
    std::fs::write(&path_a, &wavenet_bytes).unwrap();
    std::fs::write(&path_b, &wavenet_bytes).unwrap();
    let nam_a = load_nam(&path_a, MAX_BLOCK).unwrap();
    let nam_b = load_nam(&path_b, MAX_BLOCK).unwrap();
    assert_eq!(nam_a.profile(), nam_b.profile(), "同じ NAM 種別で比較する");

    // 同じパック内でも別バリアントは別キーで記録されることを確認する
    let mut zip_buf = Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut zip_buf);
        let opts = SimpleFileOptions::default();
        zw.start_file("01_a.nam", opts).unwrap();
        zw.write_all(&wavenet_bytes).unwrap();
        zw.start_file("02_b.nam", opts).unwrap();
        zw.write_all(&wavenet_bytes).unwrap();
        zw.finish().unwrap();
    }
    let pack = import_nam_pack_zip(
        &dir,
        Some("TwoTiny.zip"),
        &zip_buf.into_inner(),
        MAX_BLOCK,
        &HashSet::new(),
    )
    .unwrap()
    .pack;
    let pack_id = pack.id.clone();
    let pack_kind = pack.kind();
    let v0_file = pack.variants[0].file.clone();
    let v1_file = pack.variants[1].file.clone();

    let res = Arc::new(Resources {
        nams: vec![nam_a, nam_b],
        irs: vec![],
        nam_packs: vec![Arc::new(pack)],
    });
    let g = GraphStore::load(None, res, Arc::new(vec![sample()]), MAX_BLOCK).unwrap();
    g.set_bypass("n1", false).unwrap();

    // tiny_a だけ通す（tiny_b は繋がない）
    let na = g.add_node("nam:tiny_a", 0.0, 0.0).unwrap();
    let nb = g.add_node("nam:tiny_b", 0.0, 0.0).unwrap();
    let np = g.add_node(&pack_kind, 0.0, 0.0).unwrap();
    g.connect("n1", &na).unwrap();
    g.connect(&na, "n2").unwrap();
    g.connect("n1", &np).unwrap();
    g.connect(&np, "n2").unwrap();
    let _ = nb;

    let sh = Arc::new(Shared::new(g));
    let mut engine = Engine::new(sh.clone(), None);
    for _ in 0..(WARMUP_BLOCKS as usize + 32) {
        engine.render(32, None);
    }
    sh.graph.poll_weights();

    let st_a = sh.graph.weight_status("nam:tiny_a").unwrap();
    let st_b = sh.graph.weight_status("nam:tiny_b").unwrap();
    assert!(st_a.samples > 0);
    assert_eq!(st_b.samples, 0, "別ファイル tiny_b には記録されない");

    let key_v0 = nam_pack_weight_key(&pack_id, &v0_file);
    let key_v1 = nam_pack_weight_key(&pack_id, &v1_file);
    let st_v0 = sh.graph.weight_status(&key_v0).unwrap();
    assert!(st_v0.samples > 0);
    assert!(
        sh.graph.weight_status(&key_v1).is_none(),
        "まだ選んでいない variant 1 の記録は作られない"
    );

    // variant 1 へ切り替えるとフェード（5ms = 約 8 ブロック）の完了後に新バリアントへ差し替わる
    sh.graph.set_param(&np, "variant", 1.0).unwrap();
    for _ in 0..(16 + WARMUP_BLOCKS as usize) {
        engine.render(32, None);
    }
    sh.graph.poll_weights();
    let v0_settled = sh.graph.weight_status(&key_v0).unwrap().samples;
    let v1_settled = sh.graph.weight_status(&key_v1).unwrap().samples;

    // 差し替え完了後は旧バリアントに 1 サンプルも増えず、新バリアントだけが増える
    for _ in 0..32 {
        engine.render(32, None);
    }
    sh.graph.poll_weights();

    let st_v0_after = sh.graph.weight_status(&key_v0).unwrap();
    let st_v1_after = sh.graph.weight_status(&key_v1).unwrap();
    assert_eq!(
        st_v0_after.samples, v0_settled,
        "差し替え完了後は旧バリアントへ記録されない"
    );
    assert!(
        st_v1_after.samples > v1_settled,
        "差し替え完了後は新バリアントへ記録される"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn excludes_warmup_bypass_fade_short_blocks_and_silence() {
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![],
    });
    let g = GraphStore::load(None, res, Arc::new(vec![sample()]), MAX_BLOCK).unwrap();
    g.set_bypass("n1", false).unwrap();
    let d = g.add_node("delay", 0.0, 0.0).unwrap();
    g.connect("n1", &d).unwrap();
    g.connect(&d, "n2").unwrap();

    let sh = Arc::new(Shared::new(g));
    let mut engine = Engine::new(sh.clone(), None);

    // 1. 作成直後の WARMUP_BLOCKS だけ処理しても記録されない
    for _ in 0..WARMUP_BLOCKS {
        engine.render(32, None);
    }
    sh.graph.poll_weights();
    assert_eq!(sh.graph.weight_status("delay").unwrap().samples, 0);

    // 2. 16 フレーム未満の端数ブロックは記録されない
    for _ in 0..10 {
        engine.render(8, None);
    }
    sh.graph.poll_weights();
    assert_eq!(sh.graph.weight_status("delay").unwrap().samples, 0);

    // 3. 入力を OFF（無音）にすると、何ブロック回しても記録されない
    sh.graph.set_bypass("n1", true).unwrap();
    // フェードが完全に落ち切るまで回してから無音区間を試す
    for _ in 0..32 {
        engine.render(32, None);
    }
    sh.graph.poll_weights();
    let before_silence = sh.graph.weight_status("delay").unwrap().samples;
    for _ in 0..200 {
        engine.render(32, None);
    }
    sh.graph.poll_weights();
    assert_eq!(
        sh.graph.weight_status("delay").unwrap().samples,
        before_silence,
        "無音ブロックは記録しない"
    );

    // 4. 入力を戻し、エフェクトのバイパス遷移中（OFF -> ON）は記録されない
    sh.graph.set_bypass("n1", false).unwrap();
    sh.graph.set_bypass(&d, true).unwrap();
    for _ in 0..40 {
        engine.render(32, None);
    }
    sh.graph.poll_weights();
    let before_fade = sh.graph.weight_status("delay").unwrap().samples;
    sh.graph.set_bypass(&d, false).unwrap();
    // XFADE_SEC = 10ms = 480 フレーム。32 フレームで 15 ブロックが遷移中。最初の 10 ブロックは確実に遷移中。
    for _ in 0..10 {
        engine.render(32, None);
    }
    sh.graph.poll_weights();
    assert_eq!(
        sh.graph.weight_status("delay").unwrap().samples,
        before_fade,
        "バイパス遷移中は記録しない"
    );

    // 5. 遷移完了後の定常 ON ブロックは記録される
    for _ in 0..30 {
        engine.render(32, None);
    }
    sh.graph.poll_weights();
    assert!(
        sh.graph.weight_status("delay").unwrap().samples > before_fade,
        "定常 ON ブロックは記録される"
    );
}

#[test]
fn engine_block_size_change_resets_learned_weights() {
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![],
    });
    let g = GraphStore::load(None, res, Arc::new(vec![sample()]), MAX_BLOCK).unwrap();
    g.set_bypass("n1", false).unwrap();
    let d = g.add_node("delay", 0.0, 0.0).unwrap();
    g.connect("n1", &d).unwrap();
    g.connect(&d, "n2").unwrap();

    let sh = Arc::new(Shared::new(g));
    // 128 フレームで十分な演奏量を測って実際に上書きされる状態を作る
    let mut e128 = Engine::with_block(sh.clone(), None, 128);
    for _ in 0..WARMUP_BLOCKS {
        e128.render(128, None);
    }
    let mut done = 0u64;
    while done < PLAYING_MIN_SAMPLES + MIN_SAMPLES * 2 {
        for _ in 0..MIN_SAMPLES {
            e128.render(128, None);
        }
        sh.graph.poll_weights();
        done += MIN_SAMPLES;
    }
    let st_128 = sh.graph.weight_status("delay").unwrap();
    assert!(st_128.overridden, "128 フレームで上書きされる: {st_128:?}");

    // 同じ 128 で作り直しても覚えた値は残る
    drop(e128);
    let _e128_b = Engine::with_block(sh.clone(), None, 128);
    assert!(sh.graph.weight_status("delay").unwrap().overridden);
    assert_eq!(
        sh.graph.weight_status("delay").unwrap().effective,
        st_128.effective
    );

    // 32 フレームへ切り替えると 32 側は未計測なので表の値になる
    drop(_e128_b);
    let _e32 = Engine::with_block(sh.clone(), None, 32);
    let st_32 = sh.graph.weight_status("delay").unwrap();
    assert!(!st_32.overridden, "別バッファサイズは表の値から始まる");
    assert_eq!(st_32.confirmed, None);
    assert_eq!(st_32.samples, 0);

    // 機器なし（Engine::new, block = 0）を挟んで 128 に戻っても覚えた値が残る
    drop(_e32);
    let _e0 = Engine::new(sh.clone(), None);
    drop(_e0);
    let _e128_c = Engine::with_block(sh.clone(), None, 128);
    let st_restored = sh.graph.weight_status("delay").unwrap();
    assert!(
        st_restored.overridden,
        "128 に戻ると上書き状態が復活する: {st_restored:?}"
    );
    assert_eq!(st_restored.effective, st_128.effective);
    assert_eq!(st_restored.samples, st_128.samples);
}

#[test]
fn hum_above_silence_threshold_never_lowers_engine_weight() {
    let hum = Arc::new(Sample {
        name: "hum".into(),
        path: "hum".into(),
        frames: (0..4800)
            .map(|i| (2.0 * std::f32::consts::PI * 50.0 * i as f32 / 48000.0).sin() * 0.003)
            .collect(),
        source_rate: 48000,
        source_channels: 1,
    });
    let res = Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![],
    });
    let g = GraphStore::load(None, res, Arc::new(vec![hum]), MAX_BLOCK).unwrap();
    g.set_bypass("n1", false).unwrap();
    let st_node = g.add_node("stella", 0.0, 0.0).unwrap();
    g.connect("n1", &st_node).unwrap();
    g.connect(&st_node, "n2").unwrap();

    let sh = Arc::new(Shared::new(g));
    let mut engine = Engine::with_block(sh.clone(), None, 32);
    let base = sh.graph.weight_status("stella").unwrap().base;

    // -50 dBFS（しきい値 -60 dBFS を超える）のハムを区間ごとに吸い上げて確定させても表の値より下がらない
    for _ in 0..WARMUP_BLOCKS {
        engine.render(32, None);
    }
    for _ in 0..(CONFIRM_WINDOWS * 4) {
        for _ in 0..MIN_SAMPLES {
            engine.render(32, None);
        }
        sh.graph.poll_weights();
        if sh
            .graph
            .weight_status("stella")
            .is_some_and(|s| s.confirmed.is_some())
        {
            break;
        }
    }
    let st = sh.graph.weight_status("stella").unwrap();
    assert!(
        st.samples >= MIN_SAMPLES * CONFIRM_WINDOWS as u64,
        "ハムのブロック自体は通過している: {st:?}"
    );
    assert!(
        st.confirmed.is_some(),
        "ハムの確定 p99.5 が計算されていること（未確定だと低下の不具合を逃す）: {st:?}"
    );
    assert_eq!(st.playing_samples, 0, "ハムは演奏音量として数えない");
    assert!(
        st.effective >= base,
        "ハムだけで表の値より下がらない: {st:?}"
    );
}
