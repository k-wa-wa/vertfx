//! BD-2 のモデルが、つまみや改造に対して回路として筋の通った動きをするかを数値で確かめる。

use std::f64::consts::PI;

use vertfx::offline::chain::{Chain, ChainError};
use vertfx::offline::params::{self, SharedParams};
use vertfx::realtime::MAX_BLOCK;
use vertfx_dsp::core::BASE_RATE;

const FS: f64 = BASE_RATE as f64;

/// 指定したパラメータでチェーンに通す（アンプ OFF・キャビ OFF・マスター 0dB）
fn run(input: &[f32], sets: &[(&str, f64)]) -> Vec<f32> {
    let params = SharedParams::new();
    params.set(params::find("amp_type").unwrap(), 0.0);
    params.set(params::find("cab").unwrap(), 0.0);
    params.set(params::find("master_db").unwrap(), 0.0);
    for (id, v) in sets {
        let i = params::find(id).unwrap_or_else(|| panic!("param {id}"));
        params.set(i, *v);
    }
    let mut chain = Chain::new(MAX_BLOCK, &[], &[]);
    chain.apply_params(&params).unwrap();
    // パラメータのなめらか化が落ち着くまで無音を流す
    let silence = vec![0f32; MAX_BLOCK];
    let mut sink = vec![0f32; MAX_BLOCK];
    for _ in 0..200 {
        chain.process(&silence, &mut sink);
    }
    let mut out = vec![0f32; input.len()];
    for (i, o) in input.chunks(MAX_BLOCK).zip(out.chunks_mut(MAX_BLOCK)) {
        chain.process(i, o);
    }
    out
}

fn sine(freq: f64, amp: f64, secs: f64) -> Vec<f32> {
    (0..(secs * FS) as usize)
        .map(|i| (amp * (2.0 * PI * freq * i as f64 / FS).sin()) as f32)
        .collect()
}

/// 周波数 f の成分の振幅（Goertzel、ハン窓）
fn amplitude(x: &[f32], f: f64) -> f64 {
    let n = x.len();
    let w = 2.0 * PI * f / FS;
    let (mut re, mut im, mut wsum) = (0.0, 0.0, 0.0);
    for (i, v) in x.iter().enumerate() {
        let win = 0.5 - 0.5 * (2.0 * PI * i as f64 / (n - 1) as f64).cos();
        re += *v as f64 * win * (w * i as f64).cos();
        im -= *v as f64 * win * (w * i as f64).sin();
        wsum += win;
    }
    2.0 * (re * re + im * im).sqrt() / wsum
}

