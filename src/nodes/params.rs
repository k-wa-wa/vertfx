//! 各製品のつまみ・パラメータ定義（`*_PARAMS`）。

use super::{Display, ParamSpec, Scale, choice, db, dial, spec, switch};

pub const INPUT_PARAMS: &[ParamSpec] = &[db("input_db", "入力レベル", -24.0, 18.0)];
pub const OUTPUT_PARAMS: &[ParamSpec] = &[db("master_db", "マスター", -40.0, 6.0)];
/// ループスイッチャーの各ループの ON / OFF（順番はループの番号。realtime のスイッチャーがこの順で読む）
pub const SWITCHER_PARAMS: &[ParamSpec] = &[
    switch("loop1", "LOOP 1"),
    switch("loop2", "LOOP 2"),
    switch("loop3", "LOOP 3"),
    switch("loop4", "LOOP 4"),
];
/// ルーパーのつまみ（ループの音量だけ。realtime のルーパーが 0 番から読む）
pub const LOOPER_PARAMS: &[ParamSpec] = &[db("level", "レベル", -40.0, 6.0)];

/// BD-2 のつまみと改造。並びは Bd2Node::set_param の番号と合わせる
pub const BD2_PARAMS: &[ParamSpec] = &[
    dial("gain", "GAIN", 0.5),
    dial("tone", "TONE", 0.5),
    dial("level", "LEVEL", 0.5),
    spec(
        "tone_cap_nf",
        "トーン C15",
        "nF",
        (10.0, 150.0, 18.0),
        Scale::Linear,
        Display::Value,
        true,
    ),
    spec(
        "diode_is",
        "ダイオード Is",
        "A",
        (1e-20, 1e-4, 2.52e-9),
        Scale::Log,
        Display::Value,
        true,
    ),
    spec(
        "diode_n",
        "ダイオード n",
        "",
        (1.0, 4.0, 1.752),
        Scale::Linear,
        Display::Value,
        true,
    ),
    spec(
        "jfet_idss",
        "JFET IDSS",
        "mA",
        (0.1, 10.0, 4.0),
        Scale::Log,
        Display::Value,
        true,
    ),
    spec(
        "jfet_vp",
        "JFET |Vp|",
        "V",
        (0.2, 3.0, 0.8),
        Scale::Linear,
        Display::Value,
        true,
    ),
];

pub const NAM_PARAMS: &[ParamSpec] = &[
    db("input_db", "INPUT", -24.0, 24.0),
    db("output_db", "OUTPUT", -24.0, 24.0),
];
/// クリーンチャンネルを持つ NAM のつまみ。並びは NamNode::set_param の番号と合わせる
pub const NAM_CHANNEL_PARAMS: &[ParamSpec] = &[
    NAM_PARAMS[0],
    NAM_PARAMS[1],
    choice("channel", "CHANNEL", ["CLEAN", "LEAD"], 0.0),
];
/// `NAM_PACK_PARAMS` 内の `variant` の位置（`NodeShared` や `set_param` で参照する）
pub const NAM_PACK_VARIANT_IDX: usize = 2;
/// 複数 `.nam` をまとめた NAM パックのつまみ。
/// `variant` はファイル一覧の 0 始まりインデックスで、通常のつまみではなく詳細パネルの一覧から選ぶ
pub const NAM_PACK_PARAMS: &[ParamSpec] = &[
    NAM_PARAMS[0],
    NAM_PARAMS[1],
    spec(
        "variant",
        "MODEL",
        "",
        (
            0.0,
            (crate::assets::nampack::MAX_NAM_ENTRIES - 1) as f64,
            0.0,
        ),
        Scale::Linear,
        Display::Value,
        true,
    ),
];

/// TS808 のつまみ。並びは Ts808Node::set_param の番号と合わせる
pub const TS808_PARAMS: &[ParamSpec] = &[
    dial("drive", "OVERDRIVE", 0.5),
    dial("tone", "TONE", 0.5),
    dial("level", "LEVEL", 0.7),
];

