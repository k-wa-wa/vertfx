//! Zendrive の回路モデル（crates/vertfx-dsp/src/circuits/zendrive.rs）を、ngspice で解いた参照回路（resources/gear/zendrive/zendrive.cir）と突き合わせる。
//!
//! 突き合わせは 2 段に分ける。
//! - 実装の確認（Variant::Ideal）: 参照回路もモデルと同じ近似（理想 VCVS オペアンプ、RS=0・CJO=0 の理想ダイオード）で解く。
//!   配線や式を間違えると、ここで外れる。基準は厳しい。
//! - 近似の確認（Variant::Real）: オペアンプに AD712 相当（GBW 4MHz・出力制限 1.5〜7.5V）を、クリップ部に
//!   実物の 2N7000 サブサーキットと RS・CJO 付きダイオード（BAT41・1N34A）を入れた参照回路と比べ、
//!   近似による差が resources/gear/zendrive/model.md に書いた範囲に収まっていることを確かめる。
//!
//! ngspice は `nix develop` に入っている。無ければ失敗する（黙って飛ばさない）。

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

use vertfx_dsp::circuits::zendrive::{ZENDRIVE_FACTOR, ZendriveCore, ZendriveKnobs, pot_values};

/// モデルを回すサンプリング周波数（製品と同じ 4 倍オーバーサンプリング）
const FS: f64 = 48000.0 * ZENDRIVE_FACTOR as f64;

fn knobs(volume: f64, gain: f64, tone: f64, voice: f64) -> ZendriveKnobs {
    ZendriveKnobs {
        volume,
        gain,
        tone,
        voice,
    }
}

/// 参照回路のオペアンプとクリップ素子の組み方
#[derive(Copy, Clone, Debug)]
enum Variant {
    /// 利得 1e5 の理想 VCVS、RS=0・CJO=0 の理想ダイオード直並列（モデルと同じ近似）
    Ideal,
    /// AD712 相当（GBW 4MHz・出力制限 1.5〜7.5V）と、2N7000 サブサーキット＋RS・CJO 付きダイオード
    Real,
}

