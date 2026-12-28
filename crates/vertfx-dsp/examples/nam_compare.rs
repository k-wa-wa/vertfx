//! 実機を録った NAM と回路モデルを、同じ電圧の正弦波で比べる。
//!
//! ```text
//! cargo run --release -p vertfx-dsp --example nam_compare -- <stella|monica|ts808> <モデル.nam>
//! ```
//!
//! NAM のつまみ位置は分からないことが多いので、音量を除くつまみを探索して最も近い位置で比べる。
//! どの位置でも残る差が、回路の誤りの候補である。NAM 自体の誤差も混ざるので、
//! 回路図・写真などの根拠と照らしてから直す（手順は `.agents/skills/pedal-refine/SKILL.md`）。

use std::f64::consts::{PI, SQRT_2};

use anyhow::{Context, Result, bail};
use vertfx_dsp::circuits::monica::{Monica, MonicaKnobs};
use vertfx_dsp::circuits::stella::{Stella, StellaKnobs};
use vertfx_dsp::circuits::ts808::{Ts808, Ts808Knobs};
use vertfx_dsp::nam::NamModel;

const FS: f64 = 48000.0;
const BLOCK: usize = 64;
/// 立ち上がりを捨てる長さと、測る長さの下限（秒）
const SETTLE: f64 = 0.05;
const WINDOW: f64 = 0.05;

/// 小信号の利得を比べる周波数と入力（V）
const LINEAR_FREQS: [f64; 10] = [
    60.0, 110.0, 210.0, 490.0, 970.0, 1470.0, 2230.0, 3880.0, 7760.0, 10240.0,
];
const LINEAR_VOLTS: f64 = 0.001;
/// 歪み方を比べる周波数と入力（V）
const DRIVE_FREQS: [f64; 3] = [110.0, 440.0, 1500.0];
const DRIVE_VOLTS: [f64; 7] = [0.0056, 0.0079, 0.0112, 0.0158, 0.0316, 0.0891, 0.3548];
/// 高調波がこれより小さければ、違いとして数えない（dBc）
const HARMONIC_FLOOR_DB: f64 = -40.0;

struct Gear {
    /// 探索するつまみ（音量は全体の音量差として別に求める）
    knobs: &'static [&'static str],
    run: fn(&[f64], &[f64]) -> Vec<f64>,
}

fn blocks(x: &[f64], mut f: impl FnMut(&[f64], &mut [f64])) -> Vec<f64> {
    let mut y = vec![0.0; x.len()];
    for (xi, yi) in x.chunks(BLOCK).zip(y.chunks_mut(BLOCK)) {
        f(xi, yi);
    }
    y
}

fn gear(id: &str) -> Result<Gear> {
    Ok(match id {
        "stella" => Gear {
            knobs: &["gain", "treble", "bass"],
            run: |k, x| {
                let mut d = Stella::new(FS, BLOCK);
                d.set_knobs(StellaKnobs {
                    volume: 1.0,
                    gain: k[0],
                    treble: k[1],
                    bass: k[2],
                });
                d.jump_to_target();
                blocks(x, |a, b| d.process(a, b))
            },
        },
        "monica" => Gear {
            knobs: &["gain", "tone", "low_boost"],
            run: |k, x| {
                let mut d = Monica::new(FS, BLOCK);
                d.set_knobs(MonicaKnobs {
                    volume: 1.0,
                    gain: k[0],
                    tone: k[1],
                    low_boost: k[2],
                });
                d.jump_to_target();
                blocks(x, |a, b| d.process(a, b))
            },
        },
        "ts808" => Gear {
            knobs: &["drive", "tone"],
            run: |k, x| {
                let mut d = Ts808::new(FS, BLOCK);
                d.set_knobs(Ts808Knobs {
                    drive: k[0],
                    tone: k[1],
                    level: 1.0,
                });
                d.jump_to_target();
                blocks(x, |a, b| d.process(a, b))
            },
        },
        _ => bail!("対応していない機材: {id}（stella・monica・ts808）"),
    })
}

fn run_nam(m: &NamModel, x: &[f64]) -> Vec<f64> {
    let mut m = m.clone();
    m.reset();
    let g = 1.0 / m.volts_per_fs();
    let xi: Vec<f32> = x.iter().map(|v| (v * g) as f32).collect();
    let mut y = vec![0f32; x.len()];
    for (a, b) in xi.chunks(BLOCK).zip(y.chunks_mut(BLOCK)) {
        m.process(a, b);
    }
    y.iter().map(|v| f64::from(*v)).collect()
}

/// 1 つの正弦波で測った値（dB）
struct Point {
    freq: f64,
    volts: f64,
    fundamental: f64,
    /// 基音に対する 3 次・5 次（歪み方を比べる点だけ）
    harmonics: Vec<f64>,
}

