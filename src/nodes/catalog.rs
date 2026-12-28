//! 製品の一覧（カタログ）と、製品 id からの部品・パラメータ生成。

use std::sync::Arc;

use serde::Serialize;
use vertfx_dsp::circuits::bd2::Bd2;
use vertfx_dsp::circuits::bigmuff::{BigMuff, BigMuffKnobs, BigMuffMods, PART_COUNT};
use vertfx_dsp::circuits::dm2::{Dm2, Dm2Knobs};
use vertfx_dsp::circuits::dumbloid::{Dumbloid, DumbloidKnobs};
use vertfx_dsp::circuits::janray::{JanRay, JanRayKnobs};
use vertfx_dsp::circuits::monica::{Monica, MonicaKnobs};
use vertfx_dsp::circuits::octavia::{Octavia, OctaviaKnobs};
use vertfx_dsp::circuits::stella::{Stella, StellaKnobs};
use vertfx_dsp::circuits::ts808::{Ts808, Ts808Knobs};
use vertfx_dsp::circuits::xotic::{XoticPedal, XoticVariant};
use vertfx_dsp::circuits::zendrive::{Zendrive, ZendriveKnobs};
use vertfx_dsp::core::BASE_RATE;
use vertfx_dsp::core::convolver::{Convolver, Ir};
use vertfx_dsp::core::faust::delay::Delay;
use vertfx_dsp::core::faust::reverb::Reverb;
use vertfx_dsp::core::faust::{ParamMap, boxed_zeroed};
use vertfx_dsp::nam::{NamModel, NamProfile};
use vertfx_dsp::spring::{Spring, SpringKnobs};

use super::impls::{
    Bd2Node, BigMuffNode, DelayNode, Dm2Node, DumbloidNode, IrNode, JanRayNode, MonicaNode,
    NamNode, OctaviaNode, ReverbNode, SpringNode, StellaNode, Ts808Node, XoticNode, ZendriveNode,
};
use super::params::{
    ACBOOSTER_PARAMS, BBPREAMP_PARAMS, BD2_PARAMS, BIGMUFF_PARAMS, DELAY_PARAMS, DM2_PARAMS,
    DUMBLOID_PARAMS, INPUT_PARAMS, JANRAY_PARAMS, LOOPER_PARAMS, MONICA_PARAMS, NAM_CHANNEL_PARAMS,
    NAM_PACK_PARAMS, NAM_PARAMS, OCTAVIA_PARAMS, OUTPUT_PARAMS, RCBOOSTER_PARAMS, REVERB_PARAMS,
    SPRING_PARAMS, STELLA_PARAMS, SWITCHER_PARAMS, TS808_PARAMS, ZENDRIVE_PARAMS,
    bigmuff_unit_scale,
};
use super::presets::{Preset, presets_of};
use super::{NodeDsp, ParamSpec};
use crate::assets::nampack::NamPack;

fn nam_params(m: &NamModel) -> &'static [ParamSpec] {
    if m.has_clean_channel() {
        NAM_CHANNEL_PARAMS
    } else {
        NAM_PARAMS
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Product {
    pub id: String,
    pub genre: &'static str,
    pub name: String,
    pub subtitle: String,
    pub params: &'static [ParamSpec],
    pub presets: Vec<Preset>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face_title: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub knob_order: Option<&'static [&'static str]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub knob_layout: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub knob_ticks: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_size: Option<[u16; 2]>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dk_solver: bool,
    /// NAM パック内の表示用 `.nam` ファイル名一覧（`params["variant"]` のインデックス順）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<String>,
}

mod gear_catalog {
    include!(concat!(env!("OUT_DIR"), "/gear_catalog.rs"));
}

/// `resources/gear/*/gear.toml` から生成された全製品 ID（`nam:*`・`ir:*` を含む）
pub fn gear_product_ids() -> Vec<&'static str> {
    gear_catalog::GEAR_PRODUCTS.iter().map(|p| p.id).collect()
}

/// ノードの部品を作るのに要る、起動時・アップロード時に読み込んだもの
#[derive(Clone, Default)]
pub struct Resources {
    pub nams: Vec<NamModel>,
    pub irs: Vec<Arc<Ir>>,
    pub nam_packs: Vec<Arc<NamPack>>,
}

