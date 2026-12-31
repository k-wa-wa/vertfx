//! BOSS DM-2 の回路モデル（crates/vertfx-dsp/src/circuits/dm2.rs）を、ngspice で解いた参照回路（resources/gear/dm2/dm2.cir）と突き合わせる。
//!
//! - 線形の部分（原音の経路と、コンパンダ・BBD を利得 1 とみなしたエコーの経路）:
//!   - 実装の確認（CircuitMode::Ideal）: BUF を出力抵抗つきの利得 1 の E 素子、OPAMP を利得 1e5 の E 素子で解く。
//!   - 近似の確認（CircuitMode::Real）: BUF を 2SC732 相当の NPN トランジスタ、OPAMP を uPC4558 相当（GBW 3MHz）で解く。
//! - BBD（MN3005）とクロック（MN3101）の振る舞い:
//!   - 遅延時間 = 4096 / (2 * clock) の一致、繰り返しの減衰、繰り返すほど高域が落ちてこもること、
//!     長い遅延（低クロック）ほど高域の落ちと折り返しが増えること、REPEAT RATE 変更時のピッチ変化、BBD の飽和を確かめる。

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

use vertfx_dsp::circuits::dm2::{
    BBD_STAGES, DM2_FACTOR, Dm2Core, Dm2Knobs, MAX_DELAY_SEC, MIN_DELAY_SEC, delay_and_clock,
};

const FS: f64 = 48000.0 * DM2_FACTOR as f64;

#[derive(Copy, Clone, Debug)]
enum CircuitMode {
    /// 出力抵抗つきの利得 1 のバッファ＋理想 VCVS オペアンプ（モデルと同じ近似）
    Ideal,
    /// 2SC732 相当トランジスタ＋uPC4558 相当 1 次極（GBW 3MHz）
    Real,
}

impl CircuitMode {
    fn defs(self) -> &'static str {
        match self {
            CircuitMode::Ideal => {
                ".subckt BUF b e vcc re=1 rin=1G\nRI b 0 {rin}\nE1 x 0 b 0 1\nRO x e {re}\n.ends\n\
                 .subckt OPAMP plus minus out\nE1 out 0 plus minus 1e5\n.ends"
            }
            CircuitMode::Real => {
                ".subckt BUF b e vcc re=1 rin=1G\nQ1 vcc b e Q2SC732\n.ends\n\
                 .subckt OPAMP plus minus out\n\
                 G1 0 pole plus minus 1m\n\
                 Vbias vb_op 0 4.5\n\
                 R1 pole vb_op 100Meg\n\
                 C1 pole 0 53.05p\n\
                 Eout out 0 pole 0 1\n\
                 .ends"
            }
        }
    }
}

/// 比べる経路
#[derive(Copy, Clone, Debug)]
enum Route {
    /// 原音（プリエンファシス → ディエンファシス）
    Dry,
    /// エコーが 1 回通る線形の経路（コンパンダと BBD は利得 1）
    Wet,
}

fn run_spice_ac(mode: CircuitMode, path: Route) -> Vec<Vec<f64>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let template = std::fs::read_to_string(root.join("resources/gear/dm2/dm2.cir"))
        .expect("resources/gear/dm2/dm2.cir");
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("spice_dm2");
    std::fs::create_dir_all(&dir).unwrap();
    let data = dir.join(format!("ac_{mode:?}_{path:?}.txt"));
    let (kdry, kwet) = match path {
        Route::Dry => (1, 0),
        Route::Wet => (0, 1),
    };
    let netlist = format!(
        "{template}\n{}\n.param kdry={kdry} kwet={kwet}\nVIN input 0 DC 0 AC 1\n.control\nset wr_singlescale\nac dec 40 20 20k\nwrdata {} v(out)\nquit\n.endc\n.end\n",
        mode.defs(),
        data.display()
    );
    let cir = dir.join(format!("ac_{mode:?}_{path:?}.cir"));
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

