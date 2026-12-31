//! DK ソルバーを使う歪み系ペダルが、強い入力の一撃の後で壊れた状態に残らず
//! 無音で正常へ戻ることを確かめる回帰テスト。

use std::f64::consts::PI;

use vertfx_dsp::circuits::bigmuff::{BigMuff, BigMuffKnobs, BigMuffMods, V1_TRIANGLE};
use vertfx_dsp::circuits::dumbloid::{Dumbloid, DumbloidKnobs};
use vertfx_dsp::circuits::janray::{JanRay, JanRayKnobs};
use vertfx_dsp::circuits::monica::{Monica, MonicaKnobs};
use vertfx_dsp::circuits::octavia::{Octavia, OctaviaKnobs};
use vertfx_dsp::circuits::stella::{STELLA_FACTOR, Stella, StellaCore, StellaKnobs};
use vertfx_dsp::circuits::ts808::{Ts808, Ts808Knobs};
use vertfx_dsp::circuits::xotic::{XoticKnobs, XoticPedal, XoticVariant};
use vertfx_dsp::circuits::zendrive::{Zendrive, ZendriveKnobs};

const FS: f64 = 48000.0;
const AMPS: [f64; 5] = [0.1, 0.25, 0.5, 1.0, 2.0];
const FREQS: [f64; 4] = [196.0, 440.0, 1500.0, 4000.0];
const BURST_SAMPLES: usize = 4800; // 0.1 秒
const SILENCE_SAMPLES: usize = 24000; // 0.5 秒
const TAIL_CHECK_START: usize = 4800; // 無音になって 0.1 秒後から検査する

fn run_burst<F>(block: usize, amp: f64, freq: f64, mut process: F) -> (u64, u64, f64, f64)
where
    F: FnMut(&[f64], &mut [f64]) -> u64,
{
    let total = BURST_SAMPLES + SILENCE_SAMPLES;
    let mut input = vec![0.0; total];
    for (t, s) in input[..BURST_SAMPLES].iter_mut().enumerate() {
        *s = amp * (2.0 * PI * freq * t as f64 / FS).sin();
    }
    let mut out = vec![0.0; total];
    let mut f_burst = 0;
    let mut f_tail_start = 0;
    let mut f_end = 0;
    let mut pos = 0;
    while pos < total {
        let end = (pos + block).min(total);
        f_end = process(&input[pos..end], &mut out[pos..end]);
        if pos < BURST_SAMPLES && end >= BURST_SAMPLES {
            f_burst = f_end;
        }
        if pos < BURST_SAMPLES + TAIL_CHECK_START && end >= BURST_SAMPLES + TAIL_CHECK_START {
            f_tail_start = f_end;
        }
        pos = end;
    }
    let max_abs = |slice: &[f64]| {
        slice.iter().fold(0.0f64, |m, v| {
            if v.is_finite() {
                m.max(v.abs())
            } else {
                f64::INFINITY
            }
        })
    };
    (
        f_burst,
        f_end - f_tail_start,
        max_abs(&out),
        max_abs(&out[BURST_SAMPLES + TAIL_CHECK_START..]),
    )
}

