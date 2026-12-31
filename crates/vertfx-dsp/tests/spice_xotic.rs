//! Xotic 3 兄弟（AC Booster・RC Booster・BB Preamp）の回路モデル（crates/vertfx-dsp/src/circuits/xotic.rs）を、
//! ngspice で解いた参照回路（resources/gear/xotic/acbooster.cir・resources/gear/xotic/rcbooster.cir・resources/gear/xotic/bbpreamp.cir）と突き合わせる。
//!
//! 突き合わせは 2 段に分ける。
//! - 実装の確認（Realism::Ideal）: 参照回路もモデルと同じ近似（理想バッファ・理想オペアンプ・RS=0/CJO=0 ダイオード）で解く。
//!   配線や式を間違えると、ここで外れる。基準は厳しい。
//! - 近似の確認（Realism::Real）: 2SC1815 のエミッタフォロワ・JRC4558 相当の帯域と出力制限・1N4148 の RS/CJO を入れた
//!   参照回路と比べ、近似による差が resources/gear/xotic/model.md に書いた範囲に収まっていることを確かめる。
//!
//! ngspice は `nix develop` に入っている。無ければ失敗する（黙って飛ばさない）。

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

use vertfx_dsp::circuits::xotic::{XOTIC_FACTOR, XoticCore, XoticKnobs, XoticVariant, pot_values};

/// モデルを回すサンプリング周波数（製品と同じ 4 倍オーバーサンプリング）
const FS: f64 = 48000.0 * XOTIC_FACTOR as f64;

fn knobs(gain: f64, treble: f64, volume: f64, bass: f64) -> XoticKnobs {
    XoticKnobs {
        gain,
        treble,
        volume,
        bass,
    }
}

/// 参照回路のバッファ・オペアンプ・ダイオードの組み方
#[derive(Copy, Clone, Debug)]
enum Realism {
    /// 理想 VCVS（BUF 利得 1、OPAMP 利得 1e5）、ダイオードの RS=0・CJO=0（モデルと同じ近似）
    Ideal,
    /// 2SC1815（β=350）、JRC4558 相当の 1 次極（GBW 3MHz）と出力電圧範囲（1.2V〜7.8V）、1N4148 の RS・CJO 付き
    Real,
}

impl Realism {
    fn defs(self) -> &'static str {
        match self {
            Realism::Ideal => {
                ".subckt BUF b e vcc\nE1 e 0 b 0 1\n.ends\n\
                 .subckt OPAMP plus minus out\nE1 out 0 plus minus 1e5\n.ends\n\
                 .model DCLIP D(IS=2.52n N=1.752)"
            }
            Realism::Real => {
                ".subckt BUF b e vcc\nQ1 vcc b e Q2SC1815\n.ends\n\
                 .subckt OPAMP plus minus out\n\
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
    /// 高調波（基本波に対する比）の差 [dB]。odd_only なら奇数次だけ比べる
    harmonic_db: f64,
    odd_only: bool,
}

/// これより上の周波数は gain_hf_db で比べる
const HF_FROM: f64 = 2000.0;

const IMPLEMENTATION: Tolerance = Tolerance {
    gain_db: 0.1,
    gain_hf_db: 0.5,
    waveform: 0.01,
    harmonic_db: 0.3,
    odd_only: false,
};

/// BJT バッファ・JRC4558 の帯域 (GBW 3MHz) と電源クリップ (1.2〜7.8V)・ダイオード RS/CJO の近似による差。
/// - 小信号: <2kHz は BJT により最大 0.55dB (BB)、>=2kHz は GBW 3MHz により最大 2.64dB (BB GAIN 最大)。
/// - 0.3V 入力（通常ギター信号）の歪み波形: 差 1.1〜2.2%、奇数次高調波 0.22dB 以内。
/// - 1.0V 入力 + BASS=1（極端な大入力・低域ブースト）では、バクサンドール段（IC1B）が 9V 単電源の出力上限
///   （1.2〜7.8V）に当たり、RC Booster で波形 32.7%・H3 が 11.26dB、AC Booster で 19.9%・H3 が 4.12dB ずれる。
///
/// resources/gear/xotic/model.md に記録した実測値より少し広く取る
const APPROXIMATION: Tolerance = Tolerance {
    gain_db: 0.75,
    gain_hf_db: 3.0,
    waveform: 0.35,
    harmonic_db: 12.0,
    // 対称クリップ機種（RC・BB）では理想バッファが偶数次を出さず、1V 時は電源クリップも偶数次を変えるため奇数次のみ比べる
    odd_only: true,
};

/// BB Preamp は VOLUME と EQ を上げるとオペアンプが頭打ちになる。出力の側で切る近似なので波形の差は大きいが、
/// 高調波は合う（すべて最大で波形 48.3%・H5 が 4.3dB。頭打ちしない組では波形 2.2% 以内）
const APPROXIMATION_BB: Tolerance = Tolerance {
    waveform: 0.55,
    harmonic_db: 5.0,
    ..APPROXIMATION
};

fn cir_file(variant: XoticVariant) -> &'static str {
    match variant {
        XoticVariant::AcBooster => "resources/gear/xotic/acbooster.cir",
        XoticVariant::RcBooster => "resources/gear/xotic/rcbooster.cir",
        XoticVariant::BbPreamp => "resources/gear/xotic/bbpreamp.cir",
    }
}

fn variant_tag(variant: XoticVariant) -> &'static str {
    match variant {
        XoticVariant::AcBooster => "ac",
        XoticVariant::RcBooster => "rc",
        XoticVariant::BbPreamp => "bb",
    }
}