fn model_gain_db(path: Route, f: f64) -> f64 {
    let mut core = Dm2Core::new(Dm2Knobs::default(), FS);
    let amp = 0.01;
    let settle = 0.3;
    let cycles = (f * 0.1).ceil().max(4.0);
    let total_secs = settle + cycles / f;
    let n = (total_secs * FS) as usize;
    let mut y = Vec::with_capacity(n);
    for t in 0..n {
        let u = amp * (2.0 * PI * f * t as f64 / FS).sin();
        y.push(match path {
            Route::Dry => core.step_dry(u),
            Route::Wet => core.step_linear_filters(u),
        });
    }
    let skip = (settle * FS) as usize;
    let len = ((cycles / f) * FS).round() as usize;
    20.0 * (tone_amplitude(&y[skip..skip + len], f, FS) / amp).log10()
}

/// これより上はフィルタの減衰域とみて、許す差を分ける
const HF_FROM: f64 = 3000.0;

/// 通過域と減衰域の最大差が、許す差に収まることを確かめる
fn linear_response(mode: CircuitMode, path: Route, freqs: &[f64], tol: (f64, f64)) {
    let table = run_spice_ac(mode, path);
    let spice_db = |f: f64| {
        let i = table
            .partition_point(|r| r[0] < f)
            .clamp(1, table.len() - 1);
        let db = |r: &[f64]| 20.0 * r[1].hypot(r[2]).log10();
        let (a, b) = (&table[i - 1], &table[i]);
        let t = (f / a[0]).ln() / (b[0] / a[0]).ln();
        db(a) + t * (db(b) - db(a))
    };
    let (mut worst_pb, mut worst_hf) = (0.0f64, 0.0f64);
    let mut line = format!("{mode:?} {path:?}:");
    for &f in freqs {
        let want = spice_db(f);
        let diff = model_gain_db(path, f) - want;
        if f < HF_FROM {
            worst_pb = worst_pb.max(diff.abs());
        } else {
            worst_hf = worst_hf.max(diff.abs());
        }
        line += &format!(" {f}Hz {want:+.1}dB({diff:+.2})");
    }
    eprintln!("{line}");
    eprintln!(
        "{mode:?} {path:?} 最大差: {HF_FROM}Hz 未満 {worst_pb:.3}dB / {HF_FROM}Hz 以上 {worst_hf:.3}dB"
    );
    assert!(worst_pb < tol.0, "通過域の差が大きい: {worst_pb:.3}dB");
    assert!(worst_hf < tol.1, "減衰域の差が大きい: {worst_hf:.3}dB");
}

const WET_FREQS: [f64; 11] = [
    50.0, 100.0, 200.0, 400.0, 800.0, 1200.0, 1600.0, 2000.0, 2400.0, 3200.0, 6400.0,
];
const DRY_FREQS: [f64; 7] = [50.0, 200.0, 800.0, 2000.0, 3200.0, 6400.0, 12000.0];

#[test]
fn wet_path_matches_spice_implementation() {
    linear_response(CircuitMode::Ideal, Route::Wet, &WET_FREQS, (0.3, 0.8));
}

#[test]
fn wet_path_within_approximation() {
    linear_response(CircuitMode::Real, Route::Wet, &WET_FREQS, (0.8, 0.8));
}

#[test]
fn dry_path_matches_spice_implementation() {
    linear_response(CircuitMode::Ideal, Route::Dry, &DRY_FREQS, (0.05, 0.15));
}

#[test]
fn dry_path_within_approximation() {
    linear_response(CircuitMode::Real, Route::Dry, &DRY_FREQS, (0.25, 0.25));
}

