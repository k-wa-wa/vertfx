//! DK ソルバーを使う歪み系ペダルが、強い入力の一撃の後で壊れた状態に残らず
//! 無音で正常へ戻ることを確かめる回帰テスト。

use std::f64::consts::PI;

use vertfx_dsp::circuits::bigmuff::{BigMuff, BigMuffKnobs};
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
    // 評価回数の上限を引き上げても、小さい上限で一度壊した状態から
    // 自動的に回復できることを独立に確かめる。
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
    // 失敗が収まり正しい音量（参照と一致する RMS）へ戻ることを確かめる。
    let play_samples = 48000usize; // 1.0 秒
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
            let mut pos = 0;
            while pos < play_samples {
                let end = (pos + block).min(play_samples);
                ref_st.process(&play[pos..end], &mut ref_out[pos..end]);
                pos = end;
            }
            let ref_rms = rms(&ref_out[play_samples - 9600..]);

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
                    let mut f_check_start = 0;
                    let mut pos = 0;
                    while pos < total {
                        let end = (pos + block).min(total);
                        st.process(&inp[pos..end], &mut out[pos..end]);
                        if pos < BURST_SAMPLES && end >= BURST_SAMPLES {
                            f_burst = st.newton_failures();
                        }
                        if pos < check_start && end >= check_start {
                            f_check_start = st.newton_failures();
                        }
                        pos = end;
                    }
                    let tail_f = st.newton_failures() - f_check_start;
                    let overall_peak = out.iter().fold(0.0f64, |m, v| {
                        if v.is_finite() {
                            m.max(v.abs())
                        } else {
                            f64::INFINITY
                        }
                    });
                    let got_rms = rms(&out[check_start..]);
                    let ratio_err = (got_rms - ref_rms).abs() / ref_rms;
                    if !overall_peak.is_finite()
                        || overall_peak > 10.0
                        || ratio_err > 0.05
                        || tail_f > 200
                    {
                        problems.push(format!(
                            "stella {label} blk={block} amp={amp} freq={freq}: burst_f={f_burst} tail_f={tail_f} peak={overall_peak:.3} rms={got_rms:.4} ref={ref_rms:.4}"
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
                // （コンデンサの自然放電による直流テールは octavia で約 1.3V 程度ある）
                if tf > 0 || !overall_peak.is_finite() || overall_peak > 10.0 || tail_peak > 2.0 {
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
