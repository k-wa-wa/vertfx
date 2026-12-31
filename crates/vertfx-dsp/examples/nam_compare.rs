//! 実機を録った NAM と回路モデルを、同じ電圧の正弦波で比べる。
//!
//! ```text
//! cargo run --release -p vertfx-dsp --example nam_compare -- <stella|monica|ts808|bd2|bbpreamp|zendrive|bigmuff[-76|-v1|-rh|-gr]> <モデル.nam>
//! cargo run --release -p vertfx-dsp --example nam_compare -- ts808 \
//!     drive=0,tone=t3,level=l6:OD0.nam drive=od5,tone=t3,level=l6:OD5.nam drive=1,tone=t3,level=l6:MAX.nam
//! ```
//!
//! 2 つ目の形は、同じ個体のつまみ違いの録音をまとめて合わせる。値が数なら回転角（0〜1）として固定し、
//! 名前なら未知の位置として探索する。同じ名前は録音の間で同じ値にする。`level` は音量をそろえる組の名前である。
//! 入力レベルの記録が無ければ、入力感度（フルスケールの電圧）も共通の未知数として求める。
//! 1 本ずつ合わせると、つまみの探索が回路の間違いを吸収する。まとめて合わせると、吸収できずに差として残る。
//!
//! NAM のつまみ位置は分からないことが多いので、音量を除くつまみを探索して最も近い位置で比べる。
//! どの位置でも残る差が、回路の誤りの候補である。NAM 自体の誤差も混ざるので、
//! 回路図・写真などの根拠と照らしてから直す（手順は `.agents/skills/pedal-verify/SKILL.md`）。

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::f64::consts::{PI, SQRT_2};

use anyhow::{Context, Result, bail};
use vertfx_dsp::circuits::bd2::{Bd2, Bd2Param};
use vertfx_dsp::circuits::bigmuff::{self, BigMuff, BigMuffKnobs, BigMuffMods, PartValues};
use vertfx_dsp::circuits::monica::{Monica, MonicaKnobs};
use vertfx_dsp::circuits::stella::{Stella, StellaKnobs};
use vertfx_dsp::circuits::ts808::{Ts808, Ts808Knobs};
use vertfx_dsp::circuits::xotic::{XoticKnobs, XoticPedal, XoticVariant};
use vertfx_dsp::circuits::zendrive::{Zendrive, ZendriveKnobs};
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

/// まとめて比べるときに使う周波数の上限（Hz）。これより上は、録音や学習の帯域制限が混ざりやすい
const JOINT_MAX_HZ: f64 = 5000.0;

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

thread_local! {
    /// BD-2 は作るたびに 1 秒ぶんの空回しをするので、スレッドごとに使い回す
    static BD2: RefCell<Bd2> = RefCell::new(Bd2::new(BLOCK));
}

/// LEVEL は 12 時（0.5）に置く。後ろの X1 の頭打ちに効くので、録音の位置に合わせてある
fn run_bd2(k: &[f64], x: &[f64]) -> Vec<f64> {
    BD2.with_borrow_mut(|d| {
        for (p, v) in [
            (Bd2Param::Gain, k[0]),
            (Bd2Param::Tone, k[1]),
            (Bd2Param::Level, 0.5),
        ] {
            d.set(p, v);
        }
        // つまみのなめらか化（20ms）と、前の信号の名残りが消えるまで無音を流す
        let quiet = vec![0.0; (0.15 * FS) as usize];
        blocks(&quiet, |a, b| d.process(a, b));
        blocks(x, |a, b| d.process(a, b))
    })
}

/// Big Muff は年代ごとに部品が違うので、録音の個体に合う定数の組を選んで比べる
fn run_bigmuff(parts: PartValues, k: &[f64], x: &[f64]) -> Vec<f64> {
    let mut d = BigMuff::new(FS, BLOCK);
    d.set_mods(BigMuffMods {
        parts,
        ..BigMuffMods::default()
    });
    d.set_knobs(BigMuffKnobs {
        volume: 1.0,
        sustain: k[0],
        tone: k[1],
    });
    d.jump_to_target();
    blocks(x, |a, b| d.process(a, b))
}

