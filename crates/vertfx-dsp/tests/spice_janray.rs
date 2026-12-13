//! Jan Ray の回路モデル（crates/vertfx-dsp/src/circuits/janray.rs）を、ngspice で解いた参照回路（resources/gear/janray/janray.cir）と突き合わせる。
//!
//! 突き合わせは 2 段に分ける。
//! - 実装の確認（Opamp::Ideal）: 参照回路もモデルと同じ近似（理想の電圧制御電圧源、ダイオードの RS=0・CJO=0）で解く。
//!   配線や式を間違えると、ここで外れる。基準は厳しい。
//! - 近似の確認（Opamp::Lm4558）: オペアンプに GBW 3MHz の 1 次極と電源による出力制限を、ダイオードに RS・CJO を入れた
//!   参照回路と比べ、近似による差が resources/gear/janray/model.md に書いた範囲に収まっていることを確かめる。
//!
//! ngspice は `nix develop` に入っている。無ければ失敗する（黙って飛ばさない）。

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

use vertfx_dsp::circuits::janray::{JANRAY_FACTOR, JanRayCore, JanRayKnobs, pot_values};

/// モデルを回すサンプリング周波数（製品と同じ 4 倍オーバーサンプリング）
const FS: f64 = 48000.0 * JANRAY_FACTOR as f64;

fn knobs(volume: f64, treble: f64, bass: f64, gain: f64) -> JanRayKnobs {
    JanRayKnobs {
        volume,
        treble,
        bass,
        gain,
    }
}

/// 参照回路のオペアンプとダイオードの組み方
#[derive(Copy, Clone, Debug)]
enum Opamp {
    /// 利得 1e5 の理想 VCVS、ダイオードの RS=0・CJO=0（モデルと同じ近似）
    Ideal,
    /// LM4558 相当の 1 次極（GBW 3MHz）と出力電圧範囲（約 1.2V〜7.8V）、1N4148 の RS・CJO 付き
    Lm4558,
}

impl Opamp {
    fn defs(self) -> &'static str {
        match self {
            Opamp::Ideal => {
                ".subckt OPAMP plus minus out\nE1 out 0 plus minus 1e5\n.ends\n.model DCLIP D(IS=2.52n N=1.752)"
            }
            Opamp::Lm4558 => {
                ".subckt OPAMP plus minus out\n\
                 G1 0 pole plus minus 1m\n\
                 Vbias vb_op 0 4.5\n\
                 R1 pole vb_op 100Meg\n\
                 C1 pole 0 53.05p\n\
                 Vhi vhi 0 7.2\n\
                 Vlo vlo 0 1.8\n\
                 Dhi pole vhi DLIM\n\
                 Dlo vlo pole DLIM\n\
                 Eout out 0 pole 0 1\n\
                 .model DLIM D(IS=1e-12 N=1)\n\
                 .ends\n\
                 .model DCLIP D(IS=2.52n N=1.752 RS=0.568 CJO=4p M=0.4 VJ=0.7 TT=20n)"
            }
        }
    }
}

/// 許容する差
struct Tolerance {
    /// 小信号の利得 [dB]（HF_FROM より下）
    gain_db: f64,
    /// HF_FROM 以上の小信号の利得 [dB]。DK 法の離散化（192kHz、θ = 0.55）で高域が少し落ちる分を含める
    gain_hf_db: f64,
    /// 歪ませた波形の差（出力の実効値に対する比）
    waveform: f64,
    /// 高調波（基本波に対する比）の差 [dB]
    harmonic_db: f64,
}

/// これより上の周波数は gain_hf_db で比べる
const HF_FROM: f64 = 2000.0;

const IMPLEMENTATION: Tolerance = Tolerance {
    gain_db: 0.1,
    gain_hf_db: 0.5,
    waveform: 0.01,
    harmonic_db: 0.3,
};

/// オペアンプ（GBW 3MHz・電源クリップ 1.2〜7.8V）とダイオード（RS・CJO）の近似による差。
/// 12kHz では GAIN 最大時に GBW 3MHz により約 2.0dB 落ち、1V 入力時は U1B（2 倍増幅）が
/// 9V 単電源の出力上限に達して波形 16.9%・H3 が 3.8dB ずれる（0.3V 入力では 0.7%・0.03dB 以内）。
/// resources/gear/janray/model.md に記録した値より少し広く取る
const APPROXIMATION: Tolerance = Tolerance {
    gain_db: 0.25,
    gain_hf_db: 2.5,
    waveform: 0.20,
    harmonic_db: 4.5,
};

