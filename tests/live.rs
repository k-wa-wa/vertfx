//! パッチ・シーン・セットリストの切り替えと保存を、画面・足元のスイッチと同じ入り口から確かめる。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use vertfx::assets::wav::Sample;
use vertfx::control::library::{FootAction, Press};
use vertfx::control::{GraphStore, LiveOp, demo};
use vertfx::nodes::Resources;
use vertfx::realtime::MAX_BLOCK;
use vertfx::realtime::rig::Rig;

const FS: f64 = 48000.0;

fn samples() -> Arc<Vec<Arc<Sample>>> {
    let list = ["riff1", "riff2", "riff3"];
    Arc::new(
        list.iter()
            .map(|name| {
                Arc::new(Sample {
                    name: name.to_string(),
                    path: PathBuf::from(name),
                    frames: (0..480_000)
                        .map(|i| {
                            (0.1 * (std::f64::consts::TAU * 375.0 * i as f64 / FS).sin()) as f32
                        })
                        .collect(),
                    source_rate: 48000,
                    source_channels: 1,
                })
            })
            .collect(),
    )
}

fn res() -> Arc<Resources> {
    Arc::new(Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![],
    })
}

fn store(path: Option<&Path>) -> GraphStore {
    GraphStore::load(path, res(), samples(), MAX_BLOCK).unwrap()
}

fn demo_store(path: Option<&Path>) -> GraphStore {
    GraphStore::load_or(path, res(), samples(), MAX_BLOCK, demo::library()).unwrap()
}