/// 後半 1 秒で測る全高調波歪み率
fn thd(y: &[f32], f0: f64) -> f64 {
    let seg = &y[y.len() - FS as usize..];
    let fund = amplitude(seg, f0);
    let harm: f64 = (2..=8).map(|k| amplitude(seg, f0 * k as f64).powi(2)).sum();
    harm.sqrt() / fund
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

fn db(x: f64) -> f64 {
    20.0 * x.log10()
}

#[test]
fn silence_stays_silent() {
    let out = run(&vec![0.0; 3 * BASE_RATE as usize], &[("gain", 1.0)]);
    assert!(out.iter().all(|v| v.is_finite()));
    let peak = out.iter().fold(0f32, |a, v| a.max(v.abs()));
    let mean = out.iter().map(|v| *v as f64).sum::<f64>() / out.len() as f64;
    assert!(peak < 1e-4, "peak={peak}");
    assert!(mean.abs() < 1e-6, "mean={mean}");
}

#[test]
fn gain_raises_level_and_distortion() {
    let x = sine(220.0, 0.1, 2.0);
    let results: Vec<(f64, f64)> = [0.0, 0.5, 1.0]
        .iter()
        .map(|g| {
            let y = run(&x, &[("gain", *g)]);
            (rms(&y[BASE_RATE as usize..]), thd(&y, 220.0))
        })
        .collect();
    for w in results.windows(2) {
        assert!(w[1].0 > w[0].0, "level must rise with gain: {results:?}");
        assert!(w[1].1 > w[0].1, "THD must rise with gain: {results:?}");
    }
    assert!(
        results[2].1 > 0.2,
        "full gain should be clearly distorted: {results:?}"
    );
}

#[test]
fn second_harmonic_dominates_at_moderate_drive() {
    // BD-2 は 2 次の偶数次が主になる（非対称なディスクリートオペアンプのため）
    let y = run(&sine(220.0, 0.1, 2.0), &[("gain", 0.5)]);
    let seg = &y[y.len() - BASE_RATE as usize..];
    let h2 = amplitude(seg, 440.0);
    let h3 = amplitude(seg, 660.0);
    assert!(h2 > h3, "h2={h2} h3={h3}");
}

#[test]
fn bigger_tone_cap_passes_more_lows() {
    // C15 は LEVEL ポットの負荷とでハイパスを作る。大きくすると低域が通る（Phat Mod の狙い）
    let x = sine(100.0, 0.002, 1.5);
    let level = |cap: f64| {
        let y = run(&x, &[("gain", 0.3), ("tone", 1.0), ("tone_cap_nf", cap)]);
        db(amplitude(&y[BASE_RATE as usize / 2..], 100.0))
    };
    let stock = level(18.0);
    let phat = level(100.0);
    assert!(phat - stock > 3.0, "stock={stock:.1}dB phat={phat:.1}dB");
}

#[test]
fn tone_knob_controls_treble() {
    let x = sine(4000.0, 0.002, 1.5);
    let level = |t: f64| {
        let y = run(&x, &[("gain", 0.3), ("tone", t)]);
        db(amplitude(&y[BASE_RATE as usize / 2..], 4000.0))
    };
    let dark = level(0.0);
    let bright = level(1.0);
    assert!(
        bright - dark > 10.0,
        "dark={dark:.1}dB bright={bright:.1}dB"
    );
}

#[test]
fn diode_type_changes_clipping() {
    let x = sine(220.0, 0.3, 2.0);
    let si = run(
        &x,
        &[("gain", 0.3), ("diode_is", 2.52e-9), ("diode_n", 1.752)],
    );
    let ge = run(&x, &[("gain", 0.3), ("diode_is", 1.4e-7), ("diode_n", 1.3)]);
    let led = run(&x, &[("gain", 0.3), ("diode_is", 5e-18), ("diode_n", 2.0)]);
    let (r_si, r_ge, r_led) = (rms(&si), rms(&ge), rms(&led));
    // しきい電圧が低いほど早く・低い電圧で頭打ちになる
    assert!(
        r_ge < r_si && r_si < r_led,
        "ge={r_ge} si={r_si} led={r_led}"
    );
}

#[test]
fn jfet_parameters_change_output() {
    let x = sine(220.0, 0.1, 2.0);
    let a = run(&x, &[("gain", 0.7), ("jfet_idss", 0.6), ("jfet_vp", 0.8)]);
    let b = run(&x, &[("gain", 0.7), ("jfet_idss", 4.0), ("jfet_vp", 0.8)]);
    let (ta, tb) = (thd(&a, 220.0), thd(&b, 220.0));
    assert!((ta - tb).abs() > 0.005, "thd J201={ta} 2SK184={tb}");
}

#[test]
fn bypass_passes_the_dry_signal() {
    let x = sine(440.0, 0.25, 1.0);
    let y = run(&x, &[("bypass", 1.0)]);
    let err = x
        .iter()
        .zip(&y)
        .skip(1000)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(err < 1e-4, "err={err}");
}

#[test]
fn extreme_settings_stay_finite_and_bounded() {
    let x = sine(110.0, 3.0, 1.0);
    let y = run(
        &x,
        &[
            ("gain", 1.0),
            ("diode_is", 1e-20),
            ("diode_n", 4.0),
            ("jfet_idss", 10.0),
            ("jfet_vp", 0.2),
            ("input_db", 18.0),
        ],
    );
    assert!(y.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
}

fn fixture_nam(name: &str) -> vertfx_dsp::nam::NamModel {
    let path = format!(
        "{}/tests/fixtures/nam/{name}.nam",
        env!("CARGO_MANIFEST_DIR")
    );
    vertfx::assets::nam::load_nam(std::path::Path::new(&path), MAX_BLOCK).unwrap()
}

/// NAM を選ぶと音が変わり、OFF・NAM の切り替えで音が跳ねない
#[test]
fn amp_type_switches_smoothly() {
    let nams = [fixture_nam("wavenet_a1_standard"), fixture_nam("lstm")];
    let params = SharedParams::new();
    params.set(params::find("cab").unwrap(), 0.0);
    params.set(params::find("bypass").unwrap(), 1.0);
    let mut chain = Chain::new(MAX_BLOCK, &[], &nams);
    chain.apply_params(&params).unwrap();
    // 切り替えの時刻が波の 0 点に重ならないよう、半端な周波数にする
    let x = sine(101.3, 0.3, 2.0);
    let mut y = vec![0f32; x.len()];
    let block = 256;
    let amp = params::find("amp_type").unwrap();
    // 0.4 秒ごとに OFF → NAM 1 → NAM 2 → OFF → NAM 1
    let plan = [0.0, 1.0, 2.0, 0.0, 1.0];
    for (k, (xi, yi)) in x.chunks(block).zip(y.chunks_mut(block)).enumerate() {
        let t = k * block;
        params.set(amp, plan[(t / 19200).min(plan.len() - 1)]);
        chain.apply_params(&params).unwrap();
        chain.process(xi, yi);
    }
    assert!(y.iter().all(|v| v.is_finite()));
    // OFF（バイパスの素通し）と NAM の区間で音が違う
    let off = &y[9600..19200];
    let nam = &y[19200 + 9600..38400];
    let diff = off
        .iter()
        .zip(nam)
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(diff > 0.01, "NAM を選んでも音が変わらない（差 {diff}）");
    assert!(rms(nam) > 1e-3, "NAM の出力が無音");
    // 切り替えの最中に、1 サンプルの差が前後の落ち着いた区間より大きく跳ねない
    for edge in [19200usize, 38400, 57600, 76800] {
        let jump = (edge - 4..edge + 600)
            .map(|i| (y[i + 1] - y[i]).abs())
            .fold(0f32, f32::max);
        // 切り替えの前と、クロスフェードが済んだ後の落ち着いた区間の大きい方を基準にする
        let steady = (edge - 4000..edge - 100)
            .chain(edge + 1000..edge + 5000)
            .map(|i| (y[i + 1] - y[i]).abs())
            .fold(0f32, f32::max)
            .max(0.02);
        assert!(
            jump < 3.0 * steady,
            "{edge} での切り替えで音が跳ねた（{jump} > 3 × {steady}）"
        );
    }
}

/// 同梱の NAM モデルがすべて読み込めて、サンプル音源を通した出力が有限で無音でない
#[test]
fn bundled_nams_load_and_render() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut nams =
        vertfx::assets::load_bundled_nams(&root.join("resources/nams/bundled"), MAX_BLOCK).unwrap();
    assert!(!nams.is_empty(), "同梱の NAM モデルが 1 本も無い");
    let sample = vertfx::assets::wav::load(&root.join("resources/samples/riff1.wav")).unwrap();
    for m in &mut nams {
        let mut y = vec![0f32; sample.frames.len()];
        for (xi, yi) in sample.frames.chunks(MAX_BLOCK).zip(y.chunks_mut(MAX_BLOCK)) {
            m.process(xi, yi);
        }
        assert!(
            y.iter().all(|v| v.is_finite()),
            "{}: 出力に非有限値がある",
            m.name
        );
        let r = rms(&y);
        assert!(r > 1e-4, "{}: 出力が無音に近い（rms={r}）", m.name);
    }
}

/// 同梱の NAM を箱として作り、つまみ（番号と値）を動かしながら音を通す
fn bundled_nam_node(name: &str) -> Box<dyn vertfx::nodes::NodeDsp> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let res = vertfx::nodes::Resources {
        nams: vertfx::assets::load_bundled_nams(&root.join("resources/nams/bundled"), MAX_BLOCK)
            .unwrap(),
        irs: vec![],
        nam_packs: vec![],
    };
    let kind = format!("nam:{name}");
    let specs = res.params_of(&kind).unwrap();
    let mut node = res.create(&kind, MAX_BLOCK).unwrap();
    assert_eq!(
        (specs[CHANNEL].id, specs[CHANNEL].default),
        ("channel", 0.0)
    );
    for (i, s) in specs.iter().enumerate() {
        node.set_param(i, s.default);
    }
    node
}