/// Jan Ray のつまみ。並びは JanRayNode::set_param の番号と合わせる
pub const JANRAY_PARAMS: &[ParamSpec] = &[
    dial("volume", "VOLUME", 0.1),
    dial("treble", "TREBLE", 0.5),
    dial("bass", "BASS", 0.5),
    dial("gain", "GAIN", 0.5),
];

const fn xotic_params(vol_default: f64) -> [ParamSpec; 4] {
    [
        dial("gain", "GAIN", 0.5),
        dial("treble", "TREBLE", 0.5),
        dial("volume", "VOLUME", vol_default),
        dial("bass", "BASS", 0.5),
    ]
}

/// Xotic 3 兄弟のつまみ。並びは XoticNode::set_param の番号と合わせる
pub const ACBOOSTER_PARAMS: &[ParamSpec] = &xotic_params(0.15);
pub const RCBOOSTER_PARAMS: &[ParamSpec] = &xotic_params(0.15);
pub const BBPREAMP_PARAMS: &[ParamSpec] = &xotic_params(0.2);

/// Virtues Stella（推定）のつまみ。並びは StellaNode::set_param の番号と合わせる（実機表記・左上から時計/行順）
pub const STELLA_PARAMS: &[ParamSpec] = &[
    dial("volume", "Volume", 0.5),
    dial("gain", "Gain", 0.65),
    dial("treble", "Treble", 0.5),
    dial("bass", "Bass", 0.5),
];

/// スプリングリバーブのつまみ。並びは SpringNode::set_param の番号と合わせる（Fender 6G15 の並び）
pub const SPRING_PARAMS: &[ParamSpec] = &[
    dial("dwell", "DWELL", 0.5),
    dial("mix", "MIX", 0.35),
    dial("tone", "TONE", 0.6),
];

/// Virtues monica（推定）のつまみと上面トリム。並びは MonicaNode::set_param の番号と合わせる
pub const MONICA_PARAMS: &[ParamSpec] = &[
    dial("volume", "Volume", 0.5),
    dial("tone", "Tone", 0.5),
    dial("gain", "Gain", 0.5),
    spec(
        "low_boost",
        "Low Boost",
        "",
        (0.0, 1.0, 0.5),
        Scale::Linear,
        Display::Dial,
        true,
    ),
];

/// Zendrive のつまみ。並びは ZendriveNode::set_param の番号と合わせる（実機表記）
pub const ZENDRIVE_PARAMS: &[ParamSpec] = &[
    dial("volume", "Volume", 0.1),
    dial("gain", "Gain", 0.5),
    dial("tone", "Tone", 0.5),
    dial("voice", "Voice", 0.5),
];

/// Dumbloid Special のつまみとスイッチ。並びは DumbloidNode::set_param の番号と合わせる
pub const DUMBLOID_PARAMS: &[ParamSpec] = &[
    dial("volume", "Volume", 0.025),
    dial("drive", "Drive", 0.5),
    dial("tone", "Tone", 0.5),
    dial("accent", "Accent", 0.5),
    switch("jazz", "JAZZ"),
];

/// Octavia のつまみ。並びは OctaviaNode::set_param の番号と合わせる（実機表記・左から BOOST・VOLUME）
pub const OCTAVIA_PARAMS: &[ParamSpec] =
    &[dial("boost", "BOOST", 0.5), dial("volume", "VOLUME", 0.5)];

/// リバーブのつまみ。並びは ReverbNode::set_param の番号と合わせる
pub const REVERB_PARAMS: &[ParamSpec] = &[
    spec(
        "decay",
        "長さ",
        "s",
        (0.3, 10.0, 2.5),
        Scale::Log,
        Display::Value,
        false,
    ),
    dial("tone", "明るさ", 0.5),
    dial("mix", "ミックス", 0.25),
];