impl Resources {
    fn create_xotic(variant: XoticVariant, max_block: usize) -> Box<dyn NodeDsp> {
        let mut pedal = Box::new(XoticPedal::new(variant, BASE_RATE as f64, max_block));
        let knobs = variant.default_knobs();
        pedal.set_knobs(knobs);
        pedal.jump_to_target();
        Box::new(XoticNode { pedal, knobs })
    }

    /// 製品の一覧
    pub fn catalog(&self) -> Vec<Product> {
        let mut list = vec![
            Product {
                id: "input".into(),
                genre: "io",
                name: "INPUT".into(),
                subtitle: "音の入力 · WAV / インターフェース".into(),
                params: INPUT_PARAMS,
                presets: vec![],
                face_title: None,
                knob_order: None,
                knob_layout: None,
                knob_ticks: None,
                preview_size: None,
                dk_solver: false,
                variants: vec![],
            },
            Product {
                id: "output".into(),
                genre: "io",
                name: "OUTPUT".into(),
                subtitle: "音の出力 · ブラウザ / インターフェース".into(),
                params: OUTPUT_PARAMS,
                presets: vec![],
                face_title: None,
                knob_order: None,
                knob_layout: None,
                knob_ticks: None,
                preview_size: None,
                dk_solver: false,
                variants: vec![],
            },
        ];

        for meta in gear_catalog::GEAR_PRODUCTS {
            if meta.id == "nam:*" {
                for m in &self.nams {
                    list.push(Product {
                        id: format!("nam:{}", m.name),
                        genre: meta.genre,
                        name: meta.name.replace("{name}", &m.name),
                        subtitle: meta
                            .subtitle
                            .replace("{architecture}", &m.info.architecture),
                        params: nam_params(m),
                        presets: vec![],
                        face_title: meta.face_title,
                        knob_order: meta.knob_order,
                        knob_layout: meta.knob_layout,
                        knob_ticks: meta.knob_ticks,
                        preview_size: meta.preview_size,
                        dk_solver: meta.dk_solver,
                        variants: vec![],
                    });
                }
                for pack in &self.nam_packs {
                    list.push(Product {
                        id: pack.kind(),
                        genre: meta.genre,
                        name: pack.name.clone(),
                        subtitle: format!("NAM パック（{} ファイル）", pack.variants.len()),
                        params: NAM_PACK_PARAMS,
                        presets: vec![],
                        face_title: meta.face_title,
                        knob_order: meta.knob_order,
                        knob_layout: meta.knob_layout,
                        knob_ticks: meta.knob_ticks,
                        preview_size: meta.preview_size,
                        dk_solver: false,
                        variants: pack.variant_labels(),
                    });
                }
            } else if meta.id == "ir:*" {
                for ir in &self.irs {
                    list.push(Product {
                        id: format!("ir:{}", ir.name),
                        genre: meta.genre,
                        name: meta.name.replace("{name}", &ir.name),
                        subtitle: meta.subtitle.replace("{name}", &ir.name),
                        params: &[],
                        presets: vec![],
                        face_title: meta.face_title,
                        knob_order: meta.knob_order,
                        knob_layout: meta.knob_layout,
                        knob_ticks: meta.knob_ticks,
                        preview_size: meta.preview_size,
                        dk_solver: meta.dk_solver,
                        variants: vec![],
                    });
                }
            } else {
                let params = self
                    .params_of(meta.id)
                    .unwrap_or_else(|| panic!("gear.toml に未知の製品 {} がある", meta.id));
                list.push(Product {
                    id: meta.id.into(),
                    genre: meta.genre,
                    name: meta.name.into(),
                    subtitle: meta.subtitle.into(),
                    params,
                    presets: presets_of(meta.id),
                    face_title: meta.face_title,
                    knob_order: meta.knob_order,
                    knob_layout: meta.knob_layout,
                    knob_ticks: meta.knob_ticks,
                    preview_size: meta.preview_size,
                    dk_solver: meta.dk_solver,
                    variants: vec![],
                });
            }
        }

        list.push(Product {
            id: "switcher".into(),
            genre: "routing",
            name: "ループスイッチャー".into(),
            subtitle: "4 ループ · SEND と RETURN の間にペダルを挟み、踏んだループだけ通す".into(),
            params: SWITCHER_PARAMS,
            presets: vec![],
            face_title: None,
            knob_order: None,
            knob_layout: None,
            knob_ticks: None,
            preview_size: Some([380, 196]),
            dk_solver: false,
            variants: vec![],
        });
        list.push(Product {
            id: "looper".into(),
            genre: "routing",
            name: "ルーパー".into(),
            subtitle: "トラック数無制限 · 共通長（最長 5 分）· 重ね録りと取り消し".into(),
            params: LOOPER_PARAMS,
            presets: vec![],
            face_title: None,
            knob_order: None,
            knob_layout: None,
            knob_ticks: None,
            preview_size: Some([340, 152]),
            variants: vec![],
            dk_solver: false,
        });
        list
    }

