//! Octavia の回路モデル（crates/vertfx-dsp/src/circuits/octavia.rs）を、ngspice で解いた参照回路（resources/gear/octavia/octavia.cir）と突き合わせる。
//!
//! 突き合わせは 2 段に分ける。
//! - 実装の確認（Variant::Ideal）: 参照回路もモデルと同じ近似（理想トランス + 駆動側 195mH + 巻線抵抗、
//!   寄生容量・直列抵抗無しの BJT と CJO 無しの 1N34A）で解く。配線や式を間違えると、ここで外れる。
//! - 近似の確認（Variant::Real）: 結合インダクタ（k=0.99）と寄生容量・RB/RC/RE/TR/TF 付き BJT、
//!   CJO 付き 1N34A にした参照回路と比べ、近似による差が resources/gear/octavia/model.md に書いた範囲に収まっていることを確かめる。
//!
//! ngspice は `nix develop` に入っている。無ければ失敗する（黙って飛ばさない）。

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

use vertfx_dsp::circuits::octavia::{OCTAVIA_FACTOR, OctaviaCore, OctaviaKnobs, pot_values};

/// モデルを回すサンプリング周波数（製品と同じ 2 倍オーバーサンプリング）
const FS: f64 = 48000.0 * OCTAVIA_FACTOR as f64;

fn knobs(boost: f64, volume: f64) -> OctaviaKnobs {
    OctaviaKnobs { boost, volume }
}

/// 参照回路のトランスと半導体モデルの組み方
#[derive(Copy, Clone, Debug)]
enum Variant {
    /// 理想トランス + 駆動側 195mH + 巻線抵抗、容量・RB/RC/RE 無し BJT、CJO 無し 1N34A（モデルと同じ）
    Ideal,
    /// 結合インダクタ（k=0.99）、寄生容量・RB/RC/RE/TR/TF 付き BJT、CJO 付き 1N34A
    Real,
}

impl Variant {
    fn defs(self) -> &'static str {
        match self {
            Variant::Ideal => {
                ".subckt XFM_OCT p sa sb\n\
                 R_DRV p core 45\n\
                 L_DRV core 0 195m\n\
                 E_SA sa_raw 0 core 0 {1.725 / 2}\n\
                 E_SB 0 sb_raw core 0 {1.725 / 2}\n\
                 F_SA core 0 E_SA {-1.725 / 2}\n\
                 F_SB core 0 E_SB {-1.725 / 2}\n\
                 R_SA sa_raw sa 32.5\n\
                 R_SB sb_raw sb 32.5\n\
                 .ends\n\
                 .model Q2N3906 PNP(IS=1e-14 BF=200 VAF=100 BR=4)\n\
                 .model Q2N3904 NPN(IS=1e-14 BF=300 VAF=100 BR=4)\n\
                 .model D1N34A D(IS=2.6e-6 N=1.6 RS=6.5)"
            }
            Variant::Real => {
                // 42TM022 を逆向きに使う: 駆動側（600Ω 側）195mH、整流側（1.5kΩ 側）の半巻線は 195mH * (1.725/2)^2 = 145.06mH
                ".subckt XFM_OCT p sa sb\n\
                 R_DRV p core 45\n\
                 L_DRV core 0 195m\n\
                 L_SA sa_raw 0 145.06m\n\
                 L_SB 0 sb_raw 145.06m\n\
                 K1 L_DRV L_SA 0.99\n\
                 K2 L_DRV L_SB 0.99\n\
                 K3 L_SA L_SB 0.99\n\
                 R_SA sa_raw sa 32.5\n\
                 R_SB sb_raw sb 32.5\n\
                 .ends\n\
                 .model Q2N3906 PNP(IS=1e-14 BF=200 VAF=100 BR=4 RB=10 RC=1 RE=0.5 CJE=4.5p CJC=3.5p TF=0.35n TR=100n)\n\
                 .model Q2N3904 NPN(IS=1e-14 BF=300 VAF=100 BR=4 RB=10 RC=1 RE=0.5 CJE=4.5p CJC=3.5p TF=0.35n TR=100n)\n\
                 .model D1N34A D(IS=2.6e-6 N=1.6 RS=6.5 CJO=1p)"
            }
        }
    }
}

