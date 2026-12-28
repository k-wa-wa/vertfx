//! 各機材を `serve` と同じ条件（既定 32 フレーム・48 kHz・演奏に近い音源）で実測するコマンド。

use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use vertfx_dsp::core::BASE_RATE;
use vertfx_dsp::nam::NamProfile;

use crate::assets::{load_irs, load_nams, nampack::load_nam_packs, wav};
use crate::nodes::{NodeDsp, ParamSpec, Resources};
use crate::realtime::rig::weights::{
    EFFECT_WEIGHTS, GearWeight, IR_WEIGHT, base_weight_entry, nam_profile_weight,
};
use crate::realtime::{CpuSet, MAX_BLOCK, apply_process_affinity};

pub struct MeasureOptions<'a> {
    pub samples_dir: &'a Path,
    pub irs_dir: &'a Path,
    pub bundled_nams_dir: &'a Path,
    pub user_nams_dir: &'a Path,
    pub seconds: f64,
    pub warmup_seconds: f64,
    pub block: usize,
    pub evict_kib: usize,
    pub only: &'a [String],
    pub cpu: Option<&'a str>,
}

struct Stats {
    p50: f64,
    p95: f64,
    max: f64,
    failures: u64,
}

enum TargetSource {
    Catalog(String),
    NamDirect {
        name: String,
        profile: NamProfile,
    },
    NamPack {
        pack_id: String,
        variant: usize,
        label: String,
        profile: NamProfile,
    },
}

struct Target {
    id: String,
    detail: String,
    source: TargetSource,
    current: GearWeight,
}

fn heavy_param_value(kind: &str, spec: &ParamSpec) -> f64 {
    if spec.advanced && spec.id != "low_boost" {
        return spec.default;
    }
    match spec.id {
        "gain" | "drive" | "sustain" | "boost" | "dwell" | "intensity" | "feedback" | "mix"
        | "voice" | "accent" | "echo" | "low_boost" | "time" | "decay" => spec.max,
        "repeat_rate" if kind == "dm2" => spec.min,
        "jazz" => spec.max,
        _ => spec.default,
    }
}

fn has_heavy_diff(kind: &str, specs: &[ParamSpec]) -> bool {
    specs
        .iter()
        .any(|s| (heavy_param_value(kind, s) - s.default).abs() > 1e-12)
}

fn apply_params(dsp: &mut dyn NodeDsp, kind: &str, specs: &[ParamSpec], heavy: bool) {
    for (i, s) in specs.iter().enumerate() {
        let v = if heavy {
            heavy_param_value(kind, s)
        } else {
            s.default
        };
        dsp.set_param(i, v);
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64) * p / 100.0).ceil() as usize;
    sorted[idx.clamp(1, sorted.len()) - 1]
}

/// ブロックの合間に触るメモリ。パッチの中では、他の機材がキャッシュを使って追い出し合う。
/// 1 台だけを続けて回すと係数や履歴がキャッシュに残り、実際より速く見える（NAM は約半分になる）。
struct Evictor(Vec<u64>);

impl Evictor {
    fn new(kib: usize) -> Self {
        Self(vec![0; kib * 1024 / 8])
    }

    /// キャッシュライン（64 バイト）ごとに読み書きする
    fn run(&mut self) {
        for v in self.0.iter_mut().step_by(8) {
            *v = black_box(*v).wrapping_add(1);
        }
        black_box(&self.0);
    }
}