    /// 製品の ParamSpec（知らない製品なら None）
    pub fn params_of(&self, kind: &str) -> Option<&'static [ParamSpec]> {
        Some(match kind {
            "input" => INPUT_PARAMS,
            "output" => OUTPUT_PARAMS,
            "bd2" => BD2_PARAMS,
            "ts808" => TS808_PARAMS,
            "janray" => JANRAY_PARAMS,
            "acbooster" => ACBOOSTER_PARAMS,
            "rcbooster" => RCBOOSTER_PARAMS,
            "bbpreamp" => BBPREAMP_PARAMS,
            "stella" => STELLA_PARAMS,
            "monica" => MONICA_PARAMS,
            "zendrive" => ZENDRIVE_PARAMS,
            "dumbloid" => DUMBLOID_PARAMS,
            "octavia" => OCTAVIA_PARAMS,
            "bigmuff" => BIGMUFF_PARAMS,
            "reverb" => REVERB_PARAMS,
            "spring" => SPRING_PARAMS,
            "delay" => DELAY_PARAMS,
            "dm2" => DM2_PARAMS,
            "switcher" => SWITCHER_PARAMS,
            "looper" => LOOPER_PARAMS,
            k => {
                if let Some(name) = k.strip_prefix("nam:") {
                    nam_params(self.nams.iter().find(|m| m.name == name)?)
                } else if let Some(pack_id) = k.strip_prefix("nampack:") {
                    self.nam_packs.iter().find(|p| p.id == pack_id)?;
                    NAM_PACK_PARAMS
                } else {
                    let name = k.strip_prefix("ir:")?;
                    self.irs.iter().find(|ir| ir.name == name)?;
                    &[]
                }
            }
        })
    }

    /// 製品のパラメータ値を範囲に収める（NAM パックの `variant` は件数に合わせて整数に丸める）
    pub fn clamp_param(&self, kind: &str, spec: &ParamSpec, v: f64) -> f64 {
        if let Some(pack_id) = kind.strip_prefix("nampack:")
            && spec.id == "variant"
            && let Some(pack) = self.nam_packs.iter().find(|p| p.id == pack_id)
        {
            let max = pack.variants.len().saturating_sub(1) as f64;
            let raw = if v.is_finite() { v.round() } else { 0.0 };
            return raw.clamp(0.0, max);
        }
        spec.clamp(v)
    }

    /// NAM パックの指定バリアントを読み込んで `NodeDsp` と種別を返す（制御スレッドで呼ぶ）
    pub fn create_nam_pack_with_profile(
        &self,
        pack_id: &str,
        variant: usize,
        max_block: usize,
    ) -> anyhow::Result<(Box<dyn NodeDsp>, NamProfile)> {
        let pack = self
            .nam_packs
            .iter()
            .find(|p| p.id == pack_id)
            .ok_or_else(|| anyhow::anyhow!("NAM パックが見つかりません: {pack_id}"))?;
        let model = pack.load_variant(variant, max_block)?;
        let profile = model.profile();
        Ok((Box::new(NamNode::new_pack(model, max_block)), profile))
    }

    /// NAM パックの指定バリアントを読み込んで `NodeDsp` を作る（制御スレッドで呼ぶ）
    pub fn create_nam_pack(
        &self,
        pack_id: &str,
        variant: usize,
        max_block: usize,
    ) -> anyhow::Result<Box<dyn NodeDsp>> {
        self.create_nam_pack_with_profile(pack_id, variant, max_block)
            .map(|(dsp, _)| dsp)
    }

    /// 読み込み済みの単体 NAM モデルを参照する
    pub fn nam_model(&self, name: &str) -> Option<&NamModel> {
        self.nams.iter().find(|m| m.name == name)
    }

    /// NAM パックのバリアントファイル名（例: `0000.nam`）を返す
    pub fn nam_pack_variant_file(&self, pack_id: &str, variant: usize) -> Option<&str> {
        self.nam_packs
            .iter()
            .find(|p| p.id == pack_id)
            .and_then(|p| p.variants.get(variant))
            .map(|v| v.file.as_str())
    }

    /// 部品を作る（重いものもあるので制御スレッドで呼ぶ）。知らない製品なら None
    pub fn create(&self, kind: &str, max_block: usize) -> Option<Box<dyn NodeDsp>> {
        Some(match kind {
            "bd2" => Box::new(Bd2Node {
                bd2: Bd2::new(max_block),
            }),
            "ts808" => {
                let mut ts = Box::new(Ts808::new(BASE_RATE as f64, max_block));
                let knobs = Ts808Knobs {
                    drive: TS808_PARAMS[0].default,
                    tone: TS808_PARAMS[1].default,
                    level: TS808_PARAMS[2].default,
                };
                ts.set_knobs(knobs);
                ts.jump_to_target();
                Box::new(Ts808Node { ts, knobs })
            }
            "janray" => {
                let mut jr = Box::new(JanRay::new(BASE_RATE as f64, max_block));
                let knobs = JanRayKnobs {
                    volume: JANRAY_PARAMS[0].default,
                    treble: JANRAY_PARAMS[1].default,
                    bass: JANRAY_PARAMS[2].default,
                    gain: JANRAY_PARAMS[3].default,
                };
                jr.set_knobs(knobs);
                jr.jump_to_target();
                Box::new(JanRayNode { jr, knobs })
            }
            "acbooster" => Self::create_xotic(XoticVariant::AcBooster, max_block),
            "rcbooster" => Self::create_xotic(XoticVariant::RcBooster, max_block),
            "bbpreamp" => Self::create_xotic(XoticVariant::BbPreamp, max_block),
            "stella" => {
                let mut st = Box::new(Stella::new(BASE_RATE as f64, max_block));
                let knobs = StellaKnobs {
                    volume: STELLA_PARAMS[0].default,
                    gain: STELLA_PARAMS[1].default,
                    treble: STELLA_PARAMS[2].default,
                    bass: STELLA_PARAMS[3].default,
                };
                st.set_knobs(knobs);
                st.jump_to_target();
                Box::new(StellaNode { st, knobs })
            }
            "monica" => {
                let mut mn = Box::new(Monica::new(BASE_RATE as f64, max_block));
                let knobs = MonicaKnobs {
                    volume: MONICA_PARAMS[0].default,
                    tone: MONICA_PARAMS[1].default,
                    gain: MONICA_PARAMS[2].default,
                    low_boost: MONICA_PARAMS[3].default,
                };
                mn.set_knobs(knobs);
                mn.jump_to_target();
                Box::new(MonicaNode { mn, knobs })
            }
            "zendrive" => {
                let mut zd = Box::new(Zendrive::new(BASE_RATE as f64, max_block));
                let knobs = ZendriveKnobs {
                    volume: ZENDRIVE_PARAMS[0].default,
                    gain: ZENDRIVE_PARAMS[1].default,
                    tone: ZENDRIVE_PARAMS[2].default,
                    voice: ZENDRIVE_PARAMS[3].default,
                };
                zd.set_knobs(knobs);
                zd.jump_to_target();
                Box::new(ZendriveNode { zd, knobs })
            }
            "dumbloid" => {
                let mut dm = Box::new(Dumbloid::new(BASE_RATE as f64, max_block));
                let knobs = DumbloidKnobs {
                    volume: DUMBLOID_PARAMS[0].default,
                    drive: DUMBLOID_PARAMS[1].default,
                    tone: DUMBLOID_PARAMS[2].default,
                    accent: DUMBLOID_PARAMS[3].default,
                    jazz: DUMBLOID_PARAMS[4].default >= 0.5,
                };
                dm.set_knobs(knobs);
                dm.jump_to_target();
                Box::new(DumbloidNode { dm, knobs })
            }
            "octavia" => {
                let mut oct = Box::new(Octavia::new(BASE_RATE as f64, max_block));
                let knobs = OctaviaKnobs {
                    boost: OCTAVIA_PARAMS[0].default,
                    volume: OCTAVIA_PARAMS[1].default,
                };
                oct.set_knobs(knobs);
                oct.jump_to_target();
                Box::new(OctaviaNode { oct, knobs })
            }
            "bigmuff" => {
                let mut bm = Box::new(BigMuff::new(BASE_RATE as f64, max_block));
                let knobs = BigMuffKnobs {
                    volume: BIGMUFF_PARAMS[0].default,
                    tone: BIGMUFF_PARAMS[1].default,
                    sustain: BIGMUFF_PARAMS[2].default,
                };
                let part_scale: [f64; PART_COUNT] = std::array::from_fn(|i| {
                    let p = &BIGMUFF_PARAMS[3 + i];
                    bigmuff_unit_scale(p.unit)
                        .unwrap_or_else(|| panic!("{} の単位 {} を SI に直せない", p.id, p.unit))
                });
                let mods = BigMuffMods::default();
                bm.set_knobs(knobs);
                bm.set_mods(mods);
                bm.jump_to_target();
                Box::new(BigMuffNode {
                    bm,
                    knobs,
                    mods,
                    part_scale,
                })
            }
            "reverb" => {
                // SAFETY: Reverb は Faust が生成した数値だけの構造体。init で全部の欄を設定する
                let mut dsp: Box<Reverb> = unsafe { boxed_zeroed() };
                dsp.init(BASE_RATE as i32);
                let mut map = ParamMap::default();
                Reverb::build_user_interface_static(&mut map);
                Box::new(ReverbNode {
                    idx: ["decay", "tone", "mix"].map(|n| map.index(n)),
                    dsp,
                })
            }
            "spring" => {
                let mut dsp = Box::new(Spring::new(BASE_RATE as f64));
                let knobs = SpringKnobs {
                    dwell: SPRING_PARAMS[0].default,
                    mix: SPRING_PARAMS[1].default,
                    tone: SPRING_PARAMS[2].default,
                };
                dsp.set_knobs(knobs);
                dsp.jump_to_target();
                Box::new(SpringNode { dsp, knobs })
            }
            "delay" => {
                // SAFETY: Delay は Faust が生成した数値だけの構造体。init で全部の欄を設定する
                let mut dsp: Box<Delay> = unsafe { boxed_zeroed() };
                dsp.init(BASE_RATE as i32);
                let mut map = ParamMap::default();
                Delay::build_user_interface_static(&mut map);
                Box::new(DelayNode {
                    idx: ["time", "feedback", "tone", "mix"].map(|n| map.index(n)),
                    dsp,
                })
            }
            "dm2" => {
                let mut dm2 = Box::new(Dm2::new(BASE_RATE as f64, max_block));
                let knobs = Dm2Knobs {
                    repeat_rate: DM2_PARAMS[0].default,
                    echo: DM2_PARAMS[1].default,
                    intensity: DM2_PARAMS[2].default,
                };
                dm2.set_knobs(knobs);
                dm2.jump_to_target();
                Box::new(Dm2Node { dm2, knobs })
            }
            k => {
                if let Some(name) = k.strip_prefix("nam:") {
                    let m = self.nams.iter().find(|m| m.name == name)?;
                    Box::new(NamNode::new(m.clone(), max_block))
                } else if let Some(pack_id) = k.strip_prefix("nampack:") {
                    self.create_nam_pack(pack_id, 0, max_block).ok()?
                } else {
                    let name = k.strip_prefix("ir:")?;
                    let ir = self.irs.iter().find(|ir| ir.name == name)?;
                    let conv = Convolver::new(vec![ir.clone()]).ok()?;
                    Box::new(IrNode { conv })
                }
            }
        })
    }
}