/// ディレイのつまみ。並びは DelayNode::set_param の番号と合わせる
pub const DELAY_PARAMS: &[ParamSpec] = &[
    spec(
        "time",
        "時間",
        "ms",
        (20.0, 2000.0, 400.0),
        Scale::Log,
        Display::Value,
        false,
    ),
    dial("feedback", "繰り返し", 0.37),
    dial("tone", "トーン", 0.5),
    dial("mix", "ミックス", 0.3),
];

/// DM-2 のつまみ。並びは Dm2Node::set_param の番号と合わせる
pub const DM2_PARAMS: &[ParamSpec] = &[
    dial("repeat_rate", "REPEAT RATE", 0.35),
    dial("echo", "ECHO", 0.5),
    dial("intensity", "INTENSITY", 0.35),
];

/// Big Muff の交換できる部品（抵抗・コンデンサ）。値はつまみの単位（Ω・kΩ・pF・nF・µF）で持つ
const fn bm_part(
    id: &'static str,
    label: &'static str,
    unit: &'static str,
    range: (f64, f64, f64),
) -> ParamSpec {
    spec(id, label, unit, range, Scale::Log, Display::Value, true)
}

/// Big Muff π のつまみと改造。並びは BigMuffNode::set_param の番号と合わせる。
/// 3 番から 37 番の部品は `vertfx_dsp::circuits::bigmuff::PARTS` と同じ順（既定値は V3 の部品表）
pub const BIGMUFF_PARAMS: &[ParamSpec] = &[
    dial("volume", "VOLUME", 0.5),
    dial("tone", "TONE", 0.5),
    dial("sustain", "SUSTAIN", 0.5),
    // 入力段（Q4）
    bm_part("r2", "R2 入力", "kΩ", (4.7, 220.0, 39.0)),
    bm_part("c1", "C1 入力", "µF", (0.01, 22.0, 1.0)),
    bm_part("r14", "R14 バイアス", "kΩ", (10.0, 470.0, 47.0)),
    bm_part("r9", "R9 帰還", "kΩ", (47.0, 2200.0, 470.0)),
    bm_part("c10", "C10 帰還", "pF", (47.0, 4700.0, 470.0)),
    bm_part("r13", "R13 コレクタ", "kΩ", (2.2, 150.0, 10.0)),
    bm_part("r22", "R22 エミッタ", "Ω", (10.0, 1000.0, 100.0)),
    bm_part("c4", "C4 結合", "µF", (0.01, 10.0, 1.0)),
    bm_part("r23", "R23 SUSTAIN 下", "kΩ", (0.1, 10.0, 1.0)),
    // 1 段目のクリッピング段（Q3）
    bm_part("c5", "C5 結合", "nF", (4.7, 2200.0, 100.0)),
    bm_part("r19", "R19 入力", "kΩ", (1.0, 100.0, 10.0)),
    bm_part("r20", "R20 バイアス", "kΩ", (10.0, 1000.0, 100.0)),
    bm_part("r17", "R17 帰還", "kΩ", (47.0, 2200.0, 470.0)),
    bm_part("c12", "C12 帰還", "pF", (47.0, 4700.0, 470.0)),
    bm_part("c6", "C6 クリップ直列", "µF", (0.01, 10.0, 1.0)),
    bm_part("r18", "R18 コレクタ", "kΩ", (2.2, 150.0, 10.0)),
    bm_part("r21", "R21 エミッタ", "Ω", (10.0, 1000.0, 150.0)),
    // 2 段目のクリッピング段（Q2）
    bm_part("c13", "C13 結合", "nF", (4.7, 2200.0, 100.0)),
    bm_part("r12", "R12 入力", "kΩ", (1.0, 100.0, 10.0)),
    bm_part("r16", "R16 バイアス", "kΩ", (10.0, 1000.0, 100.0)),
    bm_part("r15", "R15 帰還", "kΩ", (47.0, 2200.0, 470.0)),
    bm_part("c11", "C11 帰還", "pF", (47.0, 4700.0, 470.0)),
    bm_part("c7", "C7 クリップ直列", "µF", (0.01, 10.0, 1.0)),
    bm_part("r11", "R11 コレクタ", "kΩ", (2.2, 150.0, 10.0)),
    bm_part("r10", "R10 エミッタ", "Ω", (10.0, 1000.0, 150.0)),
    // トーン回路
    bm_part("r8", "R8 ローパス", "kΩ", (4.7, 220.0, 39.0)),
    bm_part("c8", "C8 ローパス", "nF", (1.0, 220.0, 10.0)),
    bm_part("r5", "R5 ハイパス", "kΩ", (4.7, 220.0, 22.0)),
    bm_part("c9", "C9 ハイパス", "nF", (0.1, 100.0, 4.0)),
    // 出力段（Q1）
    bm_part("c3", "C3 結合", "nF", (4.7, 2200.0, 100.0)),
    bm_part("r7", "R7 バイアス上", "kΩ", (100.0, 2200.0, 430.0)),
    bm_part("r3", "R3 バイアス下", "kΩ", (22.0, 470.0, 100.0)),
    bm_part("r6", "R6 コレクタ", "kΩ", (2.2, 47.0, 15.0)),
    bm_part("r4", "R4 エミッタ", "kΩ", (0.33, 33.0, 3.3)),
    bm_part("c2", "C2 出力", "nF", (4.7, 2200.0, 100.0)),
    // 半導体（4 本ずつまとめて替える）
    spec(
        "diode_is",
        "ダイオード Is",
        "A",
        (1e-20, 1e-4, 2.52e-9),
        Scale::Log,
        Display::Value,
        true,
    ),
    spec(
        "diode_n",
        "ダイオード n",
        "",
        (1.0, 4.0, 1.752),
        Scale::Linear,
        Display::Value,
        true,
    ),
    spec(
        "hfe",
        "トランジスタ hFE",
        "",
        (20.0, 2000.0, 500.0),
        Scale::Log,
        Display::Value,
        true,
    ),
];