fn run_node(node: &mut dyn vertfx::nodes::NodeDsp, x: &[f32]) -> Vec<f32> {
    let x: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    let mut y = vec![0f64; x.len()];
    for (xi, yi) in x.chunks(MAX_BLOCK).zip(y.chunks_mut(MAX_BLOCK)) {
        node.process(xi, yi);
    }
    y.iter().map(|v| *v as f32).collect()
}

const CHANNEL: usize = 2;
const CHANNEL_NAMS: [&str; 2] = ["fender-deluxe-reverb", "marshall-jcm800"];

/// CLEAN は強く弾いた大きさ（ピーク 0.5V）でもほとんど歪まず、LEAD は歪む。小さめの音での音量は近い
#[test]
fn nam_clean_channel_is_clean() {
    for name in CHANNEL_NAMS {
        let measure = |channel: f64| {
            let mut node = bundled_nam_node(name);
            node.set_param(CHANNEL, channel);
            let y = run_node(node.as_mut(), &sine(330.0, 0.5, 1.0));
            let y = &y[24000..];
            let fund = amplitude(y, 330.0);
            let harm = (2..=30)
                .map(|k| amplitude(y, 330.0 * k as f64).powi(2))
                .sum::<f64>()
                .sqrt();
            let mut node = bundled_nam_node(name);
            node.set_param(CHANNEL, channel);
            let probe = vertfx_dsp::nam::probe_signal(FS);
            let x: Vec<f32> = probe.iter().map(|v| *v as f32).collect();
            (harm / fund, db(rms(&run_node(node.as_mut(), &x)) / rms(&x)))
        };
        let (clean, clean_db) = measure(0.0);
        let (lead, lead_db) = measure(1.0);
        println!(
            "{name}: 歪み率 CLEAN {clean:.3} LEAD {lead:.3}、音量 {clean_db:.2} / {lead_db:.2} dB"
        );
        assert!(clean < 0.04, "{name}: CLEAN の歪み率 {clean:.3}");
        assert!(lead > 0.2, "{name}: LEAD の歪み率 {lead:.3}");
        // 音量をそろえる倍率が上下限（±30dB）で止まると、ここがずれる
        assert!(
            clean_db.abs() < 0.3 && lead_db.abs() < 0.3,
            "{name}: 音量がそろっていない"
        );
    }
}

