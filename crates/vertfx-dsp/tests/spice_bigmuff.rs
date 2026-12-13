//! Big Muff π の回路モデル（crates/vertfx-dsp/src/circuits/bigmuff.rs）を、ngspice で解いた参照回路（resources/gear/bigmuff/bigmuff.cir）と突き合わせる。
//!
//! 突き合わせは 2 段に分ける。
//! - 実装の確認（Variant::Ideal）: 参照回路もモデルと同じ簡略形の BJT（IS・BF・BR・VAF だけ）と
//!   IS・N だけのダイオードで解く。配線や式を間違えると、ここで外れる。基準は厳しい。
//!   部品を交換した回路（年代違いの定数・ダイオード・hFE）も、モデルと同じ値を参照回路に入れて比べる。
//! - 近似の確認（Variant::Real）: LTspice 標準ライブラリの 2N5088・1N914（漏れ電流・高注入・寄生容量・直列抵抗付き）
//!   にした参照回路と比べ、近似による差が resources/gear/bigmuff/model.md に書いた範囲に収まっていることを確かめる。
//!
//! ngspice は `nix develop` に入っている。無ければ失敗する（黙って飛ばさない）。

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

use vertfx_dsp::circuits::bigmuff::{
    BIGMUFF_FACTOR, BigMuffCore, BigMuffKnobs, BigMuffMods, GREEN_RUSSIAN, PARTS, Part,
    RAMS_HEAD_73, V1_TRIANGLE, V3_76_3, pot_values,
};

/// モデルを回すサンプリング周波数（製品と同じ 2 倍オーバーサンプリング）
const FS: f64 = 48000.0 * BIGMUFF_FACTOR as f64;

fn knobs(sustain: f64, tone: f64, volume: f64) -> BigMuffKnobs {
    BigMuffKnobs {
        volume,
        tone,
        sustain,
    }
}

/// 参照回路の半導体の組み方
#[derive(Copy, Clone, Debug)]
enum Variant {
    /// モデルと同じ簡略形
    Ideal,
    /// LTspice 標準ライブラリの 2N5088・1N914
    Real,
}

