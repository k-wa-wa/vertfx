//! Dumbloid Special の回路モデル（crates/vertfx-dsp/src/circuits/dumbloid.rs）を、ngspice で解いた参照回路（resources/gear/dumbloid/dumbloid.cir）と突き合わせる。
//!
//! 突き合わせは 2 段に分ける。
//! - 実装の確認（Variant::Ideal）: 参照回路もモデルと同じ近似（理想 VCVS エミッタフォロワ、
//!   モデルと同式の電源クリップ付き理想オペアンプ、RS=0・CJO=0 の LED、4.5V 理想 VREF）で解く。
//!   配線や式を間違えると、ここで外れる。基準は厳しい。
//! - 近似の確認（Variant::Real）: 実物の BC548B トランジスタ（Q1・Q2）、OPA2134 相当の GBW 8MHz、
//!   LED の RS・CJO、1N5817＋10k 分圧電源を入れた参照回路と比べ、近似による差が
//!   resources/gear/dumbloid/model.md に書いた範囲に収まっていることを確かめる。
//!
//! ngspice は `nix develop` に入っている。無ければ失敗する（黙って飛ばさない）。

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

use vertfx_dsp::circuits::dumbloid::{DUMBLOID_FACTOR, DumbloidCore, DumbloidKnobs, pot_values};

/// モデルを回すサンプリング周波数（製品と同じ 4 倍オーバーサンプリング）
const FS: f64 = 48000.0 * DUMBLOID_FACTOR as f64;

fn knobs(volume: f64, drive: f64, tone: f64, accent: f64, jazz: bool) -> DumbloidKnobs {
    DumbloidKnobs {
        volume,
        drive,
        tone,
        accent,
        jazz,
    }
}

/// 参照回路の組み方
#[derive(Copy, Clone, Debug)]
enum Variant {
    /// モデルと同じ近似（理想バッファ・GBW 無しオペアンプ・RS=0/CJO=0 LED・理想 VREF）
    Ideal,
    /// 実物に寄せた版（BC548B・OPA2134 GBW 8MHz・LED RS/CJO・1N5817 電源分圧）
    Real,
}