#[test]
fn bbd_delay_time_follows_clock_formula() {
    for rate in [0.0, 0.5, 1.0] {
        let (want_sec, clk) = delay_and_clock(rate);
        assert!((want_sec - BBD_STAGES as f64 / (2.0 * clk)).abs() < 1e-12);
        assert!((MIN_DELAY_SEC..=MAX_DELAY_SEC).contains(&want_sec));

        let mut core = Dm2Core::new(
            Dm2Knobs {
                repeat_rate: rate,
                echo: 1.0,
                intensity: 0.0,
            },
            FS,
        );
        // 400Hz の 5ms バーストを入れてエコーの到着時刻を測る
        let total = ((want_sec + 0.05) * FS) as usize;
        let burst_len = (0.005 * FS) as usize;
        let mut y = Vec::with_capacity(total);
        for t in 0..total {
            let u = if t < burst_len {
                0.2 * (2.0 * PI * 400.0 * t as f64 / FS).sin()
            } else {
                0.0
            };
            y.push(core.step_wet_only(u));
        }
        // ピーク付近の時刻（フィルタの群遅延 0.4ms 程度を許す）
        let skip = (0.010 * FS) as usize;
        let peak_idx = (skip..total)
            .max_by(|a, b| y[*a].abs().total_cmp(&y[*b].abs()))
            .unwrap();
        let measured_sec = (peak_idx as f64 - 0.0025 * FS) / FS;
        let err_ms = (measured_sec - want_sec).abs() * 1000.0;
        eprintln!(
            "rate={rate}: 設計 {want_sec:.3}s (clk={clk:.0}Hz), 実測 {measured_sec:.3}s (差 {err_ms:.2}ms)"
        );
        assert!(err_ms < 3.0, "遅延時間が合わない: {err_ms:.2}ms");
    }
}

#[test]
fn bbd_repeats_decay_and_darken_each_pass() {
    let mut core = Dm2Core::new(
        Dm2Knobs {
            repeat_rate: 0.9, // 約 48ms 遅延（複数回分を短時間で比べる）
            echo: 1.0,
            intensity: 0.45,
        },
        FS,
    );
    let (delay_sec, _) = delay_and_clock(0.9);
    // 250Hz（低域）と 3400Hz（高域）を含む短いバースト（25ms）
    let burst_len = (0.025 * FS) as usize;
    let total = ((delay_sec * 4.5) * FS) as usize;
    let mut wet = Vec::with_capacity(total);
    for t in 0..total {
        let u = if t < burst_len {
            let env = (PI * t as f64 / burst_len as f64).sin();
            env * 0.15
                * ((2.0 * PI * 250.0 * t as f64 / FS).sin()
                    + (2.0 * PI * 3400.0 * t as f64 / FS).sin())
        } else {
            0.0
        };
        wet.push(core.step_wet_only(u));
    }

    let mut lo_amps = vec![];
    let mut hf_ratios = vec![];
    for rep in 1..=3 {
        let start = ((rep as f64 * delay_sec) * FS) as usize;
        let end = (start + burst_len).min(total);
        let seg = &wet[start..end];
        let lo = tone_amplitude(seg, 250.0, FS);
        let hi = tone_amplitude(seg, 3400.0, FS);
        lo_amps.push(lo);
        hf_ratios.push(hi / lo);
        eprintln!(
            "repeat {rep}: 250Hz={lo:.4} 3400Hz={hi:.4} ratio={:.3}",
            hi / lo
        );
    }
    assert!(
        lo_amps[0] > lo_amps[1] && lo_amps[1] > lo_amps[2],
        "繰り返しが減衰していない: {lo_amps:?}"
    );
    assert!(
        hf_ratios[0] > hf_ratios[1] && hf_ratios[1] > hf_ratios[2],
        "繰り返すほど高域が落ちていない: {hf_ratios:?}"
    );
}

