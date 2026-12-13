//! Virtues monica（推定回路: crates/vertfx-dsp/src/circuits/monica.rs）を、ngspice で解いた参照回路（resources/gear/monica/monica.cir）と突き合わせる。
//!
//! 公開回路図が存在しないため、実物との比較（近似の確認）は行わず、推定回路の参照ネットリストとの一致
//! （実装の確認）を GAIN・TONE・LOW BOOST の端と中央の組み合わせを含めて厳しい基準で検証する。
//!
//! ngspice は `nix develop` に入っている。無ければ失敗する（黙って飛ばさない）。

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

use vertfx_dsp::circuits::monica::{MONICA_FACTOR, MonicaCore, MonicaKnobs, pot_values};

/// モデルを回すサンプリング周波数（製品と同じ 4 倍オーバーサンプリング）
const FS: f64 = 48000.0 * MONICA_FACTOR as f64;

fn knobs(volume: f64, tone: f64, gain: f64, low_boost: f64) -> MonicaKnobs {
    MonicaKnobs {
        volume,
        tone,
        gain,
        low_boost,
    }
}

const HF_FROM: f64 = 2000.0;
const GAIN_TOL_DB: f64 = 0.1;
const GAIN_HF_TOL_DB: f64 = 0.5;
const WAVEFORM_TOL: f64 = 0.01;
const HARMONIC_TOL_DB: f64 = 0.3;

fn run_spice(k: MonicaKnobs, vin: &str, analysis: &str, name: &str) -> Vec<Vec<f64>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let template = std::fs::read_to_string(root.join("resources/gear/monica/monica.cir"))
        .expect("resources/gear/monica/monica.cir");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("spice_monica");
    std::fs::create_dir_all(&dir).unwrap();
    let data = dir.join(format!("{name}.txt"));
    let p = pot_values(k);
    let netlist = format!(
        "{template}\n.param rgain={} rtp={} rtm={} rlbt={} rlbb={} rvt={} rvb={}\n{vin}\n.control\nset wr_singlescale\n{analysis}\nwrdata {} v(out)\nquit\n.endc\n.end\n",
        p.gain,
        p.tone_plus,
        p.tone_minus,
        p.lb_top,
        p.lb_bot,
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

fn tone_amplitude(y: &[f64], f: f64, fs: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (t, v) in y.iter().enumerate() {
        let ph = 2.0 * PI * f * t as f64 / fs;
        re += v * ph.cos();
        im += v * ph.sin();
    }
    2.0 * (re * re + im * im).sqrt() / y.len() as f64
}

fn model_sine(k: MonicaKnobs, amp: f64, f: f64, secs: f64) -> Vec<f64> {
    let mut core = MonicaCore::new(k, FS);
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
    let mut worst = 0.0f64;
    let mut worst_hf = 0.0f64;
    for (gain, tone, lb) in [
        (0.0, 0.5, 0.0),
        (0.0, 0.5, 1.0),
        (0.5, 0.0, 0.5),
        (0.5, 0.5, 0.0),
        (0.5, 0.5, 0.5),
        (0.5, 0.5, 1.0),
        (0.5, 1.0, 0.5),
        (1.0, 0.0, 0.0),
        (1.0, 0.5, 0.5),
        (1.0, 1.0, 1.0),
    ] {
        let k = knobs(1.0, tone, gain, lb);
        let table = run_spice(
            k,
            "VIN input 0 DC 0 AC 1",
            "ac dec 40 20 20k",
            &format!("ac_{gain}_{tone}_{lb}"),
        );
        let spice_db = |f: f64| {
            let idx = table.partition_point(|r| r[0] < f);
            let a = &table[idx.saturating_sub(1)];
            let b = &table[idx.min(table.len() - 1)];
            let db_a = 20.0 * a[1].hypot(a[2]).log10();
            let db_b = 20.0 * b[1].hypot(b[2]).log10();
            if (b[0] - a[0]).abs() < 1e-12 {
                db_a
            } else {
                let t = (f / a[0]).ln() / (b[0] / a[0]).ln();
                db_a + t * (db_b - db_a)
            }
        };
        let mut line = format!("monica GAIN {gain} TONE {tone} LB {lb}:");
        for f in FREQS {
            // Gain 最大でも約 108 倍（41dB）の利得のため 10uV 入力でクリップせず小信号を測る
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
    eprintln!("monica: 小信号の最大差 {worst:.2}dB（{HF_FROM}Hz 以上 {worst_hf:.2}dB）");
    assert!(
        worst < GAIN_TOL_DB && worst_hf < GAIN_HF_TOL_DB,
        "monica: 小信号の利得の差が大きい ({worst:.2}dB / {worst_hf:.2}dB)"
    );
}

#[test]
fn clipped_waveform_matches_spice_implementation() {
    let mut bad = vec![];
    for (gain, tone, lb, amp, f) in [
        (0.5, 0.5, 0.0, 0.2, 440.0),
        (0.5, 0.5, 0.5, 0.3, 440.0),
        (0.5, 1.0, 1.0, 0.3, 196.0),
        (1.0, 0.5, 1.0, 0.5, 196.0),
    ] {
        let k = knobs(1.0, tone, gain, lb);
        let secs = 0.3;
        let step = 1.0 / FS;
        let table = run_spice(
            k,
            &format!("VIN input 0 SIN(0 {amp} {f})"),
            &format!("tran {step:e} {secs} 0 {step:e}\nlinearize v(out)"),
            &format!("tran_{gain}_{tone}_{lb}_{amp}"),
        );
        let spice: Vec<f64> = table.iter().map(|r| r[1]).collect();
        let model = model_sine(k, amp, f, secs);
        let len = ((20.0 / f) * FS).round() as usize;
        let n = spice.len().min(model.len());
        let (s, m) = (&spice[n - len..n], &model[n - len..n]);
        let rms = |v: &[f64]| (v.iter().map(|x| x * x).sum::<f64>() / v.len() as f64).sqrt();
        let err: Vec<f64> = s.iter().zip(m).map(|(a, b)| a - b).collect();
        let rel = rms(&err) / rms(s);
        let mut line = format!(
            "monica GAIN {gain} T {tone} LB {lb} {amp}V {f}Hz: 出力 {:.3}Vrms 差 {:.1}%",
            rms(s),
            rel * 100.0
        );
        for h in 2..=5 {
            let fh = f * h as f64;
            let db =
                |v: &[f64]| 20.0 * (tone_amplitude(v, fh, FS) / tone_amplitude(v, f, FS)).log10();
            let (ds, dm) = (db(s), db(m));
            line += &format!(" H{h} {ds:.1}dB({:+.2})", dm - ds);
            if ds > -60.0 && (dm - ds).abs() >= HARMONIC_TOL_DB {
                bad.push(format!(
                    "GAIN {gain} T {tone} LB {lb} {amp}V H{h}: モデル {dm:.1}dB / SPICE {ds:.1}dB"
                ));
            }
        }
        eprintln!("{line}");
        if rel >= WAVEFORM_TOL {
            bad.push(format!(
                "GAIN {gain} T {tone} LB {lb} {amp}V: 波形の差 {:.1}%",
                rel * 100.0
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
