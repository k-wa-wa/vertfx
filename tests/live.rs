//! パッチ・シーン・曲の切り替えと保存を、画面・足元のスイッチと同じ入り口から確かめる。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use vertfx::assets::wav::Sample;
use vertfx::control::library::{Action, Press};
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

    op(&g, json!({"op": "goto_scene", "scene": second})).unwrap();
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
        op(&g, json!({"op": "patch_add", "name": "複製", "from": "p1"})).unwrap();
        let p2 = patch(&g, 1);
        let (id, scene) = (&p2["id"], &p2["scenes"][1]["id"]);
        op(&g, json!({"op": "song_add", "name": "曲", "patch": id})).unwrap();
        let song = g.live_view()["songs"][0]["id"].clone();
        op(&g, json!({"op": "flow_add", "song": song, "scene": scene})).unwrap();
        let (press, to) = ("long", json!({"do": "scene", "scene": scene}));
        op(
            &g,
            json!({"op": "switch_assign", "id": "w4", "press": press, "action": to, "patch": id}),
        )
        .unwrap();
        op(&g, json!({"op": "goto_song", "song": song})).unwrap();
        op(&g, json!({"op": "goto_step", "step": 2})).unwrap();
        // 複製した機材は別物なので、片方を変えても元は変わらない
        let copied = p2["nodes"][0]["id"].as_str().unwrap();
        assert_ne!(copied, bd2);
        g.set_param(copied, "gain", 0.95).unwrap();
        g.save_if_dirty();
        (g.view(), g.live_view())
    };
    assert_eq!(live["songs"][0]["flow"].as_array().unwrap().len(), 3);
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
    // 短押しだけで 1 曲目の終わりまで行き、そこで止まる
    let mut seen = vec![scene(&g)];
    seen.extend((0..20).map_while(|_| press("w2").map(|_| scene(&g))));
    assert_eq!(seen, ["s21", "s22", "s23", "s22", "s23", "s24", "s23"]);
    assert_eq!(pos(&g)["step"], 6);
    // 戻る向きも、流れの先頭で止まる
    assert_eq!((0..20).map_while(|_| press("w1")).count(), 6);
    assert_eq!(
        (pos(&g)["step"].clone(), scene(&g).as_str()),
        (json!(0), "s21")
    );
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
    op(&g, json!({"op": "goto_step", "step": 2})).unwrap();
    hold("w2");
    assert_eq!(
        (&pos(&g)["song"], &pos(&g)["step"]),
        (&json!("g34"), &json!(0))
    );
    // すぐ戻すと、長押しの前半で動いた分は数えず、元いた 3 番目に戻る
    hold("w1");
    assert_eq!(
        (&pos(&g)["song"], &pos(&g)["step"]),
        (&json!("g33"), &json!(2))
    );
    // ブーストの短押し＋長押しで決めたシーンへ: ブーストは踏む前に戻っている
    hold("w3");
    assert_eq!(
        (scene(&g).as_str(), &g.live_view()["boost"]),
        ("s24", &json!(false))
    );
}

#[test]
fn removing_things_never_leaves_the_position_dangling() {
    let g = demo_store(None);
    // 流れの 4 番目（クランチ）にいて、クランチを消す
    op(&g, json!({"op": "goto_step", "step": 3})).unwrap();
    op(&g, json!({"op": "scene_remove", "id": "s22"})).unwrap();
    let flow = g.live_view()["songs"][0]["flow"].clone();
    assert_eq!(flow, json!(["s21", "s23", "s23", "s24", "s23"]));
    // 前にあった分だけ詰めて、すぐ次だったサビへ移る
    let p = pos(&g);
    assert_eq!((&p["step"], &p["scene"]), (&json!(2), &json!("s23")));
    // シーンを指していた割り当ても外れる
    op(&g, json!({"op": "scene_remove", "id": "s24"})).unwrap();
    assert_eq!(g.resolve("w3", Press::Long), Action::None);
    // 曲で使っているパッチは、確かめてからでないと消せない
    assert!(op(&g, json!({"op": "patch_remove", "id": "p31"})).is_err());
    op(
        &g,
        json!({"op": "patch_remove", "id": "p31", "with_songs": true}),
    )
    .unwrap();
    let live = g.live_view();
    assert_eq!(live["songs"].as_array().unwrap().len(), 1);
    assert_eq!(
        (&live["position"]["patch"], &live["position"]["song"]),
        (&json!("p32"), &json!(null))
    );
    assert_eq!(node(&g, "n8")["kind"], "input");
    assert!(
        op(
            &g,
            json!({"op": "patch_remove", "id": "p32", "with_songs": true})
        )
        .is_err()
    );
}

#[test]
fn tap_tempo_sets_the_delay_of_the_open_patch() {
    let g = demo_store(None);
    let t = Instant::now();
    for i in 0..4 {
        let at = t + Duration::from_millis(500 * i);
        g.run_action(&Action::Tap, None, at).unwrap();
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
    let (s1, s2) = (scene(&g), patch(&g, 0)["scenes"][1]["id"].clone());
    op(&g, json!({"op": "goto_scene", "scene": s2})).unwrap();
    g.set_param("n2", "master_db", -20.0).unwrap();
    let quiet = rms(&run(&g, &mut rig, "n2", 0.5)[14400..]);
    assert!((quiet / base - 0.1).abs() < 0.01, "{quiet}");
    op(&g, json!({"op": "goto_scene", "scene": s1})).unwrap();
    let back = rms(&run(&g, &mut rig, "n2", 0.5)[14400..]);
    assert!((back / base - 1.0).abs() < 0.01, "{back}");

    g.run_action(&Action::Boost, None, Instant::now()).unwrap();
    let boosted = rms(&run(&g, &mut rig, "n2", 0.5)[14400..]);
    assert!((boosted / base - 1.4125).abs() < 0.01, "{boosted}");
    g.run_action(&Action::Boost, None, Instant::now()).unwrap();

    // 何度替えても（枠を使い切らず）、替えた先のパッチの出力だけが鳴る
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