/// 弾いている途中でチャンネルを替えても、大きな音が飛び出さない
#[test]
fn nam_channel_switch_does_not_burst() {
    for name in CHANNEL_NAMS {
        let mut node = bundled_nam_node(name);
        let x = sine(110.0, 0.3, 0.5);
        let peak = |y: &[f32]| y.iter().fold(0f32, |m, v| m.max(v.abs()));
        node.set_param(CHANNEL, 1.0);
        let lead = run_node(node.as_mut(), &x);
        node.set_param(CHANNEL, 0.0);
        let to_clean = run_node(node.as_mut(), &x);
        node.set_param(CHANNEL, 1.0);
        let to_lead = run_node(node.as_mut(), &x);
        // 後ろの半分は落ち着いている
        let steady = peak(&lead[12000..]).max(peak(&to_clean[12000..]));
        for (dir, y) in [("CLEAN", &to_clean), ("LEAD", &to_lead)] {
            let p = peak(&y[..12000]);
            assert!(
                p < 1.6 * steady,
                "{name}: {dir} への切り替えで {p}（普段は {steady}）"
            );
        }
    }
}

/// IR が 1 つも無いのにキャビネットが ON ならエラーになり、OFF なら通る
#[test]
fn cab_on_without_ir_returns_error() {
    let params = SharedParams::new();
    let mut chain = Chain::new(MAX_BLOCK, &[], &[]);
    assert_eq!(chain.apply_params(&params), Err(ChainError::NoIr));

    params.set(params::find("cab").unwrap(), 0.0);
    assert_eq!(chain.apply_params(&params), Ok(()));
    let mut out = vec![0f32; MAX_BLOCK];
    chain.process(&vec![0f32; MAX_BLOCK], &mut out);
    assert!(out.iter().all(|v| v.is_finite()));

    // 途中でキャビネットを ON にしてもエラーになる
    params.set(params::find("cab").unwrap(), 1.0);
    assert_eq!(chain.apply_params(&params), Err(ChainError::NoIr));
}