impl Variant {
    fn defs(self) -> &'static str {
        match self {
            Variant::Ideal => {
                ".subckt PWR vcc vref\n\
                 Vcc vcc 0 9\n\
                 Vb vref 0 4.5\n\
                 .ends\n\
                 .subckt BUF1 b e vcc\n\
                 E1 e 0 b 0 1\n\
                 .ends\n\
                 .subckt BUF2 b e vcc\n\
                 Q1 vcc b e QBC548B_ID\n\
                 .model QBC548B_ID NPN(IS=1.8e-14 BF=290 BR=4 VAF=100)\n\
                 .ends\n\
                 .subckt OPAMP plus minus out\n\
                 Eraw raw 0 plus minus 1e5\n\
                 Rpole raw pole 1Meg\n\
                 Vhi vhi 0 6.9\n\
                 Vlo vlo 0 1.8\n\
                 Dhi pole vhi DLIM\n\
                 Dlo vlo pole DLIM\n\
                 Eout out 0 pole 0 1\n\
                 .model DLIM D(IS=1e-12 N=1)\n\
                 .ends\n\
                 .subckt DLED a k\n\
                 D1 a k LED_ID\n\
                 .ends\n\
                 .model LED_ID D(IS=5e-18 N=2.0)"
            }
            Variant::Real => {
                ".subckt PWR vcc vref\n\
                 V9 v9 0 9\n\
                 D2 v9 vcc D5817\n\
                 C12 vcc 0 47u\n\
                 R17 vcc vref 10k\n\
                 R18 vref 0 10k\n\
                 C13 vref 0 47u\n\
                 .model D5817 D(IS=31.7u N=1.373 RS=0.05 CJO=190p)\n\
                 .ends\n\
                 .subckt BUF1 b e vcc\n\
                 Q1 vcc b e QBC548B_REAL\n\
                 .ends\n\
                 .subckt BUF2 b e vcc\n\
                 Q1 vcc b e QBC548B_REAL\n\
                 .ends\n\
                 .model QBC548B_REAL NPN(IS=1.8e-14 BF=290 BR=4 VAF=100 IKF=0.15 CJC=3.5p CJE=8p)\n\
                 .subckt OPAMP plus minus out\n\
                 G1 0 pole plus minus 1m\n\
                 Vbias vb_op 0 4.42\n\
                 R1 pole vb_op 100Meg\n\
                 C1 pole 0 19.89p\n\
                 Vhi vhi 0 6.9\n\
                 Vlo vlo 0 1.8\n\
                 Dhi pole vhi DLIM\n\
                 Dlo vlo pole DLIM\n\
                 Eout out 0 pole 0 1\n\
                 .model DLIM D(IS=1e-12 N=1)\n\
                 .ends\n\
                 .subckt DLED a k\n\
                 D1 a k LED_REAL\n\
                 .ends\n\
                 .model LED_REAL D(IS=5e-18 N=2.0 RS=5 CJO=15p)"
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
    /// 高調波（基本波に対する比）の差 [dB]。odd_only なら奇数次だけ比べる
    harmonic_db: f64,
    odd_only: bool,
}

/// これより上の周波数は gain_hf_db で比べる
const HF_FROM: f64 = 2000.0;

const IMPLEMENTATION: Tolerance = Tolerance {
    gain_db: 0.1,
    // Jazz モードでは R15・C10 が 3 段目のローパス極を加えるため、DK 法 192kHz (θ=0.55) で 12kHz が約 0.51dB 落ちる
    gain_hf_db: 0.65,
    waveform: 0.015,
    harmonic_db: 0.3,
    odd_only: false,
};

const APPROXIMATION: Tolerance = Tolerance {
    // 理想 VREF（4.5V）に対し、実機の 10k/10k + 47uF 電源分圧は DRIVE 最大の 50〜200Hz で R9(10k) 経由の負帰還により約 3.6dB 低い
    gain_db: 4.0,
    gain_hf_db: 4.0,
    // 196Hz では電源 VREF 分圧の位相ずれと Q1 の Vbe 降下により最大約 11% の波形差が出る
    waveform: 0.15,
    harmonic_db: 0.8,
    // Q1（理想バッファ）と電源 D2（1N5817 による VCC/VREF 低下）の近似により偶数次（H2・H4）がずれるため奇数次のみ比べる
    odd_only: true,
};

/// 参照回路の後ろにポットの値と入力源と解析を足し、ngspice で解いて wrdata の表を返す
fn run_spice(
    k: DumbloidKnobs,
    variant: Variant,
    vin: &str,
    analysis: &str,
    name: &str,
) -> Vec<Vec<f64>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let template = std::fs::read_to_string(root.join("resources/gear/dumbloid/dumbloid.cir"))
        .expect("resources/gear/dumbloid/dumbloid.cir");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("spice_dumbloid");
    std::fs::create_dir_all(&dir).unwrap();
    let name = format!("{name}_{variant:?}");
    let data = dir.join(format!("{name}.txt"));
    let p = pot_values(k);
    let netlist = format!(
        "{template}\n{}\n.param rdrive={} rtp={} rtm={} raccent={} rvolt={} rvolb={} rsw={}\n{vin}\n.control\nset wr_singlescale\n{analysis}\nwrdata {} v(out)\nquit\n.endc\n.end\n",
        variant.defs(),
        p.drive,
        p.tone_plus,
        p.tone_minus,
        p.accent,
        p.vol_top,
        p.vol_bottom,
        p.sw_gnd,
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
fn model_sine(k: DumbloidKnobs, amp: f64, f: f64, secs: f64) -> Vec<f64> {
    let mut core = DumbloidCore::new(k, FS);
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
    small_signal(Variant::Ideal, &IMPLEMENTATION);
}

#[test]
fn small_signal_response_within_approximation() {
    small_signal(Variant::Real, &APPROXIMATION);
}

#[test]
fn clipped_waveform_matches_spice_implementation() {
    clipped(Variant::Ideal, &IMPLEMENTATION);
}

#[test]
fn clipped_waveform_within_approximation() {
    clipped(Variant::Real, &APPROXIMATION);
}

fn small_signal(variant: Variant, tol: &Tolerance) {
    let mut worst = 0.0f64;
    let mut worst_hf = 0.0f64;
    for (drive, tone, accent, jazz) in [
        (0.0, 0.0, 0.0, false),
        (0.0, 1.0, 1.0, false),
        (0.5, 0.5, 0.5, false),
        (1.0, 0.0, 0.0, false),
        (1.0, 1.0, 1.0, false),
        (0.5, 0.5, 0.5, true),
        (1.0, 1.0, 1.0, true),
    ] {
        let k = knobs(1.0, drive, tone, accent, jazz);
        let table = run_spice(
            k,
            variant,
            "VIN input 0 DC 0 AC 1",
            "ac dec 40 20 20k",
            &format!("ac_{drive}_{tone}_{accent}_{jazz}"),
        );
        let spice_db = |f: f64| {
            let row = table
                .iter()
                .min_by(|a, b| (a[0] / f).ln().abs().total_cmp(&(b[0] / f).ln().abs()))
                .unwrap();
            assert!((row[0] / f).ln().abs() < 0.03, "SPICE の周波数が合わない");
            20.0 * row[1].hypot(row[2]).log10()
        };
        let mode = if jazz { "Jazz" } else { "Rock" };
        let mut line = format!("{variant:?} {mode} DRV {drive} TONE {tone} ACC {accent}:");
        for f in FREQS {
            // どの設定でも出力が 50uV（NEWTON_TOL 以上）〜 20mV（D1・Q2 の線形領域内）に収まる振幅を選ぶ
            let amp = if drive >= 1.0 && tone >= 0.5 {
                3e-6
            } else if drive >= 1.0 {
                2e-5
            } else if drive >= 0.5 {
                5e-5
            } else {
                2e-4
            };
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
    eprintln!("{variant:?}: 小信号の最大差 {worst:.2}dB（{HF_FROM}Hz 以上 {worst_hf:.2}dB）");
    assert!(
        worst < tol.gain_db && worst_hf < tol.gain_hf_db,
        "{variant:?}: 小信号の利得の差が大きい"
    );
}

fn clipped(variant: Variant, tol: &Tolerance) {
    let mut bad = vec![];
    for (drive, accent, jazz, amp, f) in [
        (0.5, 0.5, false, 0.15, 440.0),
        (1.0, 0.5, false, 0.15, 440.0),
        (1.0, 1.0, false, 0.30, 196.0),
        (1.0, 1.0, true, 0.30, 196.0),
    ] {
        let k = knobs(1.0, drive, 0.5, accent, jazz);
        let secs = 0.4;
        let step = 1.0 / FS;
        let table = run_spice(
            k,
            variant,
            &format!("VIN input 0 SIN(0 {amp} {f})"),
            &format!("tran {step:e} {secs} 0 {step:e}\nlinearize v(out)"),
            &format!("tran_{drive}_{accent}_{jazz}_{amp}"),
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
        let mode = if jazz { "Jazz" } else { "Rock" };
        let mut line = format!(
            "{variant:?} {mode} DRV {drive} ACC {accent} {amp}V {f}Hz: 出力 {:.3}Vrms 差 {:.1}%",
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
            if ds > -60.0 && !(tol.odd_only && h % 2 == 0) && (dm - ds).abs() >= tol.harmonic_db {
                bad.push(format!(
                    "{mode} DRV {drive} ACC {accent} {amp}V H{h}: モデル {dm:.1}dB / SPICE {ds:.1}dB"
                ));
            }
        }
        eprintln!("{line}");
        if rel >= tol.waveform {
            bad.push(format!(
                "{mode} DRV {drive} ACC {accent} {amp}V: 波形の差 {:.1}%",
                rel * 100.0
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
