//! 製品のジャンル一覧とプリセット（改造の候補）。

use std::collections::BTreeMap;

use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct Preset {
    pub label: String,
    pub values: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Genre {
    pub id: &'static str,
    pub name: &'static str,
}

/// 追加の一覧に出すジャンル（並び順）
pub const GENRES: &[Genre] = &[
    Genre {
        id: "io",
        name: "入出力",
    },
    Genre {
        id: "drive",
        name: "歪み",
    },
    Genre {
        id: "amp",
        name: "アンプ",
    },
    Genre {
        id: "cab",
        name: "キャビネット",
    },
    Genre {
        id: "space",
        name: "空間系",
    },
    Genre {
        id: "routing",
        name: "ルーティング",
    },
];

fn preset(label: &str, values: &[(&str, f64)]) -> Preset {
    Preset {
        label: label.to_string(),
        values: values.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
    }
}

pub(crate) fn presets_of(id: &str) -> Vec<Preset> {
    match id {
        // 改造の候補。ダイオードは Vf(1mA) がそれらしくなる値（resources/gear/bd2/model.md）
        "bd2" => vec![
            preset("C15 18nF（純正）", &[("tone_cap_nf", 18.0)]),
            preset("C15 33nF", &[("tone_cap_nf", 33.0)]),
            preset("C15 68nF", &[("tone_cap_nf", 68.0)]),
            preset("C15 86nF（Phat）", &[("tone_cap_nf", 86.0)]),
            preset("C15 100nF", &[("tone_cap_nf", 100.0)]),
            preset(
                "1SS133（純正）",
                &[("diode_is", 2.52e-9), ("diode_n", 1.752)],
            ),
            preset("ゲルマ 1N34A", &[("diode_is", 1.4e-7), ("diode_n", 1.3)]),
            preset("ショットキー", &[("diode_is", 4e-10), ("diode_n", 1.05)]),
            preset("赤色 LED", &[("diode_is", 5e-18), ("diode_n", 2.0)]),
            preset("J201（純正）", &[("jfet_idss", 0.6), ("jfet_vp", 0.8)]),
            preset("2SK184-GR", &[("jfet_idss", 4.0), ("jfet_vp", 0.7)]),
            preset("2N5457", &[("jfet_idss", 3.0), ("jfet_vp", 1.8)]),
        ],
        "bigmuff" => bigmuff_presets(),
        _ => vec![],
    }
}

/// Big Muff の改造の候補。年代違いの定数（部品をまとめて替える）と、ダイオード・トランジスタの候補
fn bigmuff_presets() -> Vec<Preset> {
    use super::params::{BIGMUFF_PARAMS, bigmuff_unit_scale};
    use vertfx_dsp::circuits::bigmuff::{PARTS, VARIANTS};
    let mut out: Vec<Preset> = VARIANTS
        .iter()
        .map(|(name, values)| Preset {
            label: name.to_string(),
            values: PARTS
                .iter()
                .enumerate()
                .map(|(i, &part)| {
                    let p = &BIGMUFF_PARAMS[3 + i];
                    let scale = bigmuff_unit_scale(p.unit).expect("知っている単位");
                    (p.id.to_string(), values[part] / scale)
                })
                .collect(),
        })
        .collect();
    // ダイオードは BD-2 と同じ候補（Vf(1mA) がそれらしくなる値。resources/gear/bd2/model.md）
    out.extend([
        preset(
            "1N914（純正）",
            &[("diode_is", 2.52e-9), ("diode_n", 1.752)],
        ),
        preset("ゲルマ 1N34A", &[("diode_is", 1.4e-7), ("diode_n", 1.3)]),
        preset("ショットキー", &[("diode_is", 4e-10), ("diode_n", 1.05)]),
        preset("赤色 LED", &[("diode_is", 5e-18), ("diode_n", 2.0)]),
        preset("hFE 150", &[("hfe", 150.0)]),
        preset("hFE 300", &[("hfe", 300.0)]),
        preset("hFE 500（純正 2N5088 相当）", &[("hfe", 500.0)]),
        preset("hFE 1000", &[("hfe", 1000.0)]),
    ]);
    out
}