/// 許容する差
struct Tolerance {
    /// 小信号の利得 [dB]（HF_FROM より下）
    gain_db: f64,
    /// HF_FROM 以上の小信号の利得 [dB]
    gain_hf_db: f64,
    /// 歪ませた波形の差（出力の実効値に対する比）
    waveform: f64,
    /// 高調波（基本波に対する比）の差 [dB]
    harmonic_db: f64,
}

const HF_FROM: f64 = 2000.0;

const IMPLEMENTATION: Tolerance = Tolerance {
    gain_db: 0.1,
    // 96kHz・θ=0.55 の離散化で 12kHz が約 0.50dB 落ちるため余裕を持たせる
    gain_hf_db: 0.65,
    // 0.02V/0.05V 入力は 0.04% 以内。0.2V の強飽和クリップ領域のみ急峻なエッジの約 0.3 サンプル位相ずれで 2.7% 程度出る（H2〜H5 は 0.1dB 以内）
    waveform: 0.035,
    harmonic_db: 0.3,
};

const APPROXIMATION: Tolerance = Tolerance {
    gain_db: 0.5,
    gain_hf_db: 1.0,
    // 0.2V・BOOST 最大の急峻なエッジの位相ずれで 11.3% 出る（高調波の差は 0.6dB 以内）
    waveform: 0.13,
    harmonic_db: 1.0,
};