impl Variant {
    fn defs(self) -> &'static str {
        match self {
            Variant::Ideal => {
                ".subckt OPAMP plus minus out\n\
                 E1 out 0 plus minus 1e5\n\
                 .ends\n\
                 .subckt CLIP minus out\n\
                 D1 minus n1 BAT41_ID\n\
                 D2 n1 n2 D1N34A_ID\n\
                 D3 n2 out DBODY_ID\n\
                 D4 out n3 BAT41_ID\n\
                 D5 n3 minus DBODY_ID\n\
                 .ends\n\
                 .model BAT41_ID D(IS=1.0e-7 N=1.0)\n\
                 .model D1N34A_ID D(IS=2.0e-7 N=1.3)\n\
                 .model DBODY_ID D(IS=2.71011e-10 N=1.5)"
            }
            Variant::Real => {
                ".subckt OPAMP plus minus out\n\
                 G1 0 pole plus minus 1m\n\
                 Vbias vb_op 0 4.5\n\
                 R1 pole vb_op 100Meg\n\
                 C1 pole 0 39.79p\n\
                 Vhi vhi 0 6.9\n\
                 Vlo vlo 0 2.1\n\
                 Dhi pole vhi DLIM\n\
                 Dlo vlo pole DLIM\n\
                 Eout out 0 pole 0 1\n\
                 .model DLIM D(IS=1e-12 N=1)\n\
                 .ends\n\
                 .subckt M2N7000 1 2 3\n\
                 M1 9 7 8 8 MM L=100u W=100u\n\
                 .MODEL MM NMOS LEVEL=1 IS=1e-32 VTO=2.236 LAMBDA=0 KP=0.0932174 CGSO=1.79115e-07 CGDO=1.0724e-11\n\
                 RS 8 3 1.10523\n\
                 RD 9 1 0.0001\n\
                 RG 2 7 2.18034\n\
                 D1 3 1 MD\n\
                 .MODEL MD D IS=2.71011e-10 RS=0.0140826 N=1.5 BV=60 IBV=1e-05 EG=1.16084 XTI=3.00131 TT=0 CJO=3.41211e-11 VJ=4.67429 M=0.899864 FC=0.1\n\
                 RDS 3 1 2.4e+11\n\
                 .ends\n\
                 .subckt CLIP minus out\n\
                 D1 minus n1 BAT41_REAL\n\
                 D2 n1 n2 D1N34A_REAL\n\
                 XQ1 out out n2 M2N7000\n\
                 D3 out n3 BAT41_REAL\n\
                 XQ2 minus minus n3 M2N7000\n\
                 .ends\n\
                 .model BAT41_REAL D(IS=1.0e-7 N=1.0 RS=1 CJO=2p)\n\
                 .model D1N34A_REAL D(IS=2.0e-7 N=1.3 RS=7 CJO=0.5p)"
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

/// オペアンプ（AD712 相当・GBW 4MHz・出力制限 1.5〜7.5V）とクリップ素子（2N7000 の寄生容量・
/// ダイオードの RS・CJO）の近似による差。
/// 小信号（1uV）では 2N7000 の接合容量（CJO=34.1pF・CGS=17.9pF）と BAT41 の高い飽和電流
/// （Is=100nA によるゼロバイアス抵抗 258kΩ）の直列枝が 2〜12kHz で帰還（250k〜500kΩ）と並列になり、
/// GAIN 最大・VOICE 最大時に 1.6kHz で 2.38dB、6.4kHz で 5.71dB 低下する（OPAMP の GBW 4MHz による
/// 低下を含む）。歪ませた波形では 1.0〜1.6%、高調波 0.13dB 以内に収まる。
/// resources/gear/zendrive/model.md に記録した値より少し広く取る
const APPROXIMATION: Tolerance = Tolerance {
    gain_db: 2.6,
    gain_hf_db: 6.0,
    waveform: 0.03,
    harmonic_db: 0.5,
};

/// 参照回路の後ろにポットの値と入力源と解析を足し、ngspice で解いて wrdata の表を返す
fn run_spice(
    k: ZendriveKnobs,
    variant: Variant,
    vin: &str,
    analysis: &str,
    name: &str,
) -> Vec<Vec<f64>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let template = std::fs::read_to_string(root.join("resources/gear/zendrive/zendrive.cir"))
        .expect("resources/gear/zendrive/zendrive.cir");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("spice_zendrive");
    std::fs::create_dir_all(&dir).unwrap();
    let name = format!("{name}_{variant:?}");
    let data = dir.join(format!("{name}.txt"));
    let p = pot_values(k);
    let netlist = format!(
        "{template}\n{}\n.param rgain_hi={} rgain_lo={} rvoice={} rtone={} rvolt={} rvolb={}\n{vin}\n.control\nset wr_singlescale\n{analysis}\nwrdata {} v(out)\nquit\n.endc\n.end\n",
        variant.defs(),
        p.gain_hi,
        p.gain_lo,
        p.voice,
        p.tone,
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
fn model_sine(k: ZendriveKnobs, amp: f64, f: f64, secs: f64) -> Vec<f64> {
    let mut core = ZendriveCore::new(k, FS);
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
    for (gain, tone, voice) in [
        (0.0, 0.0, 0.0),
        (0.0, 1.0, 1.0),
        (0.5, 0.5, 0.5),
        (1.0, 0.0, 0.0),
        (1.0, 1.0, 1.0),
        (1.0, 0.5, 0.0),
    ] {
        let k = knobs(1.0, gain, tone, voice);
        let table = run_spice(
            k,
            variant,
            "VIN input 0 DC 0 AC 1",
            "ac dec 40 20 20k",
            &format!("ac_{gain}_{tone}_{voice}"),
        );
        let spice_db = |f: f64| {
            let row = table
                .iter()
                .min_by(|a, b| (a[0] / f).ln().abs().total_cmp(&(b[0] / f).ln().abs()))
                .unwrap();
            assert!((row[0] / f).ln().abs() < 0.03, "SPICE の周波数が合わない");
            20.0 * row[1].hypot(row[2]).log10()
        };
        let mut line = format!("{variant:?} GAIN {gain} TONE {tone} VOICE {voice}:");
        for f in FREQS {
            // Gain 最大・Voice 最大で利得が約 501 倍になるため、1uV で十分に線形領域にする
            let amp = 1e-6;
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
    for (gain, voice, amp, f) in [
        (0.5, 0.5, 0.3, 440.0),
        (1.0, 0.5, 0.3, 440.0),
        (1.0, 1.0, 1.0, 196.0),
    ] {
        let k = knobs(1.0, gain, 0.5, voice);
        let secs = 0.3;
        let step = 1.0 / FS;
        let table = run_spice(
            k,
            variant,
            &format!("VIN input 0 SIN(0 {amp} {f})"),
            &format!("tran {step:e} {secs} 0 {step:e}\nlinearize v(out)"),
            &format!("tran_{gain}_{voice}_{amp}"),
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
            "{variant:?} GAIN {gain} VOICE {voice} {amp}V {f}Hz: 出力 {:.3}Vrms 差 {:.1}%",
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
                    "GAIN {gain} VOICE {voice} {amp}V H{h}: モデル {dm:.1}dB / SPICE {ds:.1}dB"
                ));
            }
        }
        eprintln!("{line}");
        if rel >= tol.waveform {
            bad.push(format!(
                "GAIN {gain} VOICE {voice} {amp}V: 波形の差 {:.1}%",
                rel * 100.0
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