#[test]
fn stella_recovers_after_strong_burst() {
    let mut problems = Vec::new();
    for block in [32usize, 128] {
        for (label, knobs) in [
            ("def", StellaKnobs::default()),
            (
                "gain_treble_max",
                StellaKnobs {
                    volume: 0.35,
                    gain: 1.0,
                    treble: 1.0,
                    bass: 0.5,
                },
            ),
        ] {
            for &amp in &AMPS {
                for &freq in &FREQS {
                    let mut st = Stella::new(FS, block);
                    st.set_knobs(knobs);
                    st.jump_to_target();
                    let (bf, tf, overall_peak, tail_peak) = run_burst(block, amp, freq, |i, o| {
                        st.process(i, o);
                        st.newton_failures()
                    });
                    if tf > 0 || !overall_peak.is_finite() || tail_peak > 0.05 {
                        problems.push(format!(
                            "stella {label} blk={block} amp={amp} freq={freq}: burst_f={bf} tail_f={tf} peak={overall_peak:.4} tail_peak={tail_peak:.4}"
                        ));
                    }
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn stella_core_recovers_even_with_tiny_eval_budget() {
    // 評価回数の上限を小さくしても、状態保護（失敗したサンプルで状態 x を進めない）により
    // 壊れたまま残らず回復できることを、上限の変更とは独立に確かめる。
    // （連続失敗・非有限値からの自動復帰の発火自体は stella_auto_recovers_after_fault_input と
    // dk.rs の単体テストで確かめる）
    let fs_hi = FS * STELLA_FACTOR as f64;
    let blk = 32 * STELLA_FACTOR;
    let burst = 4800 * STELLA_FACTOR; // 0.1 秒
    let silence = 24000 * STELLA_FACTOR; // 0.5 秒
    let tail_start = burst + 4800 * STELLA_FACTOR; // 無音になって 0.1 秒後

    for (label, knobs) in [
        ("def", StellaKnobs::default()),
        (
            "gain_treble_max",
            StellaKnobs {
                volume: 0.35,
                gain: 1.0,
                treble: 1.0,
                bass: 0.5,
            },
        ),
    ] {
        // 1) 一撃中も無音中も上限を小さくしたままでも回復すること
        let mut core = StellaCore::new(knobs, fs_hi);
        let mut f_burst = 0u64;
        let mut f_tail_start = 0u64;
        let mut overall_peak = 0.0f64;
        let mut tail_peak = 0.0f64;
        let mut max_step_diff_after_burst = 0.0f64;
        let mut prev_y = 0.0f64;
        let mut pos = 0;
        while pos < burst + silence {
            let end = (pos + blk).min(burst + silence);
            core.set_eval_budget(6 * (end - pos) as u64);
            for t in pos..end {
                let u = if t < burst {
                    1.0 * (2.0 * PI * 4000.0 * t as f64 / fs_hi).sin()
                } else {
                    0.0
                };
                let y = core.step(u);
                assert!(y.is_finite(), "stella_core {label}: 非有限の出力が出た");
                overall_peak = overall_peak.max(y.abs());
                if t >= burst {
                    max_step_diff_after_burst = max_step_diff_after_burst.max((y - prev_y).abs());
                }
                if t >= tail_start {
                    tail_peak = tail_peak.max(y.abs());
                }
                prev_y = y;
            }
            if pos < burst && end >= burst {
                f_burst = core.newton_failures();
            }
            if pos < tail_start && end >= tail_start {
                f_tail_start = core.newton_failures();
            }
            pos = end;
        }
        let tail_failures = core.newton_failures() - f_tail_start;
        // 小さい上限によって一撃中に実際に失敗が起きたことを前提として確かめる
        assert!(
            f_burst > 0,
            "stella_core {label}: 小さい上限で失敗が再現できていない"
        );
        assert_eq!(
            tail_failures, 0,
            "stella_core {label}: 無音に戻しても失敗が止まらない ({tail_failures})"
        );
        assert!(
            tail_peak < 0.05,
            "stella_core {label}: 無音に戻しても出力が下がらない ({tail_peak:.4})"
        );
        // 復帰や破綻で極端な大音量やクリックが出ていないこと
        assert!(
            overall_peak < 10.0,
            "stella_core {label}: 出力が異常に大きい ({overall_peak:.4}V)"
        );
        assert!(
            max_step_diff_after_burst < 1.0,
            "stella_core {label}: 復帰時に大きな段差が出た ({max_step_diff_after_burst:.4}V/sample)"
        );
    }
}

#[test]
fn stella_recovers_while_continuing_to_play() {
    // 一撃の後に無音ではなく中程度の演奏（振幅 0.3、196Hz）を続けても、
    // 短時間（100ms 後）および定常（最後の 0.2 秒）で失敗が収まり正しい音量へ戻ることを確かめる。
    let play_samples = 48000usize; // 1.0 秒
    let early_start = BURST_SAMPLES + 4800; // 一撃の 100ms 後
    let early_end = BURST_SAMPLES + 14400; // 一撃の 300ms 後（200ms 区間）
    let check_start = BURST_SAMPLES + (play_samples - 9600); // 最後の 0.2 秒
    let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();
    let mut problems = Vec::new();
    for block in [32usize, 128] {
        for (label, knobs) in [
            ("def", StellaKnobs::default()),
            (
                "gain_treble_max",
                StellaKnobs {
                    volume: 0.35,
                    gain: 1.0,
                    treble: 1.0,
                    bass: 0.5,
                },
            ),
        ] {
            // 参照: 一撃なしの中程度演奏だけを与えたときの定常 RMS
            let mut ref_st = Stella::new(FS, block);
            ref_st.set_knobs(knobs);
            ref_st.jump_to_target();
            let play: Vec<f64> = (0..play_samples)
                .map(|t| 0.3 * (2.0 * PI * 196.0 * t as f64 / FS).sin())
                .collect();
            let mut ref_out = vec![0.0; play_samples];
            let mut f_ref_early_start = 0;
            let mut f_ref_early_end = 0;
            let mut f_ref_start = 0;
            let mut pos = 0;
            while pos < play_samples {
                let end = (pos + block).min(play_samples);
                ref_st.process(&play[pos..end], &mut ref_out[pos..end]);
                if pos < 4800 && end >= 4800 {
                    f_ref_early_start = ref_st.newton_failures();
                }
                if pos < 14400 && end >= 14400 {
                    f_ref_early_end = ref_st.newton_failures();
                }
                if pos < play_samples - 9600 && end >= play_samples - 9600 {
                    f_ref_start = ref_st.newton_failures();
                }
                pos = end;
            }
            let ref_early_rms = rms(&ref_out[4800..14400]);
            let ref_early_f = f_ref_early_end - f_ref_early_start;
            let ref_rms = rms(&ref_out[play_samples - 9600..]);
            let ref_tail_f = ref_st.newton_failures() - f_ref_start;

            for &amp in &AMPS {
                for &freq in &FREQS {
                    let mut st = Stella::new(FS, block);
                    st.set_knobs(knobs);
                    st.jump_to_target();
                    let total = BURST_SAMPLES + play_samples;
                    let mut inp = vec![0.0; total];
                    for (t, s) in inp[..BURST_SAMPLES].iter_mut().enumerate() {
                        *s = amp * (2.0 * PI * freq * t as f64 / FS).sin();
                    }
                    for (t, s) in inp[BURST_SAMPLES..].iter_mut().enumerate() {
                        *s = 0.3 * (2.0 * PI * 196.0 * t as f64 / FS).sin();
                    }
                    let mut out = vec![0.0; total];
                    let mut f_burst = 0;
                    let mut f_early_start = 0;
                    let mut f_early_end = 0;
                    let mut f_check_start = 0;
                    let mut pos = 0;
                    while pos < total {
                        let end = (pos + block).min(total);
                        st.process(&inp[pos..end], &mut out[pos..end]);
                        if pos < BURST_SAMPLES && end >= BURST_SAMPLES {
                            f_burst = st.newton_failures();
                        }
                        if pos < early_start && end >= early_start {
                            f_early_start = st.newton_failures();
                        }
                        if pos < early_end && end >= early_end {
                            f_early_end = st.newton_failures();
                        }
                        if pos < check_start && end >= check_start {
                            f_check_start = st.newton_failures();
                        }
                        pos = end;
                    }
                    let early_f = f_early_end - f_early_start;
                    let tail_f = st.newton_failures() - f_check_start;
                    let overall_peak = out.iter().fold(0.0f64, |m, v| {
                        if v.is_finite() {
                            m.max(v.abs())
                        } else {
                            f64::INFINITY
                        }
                    });
                    let early_rms = rms(&out[early_start..early_end]);
                    let early_err = (early_rms - ref_early_rms).abs() / ref_early_rms;
                    let got_rms = rms(&out[check_start..]);
                    let ratio_err = (got_rms - ref_rms).abs() / ref_rms;
                    // 既定つまみでは 100ms 後・最後の 0.2 秒とも失敗 0、最大つまみでは参照との差が小さいことを要求する
                    let early_limit = if ref_early_f == 0 {
                        0
                    } else {
                        ref_early_f + 20
                    };
                    let tail_limit = if ref_tail_f == 0 { 0 } else { ref_tail_f + 10 };
                    if !overall_peak.is_finite()
                        || overall_peak > 10.0
                        || early_err > 0.10
                        || early_f > early_limit
                        || ratio_err > 0.05
                        || tail_f > tail_limit
                    {
                        problems.push(format!(
                            "stella {label} blk={block} amp={amp} freq={freq}: burst_f={f_burst} early_f={early_f} (ref={ref_early_f}) tail_f={tail_f} (ref={ref_tail_f}) peak={overall_peak:.3} early_rms={early_rms:.4} (ref={ref_early_rms:.4}) rms={got_rms:.4} ref={ref_rms:.4}"
                        ));
                    }
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn other_dk_pedals_recover_without_getting_stuck() {
    type StepFn = Box<dyn FnMut(&[f64], &mut [f64]) -> u64>;
    type MakeStepFn = Box<dyn FnMut() -> StepFn>;

    let block = 32usize;
    let mut problems = Vec::new();
    let mut check = |name: &str, mut make: MakeStepFn| {
        for &amp in &AMPS {
            for &freq in &FREQS {
                let mut step = make();
                let (bf, tf, overall_peak, tail_peak) =
                    run_burst(block, amp, freq, |i, o| step(i, o));
                // 壊れて失敗し続ける状態や、非有限・異常な爆音を残さないこと
                // Octavia だけは上限を分ける。Q3 が切れた瞬間にトランスのコイルが跳ね返り、全開では参照回路
                // （spice_octavia の Real）でも 23.7V が出る。直流のままの出力なので、放電の尾も長い
                let (peak_limit, tail_limit) = if name.starts_with("octavia") {
                    (28.0, 4.0)
                } else {
                    (10.0, 2.0)
                };
                if tf > 0
                    || !overall_peak.is_finite()
                    || overall_peak > peak_limit
                    || tail_peak > tail_limit
                {
                    problems.push(format!(
                        "{name} amp={amp} freq={freq}: burst_f={bf} tail_f={tf} peak={overall_peak:.4} tail_peak={tail_peak:.4}"
                    ));
                }
            }
        }
    };

    for (label, knobs) in [
        ("janray def", JanRayKnobs::default()),
        (
            "janray max",
            JanRayKnobs {
                volume: 1.0,
                gain: 1.0,
                bass: 1.0,
                treble: 1.0,
            },
        ),
    ] {
        check(
            label,
            Box::new(move || {
                let mut p = JanRay::new(FS, block);
                p.set_knobs(knobs);
                p.jump_to_target();
                Box::new(move |i, o| {
                    p.process(i, o);
                    p.newton_failures()
                })
            }),
        );
    }
    for (label, knobs) in [
        ("ts808 def", Ts808Knobs::default()),
        (
            "ts808 max",
            Ts808Knobs {
                drive: 1.0,
                tone: 1.0,
                level: 1.0,
            },
        ),
    ] {
        check(
            label,
            Box::new(move || {
                let mut p = Ts808::new(FS, block);
                p.set_knobs(knobs);
                p.jump_to_target();
                Box::new(move |i, o| {
                    p.process(i, o);
                    p.newton_failures()
                })
            }),
        );
    }
    for (label, knobs) in [
        ("octavia def", OctaviaKnobs::default()),
        (
            "octavia max",
            OctaviaKnobs {
                boost: 1.0,
                volume: 1.0,
            },
        ),
    ] {
        check(
            label,
            Box::new(move || {
                let mut p = Octavia::new(FS, block);
                p.set_knobs(knobs);
                p.jump_to_target();
                Box::new(move |i, o| {
                    p.process(i, o);
                    p.newton_failures()
                })
            }),
        );
    }
    for (label, knobs) in [
        ("zendrive def", ZendriveKnobs::default()),
        (
            "zendrive max",
            ZendriveKnobs {
                volume: 1.0,
                gain: 1.0,
                voice: 1.0,
                tone: 1.0,
            },
        ),
    ] {
        check(
            label,
            Box::new(move || {
                let mut p = Zendrive::new(FS, block);
                p.set_knobs(knobs);
                p.jump_to_target();
                Box::new(move |i, o| {
                    p.process(i, o);
                    p.newton_failures()
                })
            }),
        );
    }
    for (label, knobs) in [
        ("dumbloid def", DumbloidKnobs::default()),
        (
            "dumbloid max",
            DumbloidKnobs {
                volume: 1.0,
                drive: 1.0,
                tone: 1.0,
                accent: 1.0,
                jazz: false,
            },
        ),
    ] {
        check(
            label,
            Box::new(move || {
                let mut p = Dumbloid::new(FS, block);
                p.set_knobs(knobs);
                p.jump_to_target();
                Box::new(move |i, o| {
                    p.process(i, o);
                    p.newton_failures()
                })
            }),
        );
    }
    for (label, knobs) in [
        ("monica def", MonicaKnobs::default()),
        (
            "monica max",
            MonicaKnobs {
                volume: 1.0,
                gain: 1.0,
                tone: 1.0,
                low_boost: 1.0,
            },
        ),
    ] {
        check(
            label,
            Box::new(move || {
                let mut p = Monica::new(FS, block);
                p.set_knobs(knobs);
                p.jump_to_target();
                Box::new(move |i, o| {
                    p.process(i, o);
                    p.newton_failures()
                })
            }),
        );
    }
    for (label, knobs) in [
        ("bigmuff def", BigMuffKnobs::default()),
        (
            "bigmuff max",
            BigMuffKnobs {
                volume: 1.0,
                tone: 1.0,
                sustain: 1.0,
            },
        ),
    ] {
        check(
            label,
            Box::new(move || {
                let mut p = BigMuff::new(FS, block);
                p.set_knobs(knobs);
                p.jump_to_target();
                Box::new(move |i, o| {
                    p.process(i, o);
                    p.newton_failures()
                })
            }),
        );
    }
    for (var, name) in [
        (XoticVariant::AcBooster, "ac"),
        (XoticVariant::RcBooster, "rc"),
        (XoticVariant::BbPreamp, "bb"),
    ] {
        for (is_max, suf) in [(false, "def"), (true, "max")] {
            let label = format!("xotic_{name} {suf}");
            let knobs = if is_max {
                XoticKnobs {
                    volume: 1.0,
                    gain: 1.0,
                    treble: 1.0,
                    bass: 1.0,
                }
            } else {
                var.default_knobs()
            };
            check(
                &label,
                Box::new(move || {
                    let mut p = XoticPedal::new(var, FS, block);
                    p.set_knobs(knobs);
                    p.jump_to_target();
                    Box::new(move |i, o| {
                        p.process(i, o);
                        p.newton_failures()
                    })
                }),
            );
        }
    }

    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

fn low500_rms(s: &[f64], fs: f64) -> f64 {
    let n = s.len();
    let mut sum_w2 = 0.0;
    let mut win = Vec::with_capacity(n);
    for i in 0..n {
        let w = 0.5 * (1.0 - (2.0 * PI * i as f64 / n as f64).cos());
        win.push(w);
        sum_w2 += w * w;
    }
    let k_max = (500.0 * n as f64 / fs).floor() as usize;
    let mut power = 0.0;
    for k in 0..=k_max {
        let mut re = 0.0;
        let mut im = 0.0;
        let omega = 2.0 * PI * k as f64 / n as f64;
        for (i, (&x, &w)) in s.iter().zip(&win).enumerate() {
            let a = omega * i as f64;
            re += x * w * a.cos();
            im -= x * w * a.sin();
        }
        let scale = if k == 0 { 1.0 } else { 2.0 };
        power += scale * (re * re + im * im);
    }
    (power / (n as f64 * sum_w2)).sqrt()
}

#[test]
fn sustained_high_tones_do_not_repeat_recovery() {
    // 強い高音を 0.5 秒続けたとき、直流への巻き戻し（自動復帰）が起きず、
    // RMS と 500Hz 以下の成分が各入力の許容値に収まることを確かめる
    let n = (FS * 0.5) as usize;
    let blk = 32;
    let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();

    for (amp, freq, max_rms, max_low500) in [(0.5, 4000.0, 1.32, 0.40), (0.5, 2500.0, 1.36, 0.50)] {
        let inp: Vec<f64> = (0..n)
            .map(|t| amp * (2.0 * PI * freq * t as f64 / FS).sin())
            .collect();
        let mut out = vec![0.0; n];
        let mut p = Dumbloid::new(FS, blk);
        p.set_knobs(DumbloidKnobs {
            volume: 1.0,
            drive: 1.0,
            tone: 1.0,
            accent: 1.0,
            jazz: false,
        });
        p.jump_to_target();
        for pos in (0..n).step_by(blk) {
            let end = (pos + blk).min(n);
            p.process(&inp[pos..end], &mut out[pos..end]);
        }
        let r = rms(&out);
        let l = low500_rms(&out, FS);
        assert_eq!(
            p.recoveries(),
            0,
            "dumbloid max {freq}Hz {amp}V: 持続高音で直流へ復帰した ({})",
            p.recoveries()
        );
        assert!(
            r < max_rms && l < max_low500,
            "dumbloid max {freq}Hz {amp}V: rms={r:.4} (limit {max_rms}) low500={l:.4} (limit {max_low500})"
        );
    }

    for &freq in &[2000.0, 3000.0, 4000.0, 5000.0] {
        for &amp in &[0.3, 0.5, 1.0] {
            let inp: Vec<f64> = (0..n)
                .map(|t| amp * (2.0 * PI * freq * t as f64 / FS).sin())
                .collect();
            let mut out = vec![0.0; n];
            let mut p = Stella::new(FS, blk);
            p.set_knobs(StellaKnobs::default());
            p.jump_to_target();
            for pos in (0..n).step_by(blk) {
                let end = (pos + blk).min(n);
                p.process(&inp[pos..end], &mut out[pos..end]);
            }
            let r = rms(&out);
            let l = low500_rms(&out, FS);
            assert_eq!(
                p.recoveries(),
                0,
                "stella def {freq}Hz {amp}V: 持続高音で直流へ復帰した ({})",
                p.recoveries()
            );
            assert!(
                r < 0.066 && l < 0.037,
                "stella def {freq}Hz {amp}V: rms={r:.4} low500={l:.4}"
            );
        }
    }
}

#[test]
fn stella_auto_recovers_after_fault_input() {
    // 実回路の Stella に連続 1ms 超の異常入力（NaN）を与えたとき、自動復帰が実際に発火し、
    // その後の中程度の演奏（0.3V・196Hz）で 100ms 後には失敗 0・参照 RMS 一致へ戻ることを確かめる
    let blk = 32;
    let fault_len = 128; // 約 2.7ms（recovery_threshold = 1ms を超える）
    let play_samples = 24000usize; // 0.5 秒
    let early_start = fault_len + 4800; // 100ms 後
    let early_end = fault_len + 14400; // 300ms 後
    let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();

    let play: Vec<f64> = (0..play_samples)
        .map(|t| 0.3 * (2.0 * PI * 196.0 * t as f64 / FS).sin())
        .collect();
    let mut ref_st = Stella::new(FS, blk);
    ref_st.set_knobs(StellaKnobs::default());
    ref_st.jump_to_target();
    let mut ref_out = vec![0.0; play_samples];
    for pos in (0..play_samples).step_by(blk) {
        let end = (pos + blk).min(play_samples);
        ref_st.process(&play[pos..end], &mut ref_out[pos..end]);
    }
    let ref_rms = rms(&ref_out[4800..14400]);

    let total = fault_len + play_samples;
    let mut inp = vec![0.0; total];
    inp[..fault_len].fill(f64::NAN);
    inp[fault_len..].copy_from_slice(&play);
    let mut out = vec![0.0; total];
    let mut st = Stella::new(FS, blk);
    st.set_knobs(StellaKnobs::default());
    st.jump_to_target();
    let mut f_early_start = 0;
    let mut f_early_end = 0;
    let mut pos = 0;
    while pos < total {
        let end = (pos + blk).min(total);
        st.process(&inp[pos..end], &mut out[pos..end]);
        if pos < early_start && end >= early_start {
            f_early_start = st.newton_failures();
        }
        if pos < early_end && end >= early_end {
            f_early_end = st.newton_failures();
        }
        pos = end;
    }
    assert!(st.recoveries() >= 1, "異常入力で自動復帰が発火していない");
    assert!(st.newton_failures() > 0, "失敗数が数えられていない");
    assert_eq!(f_early_end - f_early_start, 0, "100ms 後も失敗が続く");
    assert!(out.iter().all(|v| v.is_finite()), "非有限出力が残った");
    let got_rms = rms(&out[early_start..early_end]);
    assert!(
        (got_rms - ref_rms).abs() / ref_rms < 0.05,
        "early_rms={got_rms:.4} ref={ref_rms:.4}"
    );
}

#[test]
fn stella_recovers_after_minus_3db_burst_while_playing() {
    // -3dB 相当（約 0.707V）の一撃の後、中程度の演奏（0.3V・196Hz）を続けても
    // 短時間（100ms 後）および定常（最後の 0.2 秒）で失敗が 0 に戻り、参照 RMS と一致する
    let blk = 32;
    let play_samples = 48000usize;
    let early_start = BURST_SAMPLES + 4800; // 一撃の 100ms 後
    let early_end = BURST_SAMPLES + 14400; // 一撃の 300ms 後
    let check_start = BURST_SAMPLES + (play_samples - 9600);
    let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();

    let mut ref_st = Stella::new(FS, blk);
    ref_st.set_knobs(StellaKnobs::default());
    ref_st.jump_to_target();
    let play: Vec<f64> = (0..play_samples)
        .map(|t| 0.3 * (2.0 * PI * 196.0 * t as f64 / FS).sin())
        .collect();
    let mut ref_out = vec![0.0; play_samples];
    for pos in (0..play_samples).step_by(blk) {
        let end = (pos + blk).min(play_samples);
        ref_st.process(&play[pos..end], &mut ref_out[pos..end]);
    }
    let ref_early_rms = rms(&ref_out[4800..14400]);
    let ref_rms = rms(&ref_out[play_samples - 9600..]);

    let total = BURST_SAMPLES + play_samples;
    let mut inp = vec![0.0; total];
    for (t, s) in inp[..BURST_SAMPLES].iter_mut().enumerate() {
        *s = 0.707 * (2.0 * PI * 4000.0 * t as f64 / FS).sin();
    }
    inp[BURST_SAMPLES..].copy_from_slice(&play);
    let mut out = vec![0.0; total];
    let mut st = Stella::new(FS, blk);
    st.set_knobs(StellaKnobs::default());
    st.jump_to_target();
    let mut f_early_start = 0;
    let mut f_early_end = 0;
    let mut f_check_start = 0;
    let mut pos = 0;
    while pos < total {
        let end = (pos + blk).min(total);
        st.process(&inp[pos..end], &mut out[pos..end]);
        if pos < early_start && end >= early_start {
            f_early_start = st.newton_failures();
        }
        if pos < early_end && end >= early_end {
            f_early_end = st.newton_failures();
        }
        if pos < check_start && end >= check_start {
            f_check_start = st.newton_failures();
        }
        pos = end;
    }
    assert!(st.newton_failures() > 0, "一撃で失敗が起きていない");
    assert_eq!(
        f_early_end - f_early_start,
        0,
        "一撃の 100ms 後も失敗が続く"
    );
    assert_eq!(st.newton_failures() - f_check_start, 0);
    assert_eq!(
        st.recoveries(),
        0,
        "不要な直流復帰が起きた: {}",
        st.recoveries()
    );
    let early_rms = rms(&out[early_start..early_end]);
    assert!(
        (early_rms - ref_early_rms).abs() / ref_early_rms < 0.05,
        "early_rms={early_rms:.4} ref={ref_early_rms:.4}"
    );
    let got_rms = rms(&out[check_start..]);
    assert!(
        (got_rms - ref_rms).abs() / ref_rms < 0.05,
        "rms={got_rms:.4} ref={ref_rms:.4}"
    );
}

#[test]
fn bigmuff_v1_updates_dc_snapshot_under_noise() {
    // 部品を V1 Triangle に替えて落ち着いた後、-100dB・-80dB の実機相当ノイズ下でも
    // 直流の動作点の控えが更新され、復帰後の段差が小さくなることを確かめる
    let blk = 32;
    let mut state: u64 = 0x1234_5678_9abc_def0;
    let mut next_noise = || {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((state >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
    };
    for (label, amp, limit) in [
        ("zero", 0.0, 0.001),
        ("-100dB", 1e-5, 0.002),
        ("-80dB", 1e-4, 0.01),
    ] {
        let mut bm = BigMuff::new(FS, blk);
        bm.set_knobs(BigMuffKnobs::default());
        bm.jump_to_target();
        bm.set_mods(BigMuffMods {
            parts: V1_TRIANGLE,
            ..BigMuffMods::default()
        });
        let mut ib = vec![0.0; blk];
        let mut ob = vec![0.0; blk];
        for _ in (0..(FS * 2.5) as usize).step_by(blk) {
            for s in &mut ib {
                *s = amp * next_noise();
            }
            bm.process(&ib, &mut ob);
        }
        ib.fill(f64::NAN);
        for _ in 0..4 {
            bm.process(&ib, &mut ob);
        }
        ib.fill(0.0);
        let mut peak = 0.0f64;
        for _ in 0..100 {
            bm.process(&ib, &mut ob);
            for &v in &ob {
                peak = peak.max(v.abs());
            }
        }
        assert!(
            peak < limit,
            "bigmuff V1 ({label}): 復帰後の段差が大きい ({peak:.6}V >= {limit}V)"
        );
    }
}

#[test]
fn dumbloid_max_does_not_save_mid_discharge_as_dc() {
    // 196Hz・0.3V を止めてまだ大きく放電している最中（-0.19V 付近）に復帰させても、
    // 放電途中の値を直流の動作点として保存していないことを確かめる
    let blk = 32;
    let n_play = (FS * 0.2) as usize;
    let play: Vec<f64> = (0..n_play)
        .map(|t| 0.3 * (2.0 * PI * 196.0 * t as f64 / FS).sin())
        .collect();
    let ib_zero = vec![0.0; blk];
    let ib_nan = vec![f64::NAN; blk];
    let mut ob = vec![0.0; blk];

    let mut dm = Dumbloid::new(FS, blk);
    dm.set_knobs(DumbloidKnobs {
        volume: 1.0,
        drive: 1.0,
        tone: 1.0,
        accent: 1.0,
        jazz: false,
    });
    dm.jump_to_target();
    for pos in (0..n_play).step_by(blk) {
        let end = (pos + blk).min(n_play);
        dm.process(&play[pos..end], &mut ob);
    }
    for _ in (0..(FS * 0.15) as usize).step_by(blk) {
        dm.process(&ib_zero, &mut ob);
    }
    assert!(
        ob[blk - 1].abs() > 0.1,
        "放電途中を作れていない: {}",
        ob[blk - 1]
    );
    for _ in 0..4 {
        dm.process(&ib_nan, &mut ob);
    }
    // 5ms フェードが完了した直後（32 サンプル × 12 = 8ms 後）のピークを確認する
    for _ in 0..12 {
        dm.process(&ib_zero, &mut ob);
    }
    let mut post_fade_peak = 0.0f64;
    for _ in 0..20 {
        dm.process(&ib_zero, &mut ob);
        for &v in &ob {
            post_fade_peak = post_fade_peak.max(v.abs());
        }
    }
    assert!(
        post_fade_peak < 0.02,
        "放電途中の値を直流の動作点として保存した: {post_fade_peak:.6}V"
    );
}

fn load_wav_resampled_peak(
    path: &std::path::Path,
    target_fs: f64,
    peak: f64,
    max_samples: usize,
) -> Vec<f64> {
    let mut reader = hound::WavReader::open(path).expect("WAV を開けない");
    let spec = reader.spec();
    let src_fs = spec.sample_rate as f64;
    let scale = 1.0 / (1i64 << (spec.bits_per_sample - 1)) as f64;
    let raw: Vec<f64> = reader
        .samples::<i32>()
        .map(|s| s.expect("サンプル読込失敗") as f64 * scale)
        .collect();
    let out_len = ((raw.len() as f64) * target_fs / src_fs).floor() as usize;
    let out_len = out_len.min(max_samples);
    let mut out = Vec::with_capacity(out_len);
    let mut max_abs = 0.0f64;
    for i in 0..out_len {
        let pos = i as f64 * src_fs / target_fs;
        let idx = pos.floor() as usize;
        let frac = pos - idx as f64;
        let s = if idx + 1 < raw.len() {
            raw[idx] * (1.0 - frac) + raw[idx + 1] * frac
        } else {
            raw[idx]
        };
        max_abs = max_abs.max(s.abs());
        out.push(s);
    }
    let gain = peak / max_abs;
    for s in &mut out {
        *s *= gain;
    }
    out
}

#[test]
fn stella_has_few_failures_on_guitar_riffs() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../resources/samples");
    let blk = 32;
    // 全尺をピーク 0.3 に揃えると上限 10 で 0 回だった。
    // 強く弾いた場合も検査するため、各先頭 4 秒をピーク 0.7 に揃える（上限 10 で 0 回）。
    for (peak, max_samples, max_failures) in [(0.3, usize::MAX, 10), (0.7, (FS * 4.0) as usize, 20)]
    {
        let mut total_failures = 0;
        let mut total_samples = 0;
        for name in ["riff1.wav", "riff2.wav", "riff3.wav", "riff4.wav"] {
            let inp = load_wav_resampled_peak(&root.join(name), FS, peak, max_samples);
            let mut st = Stella::new(FS, blk);
            st.set_knobs(StellaKnobs::default());
            st.jump_to_target();
            let mut out = [0.0; 32];
            for chunk in inp.chunks(blk) {
                let out = &mut out[..chunk.len()];
                st.process(chunk, out);
                assert!(
                    out.iter().all(|v| v.is_finite()),
                    "{name} (ピーク {peak}): 非有限の出力が出た"
                );
            }
            let failures = st.newton_failures();
            eprintln!(
                "{name} (ピーク {peak}): {} サンプル、失敗 {failures} 回、自動復帰 {} 回",
                inp.len(),
                st.recoveries()
            );
            assert_eq!(
                st.recoveries(),
                0,
                "{name} (ピーク {peak}): 不要な直流復帰が起きた"
            );
            total_failures += failures;
            total_samples += inp.len();
        }
        eprintln!("ピーク {peak}: {total_samples} サンプル、失敗 {total_failures} 回");
        assert!(
            total_failures <= max_failures,
            "ピーク {peak}: ギター音源での計算失敗が多すぎる ({total_failures} / {total_samples}、許容 {max_failures} 回)"
        );
    }
}