/// 参照回路の後ろにポットの値と入力源と解析を足し、ngspice で解いて wrdata の表を返す
fn run_spice(k: JanRayKnobs, opamp: Opamp, vin: &str, analysis: &str, name: &str) -> Vec<Vec<f64>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let template = std::fs::read_to_string(root.join("resources/gear/janray/janray.cir"))
        .expect("resources/gear/janray/janray.cir");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("spice_janray");
    std::fs::create_dir_all(&dir).unwrap();
    let name = format!("{name}_{opamp:?}");
    let data = dir.join(format!("{name}.txt"));
    let p = pot_values(k);
    let netlist = format!(
        "{template}\n{}\n.param rgain={} rbass={} rtreble={} rvolt={} rvolb={}\n{vin}\n.control\nset wr_singlescale\n{analysis}\nwrdata {} v(out)\nquit\n.endc\n.end\n",
        opamp.defs(),
        p.gain,
        p.bass,
        p.treble,
        p.vol_top,
        p.vol_bottom,
        data.display()
    );
    let cir = dir.join(format!("{name}.cir"));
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
        .filter_map(|l| {
            let v: Vec<f64> = l
                .split_whitespace()
                .filter_map(|x| x.parse().ok())
                .collect();
            (!v.is_empty()).then_some(v)
        })
        .collect()
}

/// 信号 y の周波数 f の成分（振幅）。y は fs で標本化され、f の整数周期ぶんの長さであること
fn tone_amplitude(y: &[f64], f: f64, fs: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (t, v) in y.iter().enumerate() {
        let ph = 2.0 * PI * f * t as f64 / fs;
        re += v * ph.cos();
        im += v * ph.sin();
    }
    2.0 * (re * re + im * im).sqrt() / y.len() as f64
}

/// モデルに振幅 amp・周波数 f の正弦波を secs 秒入れた出力
fn model_sine(k: JanRayKnobs, amp: f64, f: f64, secs: f64) -> Vec<f64> {
    let mut core = JanRayCore::new(k, FS);
    core.set_eval_budget(u64::MAX);
    let n = (secs * FS) as usize;
    let y = (0..n)
        .map(|t| core.step(amp * (2.0 * PI * f * t as f64 / FS).sin()))
        .collect();
    assert_eq!(core.newton_failures(), 0, "ニュートン法が収束しない");
    y
}

const FREQS: [f64; 9] = [
    50.0, 100.0, 200.0, 400.0, 800.0, 1600.0, 3200.0, 6400.0, 12000.0,
];

#[test]
fn small_signal_response_matches_spice_implementation() {
    small_signal(Opamp::Ideal, &IMPLEMENTATION);
}

#[test]
fn small_signal_response_within_approximation() {
    small_signal(Opamp::Lm4558, &APPROXIMATION);
}

#[test]
fn clipped_waveform_matches_spice_implementation() {
    clipped(Opamp::Ideal, &IMPLEMENTATION);
}

#[test]
fn clipped_waveform_within_approximation() {
    clipped(Opamp::Lm4558, &APPROXIMATION);
}