/// テストごとの保存先
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("vertfx-live-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
    fn graph(&self) -> PathBuf {
        self.0.join("graph.json")
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn op(g: &GraphStore, v: Value) -> anyhow::Result<()> {
    g.live_op(serde_json::from_value::<LiveOp>(v).unwrap())
}

fn node(g: &GraphStore, id: &str) -> Value {
    let v = g.view();
    let nodes = v["nodes"].as_array().unwrap();
    nodes.iter().find(|n| n["id"] == id).unwrap().clone()
}

fn pos(g: &GraphStore) -> Value {
    g.live_view()["position"].clone()
}

/// 今のシーンの id
fn scene(g: &GraphStore) -> String {
    pos(g)["scene"].as_str().unwrap().to_string()
}

fn patch(g: &GraphStore, i: usize) -> Value {
    g.live_view()["patches"][i].clone()
}

/// secs 秒回し、鳴っているブラウザ出力 out の音を返す
fn run(g: &GraphStore, rig: &mut Rig, out: &str, secs: f64) -> Vec<f32> {
    let mut got = Vec::new();
    for _ in 0..(secs * FS) as usize / 256 {
        rig.process(256, None);
        for t in g.taps().iter_mut() {
            let c = t.ring.read_chunk(t.ring.slots()).unwrap();
            if t.id == out {
                let (a, b) = c.as_slices();
                got.extend(a.iter().chain(b));
            }
            c.commit_all();
        }
    }
    got
}

fn rms(v: &[f32]) -> f64 {
    (v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / v.len() as f64).sqrt()
}

#[test]
fn old_graph_file_becomes_one_patch_and_is_left_untouched() {
    let d = Dir::new("old");
    let old = json!({
        "next_id": 7,
        "buffer_size": 64,
        "nodes": [
            {"id": "n1", "kind": "input", "x": 1.0, "y": 2.0, "bypass": false, "params": {}, "port": "wav", "sample": "riff2"},
            {"id": "n5", "kind": "bd2", "x": 120.0, "y": 80.0, "bypass": true, "params": {"gain": 0.8}},
            {"id": "n2", "kind": "output", "x": 700.0, "y": 90.0, "bypass": false, "params": {}, "port": "browser"}
        ],
        "cables": [
            {"id": "c6", "from": "n1", "to": "n5"},
            {"id": "c7", "from": "n5", "to": "n2"}
        ]
    });
    let text = serde_json::to_string(&old).unwrap();
    std::fs::write(d.graph(), &text).unwrap();
    // 引き継いだあと書き換え、もう一度読んでも（新しいファイルから）同じ配線である
    {
        let g = store(Some(&d.graph()));
        op(
            &g,
            json!({"op": "patch_rename", "id": "p1", "name": "手持ち"}),
        )
        .unwrap();
    }
    for _ in 0..2 {
        let g = store(Some(&d.graph()));
        assert_eq!(g.live_view()["patches"].as_array().unwrap().len(), 1);
        assert_eq!(patch(&g, 0)["name"], "手持ち");
        assert_eq!(patch(&g, 0)["scenes"].as_array().unwrap().len(), 1);
        assert_eq!(g.view()["cables"], old["cables"]);
        let bd2 = node(&g, "n5");
        assert_eq!((&bd2["x"], &bd2["bypass"]), (&json!(120.0), &json!(true)));
        assert_eq!(bd2["params"]["gain"], 0.8);
        assert_eq!(node(&g, "n1")["sample"], "riff2");
        assert_eq!(g.buffer_size(), Some(64));
    }
    assert_eq!(std::fs::read_to_string(d.graph()).unwrap(), text);
}

#[test]
fn unreadable_files_stop_the_start_instead_of_being_replaced() {
    let d = Dir::new("broken");
    std::fs::write(d.graph(), "{ こわれている").unwrap();
    let load = || GraphStore::load(Some(&d.graph()), res(), samples(), MAX_BLOCK).map(|_| ());
    assert!(load().is_err());
    // 新しいほうが壊れているときに、古い配線で黙って始めない
    std::fs::write(d.graph(), r#"{"nodes": [], "cables": []}"#).unwrap();
    let lib = d.0.join("graph.patches.json");
    std::fs::write(&lib, r#"{"version": 99, "next_id": 0, "patches": []}"#).unwrap();
    assert!(load().is_err());
    assert!(std::fs::read_to_string(&lib).unwrap().contains("99"));
}

#[test]
fn edits_stay_in_their_scene_until_spread() {
    let g = store(None);
    let bd2 = g.add_node("bd2", 0.0, 0.0).unwrap();
    let first = scene(&g);
    op(&g, json!({"op": "scene_add", "patch": "p1"})).unwrap();
    let second = patch(&g, 0)["scenes"][1]["id"]
        .as_str()
        .unwrap()
        .to_string();

    assert_eq!(scene(&g), second);
    g.set_param(&bd2, "gain", 0.9).unwrap();
    g.set_bypass(&bd2, true).unwrap();
    // 配線と置き場所は、全部のシーンで同じである
    g.move_node(&bd2, 33.0, 44.0).unwrap();
    g.connect("n1", &bd2).unwrap();

    op(&g, json!({"op": "goto_scene", "scene": first})).unwrap();
    let n = node(&g, &bd2);
    assert_ne!(n["params"]["gain"], 0.9);
    assert_eq!((&n["bypass"], &n["x"]), (&json!(false), &json!(33.0)));
    assert_eq!(g.view()["cables"].as_array().unwrap().len(), 1);

    op(&g, json!({"op": "goto_scene", "scene": second})).unwrap();
    let n = node(&g, &bd2);
    assert_eq!(
        (&n["params"]["gain"], &n["bypass"]),
        (&json!(0.9), &json!(true))
    );
    // 全シーンに反映すると、つまみも ON / OFF も写る
    op(&g, json!({"op": "scene_spread", "node": bd2})).unwrap();
    op(&g, json!({"op": "goto_scene", "scene": first})).unwrap();
    let n = node(&g, &bd2);
    assert_eq!(
        (&n["params"]["gain"], &n["bypass"]),
        (&json!(0.9), &json!(true))
    );

    // 後から足した機材は、別のシーンでも同じ値で始まる。消せばどのシーンからも消える
    let ts = g.add_node("ts808", 0.0, 0.0).unwrap();
    let params = node(&g, &ts)["params"].clone();
    op(&g, json!({"op": "goto_scene", "scene": second})).unwrap();
    assert_eq!(node(&g, &ts)["params"], params);
    assert_eq!(node(&g, &ts)["bypass"], false);
    g.remove_node(&bd2).unwrap();
    op(&g, json!({"op": "goto_scene", "scene": first})).unwrap();
    assert_eq!(g.view()["nodes"].as_array().unwrap().len(), 3);
}

#[test]
fn everything_made_on_screen_survives_a_restart() {
    let d = Dir::new("restart");
    let (view, live) = {
        let g = store(Some(&d.graph()));
        let bd2 = g.add_node("bd2", 0.0, 0.0).unwrap();
        op(&g, json!({"op": "scene_add", "patch": "p1"})).unwrap();
        let s2 = patch(&g, 0)["scenes"][1]["id"].clone();
        op(
            &g,
            json!({"op": "scene_update", "id": s2, "name": "ソロ", "color": "red"}),
        )
        .unwrap();
        // 複製するのは保存した姿なので、先に保存する
        op(&g, json!({"op": "patch_save", "patch": "p1"})).unwrap();
        op(&g, json!({"op": "patch_add", "name": "複製", "from": "p1"})).unwrap();
        let p2 = patch(&g, 1);
        let (id, scene) = (&p2["id"], &p2["scenes"][1]["id"]);
        op(&g, json!({"op": "setlist_add", "name": "1/12 下北沢"})).unwrap();
        let list = g.live_view()["setlists"][0]["id"].clone();
        for patch in [json!("p1"), id.clone()] {
            op(
                &g,
                json!({"op": "setlist_push", "id": list, "patch": patch}),
            )
            .unwrap();
        }
        let (press, to) = ("long", json!({"do": "scene", "scene": scene}));
        op(
            &g,
            json!({"op": "switch_assign", "id": "w4", "press": press, "action": to, "patch": id}),
        )
        .unwrap();
        op(&g, json!({"op": "goto_setlist", "setlist": list, "at": 1})).unwrap();
        op(&g, json!({"op": "goto_scene", "scene": scene})).unwrap();
        // 複製した機材は別物なので、片方を変えても元は変わらない
        let copied = p2["nodes"][0]["id"].as_str().unwrap();
        assert_ne!(copied, bd2);
        // 保存していないつまみも、下書きとして再起動の後に残る
        g.set_param(copied, "gain", 0.95).unwrap();
        g.save_if_dirty();
        (g.view(), g.live_view())
    };
    assert_eq!(live["setlists"][0]["patches"].as_array().unwrap().len(), 2);
    assert_eq!(live["position"]["at"], 1);
    assert_eq!(live["draft"], true);
    let g = store(Some(&d.graph()));
    assert_eq!(g.view(), view);
    assert_eq!(g.live_view(), live);
}

#[test]
fn switches_walk_the_setlist_to_the_end() {
    let g = demo_store(None);
    let now = Instant::now();
    let press = |w: &str| {
        let a = g.resolve(w, Press::Short);
        g.run_action(&a, None, now).unwrap()
    };
    // 短押しだけで 1 曲目のシーンを最後まで進み、そこで止まる（勝手に次のパッチへ行かない）
    let mut seen = vec![scene(&g)];
    seen.extend((0..20).map_while(|_| press("w2").map(|_| scene(&g))));
    assert_eq!(seen, ["s21", "s22", "s23", "s24"]);
    assert_eq!(pos(&g)["at"], 0);
    // 戻る向きも、先頭のシーンで止まる
    assert_eq!((0..20).map_while(|_| press("w1")).count(), 3);
    assert_eq!(scene(&g), "s21");
    // 長押しの機能だけで、セットリストを最後まで進み、端で止まる
    let hold = |w: &str| g.run_action(&g.resolve(w, Press::Long), None, now).unwrap();
    let mut patches = vec![pos(&g)["patch"].clone()];
    patches.extend((0..10).map_while(|_| hold("w2").map(|_| pos(&g)["patch"].clone())));
    assert_eq!(patches, [json!("p31"), json!("p32"), json!("p33")]);
}

#[test]
fn long_press_cancels_its_own_short_press() {
    let g = demo_store(None);
    let now = Instant::now();
    let hold = |w: &str| {
        let undo = g
            .run_action(&g.resolve(w, Press::Short), None, now)
            .unwrap();
        g.run_action(&g.resolve(w, Press::Long), undo, now).unwrap();
    };
    op(&g, json!({"op": "goto_scene", "scene": "s23"})).unwrap();
    hold("w2");
    assert_eq!((&pos(&g)["at"], scene(&g).as_str()), (&json!(1), "s25"));
    // すぐ戻すと、長押しの前半で動いた分は数えず、元いた 3 番目のシーンに戻る
    hold("w1");
    assert_eq!((&pos(&g)["at"], scene(&g).as_str()), (&json!(0), "s23"));
    // ブーストの短押し＋長押しで決めたシーンへ: ブーストは踏む前に戻っている
    let assign = |press: &str, action: Value| {
        let v = json!({"op": "switch_assign", "id": "w3", "press": press, "action": action, "patch": "p31"});
        op(&g, v).unwrap();
    };
    assign("short", json!({"do": "boost"}));
    assign("long", json!({"do": "scene", "scene": "s24"}));
    hold("w3");
    assert_eq!(
        (scene(&g).as_str(), &g.live_view()["boost"]),
        ("s24", &json!(false))
    );
}

#[test]
fn removing_things_never_leaves_the_position_dangling() {
    let g = demo_store(None);
    // クランチにいて、クランチを消すと、1 つ前のクリーンへ移る
    op(&g, json!({"op": "goto_scene", "scene": "s22"})).unwrap();
    op(&g, json!({"op": "scene_remove", "id": "s22"})).unwrap();
    assert_eq!(scene(&g), "s21");
    // シーンを指していた割り当ても外れる
    let v = json!({"op": "switch_assign", "id": "w3", "press": "long",
        "action": {"do": "scene", "scene": "s24"}, "patch": "p31"});
    op(&g, v).unwrap();
    op(&g, json!({"op": "scene_remove", "id": "s24"})).unwrap();
    assert_eq!(g.resolve("w3", Press::Long), FootAction::Looper);
    // セットリストで使っているパッチは、確かめてからでないと消せない
    assert!(op(&g, json!({"op": "patch_remove", "id": "p31"})).is_err());
    // 2 つ目のセットリストの最後（p31）の 1 つ前にいてから消す
    op(&g, json!({"op": "goto_setlist", "setlist": "l41", "at": 1})).unwrap();
    op(
        &g,
        json!({"op": "patch_remove", "id": "p31", "with_setlists": true}),
    )
    .unwrap();
    let live = g.live_view();
    assert_eq!(live["patches"].as_array().unwrap().len(), 3);
    let lists: Vec<Value> = live["setlists"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["patches"].clone())
        .collect();
    assert_eq!(lists, [json!(["p32", "p33"]), json!(["p34", "p33"])]);
    assert_eq!(
        (&live["position"]["patch"], &live["position"]["at"]),
        (&json!("p33"), &json!(1))
    );
    // 開いているパッチを消すと、隣のパッチへ移ってセットリストを閉じる
    op(
        &g,
        json!({"op": "patch_remove", "id": "p33", "with_setlists": true}),
    )
    .unwrap();
    let p = pos(&g);
    assert_eq!((&p["patch"], &p["setlist"]), (&json!("p32"), &json!(null)));
    assert_eq!(node(&g, "n8")["kind"], "input");
}

#[test]
fn editing_the_open_setlist_keeps_the_place() {
    let g = demo_store(None);
    // 1/12 下北沢: 夜明けの道（p31）・遠い灯（p32）・帰り道（p33）
    op(&g, json!({"op": "goto_setlist", "setlist": "l40", "at": 1})).unwrap();
    // 並べ替えても、今の項目について行く
    let mv = |from: usize, to: usize| {
        op(
            &g,
            json!({"op": "setlist_move", "id": "l40", "from": from, "to": to}),
        )
        .unwrap();
    };
    mv(1, 2);
    assert_eq!(pos(&g)["at"], 2);
    mv(0, 2);
    assert_eq!(pos(&g)["at"], 1);
    // 同じパッチを 2 回置ける。前の項目を外すと、今の項目にとどまる
    op(
        &g,
        json!({"op": "setlist_push", "id": "l40", "patch": "p32"}),
    )
    .unwrap();
    op(&g, json!({"op": "setlist_drop", "id": "l40", "at": 0})).unwrap();
    let p = pos(&g);
    assert_eq!((&p["patch"], &p["at"]), (&json!("p32"), &json!(0)));
    // 今の項目を外すと、パッチはそのままでセットリストを閉じる
    op(&g, json!({"op": "setlist_drop", "id": "l40", "at": 0})).unwrap();
    let p = pos(&g);
    assert_eq!((&p["patch"], &p["setlist"]), (&json!("p32"), &json!(null)));
    // パッチを選んで開くと、そのパッチが入っているセットリストでも閉じる（複数に入りうるため）
    op(&g, json!({"op": "goto_setlist", "setlist": "l41", "at": 0})).unwrap();
    op(&g, json!({"op": "goto_patch", "patch": "p31"})).unwrap();
    assert_eq!(
        (&pos(&g)["patch"], &pos(&g)["setlist"]),
        (&json!("p31"), &json!(null))
    );
    // 開いているセットリストを消しても、パッチはそのまま
    op(&g, json!({"op": "goto_setlist", "setlist": "l41", "at": 1})).unwrap();
    op(&g, json!({"op": "setlist_remove", "id": "l41"})).unwrap();
    let p = pos(&g);
    assert_eq!((&p["patch"], &p["setlist"]), (&json!("p33"), &json!(null)));
}

#[test]
fn tap_tempo_sets_the_delay_of_the_open_patch() {
    let g = demo_store(None);
    let t = Instant::now();
    for i in 0..4 {
        let at = t + Duration::from_millis(500 * i);
        g.run_action(&FootAction::Tap, None, at).unwrap();
    }
    let time = node(&g, "n5")["params"]["time"].as_f64().unwrap();
    assert!((time - 500.0).abs() < 1.0, "{time}");
}

#[test]
fn sound_follows_scenes_patches_and_boost() {
    let g = store(None);
    let mut rig = g.build_rig(None);
    g.set_bypass("n1", false).unwrap();
    g.connect("n1", "n2").unwrap();
    let base = rms(&run(&g, &mut rig, "n2", 0.3)[4800..]);
    assert!((base - 0.0707).abs() < 0.001, "{base}");

    // シーン 2 では出力を絞る
    op(&g, json!({"op": "scene_add", "patch": "p1"})).unwrap();
    let (s1, s2) = (patch(&g, 0)["scenes"][0]["id"].clone(), scene(&g));
    op(&g, json!({"op": "goto_scene", "scene": s2})).unwrap();
    g.set_param("n2", "master_db", -20.0).unwrap();
    let quiet = rms(&run(&g, &mut rig, "n2", 0.5)[14400..]);
    assert!((quiet / base - 0.1).abs() < 0.01, "{quiet}");
    op(&g, json!({"op": "goto_scene", "scene": s1})).unwrap();
    let back = rms(&run(&g, &mut rig, "n2", 0.5)[14400..]);
    assert!((back / base - 1.0).abs() < 0.01, "{back}");

    g.run_action(&FootAction::Boost, None, Instant::now())
        .unwrap();
    let boosted = rms(&run(&g, &mut rig, "n2", 0.5)[14400..]);
    assert!((boosted / base - 1.4125).abs() < 0.01, "{boosted}");
    g.run_action(&FootAction::Boost, None, Instant::now())
        .unwrap();

    // 何度替えても（枠を使い切らず）、替えた先のパッチの出力だけが鳴る
    op(&g, json!({"op": "patch_save", "patch": "p1"})).unwrap();
    op(&g, json!({"op": "patch_add", "name": "2", "from": "p1"})).unwrap();
    let p2 = patch(&g, 1)["id"].clone();
    for _ in 0..40 {
        op(&g, json!({"op": "goto_patch", "patch": "p1"})).unwrap();
        run(&g, &mut rig, "n2", 0.03);
        op(&g, json!({"op": "goto_patch", "patch": p2})).unwrap();
        run(&g, &mut rig, "n2", 0.03);
    }
    let out = g.browser_outputs().remove(0);
    assert_ne!(out, "n2");
    let there = rms(&run(&g, &mut rig, &out, 0.3)[4800..]);
    assert!((there / base - 1.0).abs() < 0.01, "{there}");
    assert!(run(&g, &mut rig, "n2", 0.1).iter().all(|x| x.abs() < 1e-6));
}

#[test]
fn a_blank_patch_can_be_made_inside_a_setlist() {
    let g = demo_store(None);
    let before = pos(&g);
    op(
        &g,
        json!({"op": "patch_add", "name": "新曲", "setlist": "l40"}),
    )
    .unwrap();
    let live = g.live_view();
    let made = live["patches"][4].clone();
    assert_eq!(made["name"], "新曲");
    // 曲順を準備している間は演奏位置を保ち、選んだ時点で切り替える
    assert_eq!(pos(&g), before);
    op(&g, json!({"op": "goto_setlist", "setlist": "l40", "at": 3})).unwrap();
    // 空のパッチ: 入出力のほかに機材が無く、シーンは 1 つ
    assert_eq!(g.view()["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(made["scenes"].as_array().unwrap().len(), 1);
    let list = &live["setlists"][0]["patches"];
    assert_eq!(list.as_array().unwrap().last(), Some(&made["id"]));
    let p = pos(&g);
    assert_eq!(
        (&p["patch"], &p["setlist"], &p["at"]),
        (&made["id"], &json!("l40"), &json!(3))
    );
    // 無いセットリストを指したら、パッチを作らない
    let bad = json!({"op": "patch_add", "name": "x", "setlist": "l999"});
    assert!(op(&g, bad).is_err());
    assert_eq!(g.live_view()["patches"].as_array().unwrap().len(), 5);
}

#[test]
fn spreading_a_switcher_copies_its_loops() {
    let g = store(None);
    let sw = g.add_node("switcher", 0.0, 0.0).unwrap();
    let first = scene(&g);
    op(&g, json!({"op": "scene_add", "patch": "p1"})).unwrap();
    let second = patch(&g, 0)["scenes"][1]["id"]
        .as_str()
        .unwrap()
        .to_string();
    op(&g, json!({"op": "goto_scene", "scene": second})).unwrap();
    g.set_param(&sw, "loop1", 1.0).unwrap();
    op(&g, json!({"op": "goto_scene", "scene": first})).unwrap();
    // 反映するまでは、ループの ON / OFF もシーンごとである
    assert_eq!(node(&g, &sw)["params"]["loop1"], json!(0.0));
    op(&g, json!({"op": "goto_scene", "scene": second})).unwrap();
    op(&g, json!({"op": "scene_spread", "node": sw})).unwrap();
    op(&g, json!({"op": "goto_scene", "scene": first})).unwrap();
    assert_eq!(node(&g, &sw)["params"]["loop1"], json!(1.0));
}

#[test]
fn copying_a_patch_with_assignments_to_missing_things_does_not_break() {
    let dir = Dir::new("dangling");
    let g = demo_store(Some(&dir.graph()));
    // 何か操作すると保存される
    op(
        &g,
        json!({"op": "patch_rename", "id": "p31", "name": "歪み"}),
    )
    .unwrap();
    drop(g);
    // 手で直したファイル: 割り当てが無いシーンと機材を指している
    let lib_path = dir.0.join("graph.patches.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&lib_path).unwrap()).unwrap();
    v["patches"][0]["assigns"] = json!({
        "w3": { "short": { "do": "scene", "scene": "s999" }, "long": { "do": "boost" } },
        "w4": { "short": { "do": "node", "node": "n999" } },
    });
    std::fs::write(&lib_path, v.to_string()).unwrap();

    let g = demo_store(Some(&dir.graph()));
    let assigns = patch(&g, 0)["assigns"].clone();
    assert_eq!(assigns, json!({ "w3": { "long": { "do": "boost" } } }));
    op(
        &g,
        json!({"op": "patch_add", "name": "コピー", "from": "p31"}),
    )
    .unwrap();
    // 落ちずに、次の操作も受け付ける
    assert_eq!(patch(&g, 4)["assigns"], assigns);
    op(&g, json!({"op": "goto_patch", "patch": "p31"})).unwrap();
}

fn cables(g: &GraphStore) -> usize {
    g.view()["cables"].as_array().unwrap().len()
}

#[test]
fn unsaved_changes_are_dropped_when_leaving_the_patch() {
    let d = Dir::new("draft");
    let g = store(Some(&d.graph()));
    // WAV を流すのは下書きにしない
    g.set_bypass("n1", false).unwrap();
    assert_eq!(g.live_view()["draft"], false);
    assert!(!g.take_draft_started());
    g.connect("n1", "n2").unwrap();
    op(&g, json!({"op": "scene_add", "patch": "p1"})).unwrap();
    assert_eq!(g.live_view()["draft"], true);
    assert!(g.take_draft_started());
    assert!(!g.take_draft_started());
    // パッチを作っても、名前を変えても、下書きは残る。名前はすぐ保存する
    op(&g, json!({"op": "patch_add", "name": "B"})).unwrap();
    op(
        &g,
        json!({"op": "patch_rename", "id": "p1", "name": "歪み"}),
    )
    .unwrap();
    assert_eq!(
        (cables(&g), g.live_view()["draft"].clone()),
        (1, json!(true))
    );
    // 再起動しても下書きのまま
    drop(g);
    let g = store(Some(&d.graph()));
    assert_eq!(
        (cables(&g), g.live_view()["draft"].clone()),
        (1, json!(true))
    );
    assert_eq!(patch(&g, 0)["scenes"].as_array().unwrap().len(), 2);

    // 別のパッチへ移ると捨てる
    let b = patch(&g, 1)["id"].clone();
    op(&g, json!({"op": "goto_patch", "patch": b})).unwrap();
    assert_eq!(g.live_view()["draft"], false);
    op(&g, json!({"op": "goto_patch", "patch": "p1"})).unwrap();
    assert_eq!(cables(&g), 0);
    assert_eq!(patch(&g, 0)["scenes"].as_array().unwrap().len(), 1);
    assert_eq!(patch(&g, 0)["name"], "歪み");

    // 保存すれば、移っても再起動しても残る
    g.connect("n1", "n2").unwrap();
    op(&g, json!({"op": "patch_save", "patch": "p1"})).unwrap();
    assert_eq!(g.live_view()["draft"], false);
    op(&g, json!({"op": "goto_patch", "patch": b})).unwrap();
    op(&g, json!({"op": "goto_patch", "patch": "p1"})).unwrap();
    assert_eq!(cables(&g), 1);
    drop(g);
    let g = store(Some(&d.graph()));
    assert_eq!(
        (cables(&g), g.live_view()["draft"].clone()),
        (1, json!(false))
    );
}

fn draft(g: &GraphStore) -> bool {
    g.live_view()["draft"] == true
}

#[test]
fn saving_checks_the_patch_and_keeps_the_draft_on_failure() {
    let d = Dir::new("save");
    let g = store(Some(&d.graph()));
    op(&g, json!({"op": "patch_add", "name": "B"})).unwrap();
    let b = patch(&g, 1)["id"].clone();
    g.connect("n1", "n2").unwrap();
    // 画面が開いていたのと違うパッチへの保存は、何もせずに断る
    assert!(op(&g, json!({"op": "patch_save", "patch": b})).is_err());
    assert!(draft(&g));
    assert_eq!(g.live_view()["patches"].as_array().unwrap().len(), 2);

    // ファイルに書けなければ、保存したことにせず下書きのまま残す
    let file = d.0.join("graph.patches.json");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert!(op(&g, json!({"op": "patch_save", "patch": "p1"})).is_err());
    assert!(draft(&g));
    std::fs::remove_dir(&file).unwrap();

    op(&g, json!({"op": "patch_save", "patch": "p1"})).unwrap();
    assert!(!draft(&g));
    op(&g, json!({"op": "goto_patch", "patch": b})).unwrap();
    op(&g, json!({"op": "goto_patch", "patch": "p1"})).unwrap();
    assert_eq!(cables(&g), 1);
}

#[test]
fn a_cancelled_short_press_keeps_the_draft() {
    let g = demo_store(None);
    let now = Instant::now();
    let assign = |press: &str, action: Value| {
        let v = json!({"op": "switch_assign", "id": "w3", "press": press, "action": action});
        op(&g, v).unwrap();
    };
    // 短押しで次のパッチへ移り、長押しでブーストにするスイッチ
    assign("short", json!({"do": "next_patch"}));
    assign("long", json!({"do": "boost"}));
    // 下書きにだけあるシーンを開いておく
    op(&g, json!({"op": "scene_add", "patch": "p31"})).unwrap();
    let added = scene(&g);
    let here = pos(&g)["patch"].clone();
    let i = g.live_view()["patches"]
        .as_array()
        .unwrap()
        .iter()
        .position(|p| p["id"] == here)
        .unwrap();
    let scenes = patch(&g, i)["scenes"].as_array().unwrap().len();
    let undo = g
        .run_action(&g.resolve("w3", Press::Short), None, now)
        .unwrap();
    assert_ne!(pos(&g)["patch"], here);
    g.run_action(&g.resolve("w3", Press::Long), undo, now)
        .unwrap();
    // 長押しで短押しを取り消して戻ると、捨てた下書きも戻る
    let live = g.live_view();
    assert_eq!((&live["position"]["patch"], scene(&g)), (&here, added));
    assert_eq!(
        (&live["draft"], &live["boost"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(patch(&g, i)["scenes"].as_array().unwrap().len(), scenes);

    // 短押しの ON / OFF を長押しで取り消すと、短押しで始まった下書きも消える
    let fx = patch(&g, i)["nodes"][0]["id"].as_str().unwrap().to_string();
    let v = json!({"op": "switch_assign", "id": "w4", "press": "short",
        "action": {"do": "node", "node": fx}, "patch": here});
    op(&g, v).unwrap();
    op(&g, json!({"op": "patch_save", "patch": here})).unwrap();
    let before = node(&g, &fx)["bypass"].clone();
    let undo = g
        .run_action(&g.resolve("w4", Press::Short), None, now)
        .unwrap();
    assert!(draft(&g));
    g.run_action(&FootAction::Boost, undo, now).unwrap();
    assert!(!draft(&g));
    assert_eq!(node(&g, &fx)["bypass"], before);
}

#[test]
fn refused_edits_do_not_start_a_draft() {
    let g = store(None);
    let s1 = scene(&g);
    assert!(op(&g, json!({"op": "scene_remove", "id": s1})).is_err());
    assert!(
        op(
            &g,
            json!({"op": "scene_update", "id": s1, "color": "purple"})
        )
        .is_err()
    );
    assert!(!draft(&g));
    assert!(!g.take_draft_started());

    // 下書きの間に消したスイッチは、移って下書きを捨てた後の割り当てにも戻らない
    op(&g, json!({"op": "patch_add", "name": "B"})).unwrap();
    let b = patch(&g, 1)["id"].clone();
    let v = json!({"op": "switch_assign", "id": "w4", "press": "short",
        "action": {"do": "scene", "scene": s1}, "patch": "p1"});
    op(&g, v).unwrap();
    op(&g, json!({"op": "patch_save", "patch": "p1"})).unwrap();
    op(&g, json!({"op": "scene_add", "patch": "p1"})).unwrap();
    op(&g, json!({"op": "switch_remove", "id": "w4"})).unwrap();
    op(&g, json!({"op": "goto_patch", "patch": b})).unwrap();
    op(&g, json!({"op": "goto_patch", "patch": "p1"})).unwrap();
    assert_eq!(patch(&g, 0)["scenes"].as_array().unwrap().len(), 1);
    assert!(patch(&g, 0)["assigns"].get("w4").is_none());
}

#[test]
fn a_draft_left_behind_by_a_moved_position_is_dropped() {
    let d = Dir::new("moved");
    let b = {
        let g = store(Some(&d.graph()));
        op(&g, json!({"op": "patch_add", "name": "B"})).unwrap();
        let b = patch(&g, 1)["id"].clone();
        op(&g, json!({"op": "goto_patch", "patch": b})).unwrap();
        let ids: Vec<String> = g.view()["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap().to_string())
            .collect();
        g.connect(&ids[0], &ids[1]).unwrap();
        assert!(draft(&g));
        b
    };
    // 開いていた場所が読めないと先頭のパッチを開くので、B の下書きは捨てる
    let file = d.0.join("graph.patches.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    v["position"]["setlist"] = json!("l999");
    std::fs::write(&file, v.to_string()).unwrap();
    let g = store(Some(&d.graph()));
    assert_eq!((pos(&g)["patch"].clone(), draft(&g)), (json!("p1"), false));
    op(&g, json!({"op": "goto_patch", "patch": b})).unwrap();
    assert_eq!(cables(&g), 0);
}

fn ids(g: &GraphStore, key: &str) -> Vec<String> {
    let v = g.live_view();
    let list = v[key].as_array().unwrap();
    list.iter()
        .map(|x| x["id"].as_str().unwrap().to_string())
        .collect()
}

fn names(g: &GraphStore, key: &str) -> Vec<String> {
    let v = g.live_view();
    let list = v[key].as_array().unwrap();
    list.iter()
        .map(|x| x["name"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn samples_come_and_go_without_touching_own_patches() {
    let dir = Dir::new("samples");
    let g = store(Some(&dir.graph()));
    let own = ids(&g, "patches")[0].clone();
    assert_eq!(g.live_view()["samples"], false);

    op(&g, json!({"op": "sample_add"})).unwrap();
    assert_eq!(g.live_view()["samples"], true);
    assert_eq!(names(&g, "patches").len(), 5);
    assert_eq!(names(&g, "setlists"), ["1/12 下北沢", "2/3 渋谷"]);
    // 2 回足すと同じ見本が並ぶので断る
    assert!(op(&g, json!({"op": "sample_add"})).is_err());
    assert_eq!(names(&g, "patches").len(), 5);
    // 見本のセットリストは、足した見本のパッチを指す
    let v = g.live_view();
    let sample_ids = &ids(&g, "patches")[1..];
    for l in v["setlists"].as_array().unwrap() {
        for p in l["patches"].as_array().unwrap() {
            assert!(
                sample_ids.iter().any(|id| id == p),
                "見本のセットリストが見本以外を指す: {p}"
            );
        }
    }

    // 見本の複製と、自分のセットリスト（見本・自分・見本の順）は自分のもの
    let sample = sample_ids[0].clone();
    op(
        &g,
        json!({"op": "patch_add", "name": "写し", "from": sample}),
    )
    .unwrap();
    op(&g, json!({"op": "setlist_add", "name": "自分"})).unwrap();
    let mine = ids(&g, "setlists")[2].clone();
    for p in [&sample, &own, &sample] {
        op(&g, json!({"op": "setlist_push", "id": mine, "patch": p})).unwrap();
    }
    op(&g, json!({"op": "goto_setlist", "setlist": mine, "at": 1})).unwrap();

    op(&g, json!({"op": "sample_remove"})).unwrap();
    assert_eq!(g.live_view()["samples"], false);
    assert_eq!(names(&g, "patches"), ["パッチ 1", "写し"]);
    assert_eq!(names(&g, "setlists"), ["自分"]);
    assert_eq!(g.live_view()["setlists"][0]["patches"], json!([own]));
    // 前にあった見本の分だけ、今の場所を詰める
    assert_eq!(pos(&g)["setlist"], json!(mine));
    assert_eq!(pos(&g)["at"], 0);
    assert_eq!(pos(&g)["patch"], json!(own));
    assert!(op(&g, json!({"op": "sample_remove"})).is_err());

    // 消したことは再起動しても残る
    drop(g);
    let g = store(Some(&dir.graph()));
    assert_eq!(names(&g, "patches"), ["パッチ 1", "写し"]);
    assert_eq!(g.live_view()["samples"], false);
}

#[test]
fn removing_samples_while_playing_one_moves_to_a_patch_of_your_own() {
    // 見本だけで始めた試用の状態（見本のセットリストで見本のパッチを開いている）
    let g = demo_store(None);
    assert_eq!(g.live_view()["samples"], true);
    assert!(pos(&g)["setlist"].is_string());
    op(&g, json!({"op": "scene_add", "patch": pos(&g)["patch"]})).unwrap();
    assert!(draft(&g));

    op(&g, json!({"op": "sample_remove"})).unwrap();
    // 自分のパッチが無いので、今の入出力だけを置いた空のパッチを作って移る
    assert_eq!(names(&g, "patches"), ["パッチ 1"]);
    assert_eq!(ids(&g, "setlists").len(), 0);
    assert_eq!(pos(&g)["patch"], json!(ids(&g, "patches")[0]));
    assert_eq!(pos(&g)["setlist"], Value::Null);
    assert!(!draft(&g));
    let v = g.view();
    let kinds: Vec<&str> = v["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds.len(), 2, "入出力だけのはず: {kinds:?}");
}

#[test]
fn looper_limits_mode_transitions_and_assignments() {
    let dir = Dir::new("looper-mode");
    let g = store(Some(&dir.graph()));
    // ルーパーが無いパッチではモードに入れない
    assert!(op(&g, json!({"op": "looper_mode", "on": true})).is_err());
    assert_eq!(g.live_view()["looper_mode"], json!(false));

    // ルーパーは 1 パッチに 1 台まで。バイパスは断る
    let lp = g.add_node("looper", 100.0, 100.0).unwrap();
    assert!(g.add_node("looper", 200.0, 100.0).is_err());
    assert!(g.set_bypass(&lp, true).is_err());

    // モードに入ってルーパー中の割り当てを使う
    op(&g, json!({"op": "looper_mode", "on": true})).unwrap();
    assert_eq!(g.live_view()["looper_mode"], json!(true));
    assert_eq!(g.resolve("w1", Press::Short), FootAction::LooperRec);
    assert_eq!(g.resolve("w1", Press::Double), FootAction::LooperOverdub);
    assert_eq!(g.resolve("w3", Press::Long), FootAction::LooperExit);

    // 共通の割り当てを変更し、パッチごとの上書きも確認する
    op(
        &g,
        json!({
            "op": "switch_assign",
            "id": "w2",
            "press": "double",
            "action": {"do": "looper_clear_all"},
            "looper": true,
        }),
    )
    .unwrap();
    assert_eq!(g.resolve("w2", Press::Double), FootAction::LooperClearAll);

    // 初期値に戻すと w2 の 2 回踏みはなしに戻る
    op(&g, json!({"op": "looper_reset"})).unwrap();
    assert_eq!(g.resolve("w2", Press::Double), FootAction::None);

    // 通常時の 2 回踏みとルーパー操作の保存・再読み込み
    op(
        &g,
        json!({
            "op": "switch_assign",
            "id": "w4",
            "press": "double",
            "action": {"do": "looper_rec"},
        }),
    )
    .unwrap();
    op(&g, json!({"op": "patch_save", "patch": "p1"})).unwrap();

    // ルーパーの無いパッチへ移るとモードを抜ける
    op(&g, json!({"op": "patch_add", "name": "別"})).unwrap();
    let p2 = ids(&g, "patches")[1].clone();
    op(&g, json!({"op": "goto_patch", "patch": p2})).unwrap();
    assert_eq!(g.live_view()["looper_mode"], json!(false));

    // 再読み込みしても通常時の 2 回踏み・ルーパー操作が残る
    drop(g);
    let g = store(Some(&dir.graph()));
    assert_eq!(g.resolve("w4", Press::Double), FootAction::LooperRec);
}

#[test]
fn removing_looper_node_exits_looper_mode() {
    let g = store(None);
    let lp = g.add_node("looper", 100.0, 100.0).unwrap();
    op(&g, json!({"op": "looper_mode", "on": true})).unwrap();
    assert_eq!(g.live_view()["looper_mode"], json!(true));
    g.remove_node(&lp).unwrap();
    assert_eq!(g.live_view()["looper_mode"], json!(false));
}

#[test]
fn looper_records_and_exposes_meter_through_rig() {
    let g = store(None);
    let lp = g.add_node("looper", 0.0, 0.0).unwrap();
    g.connect("n1", &lp).unwrap();
    g.connect(&lp, "n2").unwrap();
    g.set_bypass("n1", false).unwrap();
    let mut rig = g.build_rig(None);

    // 録音開始 → 0.2s 録音 → 停止して再生
    g.run_action(&FootAction::LooperRec, None, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.2);
    g.run_action(&FootAction::LooperRec, None, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.1);
    let meters = g.take_meters();
    let lm = &meters[&lp]["looper"];
    assert_eq!(lm["phase"], json!("playing"));
    assert_eq!(lm["tracks"].as_array().unwrap().len(), 1);
    assert!(lm["loop_len"].as_f64().unwrap() > 0.19);
}

#[test]
fn disconnected_looper_rejects_commands_instead_of_queuing() {
    let g = store(None);
    let _lp = g.add_node("looper", 0.0, 0.0).unwrap();
    // まだ入力・出力につないでいない状態では操作を断る
    assert!(
        g.run_action(&FootAction::LooperRec, None, Instant::now())
            .is_err()
    );
}

#[test]
fn tuner_defaults_to_switch_four_long_press_and_is_not_persisted() {
    let d = Dir::new("tuner_persist");
    {
        let g = store(Some(&d.graph()));
        assert_eq!(g.resolve("w4", Press::Long), FootAction::Tuner);
        op(&g, json!({"op": "tuner", "open": true})).unwrap();
        assert!(g.tuner_open());
        assert_eq!(g.live_view()["tuner"], json!(true));
        // 下書きは始まらず、別の設定変更で保存してもチューナー状態は入らない
        assert!(!draft(&g));
        op(&g, json!({"op": "patch_rename", "id": "p1", "name": "曲"})).unwrap();
    }
    let g = store(Some(&d.graph()));
    assert!(!g.tuner_open());
    assert_eq!(g.live_view()["tuner"], json!(false));
}

#[test]
fn tuner_mutes_output_with_fade_and_captures_loudest_on_input() {
    let samples = Arc::new(vec![
        Arc::new(Sample {
            name: "quiet".into(),
            path: PathBuf::from("quiet"),
            frames: (0..48000)
                .map(|i| (0.05 * (std::f64::consts::TAU * 110.0 * i as f64 / FS).sin()) as f32)
                .collect(),
            source_rate: 48000,
            source_channels: 1,
        }),
        Arc::new(Sample {
            name: "loud".into(),
            path: PathBuf::from("loud"),
            frames: (0..48000)
                .map(|i| (0.4 * (std::f64::consts::TAU * 220.0 * i as f64 / FS).sin()) as f32)
                .collect(),
            source_rate: 48000,
            source_channels: 1,
        }),
    ]);
    let g = GraphStore::load(None, res(), samples, MAX_BLOCK).unwrap();
    let mut rig = g.build_rig(None);
    let in2 = g.add_node("input", 0.0, 0.0).unwrap();
    g.set_sample(&in2, 1).unwrap();
    g.set_bypass("n1", false).unwrap();
    g.set_bypass(&in2, false).unwrap();
    // 出力につなぐのは小さい方（n1）だけにし、大きい方（in2）は未接続のままでも拾えることを確かめる
    g.connect("n1", "n2").unwrap();

    let normal = run(&g, &mut rig, "n2", 0.05);
    let normal_rms = rms(&normal[1024..]);
    assert!(normal_rms > 0.02, "通常時に音が出ていない: {normal_rms}");

    // チューナーを開くとフェードアウトして無音になる
    op(&g, json!({"op": "tuner", "open": true})).unwrap();
    let fading_out = run(&g, &mut rig, "n2", 0.03);
    let max_step_out = fading_out
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0f32, f32::max);
    assert!(max_step_out < 0.05, "ミュート時に急変した: {max_step_out}");
    assert!(
        rms(&fading_out[512..]) < 1e-6,
        "チューナー中に音が残っている: {}",
        rms(&fading_out[512..])
    );

    // ON の入力のうち大きい方（in2: 220Hz, 0.4）の波形がチューナーへ渡される
    let mut captured = Vec::new();
    g.take_tuner_samples(&mut captured);
    assert!(!captured.is_empty());
    let cap_values: Vec<f32> = captured.iter().map(|s| s.value).collect();
    let cap_rms = rms(&cap_values);
    assert!(
        (cap_rms - 0.4 / std::f64::consts::SQRT_2).abs() < 0.05,
        "大きい方の入力が選ばれていない: {cap_rms}"
    );

    // 大きい方の入力を OFF にすると、ON のまま残る小さい方（n1: 0.05）へ切り替わる
    g.set_bypass(&in2, true).unwrap();
    captured.clear();
    run(&g, &mut rig, "n2", 0.03);
    g.take_tuner_samples(&mut captured);
    let quiet_values: Vec<f32> = captured.iter().map(|s| s.value).collect();
    let quiet_rms = rms(&quiet_values[512..]);
    assert!(
        (quiet_rms - 0.05 / std::f64::consts::SQRT_2).abs() < 0.02,
        "OFF の入力を除いた最大が選ばれていない: {quiet_rms}"
    );

    // チューナーを閉じるとフェードインして元の音量に戻る
    op(&g, json!({"op": "tuner", "open": false})).unwrap();
    let fading_in = run(&g, &mut rig, "n2", 0.05);
    assert!(
        (rms(&fading_in[1024..]) - normal_rms).abs() < 0.005,
        "復帰後の音量が元に戻らない"
    );
}

#[test]
fn re_learned_switches_get_looper_defaults_and_reset_restores_them() {
    let g = store(None);
    // 4 つ全部削除して別の CC（40〜43）で登録し直す（id は w5〜w8 になる）
    for id in ["w1", "w2", "w3", "w4"] {
        op(&g, json!({"op": "switch_remove", "id": id})).unwrap();
    }
    for cc in 40u8..44 {
        op(&g, json!({"op": "learn", "on": true})).unwrap();
        g.learn(vertfx::control::library::Trigger {
            kind: vertfx::control::library::TriggerKind::Cc,
            number: cc,
        });
    }
    let _lp = g.add_node("looper", 0.0, 0.0).unwrap();
    op(&g, json!({"op": "looper_mode", "on": true})).unwrap();
    let ids: Vec<String> = g.live_view()["switches"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids.len(), 4);
    assert_eq!(g.resolve(&ids[0], Press::Short), FootAction::LooperRec);
    assert_eq!(g.resolve(&ids[0], Press::Double), FootAction::LooperOverdub);
    assert_eq!(g.resolve(&ids[0], Press::Long), FootAction::LooperUndo);
    assert_eq!(g.resolve(&ids[2], Press::Long), FootAction::LooperExit);
    assert_eq!(g.resolve(&ids[3], Press::Long), FootAction::LooperClearAll);

    // 1 つ変更してから「初期値に戻す」で表の初期値へ戻る
    op(
        &g,
        json!({
            "op": "switch_assign",
            "id": ids[0],
            "press": "short",
            "action": {"do": "none"},
            "looper": true,
        }),
    )
    .unwrap();
    assert_eq!(g.resolve(&ids[0], Press::Short), FootAction::None);
    op(&g, json!({"op": "looper_reset"})).unwrap();
    assert_eq!(g.resolve(&ids[0], Press::Short), FootAction::LooperRec);
}

#[test]
fn removing_switch_from_legacy_file_preserves_remaining_looper_defaults() {
    let dir = Dir::new("legacy-remove-looper");
    let path = dir.graph();
    let json = r#"{
        "version": 3,
        "next_id": 60,
        "patches": [{
            "id": "p1",
            "name": "p1",
            "nodes": [],
            "cables": [],
            "scenes": [{"id": "s1", "name": "s1", "color": "blue", "nodes": {}}]
        }],
        "position": {"patch": "p1", "scene": "s1", "setlist": null, "at": 0},
        "switches": [
            {"id": "w50", "trigger": {"kind": "cc", "number": 20}, "short": {"do": "none"}, "long": {"do": "none"}, "releases": true},
            {"id": "w51", "trigger": {"kind": "cc", "number": 21}, "short": {"do": "none"}, "long": {"do": "none"}, "releases": true},
            {"id": "w52", "trigger": {"kind": "cc", "number": 22}, "short": {"do": "none"}, "long": {"do": "none"}, "releases": true},
            {"id": "w53", "trigger": {"kind": "cc", "number": 23}, "short": {"do": "none"}, "long": {"do": "none"}, "releases": true}
        ]
    }"#;
    std::fs::write(dir.0.join("graph.patches.json"), json).unwrap();
    let g = store(Some(&path));
    g.add_node("looper", 0.0, 0.0).unwrap();
    op(&g, json!({"op": "looper_mode", "on": true})).unwrap();
    op(&g, json!({"op": "switch_remove", "id": "w50"})).unwrap();
    assert_eq!(g.resolve("w51", Press::Short), FootAction::LooperMute);
    assert_eq!(g.resolve("w52", Press::Long), FootAction::LooperExit);
    assert_eq!(g.resolve("w53", Press::Short), FootAction::LooperPlayStop);
    assert_eq!(g.resolve("w53", Press::Long), FootAction::LooperClearAll);
}

#[test]
fn exiting_looper_mode_finishes_recording_after_short_press_revert() {
    let g = store(None);
    let lp = g.add_node("looper", 0.0, 0.0).unwrap();
    g.connect("n1", &lp).unwrap();
    g.connect(&lp, "n2").unwrap();
    let mut rig = g.build_rig(None);
    op(&g, json!({"op": "looper_mode", "on": true})).unwrap();

    // 1 本目を録って再生状態にする
    g.run_action(&FootAction::LooperRec, None, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.1);
    g.run_action(&FootAction::LooperRec, None, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.05);

    // 2 本目の録音中にボタン 3 の短押し（次のトラック）→ 長押し（抜ける）
    g.run_action(&FootAction::LooperRec, None, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.05);
    let undo = g
        .run_short_action(&FootAction::LooperNextTrack, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.05);
    g.run_action(&FootAction::LooperExit, undo, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.05);
    assert_eq!(g.live_view()["looper_mode"], json!(false));
    let meters = g.take_meters();
    assert_eq!(meters[&lp]["looper"]["phase"], json!("playing"));

    // 画面の「抜ける」でも録音を終える
    op(&g, json!({"op": "looper_mode", "on": true})).unwrap();
    g.run_action(&FootAction::LooperOverdub, None, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.05);
    op(&g, json!({"op": "looper_mode", "on": false})).unwrap();
    let _ = run(&g, &mut rig, "n2", 0.05);
    assert_eq!(g.live_view()["looper_mode"], json!(false));
    let meters = g.take_meters();
    assert_eq!(meters[&lp]["looper"]["phase"], json!("playing"));
}

#[test]
fn short_looper_exit_reverts_recording_and_mode_and_errors_when_full() {
    let g = store(None);
    let lp = g.add_node("looper", 0.0, 0.0).unwrap();
    g.connect("n1", &lp).unwrap();
    g.connect(&lp, "n2").unwrap();
    let mut rig = g.build_rig(None);
    op(&g, json!({"op": "looper_mode", "on": true})).unwrap();

    // 1. 最初の録音中に短押し「抜ける」→ ルーパー以外（Boost）で録音とモードの両方が戻る
    g.run_action(&FootAction::LooperRec, None, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.05);
    let undo = g
        .run_short_action(&FootAction::LooperExit, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.05);
    assert_eq!(g.live_view()["looper_mode"], json!(false));
    assert_eq!(g.take_meters()[&lp]["looper"]["phase"], json!("playing"));
    g.run_action(&FootAction::Boost, undo, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.05);
    assert_eq!(g.live_view()["looper_mode"], json!(true));
    assert_eq!(g.take_meters()[&lp]["looper"]["phase"], json!("rec_first"));

    // 2. 最初の録音中に短押し「抜ける」→ 2 回踏み「録音」で 2 本目へ進まず 1 本目のまま確定する
    let undo2 = g
        .run_short_action(&FootAction::LooperExit, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.05);
    g.run_action(&FootAction::LooperRec, undo2, Instant::now())
        .unwrap();
    let _ = run(&g, &mut rig, "n2", 0.05);
    assert_eq!(g.live_view()["looper_mode"], json!(true));
    let lp_state = g.take_meters()[&lp]["looper"].clone();
    assert_eq!(lp_state["phase"], json!("playing"));
    assert_eq!(lp_state["tracks"].as_array().unwrap().len(), 1);

    // 3. コマンド列が満杯のとき、「抜ける」（画面・足元とも）はエラーを返しモードを維持する
    let mut filled = false;
    for _ in 0..300 {
        if g.run_action(&FootAction::LooperMute, None, Instant::now())
            .is_err()
        {
            filled = true;
            break;
        }
    }
    assert!(filled, "コマンド列が満杯にならなかった");
    assert!(op(&g, json!({"op": "looper_mode", "on": false})).is_err());
    assert_eq!(g.live_view()["looper_mode"], json!(true));
    assert!(
        g.run_action(&FootAction::LooperExit, None, Instant::now())
            .is_err()
    );
    assert_eq!(g.live_view()["looper_mode"], json!(true));
}

#[test]
fn tuner_keeps_picking_louder_low_string_across_small_blocks() {
    use vertfx_dsp::tuner::Tuner;

    let cases = [
        (61.7354, 0.4, "B", 1, 220.0, 0.3, 128usize),
        (61.7354, 0.4, "B", 1, 1000.0, 0.2, 64usize),
        (82.4069, 0.4, "E", 2, 196.0, 0.25, 32usize),
    ];

    for (loud_hz, loud_amp, note, octave, quiet_hz, quiet_amp, block) in cases {
        let samples = Arc::new(vec![
            Arc::new(Sample {
                name: "loud".into(),
                path: PathBuf::from("loud"),
                frames: (0..96000)
                    .map(|i| {
                        (loud_amp * (std::f64::consts::TAU * loud_hz * i as f64 / FS).sin()) as f32
                    })
                    .collect(),
                source_rate: 48000,
                source_channels: 1,
            }),
            Arc::new(Sample {
                name: "quiet".into(),
                path: PathBuf::from("quiet"),
                frames: (0..96000)
                    .map(|i| {
                        (quiet_amp * (std::f64::consts::TAU * quiet_hz * i as f64 / FS).sin())
                            as f32
                    })
                    .collect(),
                source_rate: 48000,
                source_channels: 1,
            }),
        ]);
        let g = GraphStore::load(None, res(), samples, MAX_BLOCK).unwrap();
        let in2 = g.add_node("input", 0.0, 0.0).unwrap();
        g.set_sample(&in2, 1).unwrap();
        g.set_bypass("n1", false).unwrap();
        g.set_bypass(&in2, false).unwrap();
        let mut rig = g.build_rig(None);

        // 平滑化レベルを立ち上げる
        for _ in 0..(0.25 * FS) as usize / block {
            rig.process(block, None);
        }
        op(&g, json!({"op": "tuner", "open": true})).unwrap();

        let mut tuner = Tuner::new(FS);
        let mut raw = Vec::new();
        let mut buf = Vec::new();
        let mut last_slot = None;
        for step in 0..40 {
            for _ in 0..((0.02 * FS) as usize / block).max(1) {
                rig.process(block, None);
            }
            raw.clear();
            g.take_tuner_samples(&mut raw);
            for s in &raw {
                if last_slot != Some(s.slot) {
                    buf.clear();
                    tuner.reset();
                    last_slot = Some(s.slot);
                }
                buf.push(s.value);
            }
            if buf.len() > tuner.window_samples() {
                let drop_n = buf.len() - tuner.window_samples();
                buf.drain(..drop_n);
            }
            if step >= 8 {
                let p = tuner.detect(&buf).unwrap_or_else(|| {
                    panic!("block={block}, loud={loud_hz}Hz, step={step} で未検出")
                });
                assert_eq!(
                    (p.note, p.octave),
                    (note, octave),
                    "block={block}, loud={loud_hz}Hz, step={step}, got={p:?}"
                );
                assert!(
                    p.cents.abs() < 2.0,
                    "block={block}, loud={loud_hz}Hz, step={step}, cents={}",
                    p.cents
                );
            }
        }
    }
}