/// 参照回路の後ろにポットの値と入力源と解析を足し、ngspice で解いて wrdata の表を返す
fn run_spice(
    variant: XoticVariant,
    k: XoticKnobs,
    realism: Realism,
    vin: &str,
    analysis: &str,
    name: &str,
) -> Vec<Vec<f64>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let template = std::fs::read_to_string(root.join(cir_file(variant))).expect("cir");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("spice_xotic");
    std::fs::create_dir_all(&dir).unwrap();
    let tag = variant_tag(variant);
    let name = format!("{tag}_{name}_{realism:?}");
    let data = dir.join(format!("{name}.txt"));
    let p = pot_values(variant, k);
    let pre_param = if variant == XoticVariant::BbPreamp {
        format!(" rpre={}", p.pre_vol)
    } else {
        String::new()
    };
    let netlist = format!(
        "{template}\n{}\n.param rgain={} rbi={} rbf={} rti={} rtf={} rvt={} rvb={}{pre_param}\n{vin}\n.control\nset wr_singlescale\n{analysis}\nwrdata {} v(out)\nquit\n.endc\n.end\n",
        realism.defs(),
        p.gain,
        p.bass_in,
        p.bass_fb,
        p.treble_in,
        p.treble_fb,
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
fn model_sine(variant: XoticVariant, k: XoticKnobs, amp: f64, f: f64, secs: f64) -> Vec<f64> {
    let mut core = XoticCore::new(variant, k, FS);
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
    for v in [
        XoticVariant::AcBooster,
        XoticVariant::RcBooster,
        XoticVariant::BbPreamp,
    ] {
        small_signal(v, Realism::Ideal, &IMPLEMENTATION);
    }
}

#[test]
fn small_signal_response_within_approximation() {
    for v in [
        XoticVariant::AcBooster,
        XoticVariant::RcBooster,
        XoticVariant::BbPreamp,
    ] {
        small_signal(v, Realism::Real, &APPROXIMATION);
    }
}

#[test]
fn clipped_waveform_matches_spice_implementation() {
    for v in [
        XoticVariant::AcBooster,
        XoticVariant::RcBooster,
        XoticVariant::BbPreamp,
    ] {
        clipped(v, Realism::Ideal, &IMPLEMENTATION);
    }
}

#[test]
fn clipped_waveform_within_approximation() {
    for v in [
        XoticVariant::AcBooster,
        XoticVariant::RcBooster,
        XoticVariant::BbPreamp,
    ] {
        let tol = match v {
            XoticVariant::BbPreamp => &APPROXIMATION_BB,
            _ => &APPROXIMATION,
        };
        clipped(v, Realism::Real, tol);
    }
}

fn small_signal(variant: XoticVariant, realism: Realism, tol: &Tolerance) {
    let mut worst = 0.0f64;
    let mut worst_hf = 0.0f64;
    let mut cases = vec![
        (0.0, 0.0, 0.0, 1.0),
        (0.0, 1.0, 1.0, 1.0),
        (0.5, 0.5, 0.5, 1.0),
        (1.0, 0.0, 1.0, 1.0),
        (1.0, 1.0, 0.0, 1.0),
        (1.0, 1.0, 1.0, 1.0),
    ];
    if variant == XoticVariant::BbPreamp {
        // 2 連 VOLUME B の効きも確かめる
        cases.push((0.5, 0.5, 0.5, 0.5));
    }
    for (gain, bass, treble, volume) in cases {
        let k = knobs(gain, treble, volume, bass);
        let table = run_spice(
            variant,
            k,
            realism,
            "VIN input 0 DC 0 AC 1",
            "ac dec 40 20 20k",
            &format!("ac_{gain}_{bass}_{treble}_{volume}"),
        );
        // 列: 周波数, 実部, 虚部（対数周波数で線形補間して 0.7% 程度の刻み誤差を除く）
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
        let mut line = format!("{variant:?} {realism:?} G={gain} B={bass} T={treble} V={volume}:");
        for f in FREQS {
            // ダイオードが導通しない小さな振幅で、整数周期ぶんを測る
            let amp = 1e-5;
            let cycles = (f * 0.1).ceil();
            let settle = 0.3;
            let y = model_sine(variant, k, amp, f, settle + cycles / f);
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
        "{variant:?} {realism:?}: 小信号の最大差 {worst:.2}dB（{HF_FROM}Hz 以上 {worst_hf:.2}dB）"
    );
    assert!(
        worst < tol.gain_db && worst_hf < tol.gain_hf_db,
        "{variant:?} {realism:?}: 小信号の利得の差が大きい ({worst:.2}dB / {worst_hf:.2}dB)"
    );
}

fn clipped(variant: XoticVariant, realism: Realism, tol: &Tolerance) {
    let mut bad = vec![];
    let mut cases = vec![
        (0.5, 0.5, 0.5, 1.0, 0.3, 440.0),
        (1.0, 0.5, 0.5, 1.0, 0.3, 440.0),
        (1.0, 1.0, 1.0, 1.0, 1.0, 196.0),
    ];
    if variant == XoticVariant::BbPreamp {
        cases.push((1.0, 0.5, 0.5, 0.5, 0.3, 440.0));
        // オペアンプの頭打ちが効く組
        cases.push((1.0, 1.0, 0.5, 1.0, 0.3, 110.0));
        cases.push((1.0, 1.0, 1.0, 0.7, 1.0, 196.0));
    }
    for (gain, bass, treble, volume, amp, f) in cases {
        let k = knobs(gain, treble, volume, bass);
        let secs = 0.3;
        let step = 1.0 / FS;
        let table = run_spice(
            variant,
            k,
            realism,
            &format!("VIN input 0 SIN(0 {amp} {f})"),
            &format!("tran {step:e} {secs} 0 {step:e}\nlinearize v(out)"),
            &format!("tran_{gain}_{bass}_{treble}_{volume}_{amp}"),
        );
        let spice: Vec<f64> = table.iter().map(|r| r[1]).collect();
        let mut model = model_sine(variant, k, amp, f, secs);
        if matches!(realism, Realism::Real) {
            // 製品（XoticPedal）と同じく、電源による頭打ちを入れて比べる。理想の参照回路には頭打ちが無い
            let core = XoticCore::new(variant, k, FS);
            for y in &mut model {
                *y = core.limit_to_supply(*y, volume);
            }
        }
        // 最後の 20 周期（整数周期）で比べる
        let len = ((20.0 / f) * FS).round() as usize;
        let n = spice.len().min(model.len());
        let (s, m) = (&spice[n - len..n], &model[n - len..n]);
        let rms = |v: &[f64]| (v.iter().map(|x| x * x).sum::<f64>() / v.len() as f64).sqrt();
        let err: Vec<f64> = s.iter().zip(m).map(|(a, b)| a - b).collect();
        let rel = rms(&err) / rms(s);
        let mut line = format!(
            "{variant:?} {realism:?} G={gain} B={bass} T={treble} V={volume} {amp}V {f}Hz: 出力 {:.3}Vrms 差 {:.1}%",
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
                    "{variant:?} G={gain} V={volume} {amp}V H{h}: モデル {dm:.1}dB / SPICE {ds:.1}dB"
                ));
            }
        }
        eprintln!("{line}");
        if rel >= tol.waveform {
            bad.push(format!(
                "{variant:?} G={gain} V={volume} {amp}V: 波形の差 {:.1}%",
                rel * 100.0
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