fn run_one(
    dsp: &mut dyn NodeDsp,
    input: &[f64],
    block: usize,
    warmup_blocks: usize,
    measure_blocks: usize,
    evictor: &mut Evictor,
) -> Stats {
    let mut in_buf = vec![0.0f64; block];
    let mut out_buf = vec![0.0f64; block];
    let deadline_secs = block as f64 / BASE_RATE as f64;
    let mut pos = 0usize;
    let mut fill = |dst: &mut [f64]| {
        for x in dst.iter_mut() {
            *x = input[pos];
            pos += 1;
            if pos >= input.len() {
                pos = 0;
            }
        }
    };

    for _ in 0..warmup_blocks {
        fill(&mut in_buf);
        dsp.process(black_box(&in_buf), black_box(&mut out_buf));
        black_box(&out_buf);
    }

    let fail_before = dsp.failures();
    let mut loads = Vec::with_capacity(measure_blocks);
    for _ in 0..measure_blocks {
        evictor.run();
        fill(&mut in_buf);
        let t0 = Instant::now();
        dsp.process(black_box(&in_buf), black_box(&mut out_buf));
        let elapsed = t0.elapsed().as_secs_f64();
        black_box(&out_buf);
        loads.push(elapsed / deadline_secs * 100.0);
    }
    let failures = dsp.failures().saturating_sub(fail_before);
    loads.sort_by(f64::total_cmp);
    Stats {
        p50: percentile(&loads, 50.0),
        p95: percentile(&loads, 95.0),
        max: loads.last().copied().unwrap_or(0.0),
        failures,
    }
}

fn create_target_dsp(
    res: &Resources,
    target: &Target,
    max_block: usize,
) -> Result<Box<dyn NodeDsp>> {
    match &target.source {
        TargetSource::Catalog(kind) => res
            .create(kind, max_block)
            .with_context(|| format!("機材 {kind} を作成できない")),
        TargetSource::NamDirect { name, .. } => res
            .create(&format!("nam:{name}"), max_block)
            .with_context(|| format!("NAM モデル {name} を作成できない")),
        TargetSource::NamPack {
            pack_id,
            variant,
            label,
            ..
        } => res
            .create_nam_pack(pack_id, *variant, max_block)
            .with_context(|| format!("NAM パック {pack_id} の {label} を作成できない")),
    }
}