fn small_signal(opamp: Opamp, tol: &Tolerance) {
    let mut worst = 0.0f64;
    let mut worst_hf = 0.0f64;
    for (gain, bass, treble) in [
        (0.0, 0.0, 0.0),
        (0.0, 1.0, 1.0),
        (0.5, 0.5, 0.5),
        (1.0, 0.0, 1.0),
        (1.0, 1.0, 0.0),
        (1.0, 1.0, 1.0),
    ] {
        let k = knobs(1.0, treble, bass, gain);
        let table = run_spice(
            k,
            opamp,
            "VIN input 0 DC 0 AC 1",
            "ac dec 40 20 20k",
            &format!("ac_{gain}_{bass}_{treble}"),
        );
        // 列: 周波数, 実部, 虚部
        let spice_db = |f: f64| {
            let row = table
                .iter()
                .min_by(|a, b| (a[0] / f).ln().abs().total_cmp(&(b[0] / f).ln().abs()))
                .unwrap();
            assert!((row[0] / f).ln().abs() < 0.03, "SPICE の周波数が合わない");
            20.0 * row[1].hypot(row[2]).log10()
        };
        let mut line = format!("{opamp:?} GAIN {gain} BASS {bass} TREBLE {treble}:");
        for f in FREQS {
            // ダイオードが導通しない小さな振幅で、整数周期ぶんを測る
            let amp = 1e-5;
            let cycles = (f * 0.1).ceil();
            let settle = 0.3;
            let y = model_sine(k, amp, f, settle + cycles / f);
            let skip = (settle * FS) as usize;
            let len = ((cycles / f) * FS).round() as usize;
            let model_db = 20.0 * (tone_amplitude(&y[skip..skip + len], f, FS) / amp).log10();
            let want = spice_db(f);
            let diff = model_db - want;
            if f < HF_FROM {
                worst = worst.max(diff.abs());
            } else {
                worst_hf = worst_hf.max(diff.abs());
            }
            line += &format!(" {f}Hz {want:+.1}dB({diff:+.2})");
        }
        eprintln!("{line}");
    }
    eprintln!("{opamp:?}: 小信号の最大差 {worst:.2}dB（{HF_FROM}Hz 以上 {worst_hf:.2}dB）");
    assert!(
        worst < tol.gain_db && worst_hf < tol.gain_hf_db,
        "{opamp:?}: 小信号の利得の差が大きい"
    );
}

fn clipped(opamp: Opamp, tol: &Tolerance) {
    let mut bad = vec![];
    for (gain, bass, treble, amp, f) in [
        (0.5, 0.5, 0.5, 0.3, 440.0),
        (1.0, 0.5, 0.5, 0.3, 440.0),
        (1.0, 1.0, 1.0, 1.0, 196.0),
    ] {
        let k = knobs(1.0, treble, bass, gain);
        let secs = 0.3;
        let step = 1.0 / FS;
        let table = run_spice(
            k,
            opamp,
            &format!("VIN input 0 SIN(0 {amp} {f})"),
            &format!("tran {step:e} {secs} 0 {step:e}\nlinearize v(out)"),
            &format!("tran_{gain}_{bass}_{treble}_{amp}"),
        );
        let spice: Vec<f64> = table.iter().map(|r| r[1]).collect();
        let model = model_sine(k, amp, f, secs);
        // 最後の 20 周期（整数周期）で比べる
        let len = ((20.0 / f) * FS).round() as usize;
        let n = spice.len().min(model.len());
        let (s, m) = (&spice[n - len..n], &model[n - len..n]);
        let rms = |v: &[f64]| (v.iter().map(|x| x * x).sum::<f64>() / v.len() as f64).sqrt();
        let err: Vec<f64> = s.iter().zip(m).map(|(a, b)| a - b).collect();
        let rel = rms(&err) / rms(s);
        let mut line = format!(
            "{opamp:?} GAIN {gain} BASS {bass} TREBLE {treble} {amp}V {f}Hz: 出力 {:.3}Vrms 差 {:.1}%",
            rms(s),
            rel * 100.0
        );
        for h in 2..=5 {
            let fh = f * h as f64;
            let db =
                |v: &[f64]| 20.0 * (tone_amplitude(v, fh, FS) / tone_amplitude(v, f, FS)).log10();
            let (ds, dm) = (db(s), db(m));
            line += &format!(" H{h} {ds:.1}dB({:+.2})", dm - ds);
            // 十分に大きい高調波だけ比べる（-60dB 未満は数値の誤差に埋もれる）
            if ds > -60.0 && (dm - ds).abs() >= tol.harmonic_db {
                bad.push(format!(
                    "GAIN {gain} {amp}V H{h}: モデル {dm:.1}dB / SPICE {ds:.1}dB"
                ));
            }
        }
        eprintln!("{line}");
        if rel >= tol.waveform {
            bad.push(format!("GAIN {gain} {amp}V: 波形の差 {:.1}%", rel * 100.0));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