/// Big Muff の部品パラメータの単位を SI（Ω・F）に直す倍率。知らない単位なら None
pub(crate) fn bigmuff_unit_scale(unit: &str) -> Option<f64> {
    match unit {
        "Ω" => Some(1.0),
        "kΩ" => Some(1e3),
        "pF" => Some(1e-12),
        "nF" => Some(1e-9),
        "µF" => Some(1e-6),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vertfx_dsp::circuits::bigmuff::{BigMuffMods, Kind, PART_COUNT, PARTS, V3};

    /// 部品パラメータの並び・単位・既定値が DSP 側の部品表（V3）とそろっている
    #[test]
    fn bigmuff_params_match_parts_table() {
        assert_eq!(BIGMUFF_PARAMS.len(), 3 + PART_COUNT + 3);
        for (i, part) in PARTS.iter().enumerate() {
            let p = &BIGMUFF_PARAMS[3 + i];
            assert_eq!(p.id, part.name().to_lowercase(), "{i} 番目の部品");
            let scale = bigmuff_unit_scale(p.unit).expect("知っている単位");
            let ohm = matches!(p.unit, "Ω" | "kΩ");
            assert_eq!(ohm, part.kind() == Kind::R, "{} の単位", p.id);
            let si = p.default * scale;
            assert!((si / V3[*part] - 1.0).abs() < 1e-9, "{} の既定値", p.id);
            assert!(p.min < p.default && p.default < p.max, "{} の範囲", p.id);
        }
        let d = BigMuffMods::default();
        let semi = &BIGMUFF_PARAMS[3 + PART_COUNT..];
        assert_eq!(
            [semi[0].id, semi[1].id, semi[2].id],
            ["diode_is", "diode_n", "hfe"]
        );
        assert_eq!(semi[0].default, d.diode_is);
        assert_eq!(semi[1].default, d.diode_n);
        assert_eq!(semi[2].default, d.hfe);
    }
}
