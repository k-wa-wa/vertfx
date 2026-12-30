//! BD-2 の後段（resources/gear/bd2/bd2_post.dsp）を、ngspice で解いた参照回路（resources/gear/bd2/bd2_post.cir）と突き合わせる。
//!
//! トーン回路・LEVEL・ピークフィルタの小信号の周波数特性を比べる。部品の定数や、Q3 の扱いを間違えると外れる。
//! 歪む部分（ゲイン段・ダイオード）の参照回路はまだ無い。
//!
//! ngspice は `nix develop` に入っている。無ければ失敗する（黙って飛ばさない）。

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

use vertfx_dsp::circuits::taper::audio_taper;
use vertfx_dsp::core::faust::{ParamMap, bd2_post::Bd2Post};

const FS: f64 = 48000.0;
/// ポットの値（bd2_post.dsp の RTONE・RVOL）
const R_TONE: f64 = 10e3;
const R_LEVEL: f64 = 100e3;
const FREQS: [f64; 11] = [
    50.0, 80.0, 110.0, 125.0, 160.0, 210.0, 400.0, 1000.0, 2000.0, 4000.0, 8000.0,
];
/// これより上は、48kHz の双一次変換で高域が縮む分を許す。8kHz は 10% 縮むので、
/// TONE 0 の傾き（約 −6dB/oct）では計算でも約 0.85dB 低くなる（実測 0.87dB）
const HF_FROM: f64 = 3000.0;
const TOLERANCE_DB: f64 = 0.15;
const TOLERANCE_HF_DB: f64 = 1.0;

fn spice(tone: f64, level: f64) -> Vec<Vec<f64>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let template = std::fs::read_to_string(root.join("resources/gear/bd2/bd2_post.cir"))
        .expect("resources/gear/bd2/bd2_post.cir");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("spice_bd2");
    std::fs::create_dir_all(&dir).unwrap();
    let data = dir.join(format!("ac_{tone}_{level}.txt"));
    let bottom = (R_LEVEL * audio_taper(level)).max(1.0);
    let netlist = format!(
        "{template}\n.param rt1={} rt2={} rv1={} rv2={bottom}\n.control\nset wr_singlescale\nac dec 200 20 20k\nwrdata {} v(out)\nquit\n.endc\n.end\n",
        (R_TONE * (1.0 - tone)).max(1.0),
        (R_TONE * tone).max(1.0),
        (R_LEVEL - bottom).max(1.0),
        data.display()
    );
    let cir = dir.join(format!("ac_{tone}_{level}.cir"));
    std::fs::write(&cir, netlist).unwrap();
    let out = Command::new("ngspice")
        .arg("-b")
        .arg(&cir)
        .output()
        .expect("ngspice を起動できない。`nix develop` の中でテストする");
    assert!(
        out.status.success() && data.exists(),
        "ngspice が失敗した: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    std::fs::read_to_string(&data)
        .unwrap()
        .lines()
        .map(|l| {
            l.split_whitespace()
                .map(|x| x.parse().expect("ngspice の表が数でない"))
                .collect()
        })
        .collect()
}

fn model_db(tone: f64, level: f64, f: f64) -> f64 {
    let mut d = Bd2Post::new();
    d.init(FS as i32);
    let mut map = ParamMap::default();
    Bd2Post::build_user_interface_static(&mut map);
    d.set_param(map.index("tone"), tone);
    d.set_param(map.index("level"), level);
    // つまみのなめらか化と結合コンデンサが落ち着くまで捨て、整数周期ぶんを測る
    let skip = (0.5 * FS) as usize;
    let len = ((f * 0.2).ceil() / f * FS).round() as usize;
    let amp = 1e-3;
    let x: Vec<f64> = (0..skip + len)
        .map(|t| amp * (2.0 * PI * f * t as f64 / FS).sin())
        .collect();
    let mut y = vec![0.0; x.len()];
    d.compute(x.len(), &[&x], &mut [&mut y]);
    let (mut re, mut im) = (0.0, 0.0);
    for (t, v) in y[skip..].iter().enumerate() {
        let ph = 2.0 * PI * f * t as f64 / FS;
        re += v * ph.cos();
        im += v * ph.sin();
    }
    20.0 * (2.0 * re.hypot(im) / len as f64 / amp).log10()
}

#[test]
fn post_stage_response_matches_spice() {
    let mut bad = vec![];
    for (tone, level) in [(0.0, 0.5), (0.2, 0.5), (0.5, 0.5), (1.0, 0.5), (0.5, 1.0)] {
        let table = spice(tone, level);
        let mut line = format!("TONE {tone} LEVEL {level}:");
        for f in FREQS {
            let row = table
                .iter()
                .min_by(|a, b| (a[0] / f).ln().abs().total_cmp(&(b[0] / f).ln().abs()))
                .unwrap();
            // 表の周波数そのもので比べ、山の斜面での読み違いを避ける
            let want = 20.0 * row[1].hypot(row[2]).log10();
            let diff = model_db(tone, level, row[0]) - want;
            line += &format!(" {f}Hz {want:+.1}dB({diff:+.2})");
            let limit = if f < HF_FROM {
                TOLERANCE_DB
            } else {
                TOLERANCE_HF_DB
            };
            if diff.abs() >= limit {
                bad.push(format!("TONE {tone} LEVEL {level} {f}Hz: 差 {diff:+.2}dB"));
            }
        }
        eprintln!("{line}");
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