#[test]
fn longer_delay_increases_hf_loss_and_aliasing() {
    // 1) クロックが低い長い遅延ほど BBD ゼロ次ホールドで高域（2.5kHz）が余分に落ちる
    let measure_gain = |rate: f64, f: f64| {
        let mut core = Dm2Core::new(
            Dm2Knobs {
                repeat_rate: rate,
                echo: 1.0,
                intensity: 0.0,
            },
            FS,
        );
        let n = (0.6 * FS) as usize;
        let skip = (0.4 * FS) as usize;
        let mut y = Vec::with_capacity(n);
        for t in 0..n {
            y.push(core.step_wet_only(0.1 * (2.0 * PI * f * t as f64 / FS).sin()));
        }
        tone_amplitude(&y[skip..], f, FS)
    };
    let g_short = measure_gain(1.0, 2500.0);
    let g_long = measure_gain(0.0, 2500.0);
    eprintln!("2500Hz gain: short(20ms, 102.4kHz)={g_short:.5}, long(300ms, 6.83kHz)={g_long:.5}");
    assert!(
        g_long < g_short * 0.9,
        "長い遅延で高域が余分に落ちていない（short={g_short:.5}, long={g_long:.5}）"
    );

    // 2) 長い遅延（f_clk = 6827Hz）では、4.2kHz 入力の折り返し成分（6827 - 4200 = 2627Hz）が
    //    短い遅延（f_clk = 102.4kHz）より多く現れる
    let measure_alias = |rate: f64| {
        let mut core = Dm2Core::new(
            Dm2Knobs {
                repeat_rate: rate,
                echo: 1.0,
                intensity: 0.0,
            },
            FS,
        );
        let n = (0.7 * FS) as usize;
        let skip = (0.4 * FS) as usize;
        let f_in = 4200.0;
        let f_alias = 6_826.666_666_7 - f_in;
        let mut y = Vec::with_capacity(n);
        for t in 0..n {
            y.push(core.step_wet_only(0.2 * (2.0 * PI * f_in * t as f64 / FS).sin()));
        }
        tone_amplitude(&y[skip..], f_alias, FS)
    };
    let a_short = measure_alias(1.0);
    let a_long = measure_alias(0.0);
    eprintln!("aliasing @ 2627Hz: short={a_short:.6}, long={a_long:.6}");
    assert!(
        a_long > a_short * 3.0,
        "長い遅延で折り返しが増えていない（short={a_short:.6}, long={a_long:.6}）"
    );
}

#[test]
fn sweeping_repeat_rate_shifts_pitch() {
    // 440Hz を入れつつ REPEAT RATE を 0.0 -> 1.0 へ上げるとクロックが上がり、出力周波数が高くなる
    let mut core = Dm2Core::new(
        Dm2Knobs {
            repeat_rate: 0.0,
            echo: 1.0,
            intensity: 0.0,
        },
        FS,
    );
    let f_in = 440.0;
    let fill = (0.35 * FS) as usize;
    for t in 0..fill {
        core.step_wet_only(0.15 * (2.0 * PI * f_in * t as f64 / FS).sin());
    }
    let sweep = (0.10 * FS) as usize;
    let mut y = Vec::with_capacity(sweep);
    for s in 0..sweep {
        let r = s as f64 / sweep as f64;
        core.set_knobs(Dm2Knobs {
            repeat_rate: r,
            echo: 1.0,
            intensity: 0.0,
        });
        let t = fill + s;
        y.push(core.step_wet_only(0.15 * (2.0 * PI * f_in * t as f64 / FS).sin()));
    }
    let zc = y.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
    let avg_freq = zc as f64 / 0.10;
    eprintln!("sweep repeat_rate 0->1: 入力 440Hz -> 出力平均 {avg_freq:.1}Hz");
    assert!(
        avg_freq > 550.0,
        "CLOCK 上昇でピッチが上がっていない: {avg_freq:.1}Hz"
    );
}

#[test]
fn bbd_saturates_smoothly_on_large_input() {
    let measure_thd = |amp: f64| {
        let mut core = Dm2Core::new(
            Dm2Knobs {
                repeat_rate: 1.0,
                echo: 1.0,
                intensity: 0.0,
            },
            FS,
        );
        let f = 400.0;
        let n = (0.2 * FS) as usize;
        let skip = (0.1 * FS) as usize;
        let mut y = Vec::with_capacity(n);
        for t in 0..n {
            y.push(core.step_wet_only(amp * (2.0 * PI * f * t as f64 / FS).sin()));
        }
        let seg = &y[skip..];
        let h1 = tone_amplitude(seg, f, FS);
        let h3 = tone_amplitude(seg, f * 3.0, FS);
        (h1, h3 / h1)
    };
    let (h1_small, thd_small) = measure_thd(0.1);
    let (h1_large, thd_large) = measure_thd(4.0);
    eprintln!(
        "small(0.1V): h1={h1_small:.4}, h3/h1={thd_small:.5}; large(4.0V): h1={h1_large:.4}, h3/h1={thd_large:.5}"
    );
    assert!(thd_large > thd_small * 2.5, "大入力で飽和していない");
    assert!(h1_large / h1_small < 30.0, "大入力が線形に増えすぎている");
}