fn parse_only_filters(only: &[String]) -> Vec<String> {
    only.iter()
        .flat_map(|s| s.split(','))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn build_all_targets(res: &Resources) -> Result<(Vec<Target>, Vec<NamProfile>)> {
    let mut targets = Vec::new();
    for &(kind, entry) in EFFECT_WEIGHTS {
        targets.push(Target {
            id: kind.to_string(),
            detail: String::new(),
            source: TargetSource::Catalog(kind.to_string()),
            current: entry,
        });
    }

    if let Some(ir) = res.irs.first() {
        targets.push(Target {
            id: "ir".to_string(),
            detail: ir.name.clone(),
            source: TargetSource::Catalog(format!("ir:{}", ir.name)),
            current: IR_WEIGHT,
        });
    } else {
        bail!("IR が 1 本も無いため ir を測れない（--irs を確認する）");
    }

    let mut nam_reps: BTreeMap<NamProfile, Target> = BTreeMap::new();
    for m in &res.nams {
        let profile = m.profile();
        nam_reps.entry(profile).or_insert_with(|| Target {
            id: profile.id().to_string(),
            detail: format!("{} ({})", m.name, m.shape_key()),
            source: TargetSource::NamDirect {
                name: m.name.clone(),
                profile,
            },
            current: nam_profile_weight(profile),
        });
    }
    // 全種別の代表が揃うまでだけ、軽量な inspect_variant_profile でパックを走査する。
    for pack in &res.nam_packs {
        if nam_reps.len() == NamProfile::ALL.len() {
            break;
        }
        eprintln!(
            "NAM パックを走査中: {}（{} ファイル）",
            pack.id,
            pack.variants.len()
        );
        for (idx, v) in pack.variants.iter().enumerate() {
            if nam_reps.len() == NamProfile::ALL.len() {
                break;
            }
            let profile = pack
                .inspect_variant_profile(idx)
                .with_context(|| format!("NAM パック {} の {} を判定できない", pack.id, v.label))?;
            if let std::collections::btree_map::Entry::Vacant(e) = nam_reps.entry(profile) {
                let model = pack.load_variant(idx, MAX_BLOCK).with_context(|| {
                    format!("NAM パック {} の {} を読み込めない", pack.id, v.label)
                })?;
                e.insert(Target {
                    id: profile.id().to_string(),
                    detail: format!("nampack:{}/{} ({})", pack.id, v.label, model.shape_key()),
                    source: TargetSource::NamPack {
                        pack_id: pack.id.clone(),
                        variant: idx,
                        label: v.label.clone(),
                        profile,
                    },
                    current: nam_profile_weight(profile),
                });
            }
        }
    }

    let mut missing_profiles = Vec::new();
    for &profile in NamProfile::ALL {
        if let Some(t) = nam_reps.remove(&profile) {
            targets.push(t);
        } else {
            missing_profiles.push(profile);
        }
    }
    Ok((targets, missing_profiles))
}

fn resolve_nampack_target(res: &Resources, spec: &str) -> Result<Target> {
    let rest = spec
        .strip_prefix("nampack:")
        .expect("nampack: で始まる指定");
    let (pack_id, variant_spec) = match rest.split_once(':') {
        Some((id, v)) => (id, Some(v)),
        None => (rest, None),
    };
    let pack = res
        .nam_packs
        .iter()
        .find(|p| p.id == pack_id)
        .with_context(|| format!("指定された NAM パックが見つからない: {pack_id}"))?;
    let idx = match variant_spec {
        None => 0,
        Some(v) => {
            if let Ok(i) = v.parse::<usize>() {
                if i >= pack.variants.len() {
                    bail!(
                        "NAM パック {pack_id} のバリアント番号 {i} が範囲外（0..{}）",
                        pack.variants.len()
                    );
                }
                i
            } else {
                pack.variants
                    .iter()
                    .position(|item| item.file == v || item.label == v)
                    .with_context(|| format!("NAM パック {pack_id} に {v} が見つからない"))?
            }
        }
    };
    let v = &pack.variants[idx];
    let model = pack
        .load_variant(idx, MAX_BLOCK)
        .with_context(|| format!("NAM パック {pack_id} の {} を読み込めない", v.label))?;
    let profile = model.profile();
    Ok(Target {
        id: spec.to_string(),
        detail: format!("{} / {} ({})", profile.id(), v.label, model.shape_key()),
        source: TargetSource::NamPack {
            pack_id: pack.id.clone(),
            variant: idx,
            label: v.label.clone(),
            profile,
        },
        current: nam_profile_weight(profile),
    })
}

fn select_targets(res: &Resources, filters: &[String]) -> Result<(Vec<Target>, Vec<NamProfile>)> {
    if filters.is_empty() {
        return build_all_targets(res);
    }

    let mut selected = Vec::new();
    let mut unmatched = Vec::new();
    let mut all_cache: Option<(Vec<Target>, Vec<NamProfile>)> = None;

    for f in filters {
        if let Some(entry) = base_weight_entry(f) {
            if let Some(ir_name) = f.strip_prefix("ir:") {
                if !res.irs.iter().any(|ir| ir.name == ir_name) {
                    bail!("指定された IR が見つからない: {f}");
                }
                selected.push(Target {
                    id: f.clone(),
                    detail: ir_name.to_string(),
                    source: TargetSource::Catalog(f.clone()),
                    current: entry,
                });
            } else {
                selected.push(Target {
                    id: f.clone(),
                    detail: String::new(),
                    source: TargetSource::Catalog(f.clone()),
                    current: entry,
                });
            }
        } else if f == "ir" {
            let ir = res
                .irs
                .first()
                .context("IR が 1 本も無いため ir を測れない（--irs を確認する）")?;
            selected.push(Target {
                id: "ir".to_string(),
                detail: ir.name.clone(),
                source: TargetSource::Catalog(format!("ir:{}", ir.name)),
                current: IR_WEIGHT,
            });
        } else if f.starts_with("nampack:") {
            selected.push(resolve_nampack_target(res, f)?);
        } else if let Some(nam_name) = f.strip_prefix("nam:")
            && let Some(model) = res.nam_model(nam_name)
        {
            let profile = model.profile();
            selected.push(Target {
                id: f.clone(),
                detail: format!("{} ({})", profile.id(), model.shape_key()),
                source: TargetSource::NamDirect {
                    name: nam_name.to_string(),
                    profile,
                },
                current: nam_profile_weight(profile),
            });
        } else {
            let (all, _) = match &all_cache {
                Some(c) => c,
                None => {
                    let built = build_all_targets(res)?;
                    all_cache.insert(built)
                }
            };
            if let Some(src) = all.iter().find(|t| t.id == *f) {
                let source = match &src.source {
                    TargetSource::Catalog(k) => TargetSource::Catalog(k.clone()),
                    TargetSource::NamDirect { name, profile } => TargetSource::NamDirect {
                        name: name.clone(),
                        profile: *profile,
                    },
                    TargetSource::NamPack {
                        pack_id,
                        variant,
                        label,
                        profile,
                    } => TargetSource::NamPack {
                        pack_id: pack_id.clone(),
                        variant: *variant,
                        label: label.clone(),
                        profile: *profile,
                    },
                };
                selected.push(Target {
                    id: src.id.clone(),
                    detail: src.detail.clone(),
                    source,
                    current: src.current,
                });
            } else {
                unmatched.push(f.clone());
            }
        }
    }
    if !unmatched.is_empty() {
        bail!("指定された機材が見つからない: {}", unmatched.join(", "));
    }
    let missing = all_cache.map(|(_, m)| m).unwrap_or_default();
    Ok((selected, missing))
}

pub fn measure_weights(opts: &MeasureOptions<'_>) -> Result<()> {
    if opts.block == 0 || opts.block > MAX_BLOCK {
        bail!("--block は 1..={MAX_BLOCK} の範囲で指定する");
    }
    if !opts.seconds.is_finite() || opts.seconds <= 0.0 {
        bail!("--seconds は正の数で指定する");
    }
    if !opts.warmup_seconds.is_finite() || opts.warmup_seconds < 0.0 {
        bail!("--warmup-seconds は 0 以上で指定する");
    }
    if let Some(cpu) = opts.cpu {
        let set = CpuSet::parse(cpu)?;
        apply_process_affinity(&set)?;
    }

    let samples = wav::load_dir(opts.samples_dir)?;
    let sample = samples
        .first()
        .with_context(|| format!("{} に WAV が無い", opts.samples_dir.display()))?;
    let input: Vec<f64> = sample.frames.iter().map(|&v| v as f64).collect();
    if input.is_empty() {
        bail!("音源 {} が空である", sample.name);
    }

    let irs: Vec<_> = load_irs(opts.irs_dir)?.into_iter().map(Arc::new).collect();
    // 部品は serve と同じ MAX_BLOCK で作り、process の呼び出し長だけを opts.block にする
    let nams = load_nams(opts.bundled_nams_dir, opts.user_nams_dir, MAX_BLOCK)?;
    let nam_packs = load_nam_packs(opts.user_nams_dir);
    let res = Resources {
        nams,
        irs,
        nam_packs,
    };

    let filters = parse_only_filters(opts.only);
    if !opts.only.is_empty() && filters.is_empty() {
        bail!("--only に有効な機材名を指定する");
    }
    let (targets, missing_profiles) = select_targets(&res, &filters)?;

    let warmup_blocks =
        ((opts.warmup_seconds * BASE_RATE as f64) / opts.block as f64).round() as usize;
    let measure_blocks = ((opts.seconds * BASE_RATE as f64) / opts.block as f64)
        .ceil()
        .max(1.0) as usize;

    let mut evictor = Evictor::new(opts.evict_kib);
    println!(
        "条件: 48 kHz / {} フレーム / 各設定 {:.2} 秒（ウォームアップ {:.2} 秒） / キャッシュ追い出し {} KiB / 音源: {} / CPU 固定: {}",
        opts.block,
        opts.seconds,
        opts.warmup_seconds,
        opts.evict_kib,
        sample.name,
        opts.cpu.unwrap_or("なし")
    );
    println!(
        "目標: src/realtime/rig/weights.rs へ写す値は「推奨(%)」（既定・重い側の p95 の大きい方を切り上げ）\n"
    );
    println!(
        "{:<22} {:<6} {:>9} {:>9} {:>9} {:>8} {:<8} {:>8}  備考",
        "機材", "設定", "中央値%", "p95%", "最大%", "現在表%", "状態", "推奨%"
    );
    println!("{}", "-".repeat(104));

    let mut recommended: Vec<(String, usize, GearWeight, String)> = Vec::new();

    for target in &targets {
        let specs = match &target.source {
            TargetSource::Catalog(kind) => res.params_of(kind).unwrap_or(&[]),
            TargetSource::NamDirect { name, .. } => {
                res.params_of(&format!("nam:{name}")).unwrap_or(&[])
            }
            TargetSource::NamPack { pack_id, .. } => {
                res.params_of(&format!("nampack:{pack_id}")).unwrap_or(&[])
            }
        };
        let kind_for_params = match &target.source {
            TargetSource::Catalog(k) => k.as_str(),
            _ => &target.id,
        };

        let mut dsp_default = create_target_dsp(&res, target, MAX_BLOCK)?;
        apply_params(dsp_default.as_mut(), kind_for_params, specs, false);
        let default_stats = run_one(
            dsp_default.as_mut(),
            &input,
            opts.block,
            warmup_blocks,
            measure_blocks,
            &mut evictor,
        );
        let mut worst_p95 = default_stats.p95;
        let mut failures = default_stats.failures;

        let state = if target.current.measured {
            "実測"
        } else {
            "未測定"
        };
        println!(
            "{:<22} {:<6} {:>9.1} {:>9.1} {:>9.1} {:>8} {:<8} {:>8}  {}",
            target.id,
            "既定",
            default_stats.p50,
            default_stats.p95,
            default_stats.max,
            target.current.weight,
            state,
            "",
            target.detail,
        );

        if has_heavy_diff(kind_for_params, specs) {
            let mut dsp_heavy = create_target_dsp(&res, target, MAX_BLOCK)?;
            apply_params(dsp_heavy.as_mut(), kind_for_params, specs, true);
            let heavy_stats = run_one(
                dsp_heavy.as_mut(),
                &input,
                opts.block,
                warmup_blocks,
                measure_blocks,
                &mut evictor,
            );
            worst_p95 = worst_p95.max(heavy_stats.p95);
            failures += heavy_stats.failures;
            let rec = (worst_p95.ceil() as usize).max(1);
            println!(
                "{:<22} {:<6} {:>9.1} {:>9.1} {:>9.1} {:>8} {:<8} {:>8}",
                "", "重い側", heavy_stats.p50, heavy_stats.p95, heavy_stats.max, "", "", rec,
            );
        } else {
            let rec = (worst_p95.ceil() as usize).max(1);
            println!(
                "{:<22} {:<6} {:>9} {:>9} {:>9} {:>8} {:<8} {:>8}",
                "", "採用", "", "", "", "", "", rec
            );
        }

        let rec = (worst_p95.ceil() as usize).max(1);
        let note = match (target.detail.is_empty(), failures > 0) {
            (true, false) => String::new(),
            (false, false) => target.detail.clone(),
            (true, true) => format!("未収束 {failures} 回"),
            (false, true) => format!("{} / 未収束 {failures} 回", target.detail),
        };
        recommended.push((target.id.clone(), rec, target.current, note));
    }

    println!("\n=== 表へ写す値（p95 最大の切り上げ %） ===");
    for (id, rec, cur, note) in &recommended {
        let diff = *rec as isize - cur.weight as isize;
        let suffix = if note.is_empty() {
            String::new()
        } else {
            format!("  // {note}")
        };
        println!(
            "{id:<22} => {rec:>3}  (現在 {:>3}, 差 {diff:+3}){suffix}",
            cur.weight
        );
    }

    if filters.is_empty() && !missing_profiles.is_empty() {
        println!("\n=== モデルが無いため未計測の NAM 種別 ===");
        for p in missing_profiles {
            println!("- {} ({})", p.id(), p.label());
        }
    }
    Ok(())
}