impl Variant {
    fn models(self, m: &BigMuffMods) -> String {
        match self {
            Variant::Ideal => format!(
                ".model QBM NPN(IS=5.911f BF={} BR=1.271 VAF=62.37)\n.model DBM D(IS={:e} N={})",
                m.hfe, m.diode_is, m.diode_n
            ),
            // 交換した値は比べない（近似の確認は V3 の純正の部品だけで行う）
            Variant::Real => ".model QBM NPN(Is=5.911f Xti=3 Eg=1.11 Vaf=62.37 Bf=1.122K Ne=1.394 Ise=5.911f \
                 Ikf=14.92m Xtb=1.5 Br=1.271 Nc=2 Isc=0 Ikr=0 Rc=1.61 Cjc=4.017p Mjc=.3174 Vjc=.75 Fc=.5 \
                 Cje=4.973p Mje=.4146 Vje=.75 Tr=4.673n Tf=821.7p Itf=.35 Vtf=4 Xtf=7 Rb=10)\n\
                 .model DBM D(Is=2.52n Rs=.568 N=1.752 Cjo=4p M=.4 tt=20n)"
                .to_string(),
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

/// これより上の周波数は gain_hf_db で比べる
const HF_FROM: f64 = 2000.0;

const IMPLEMENTATION: Tolerance = Tolerance {
    gain_db: 0.1,
    // 96kHz・θ = 0.55 の離散化で高域が落ちる。Big Muff はミラー容量の極（約 1kHz）が 3 段重なるので、
    // 12kHz で最大 1.98dB 低い（resources/gear/bigmuff/model.md）。サンプリング周波数を 2 倍にするたびに
    // 約 1/4（4 倍で 0.54dB、8 倍で 0.16dB）に縮むことを確かめてある
    gain_hf_db: 2.2,
    waveform: 0.01,
    harmonic_db: 0.3,
};

/// 2N5088・1N914 の簡略化による差（resources/gear/bigmuff/model.md に記録した値より少し広く取る）
const APPROXIMATION: Tolerance = Tolerance {
    // 漏れ電流 ISE・ベース抵抗 RB などを落とした差。低域ほど大きく、50Hz で 0.30dB 低い
    gain_db: 0.4,
    // 離散化の差に、接合容量（CJC 4pF がミラー容量 470pF に加わる）の差が重なり、12kHz で 1.56dB 低い
    gain_hf_db: 1.8,
    // 波形の差は最大 3.0%（SUSTAIN 0.3 の軽い歪み）
    waveform: 0.04,
    // 偶数次（H2・H4）が最大 0.36dB 低い
    harmonic_db: 0.6,
};

/// 参照回路の後ろに部品・ポットの値とモデルと入力源と解析を足し、ngspice で解いて wrdata の表を返す
fn run_spice(
    k: BigMuffKnobs,
    m: &BigMuffMods,
    variant: Variant,
    vin: &str,
    analysis: &str,
    name: &str,
) -> Vec<Vec<f64>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let template = std::fs::read_to_string(root.join("resources/gear/bigmuff/bigmuff.cir"))
        .expect("resources/gear/bigmuff/bigmuff.cir");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("spice_bigmuff");
    std::fs::create_dir_all(&dir).unwrap();
    let name = format!("{name}_{variant:?}");
    let data = dir.join(format!("{name}.txt"));
    let p = pot_values(k);
    let parts: String = PARTS
        .iter()
        .map(|&part| {
            format!(
                ".param {}={:e}\n",
                part.name().to_lowercase(),
                m.parts[part]
            )
        })
        .collect();
    let netlist = format!(
        "{template}\n{parts}.param rsust={} rsusb={} rtoneh={} rtonel={} rvolt={} rvolb={}\n{}\n{vin}\n.control\nset wr_singlescale\n{analysis}\nwrdata {} v(out)\nquit\n.endc\n.end\n",
        p.sus_top,
        p.sus_bottom,
        p.tone_hp,
        p.tone_lp,
        p.vol_top,
        p.vol_bottom,
        variant.models(m),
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

/// モデルに振幅 amp・周波数 f の正弦波を secs 秒入れた出力。newton_tol を与えると打ち切りの幅を締める
fn model_sine(
    k: BigMuffKnobs,
    m: BigMuffMods,
    amp: f64,
    f: f64,
    secs: f64,
    newton_tol: Option<f64>,
) -> Vec<f64> {
    let mut core = BigMuffCore::new(k, m, FS);
    core.set_eval_budget(u64::MAX);
    if let Some(tol) = newton_tol {
        core.set_newton_tol(tol);
    }
    let n = (secs * FS) as usize;
    let y = (0..n)
        .map(|t| core.step(amp * (2.0 * PI * f * t as f64 / FS).sin()))
        .collect();
    assert_eq!(core.newton_failures(), 0, "ニュートン法が収束しない");
    y
}

/// 交換した部品の組（実装の確認で使う）
fn mods_cases() -> Vec<(&'static str, BigMuffMods)> {
    let d = BigMuffMods::default();
    vec![
        ("V3", d),
        (
            "V3_76_3",
            BigMuffMods {
                parts: V3_76_3,
                ..d
            },
        ),
        (
            "RamsHead",
            BigMuffMods {
                parts: RAMS_HEAD_73,
                ..d
            },
        ),
        (
            "Russian",
            BigMuffMods {
                parts: GREEN_RUSSIAN,
                ..d
            },
        ),
        (
            // ゲルマニウムダイオードと hFE の低いトランジスタに替え、トーンの定数も替える
            "GeLowHfe",
            BigMuffMods {
                parts: {
                    let mut p = V1_TRIANGLE;
                    p[Part::C9] = 10e-9;
                    p[Part::C8] = 22e-9;
                    p
                },
                diode_is: 1.4e-7,
                diode_n: 1.3,
                hfe: 150.0,
            },
        ),
    ]
}

const FREQS: [f64; 9] = [
    50.0, 100.0, 200.0, 400.0, 800.0, 1600.0, 3200.0, 6400.0, 12000.0,
];

#[test]
fn small_signal_response_matches_spice_implementation() {
    for (name, m) in mods_cases() {
        small_signal(name, m, Variant::Ideal, &IMPLEMENTATION);
    }
}

#[test]
fn small_signal_response_within_approximation() {
    small_signal("V3", BigMuffMods::default(), Variant::Real, &APPROXIMATION);
}

#[test]
fn clipped_waveform_matches_spice_implementation() {
    for (name, m) in mods_cases() {
        clipped(name, m, Variant::Ideal, &IMPLEMENTATION);
    }
}

#[test]
fn clipped_waveform_within_approximation() {
    clipped("V3", BigMuffMods::default(), Variant::Real, &APPROXIMATION);
}

fn small_signal(case: &str, m: BigMuffMods, variant: Variant, tol: &Tolerance) {
    let mut worst = 0.0f64;
    let mut worst_hf = 0.0f64;
    for (sustain, tone) in [(0.0, 0.0), (0.0, 1.0), (0.5, 0.5), (1.0, 0.0), (1.0, 1.0)] {
        let k = knobs(sustain, tone, 1.0);
        let table = run_spice(
            k,
            &m,
            variant,
            "VIN input 0 DC 0 AC 1",
            "ac dec 100 20 20k",
            &format!("ac_{case}_{sustain}_{tone}"),
        );
        // 列: 周波数, 実部, 虚部。Big Muff は −40〜−60dB/dec の急な斜面を持つので、表の最も近い点を拾うと
        // 周波数のずれ（40 点/dec で最大 3%）だけで 0.2dB 以上ずれる。対数周波数で両隣の点から補間する
        let spice_db = |f: f64| {
            let db = |r: &Vec<f64>| 20.0 * r[1].hypot(r[2]).log10();
            let j = table
                .windows(2)
                .position(|w| w[0][0] <= f && f <= w[1][0])
                .expect("SPICE の周波数の範囲外");
            let (a, b) = (&table[j], &table[j + 1]);
            let t = (f / a[0]).ln() / (b[0] / a[0]).ln();
            db(a) + t * (db(b) - db(a))
        };
        let mut line = format!("{variant:?} {case} SUSTAIN {sustain} TONE {tone}:");
        for f in FREQS {
            // ダイオードとトランジスタが線形に振る舞う小さな振幅で、整数周期ぶんを測る
            // （SUSTAIN 最大では 70dB 近い利得になるので、1µV でもクリッピング段の出力は数 mV になる）。
            // このときトランジスタのベース・エミッタ間の振れは 1µV を大きく下回るので、ニュートン法の
            // 打ち切り（既定 10µV）では解かずに止まってしまう。打ち切りを 1e-13V に締めて測る
            let amp = 1e-6;
            let cycles = (f * 0.1).ceil();
            let settle = 0.4;
            let y = model_sine(k, m, amp, f, settle + cycles / f, Some(1e-13));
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
    eprintln!(
        "{variant:?} {case}: 小信号の最大差 {worst:.2}dB（{HF_FROM}Hz 以上 {worst_hf:.2}dB）"
    );
    assert!(
        worst < tol.gain_db && worst_hf < tol.gain_hf_db,
        "{variant:?} {case}: 小信号の利得の差が大きい"
    );
}

fn clipped(case: &str, m: BigMuffMods, variant: Variant, tol: &Tolerance) {
    let mut bad = vec![];
    for (sustain, tone, amp, f) in [
        (0.3, 0.5, 0.05, 440.0),
        (0.7, 0.5, 0.2, 196.0),
        (1.0, 0.3, 0.5, 110.0),
    ] {
        let k = knobs(sustain, tone, 1.0);
        let secs = 0.3;
        let step = 1.0 / FS;
        let table = run_spice(
            k,
            &m,
            variant,
            &format!("VIN input 0 SIN(0 {amp} {f})"),
            &format!("tran {step:e} {secs} 0 {step:e}\nlinearize v(out)"),
            &format!("tran_{case}_{sustain}_{amp}"),
        );
        let spice: Vec<f64> = table.iter().map(|r| r[1]).collect();
        let model = model_sine(k, m, amp, f, secs, None);
        // 最後の 20 周期（整数周期）で比べる
        let len = ((20.0 / f) * FS).round() as usize;
        let n = spice.len().min(model.len());
        let (s, md) = (&spice[n - len..n], &model[n - len..n]);
        let rms = |v: &[f64]| (v.iter().map(|x| x * x).sum::<f64>() / v.len() as f64).sqrt();
        let err: Vec<f64> = s.iter().zip(md).map(|(a, b)| a - b).collect();
        let rel = rms(&err) / rms(s);
        let mut line = format!(
            "{variant:?} {case} SUSTAIN {sustain} {amp}V {f}Hz: 出力 {:.3}Vrms 差 {:.1}%",
            rms(s),
            rel * 100.0
        );
        for h in 2..=5 {
            let fh = f * h as f64;
            let db =
                |v: &[f64]| 20.0 * (tone_amplitude(v, fh, FS) / tone_amplitude(v, f, FS)).log10();
            let (ds, dm) = (db(s), db(md));
            line += &format!(" H{h} {ds:.1}dB({:+.2})", dm - ds);
            // 十分に大きい高調波だけ比べる（-60dB 未満は数値の誤差に埋もれる）
            if ds > -60.0 && (dm - ds).abs() >= tol.harmonic_db {
                bad.push(format!(
                    "{case} SUSTAIN {sustain} {amp}V H{h}: モデル {dm:.1}dB / SPICE {ds:.1}dB"
                ));
            }
        }
        eprintln!("{line}");
        if rel >= tol.waveform {
            bad.push(format!(
                "{case} SUSTAIN {sustain} {amp}V: 波形の差 {:.1}%",
                rel * 100.0
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