const BIGMUFF_KNOBS: &[&str] = &["sustain", "tone"];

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
        "bd2" => Gear {
            knobs: &["gain", "tone"],
            run: run_bd2,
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
        // VOLUME は 2 連で、EQ の前の段の利得と低域の削れ方も変えるので、つまみとして探索する
        "bbpreamp" => Gear {
            knobs: &["gain", "treble", "bass", "volume"],
            run: |k, x| {
                let mut d = XoticPedal::new(XoticVariant::BbPreamp, FS, BLOCK);
                d.set_knobs(XoticKnobs {
                    gain: k[0],
                    treble: k[1],
                    bass: k[2],
                    volume: k[3],
                });
                d.jump_to_target();
                blocks(x, |a, b| d.process(a, b))
            },
        },
        "zendrive" => Gear {
            knobs: &["gain", "tone", "voice"],
            run: |k, x| {
                let mut d = Zendrive::new(FS, BLOCK);
                d.set_knobs(ZendriveKnobs {
                    volume: 1.0,
                    gain: k[0],
                    tone: k[1],
                    voice: k[2],
                });
                d.jump_to_target();
                blocks(x, |a, b| d.process(a, b))
            },
        },
        "bigmuff" => Gear {
            knobs: BIGMUFF_KNOBS,
            run: |k, x| run_bigmuff(bigmuff::V3, k, x),
        },
        "bigmuff-76" => Gear {
            knobs: BIGMUFF_KNOBS,
            run: |k, x| run_bigmuff(bigmuff::V3_76_3, k, x),
        },
        "bigmuff-v1" => Gear {
            knobs: BIGMUFF_KNOBS,
            run: |k, x| run_bigmuff(bigmuff::V1_TRIANGLE, k, x),
        },
        "bigmuff-rh" => Gear {
            knobs: BIGMUFF_KNOBS,
            run: |k, x| run_bigmuff(bigmuff::RAMS_HEAD_73, k, x),
        },
        "bigmuff-gr" => Gear {
            knobs: BIGMUFF_KNOBS,
            run: |k, x| run_bigmuff(bigmuff::GREEN_RUSSIAN, k, x),
        },
        _ => bail!(
            "対応していない機材: {id}（stella・monica・ts808・bd2・bbpreamp・zendrive・bigmuff・bigmuff-76・bigmuff-v1・bigmuff-rh・bigmuff-gr）"
        ),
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
#[derive(Clone)]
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

/// つまみの置き方: 決まった回転角か、録音の間で共有する未知数の番号
#[derive(Clone, Copy)]
enum Setting {
    Fixed(f64),
    Shared(usize),
}

struct Capture {
    name: String,
    settings: Vec<Setting>,
    /// 音量が同じ録音の組
    volume_group: String,
    want: Vec<Point>,
}

/// 共有する未知数。`log2_volts` は入力感度（1 フルスケールの電圧）の 2 を底とする対数
#[derive(Clone)]
struct Joint {
    log2_volts: f64,
    shared: Vec<f64>,
}

impl Joint {
    fn knobs(&self, c: &Capture) -> Vec<f64> {
        c.settings
            .iter()
            .map(|s| match *s {
                Setting::Fixed(v) => v,
                Setting::Shared(i) => self.shared[i],
            })
            .collect()
    }
}

struct JointFit {
    rms_db: f64,
    at: Joint,
    /// 録音ごとのモデルの測定
    points: Vec<Vec<Point>>,
    /// 組ごとの音量差（NAM − モデル、dB）
    volumes: BTreeMap<String, f64>,
}

/// 帯域制限の影響を受けない高調波だけを (何番目か, 次数) で返す
fn usable_harmonics(freq: f64) -> impl Iterator<Item = usize> {
    [3.0, 5.0]
        .into_iter()
        .enumerate()
        .filter(move |(_, h)| freq * h <= JOINT_MAX_HZ)
        .map(|(i, _)| i)
}

fn joint_fit(captures: &[Capture], at: Joint, points: Vec<Vec<Point>>) -> JointFit {
    let usable = |p: &Point| p.freq <= JOINT_MAX_HZ;
    let mut sums: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    for (c, ps) in captures.iter().zip(&points) {
        let e = sums.entry(c.volume_group.clone()).or_default();
        for (w, p) in c.want.iter().zip(ps).filter(|(w, _)| usable(w)) {
            e.0 += w.fundamental - p.fundamental;
            e.1 += 1.0;
        }
    }
    let volumes: BTreeMap<String, f64> = sums.into_iter().map(|(k, (s, n))| (k, s / n)).collect();
    let (mut sum, mut weight) = (0.0, 0.0);
    for (c, ps) in captures.iter().zip(&points) {
        let (s, n) = squared_error(c, ps, volumes[&c.volume_group]);
        sum += s;
        weight += n;
    }
    JointFit {
        rms_db: (sum / weight).sqrt(),
        at,
        points,
        volumes,
    }
}

/// 1 本の録音の差の 2 乗和と重みの和
fn squared_error(c: &Capture, points: &[Point], volume_db: f64) -> (f64, f64) {
    let (mut sum, mut weight) = (0.0, 0.0);
    for (w, p) in c.want.iter().zip(points) {
        if w.freq > JOINT_MAX_HZ {
            continue;
        }
        sum += (p.fundamental + volume_db - w.fundamental).powi(2);
        weight += 1.0;
        if !w.harmonics.is_empty() {
            for i in usable_harmonics(w.freq) {
                sum += 0.15 * (p.harmonics[i] - w.harmonics[i]).powi(2);
                weight += 0.15;
            }
        }
    }
    (sum, weight)
}

/// 候補 × 録音を手分けして測り、最も差の小さい候補を返す。
/// `known` と条件が変わらない録音は、測り直さずにその結果を使う
fn best_joint(
    gear: &Gear,
    captures: &[Capture],
    candidates: Vec<Joint>,
    known: Option<&JointFit>,
) -> JointFit {
    let reusable = |j: &Joint, c: usize| {
        known.filter(|k| {
            k.at.log2_volts == j.log2_volts && k.at.knobs(&captures[c]) == j.knobs(&captures[c])
        })
    };
    let jobs: Vec<(usize, usize)> = (0..candidates.len())
        .flat_map(|j| (0..captures.len()).map(move |c| (j, c)))
        .filter(|&(j, c)| reusable(&candidates[j], c).is_none())
        .collect();
    let workers = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let measured: Vec<Vec<Point>> = std::thread::scope(|s| {
        let handles: Vec<_> = jobs
            .chunks(jobs.len().div_ceil(workers).max(1))
            .map(|chunk| {
                let candidates = &candidates;
                s.spawn(move || {
                    chunk
                        .iter()
                        .map(|&(j, c)| {
                            let knobs = candidates[j].knobs(&captures[c]);
                            let volts = candidates[j].log2_volts.exp2();
                            measure(&|x| {
                                let x: Vec<f64> = x.iter().map(|v| v * volts).collect();
                                (gear.run)(&knobs, &x)
                            })
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("測定のスレッドが落ちた"))
            .collect()
    });
    let mut measured = measured.into_iter();
    candidates
        .into_iter()
        .map(|at| {
            let points = (0..captures.len())
                .map(|c| match reusable(&at, c) {
                    Some(k) => k.points[c].clone(),
                    None => measured.next().expect("測定の数が合わない"),
                })
                .collect();
            joint_fit(captures, at, points)
        })
        .min_by(|a, b| a.rms_db.total_cmp(&b.rms_db))
        .expect("候補が無い")
}

/// 今の点から一歩動かした候補。`paired` なら入力感度とつまみを同時に動かす
fn neighbors(at: &Joint, step: f64, level_known: bool, paired: bool) -> Vec<Joint> {
    let moved = |volts: f64, knob: Option<(usize, f64)>| {
        let mut j = at.clone();
        j.log2_volts += 4.0 * volts;
        if let Some((i, d)) = knob {
            j.shared[i] = (j.shared[i] + d).clamp(0.0, 1.0);
        }
        j
    };
    let knob_steps = || (0..at.shared.len()).flat_map(|i| [-step, step].map(|d| Some((i, d))));
    match (paired, level_known) {
        (false, true) => knob_steps().map(|k| moved(0.0, k)).collect(),
        (false, false) => [-step, step]
            .map(|v| moved(v, None))
            .into_iter()
            .chain(knob_steps().map(|k| moved(0.0, k)))
            .collect(),
        (true, true) => vec![],
        (true, false) => [-step, step]
            .into_iter()
            .flat_map(|v| knob_steps().map(move |k| moved(v, k)))
            .collect(),
    }
}

/// つまみ違いの録音をまとめて合わせる
fn compare_jointly(gear: &Gear, args: &[String]) -> Result<()> {
    let mut labels: Vec<String> = vec![];
    let mut captures = vec![];
    let mut sensitivities = vec![];
    for arg in args {
        let (spec, path) = arg
            .split_once(':')
            .with_context(|| format!("「つまみ=値,…:モデル.nam」の形でない: {arg}"))?;
        let mut given: BTreeMap<&str, &str> = BTreeMap::new();
        for pair in spec.split(',') {
            let (k, v) = pair
                .split_once('=')
                .with_context(|| format!("「つまみ=値」の形でない: {pair}"))?;
            if k != "level" && !gear.knobs.contains(&k) {
                bail!("知らないつまみ: {k}（{} と level）", gear.knobs.join("・"));
            }
            given.insert(k, v);
        }
        let mut settings = vec![];
        for knob in gear.knobs {
            let v = given
                .get(knob)
                .with_context(|| format!("{knob} の指定が無い: {arg}"))?;
            settings.push(match v.parse::<f64>() {
                Ok(x) if (0.0..=1.0).contains(&x) => Setting::Fixed(x),
                Ok(x) => bail!("{knob} は 0〜1 の回転角で指定する: {x}"),
                Err(_) => {
                    let label = format!("{knob}={v}");
                    let i = labels.iter().position(|l| *l == label).unwrap_or_else(|| {
                        labels.push(label);
                        labels.len() - 1
                    });
                    Setting::Shared(i)
                }
            });
        }
        let text = std::fs::read_to_string(path).with_context(|| format!("{path} を読めない"))?;
        let nam = NamModel::from_json_at_rate(path, &text, BLOCK, FS)?;
        sensitivities.push(nam.info.input_level_dbu.map(|_| nam.volts_per_fs()));
        // 入力感度は後で合わせるので、NAM にはフルスケール基準の信号をそのまま入れる
        let g = nam.volts_per_fs();
        let want = measure(&|x| run_nam(&nam, &x.iter().map(|v| v * g).collect::<Vec<_>>()));
        captures.push(Capture {
            name: path.rsplit('/').next().unwrap_or(path).to_string(),
            settings,
            volume_group: given.get("level").map_or(path, |v| *v).to_string(),
            want,
        });
    }
    let known = sensitivities[0];
    if sensitivities.iter().any(|s| *s != known) {
        bail!("入力レベルの記録が録音の間で違う（または一部にしか無い）。同じ条件の録音だけを渡す");
    }

    // 入力感度の出発点を変えて、局所解に落ちないようにする
    let starts: Vec<f64> = known.map_or(vec![-2.0, -1.0, 0.0, 1.0, 2.0], |v| vec![v.log2()]);
    let shared = vec![0.5; labels.len()];
    let first = starts
        .into_iter()
        .map(|log2_volts| Joint {
            log2_volts,
            shared: shared.clone(),
        })
        .collect();
    let mut best = best_joint(gear, &captures, first, None);
    for step in [0.2, 0.1, 0.05, 0.025, 0.0125] {
        // まず 1 つずつ動かす。止まったら、入力感度とつまみを同時に動かす。
        // どちらも歪みの量を変えるので、片方ずつでは谷に沿って進めずに途中で止まる
        while let Some(next) = [false, true].into_iter().find_map(|paired| {
            let near = neighbors(&best.at, step, known.is_some(), paired);
            if near.is_empty() {
                return None;
            }
            let next = best_joint(gear, &captures, near, Some(&best));
            (next.rms_db < best.rms_db - 1e-6).then_some(next)
        }) {
            best = next;
        }
    }
    print_joint(&captures, &labels, known.is_some(), &best);
    Ok(())
}

fn print_joint(captures: &[Capture], labels: &[String], level_known: bool, best: &JointFit) {
    println!(
        "入力感度: フルスケール {:.2}V（{}）",
        best.at.log2_volts.exp2(),
        if level_known { "記録" } else { "推定" }
    );
    for (l, v) in labels.iter().zip(&best.at.shared) {
        println!("  {l}: {v:.2}");
    }
    println!("差の実効値: {:.2}dB（{JOINT_MAX_HZ}Hz まで）", best.rms_db);
    println!("録音ごと（音量差は、同じ組なら 0 に近いはず）:");
    for (i, (c, ps)) in captures.iter().zip(&best.points).enumerate() {
        let shared_volume = best.volumes[&c.volume_group];
        let (s, n) = squared_error(c, ps, shared_volume);
        let used = c
            .want
            .iter()
            .zip(ps)
            .filter(|(w, _)| w.freq <= JOINT_MAX_HZ);
        let (d, m) = used.fold((0.0, 0.0), |(d, m), (w, p)| {
            (d + w.fundamental - p.fundamental, m + 1.0)
        });
        println!(
            "  [{i}] {}: 差 {:.2}dB、組の音量からのずれ（NAM − モデル） {:+.2}dB",
            c.name,
            (s / n).sqrt(),
            d / m - shared_volume
        );
    }
    println!(
        "モデル − NAM（dB）。基音、続けて H3・H5。「×」は {JOINT_MAX_HZ}Hz を超え、合わせるのに使わない"
    );
    for k in 0..captures[0].want.len() {
        let w = &captures[0].want[k];
        let mark = if w.freq > JOINT_MAX_HZ { "×" } else { " " };
        let mut line = format!("{:>6}Hz {:>6.1}mFS{mark}", w.freq, w.volts * 1000.0);
        for (c, ps) in captures.iter().zip(&best.points) {
            let (w, p) = (&c.want[k], &ps[k]);
            line += &format!(
                " |{:+6.1}",
                p.fundamental + best.volumes[&c.volume_group] - w.fundamental
            );
            if !w.harmonics.is_empty() {
                let usable: Vec<usize> = usable_harmonics(w.freq).collect();
                for i in 0..w.harmonics.len() {
                    line += &if usable.contains(&i) {
                        format!("{:+6.1}", p.harmonics[i] - w.harmonics[i])
                    } else {
                        format!("{:>6}", "×")
                    };
                }
            }
        }
        println!("{line}");
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [id, captures @ ..] = args.as_slice()
        && captures.iter().any(|a| a.contains('='))
    {
        return compare_jointly(&gear(id)?, captures);
    }
    let [id, path] = args.as_slice() else {
        bail!(
            "使い方: nam_compare <stella|monica|ts808|bd2|bbpreamp|zendrive|bigmuff[-76|-v1|-rh|-gr]> <モデル.nam>\n        nam_compare <同> <つまみ=値,…,level=組:モデル.nam>…"
        );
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