fn run_spice(
    k: OctaviaKnobs,
    variant: Variant,
    vin: &str,
    analysis: &str,
    probe: &str,
    name: &str,
) -> Vec<Vec<f64>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let template = std::fs::read_to_string(root.join("resources/gear/octavia/octavia.cir"))
        .expect("resources/gear/octavia/octavia.cir");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("spice_octavia");
    std::fs::create_dir_all(&dir).unwrap();
    let name = format!("{name}_{variant:?}");
    let data = dir.join(format!("{name}.txt"));
    let p = pot_values(k);
    let netlist = format!(
        "{template}\n{}\n.param rboost={} rvolt={} rvolb={}\n{vin}\n.control\nset wr_singlescale\n{analysis}\nwrdata {} {probe}\nquit\n.endc\n.end\n",
        variant.defs(),
        p.boost,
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

/// モデルに正弦波を入れ、出力 0 (`out`) と 出力 1 (`sec_a`) の列を返す
fn model_sine(k: OctaviaKnobs, amp: f64, f: f64, secs: f64) -> (Vec<f64>, Vec<f64>) {
    let mut core = OctaviaCore::new(k, FS);
    core.set_eval_budget(u64::MAX);
    let n = (secs * FS) as usize;
    let mut out = Vec::with_capacity(n);
    let mut sec_a = Vec::with_capacity(n);
    for t in 0..n {
        out.push(core.step(amp * (2.0 * PI * f * t as f64 / FS).sin()));
        sec_a.push(core.sec_a());
    }
    assert_eq!(core.newton_failures(), 0, "ニュートン法が収束しない");
    (out, sec_a)
}

const FREQS: [f64; 9] = [
    50.0, 100.0, 200.0, 400.0, 800.0, 1600.0, 3200.0, 6400.0, 12000.0,
];

#[test]
fn small_signal_response_matches_spice_implementation() {
    small_signal(Variant::Ideal, &IMPLEMENTATION);
}

#[test]
fn small_signal_response_within_approximation() {
    small_signal(Variant::Real, &APPROXIMATION);
}

#[test]
fn octave_waveform_matches_spice_implementation() {
    waveform(Variant::Ideal, &IMPLEMENTATION);
}

#[test]
fn octave_waveform_within_approximation() {
    waveform(Variant::Real, &APPROXIMATION);
}

fn small_signal(variant: Variant, tol: &Tolerance) {
    let mut worst = 0.0f64;
    let mut worst_hf = 0.0f64;
    for boost in [0.0, 0.5, 1.0] {
        let k = knobs(boost, 1.0);
        let table = run_spice(
            k,
            variant,
            "VIN input 0 DC 0 AC 1",
            "ac dec 40 20 20k",
            "v(sec_a)",
            &format!("ac_{boost}"),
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
        let mut line = format!("{variant:?} BOOST {boost}:");
        for f in FREQS {
            // 小信号（Q1〜Q3 とダイオードが線形領域に留まる 10uV）で整流前の sec_a を測る
            let amp = 1e-5;
            let cycles = (f * 0.1).ceil();
            let settle = 0.3;
            let (_, sec_a) = model_sine(k, amp, f, settle + cycles / f);
            let skip = (settle * FS) as usize;
            let len = ((cycles / f) * FS).round() as usize;
            let model_db = 20.0 * (tone_amplitude(&sec_a[skip..skip + len], f, FS) / amp).log10();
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
    eprintln!("{variant:?}: 小信号の最大差 {worst:.2}dB（{HF_FROM}Hz 以上 {worst_hf:.2}dB）");
    assert!(
        worst < tol.gain_db && worst_hf < tol.gain_hf_db,
        "{variant:?}: 小信号の利得の差が大きい"
    );
}

fn waveform(variant: Variant, tol: &Tolerance) {
    let mut bad = vec![];
    for (boost, amp, f) in [
        (0.0, 0.05, 440.0),
        (0.5, 0.02, 440.0),
        (0.5, 0.2, 440.0),
        (1.0, 0.2, 196.0),
    ] {
        let k = knobs(boost, 1.0);
        let secs = 0.3;
        // Variant::Real は結合インダクタ k=0.99 の高域リンギングを SPICE 側で正確に解くため 2 倍細かい刻み（192kHz）で解き間引く
        let spice_sub = match variant {
            Variant::Ideal => 1,
            Variant::Real => 2,
        };
        let step = 1.0 / (FS * spice_sub as f64);
        let table = run_spice(
            k,
            variant,
            &format!("VIN input 0 SIN(0 {amp} {f})"),
            &format!("tran {step:e} {secs} 0 {step:e}\nlinearize v(out)"),
            "v(out)",
            &format!("tran_{boost}_{amp}_{f}"),
        );
        let spice: Vec<f64> = table.iter().step_by(spice_sub).map(|r| r[1]).collect();
        let (model, _) = model_sine(k, amp, f, secs);
        // 最後の 20 周期（整数周期）で比べる
        let len = ((20.0 / f) * FS).round() as usize;
        let n = spice.len().min(model.len());
        let (s, m) = (&spice[n - len..n], &model[n - len..n]);
        let rms = |v: &[f64]| (v.iter().map(|x| x * x).sum::<f64>() / v.len() as f64).sqrt();
        let err: Vec<f64> = s.iter().zip(m).map(|(a, b)| a - b).collect();
        let rel = rms(&err) / rms(s);
        let h1_s = tone_amplitude(s, f, FS);
        let h2_s = tone_amplitude(s, 2.0 * f, FS);
        let h1_m = tone_amplitude(m, f, FS);
        let h2_m = tone_amplitude(m, 2.0 * f, FS);
        let mut line = format!(
            "{variant:?} BOOST {boost} {amp}V {f}Hz: 出力 {:.3}Vrms 差 {:.2}% H2/H1={:+.1}dB(モデル {:+.1}dB)",
            rms(s),
            rel * 100.0,
            20.0 * (h2_s / h1_s).log10(),
            20.0 * (h2_m / h1_m).log10(),
        );
        for h in 2..=5 {
            let fh = f * h as f64;
            let db =
                |v: &[f64]| 20.0 * (tone_amplitude(v, fh, FS) / tone_amplitude(v, f, FS)).log10();
            let (ds, dm) = (db(s), db(m));
            line += &format!(" H{h} {ds:.1}dB({:+.2})", dm - ds);
            if ds > -60.0 && (dm - ds).abs() >= tol.harmonic_db {
                bad.push(format!(
                    "BOOST {boost} {amp}V H{h}: モデル {dm:.1}dB / SPICE {ds:.1}dB"
                ));
            }
        }
        eprintln!("{line}");
        if rel >= tol.waveform {
            bad.push(format!(
                "BOOST {boost} {amp}V: 波形の差 {:.2}%",
                rel * 100.0
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