fn measure(run: &dyn Fn(&[f64]) -> Vec<f64>) -> Vec<Point> {
    let linear = LINEAR_FREQS.iter().map(|&f| (f, LINEAR_VOLTS, false));
    let drive = DRIVE_FREQS
        .iter()
        .flat_map(|&f| DRIVE_VOLTS.iter().map(move |&v| (f, v, true)));
    linear
        .chain(drive)
        .map(|(freq, volts, distorted)| {
            let skip = (SETTLE * FS) as usize;
            let len = ((WINDOW * freq).ceil() / freq * FS).round() as usize;
            let x: Vec<f64> = (0..skip + len)
                .map(|t| volts * (2.0 * PI * freq * t as f64 / FS).sin())
                .collect();
            let y = run(&x);
            let level = |h: f64| {
                let (mut re, mut im) = (0.0, 0.0);
                for (t, v) in y[skip..].iter().enumerate() {
                    let ph = 2.0 * PI * freq * h * t as f64 / FS;
                    re += v * ph.cos();
                    im += v * ph.sin();
                }
                20.0 * (2.0 * re.hypot(im) / len as f64).max(1e-12).log10()
            };
            let fundamental = level(1.0);
            let harmonics = if distorted {
                [3.0, 5.0]
                    .map(|h| (level(h) - fundamental).max(HARMONIC_FLOOR_DB))
                    .to_vec()
            } else {
                vec![]
            };
            Point {
                freq,
                volts,
                fundamental,
                harmonics,
            }
        })
        .collect()
}

struct Fit {
    rms_db: f64,
    volume_db: f64,
    knobs: Vec<f64>,
    points: Vec<Point>,
}

/// 音量差を除いた差の実効値。NAM が苦手な 5kHz 以上と、振れやすい高調波は軽く数える
fn score(gear: &Gear, knobs: &[f64], want: &[Point]) -> Fit {
    let points = measure(&|x| (gear.run)(knobs, x));
    let volume_db = want
        .iter()
        .zip(&points)
        .map(|(w, p)| w.fundamental - p.fundamental)
        .sum::<f64>()
        / want.len() as f64;
    let (mut sum, mut weight) = (0.0, 0.0);
    for (w, p) in want.iter().zip(&points) {
        let k = if w.freq > 5000.0 { 0.3 } else { 1.0 };
        sum += k * (p.fundamental + volume_db - w.fundamental).powi(2);
        weight += k;
        for (a, b) in w.harmonics.iter().zip(&p.harmonics) {
            sum += 0.15 * (b - a).powi(2);
            weight += 0.15;
        }
    }
    Fit {
        rms_db: (sum / weight).sqrt(),
        volume_db,
        knobs: knobs.to_vec(),
        points,
    }
}

fn best_of(gear: &Gear, candidates: &[Vec<f64>], want: &[Point]) -> Fit {
    let workers = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let mut fits: Vec<Fit> = std::thread::scope(|s| {
        let handles: Vec<_> = candidates
            .chunks(candidates.len().div_ceil(workers))
            .map(|c| s.spawn(move || c.iter().map(|k| score(gear, k, want)).collect::<Vec<_>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("測定のスレッドが落ちた"))
            .collect()
    });
    fits.sort_by(|a, b| a.rms_db.total_cmp(&b.rms_db));
    fits.swap_remove(0)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [id, path] = args.as_slice() else {
        bail!("使い方: nam_compare <stella|monica|ts808> <モデル.nam>");
    };
    let gear = gear(id)?;
    let text = std::fs::read_to_string(path).with_context(|| format!("{path} を読めない"))?;
    let nam = NamModel::from_json_at_rate(path, &text, BLOCK, FS)?;
    match nam.info.input_level_dbu {
        Some(dbu) => println!(
            "NAM の入力レベル: {dbu}dBu（フルスケール {:.2}V）",
            nam.volts_per_fs()
        ),
        None => println!(
            "注意: 入力レベルの記録が無い。1V をフルスケールとみなすため、歪み量（GAIN の位置）は当てにならない"
        ),
    }
    let want = measure(&|x| run_nam(&nam, x));

    // 粗い格子で当たりを付け、最良の点の周りを細かく探す
    let mut grid = vec![vec![]];
    for _ in gear.knobs {
        grid = grid
            .into_iter()
            .flat_map(|k: Vec<f64>| {
                [0.15, 0.4, 0.65, 0.9].map(|v| k.iter().copied().chain([v]).collect())
            })
            .collect();
    }
    let mut best = best_of(&gear, &grid, &want);
    for step in [0.1, 0.05, 0.025] {
        loop {
            let near: Vec<Vec<f64>> = (0..gear.knobs.len())
                .flat_map(|i| [-step, step].map(|d| (i, d)))
                .map(|(i, d)| {
                    let mut k = best.knobs.clone();
                    k[i] = (k[i] + d).clamp(0.0, 1.0);
                    k
                })
                .collect();
            let next = best_of(&gear, &near, &want);
            if next.rms_db >= best.rms_db {
                break;
            }
            best = next;
        }
    }

    println!("最も近いつまみ（回転角 0〜1）:");
    for (name, v) in gear.knobs.iter().zip(&best.knobs) {
        println!("  {name}: {v:.2}");
    }
    // 出力レベルの記録があれば、音量つまみの減衰も求まる
    if let Some(dbu) = nam.info.output_level_dbu {
        let volts = 20.0 * (0.774_596_7 * 10f64.powf(dbu / 20.0) * SQRT_2).log10();
        println!("  音量つまみの減衰: {:.1}dB", best.volume_db + volts);
    }
    println!("差の実効値: {:.2}dB", best.rms_db);
    println!("周波数  入力     基音の差  H3 の差  H5 の差（モデル − NAM、dB）");
    for (w, p) in want.iter().zip(&best.points) {
        let mut line = format!(
            "{:>6}Hz {:>6.1}mV {:+7.1}",
            w.freq,
            w.volts * 1000.0,
            p.fundamental + best.volume_db - w.fundamental
        );
        for (a, b) in w.harmonics.iter().zip(&p.harmonics) {
            line += &format!(" {:+8.1}", b - a);
        }
        println!("{line}");
    }
    Ok(())
}