/// 0 始まりの `cab_type` がそれぞれの IR を選び、`cab=0` で素通し、範囲外はエラーになる
#[test]
fn cab_type_selects_matching_ir_and_rejects_out_of_range() {
    use std::sync::Arc;
    use vertfx_dsp::core::convolver::Ir;

    // 低域を通す移動平均 IR と、高域を通す 1 階差分 IR
    let lp = Arc::new(Ir::from_samples("lp", &[1.0; 8], FS).unwrap());
    let hp = Arc::new(Ir::from_samples("hp", &[1.0, -1.0], FS).unwrap());
    let irs = [lp, hp];

    let x_lo = sine(250.0, 0.2, 0.5);
    let x_hi = sine(3500.0, 0.2, 0.5);
    let run_with = |input: &[f32], cab: f64, cab_type: f64| {
        let params = SharedParams::new();
        params.set(params::find("bypass").unwrap(), 1.0);
        params.set(params::find("amp_type").unwrap(), 0.0);
        params.set(params::find("master_db").unwrap(), 0.0);
        params.set(params::find("cab").unwrap(), cab);
        params.set(params::find("cab_type").unwrap(), cab_type);
        let mut chain = Chain::new(MAX_BLOCK, &irs, &[]);
        chain.apply_params(&params).unwrap();
        let mut out = vec![0f32; input.len()];
        for (i, o) in input.chunks(MAX_BLOCK).zip(out.chunks_mut(MAX_BLOCK)) {
            chain.process(i, o);
        }
        out
    };

    // cab_type=0 は 1 本目（ローパス）、cab_type=1 は 2 本目（ハイパス）
    let lp_lo = rms(&run_with(&x_lo, 1.0, 0.0)[4096..]);
    let lp_hi = rms(&run_with(&x_hi, 1.0, 0.0)[4096..]);
    assert!(lp_lo > lp_hi * 1.5, "lp_lo={lp_lo} lp_hi={lp_hi}");

    let hp_lo = rms(&run_with(&x_lo, 1.0, 1.0)[4096..]);
    let hp_hi = rms(&run_with(&x_hi, 1.0, 1.0)[4096..]);
    assert!(hp_hi > hp_lo * 5.0, "hp_lo={hp_lo} hp_hi={hp_hi}");

    // cab=0 は素通し（クロスフェード後は IR の遅延も乗らず入力と一致する）
    let dry = run_with(&x_lo, 0.0, 0.0);
    let max_err = x_lo[4096..]
        .iter()
        .zip(&dry[4096..])
        .map(|(a, b)| (a - b).abs())
        .fold(0f32, f32::max);
    assert!(max_err < 1e-5, "max_err={max_err}");

    // 範囲外の cab_type は cab=1 でエラー、cab=0 なら通る
    let params = SharedParams::new();
    params.set(params::find("cab").unwrap(), 1.0);
    params.set(params::find("cab_type").unwrap(), 2.0);
    let mut chain = Chain::new(MAX_BLOCK, &irs, &[]);
    assert_eq!(
        chain.apply_params(&params),
        Err(ChainError::CabTypeOutOfRange { index: 2, count: 2 })
    );
    params.set(params::find("cab_type").unwrap(), 40.0);
    assert_eq!(
        chain.apply_params(&params),
        Err(ChainError::CabTypeOutOfRange {
            index: 40,
            count: 2
        })
    );
    params.set(params::find("cab").unwrap(), 0.0);
    assert_eq!(chain.apply_params(&params), Ok(()));
}

/// 範囲外の `amp_type` は黙って OFF や別アンプに読み替えずエラーにする
#[test]
fn amp_type_rejects_out_of_range() {
    let amp = params::find("amp_type").unwrap();
    let cab = params::find("cab").unwrap();

    // NAM が無いときは 0 だけ通る
    let params = SharedParams::new();
    params.set(cab, 0.0);
    let mut chain = Chain::new(MAX_BLOCK, &[], &[]);
    assert_eq!(chain.apply_params(&params), Ok(()));
    params.set(amp, 1.0);
    assert_eq!(
        chain.apply_params(&params),
        Err(ChainError::AmpTypeOutOfRange { index: 1, count: 0 })
    );
    params.set(amp, 40.0);
    assert_eq!(
        chain.apply_params(&params),
        Err(ChainError::AmpTypeOutOfRange {
            index: 40,
            count: 0
        })
    );

    // NAM が 2 本あるときは 0..=2 が通り、3 以上はエラーになる
    let nams = [fixture_nam("wavenet_a1_standard"), fixture_nam("lstm")];
    let params = SharedParams::new();
    params.set(cab, 0.0);
    let mut chain = Chain::new(MAX_BLOCK, &[], &nams);
    for v in [0.0, 1.0, 2.0] {
        params.set(amp, v);
        assert_eq!(chain.apply_params(&params), Ok(()));
    }
    params.set(amp, 3.0);
    assert_eq!(
        chain.apply_params(&params),
        Err(ChainError::AmpTypeOutOfRange { index: 3, count: 2 })
    );
    // エラー時に他パラメータが部分反映されない
    let bypass = params::find("bypass").unwrap();
    params.set(bypass, 1.0);
    assert_eq!(
        chain.apply_params(&params),
        Err(ChainError::AmpTypeOutOfRange { index: 3, count: 2 })
    );
    params.set(amp, 0.0);
    assert_eq!(chain.apply_params(&params), Ok(()));
}
