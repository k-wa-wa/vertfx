//! 製品の一覧（カタログ）と、製品 id からの部品・パラメータ生成。

use std::sync::Arc;

use serde::Serialize;
use vertfx_dsp::circuits::bd2::Bd2;
use vertfx_dsp::circuits::bigmuff::{BigMuff, BigMuffKnobs, BigMuffMods, PART_COUNT};
use vertfx_dsp::circuits::deluxe::{Deluxe, DeluxeKnobs};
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
use vertfx_dsp::core::faust::cab::Cab;
use vertfx_dsp::core::faust::delay::Delay;
use vertfx_dsp::core::faust::reverb::Reverb;
use vertfx_dsp::core::faust::{ParamMap, boxed_zeroed};
use vertfx_dsp::nam::NamModel;
use vertfx_dsp::spring::{Spring, SpringKnobs};

use super::impls::{
    Bd2Node, BigMuffNode, CabEqNode, DelayNode, DeluxeNode, Dm2Node, DumbloidNode, IrNode,
    JanRayNode, MonicaNode, NamNode, OctaviaNode, ReverbNode, SpringNode, StellaNode, Ts808Node,
    XoticNode, ZendriveNode,
};
use super::params::{
    ACBOOSTER_PARAMS, BBPREAMP_PARAMS, BD2_PARAMS, BIGMUFF_PARAMS, DELAY_PARAMS, DELUXE_PARAMS,
    DM2_PARAMS, DUMBLOID_PARAMS, INPUT_PARAMS, JANRAY_PARAMS, MONICA_PARAMS, NAM_PARAMS,
    OCTAVIA_PARAMS, OUTPUT_PARAMS, RCBOOSTER_PARAMS, REVERB_PARAMS, SPRING_PARAMS, STELLA_PARAMS,
    SWITCHER_PARAMS, TS808_PARAMS, ZENDRIVE_PARAMS, bigmuff_unit_scale,
};
use super::presets::{Preset, presets_of};
use super::{AMP_PREROLL_SEC, NodeDsp, ParamSpec};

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
}

mod gear_catalog {
    include!(concat!(env!("OUT_DIR"), "/gear_catalog.rs"));
}

/// ノードの部品を作るのに要る、起動時に読み込んだもの
pub struct Resources {
    pub nams: Vec<NamModel>,
    pub irs: Vec<Arc<Ir>>,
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
                subtitle: "WAV の音源か、オーディオインターフェースの入力チャンネル".into(),
                params: INPUT_PARAMS,
                presets: vec![],
                face_title: None,
                knob_order: None,
                knob_layout: None,
                knob_ticks: None,
                preview_size: None,
                dk_solver: false,
            },
            Product {
                id: "output".into(),
                genre: "io",
                name: "OUTPUT".into(),
                subtitle:
                    "ブラウザか、オーディオインターフェースの出力チャンネル · マスター・リミッター"
                        .into(),
                params: OUTPUT_PARAMS,
                presets: vec![],
                face_title: None,
                knob_order: None,
                knob_layout: None,
                knob_ticks: None,
                preview_size: None,
                dk_solver: false,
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
                        params: NAM_PARAMS,
                        presets: vec![],
                        face_title: meta.face_title,
                        knob_order: meta.knob_order,
                        knob_layout: meta.knob_layout,
                        knob_ticks: meta.knob_ticks,
                        preview_size: meta.preview_size,
                        dk_solver: meta.dk_solver,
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
        });
        list
    }

    /// 製品の ParamSpec（知らない製品なら None）
    pub fn params_of(&self, kind: &str) -> Option<&'static [ParamSpec]> {
        Some(match kind {
            "input" => INPUT_PARAMS,
            "output" => OUTPUT_PARAMS,
            "bd2" => BD2_PARAMS,
            "deluxe" => DELUXE_PARAMS,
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
            "cab_eq" => &[],
            "reverb" => REVERB_PARAMS,
            "spring" => SPRING_PARAMS,
            "delay" => DELAY_PARAMS,
            "dm2" => DM2_PARAMS,
            "switcher" => SWITCHER_PARAMS,
            k => {
                if let Some(name) = k.strip_prefix("nam:") {
                    self.nams.iter().find(|m| m.name == name)?;
                    NAM_PARAMS
                } else {
                    let name = k.strip_prefix("ir:")?;
                    self.irs.iter().find(|ir| ir.name == name)?;
                    &[]
                }
            }
        })
    }

    /// 部品を作る（重いものもあるので制御スレッドで呼ぶ）。知らない製品なら None
    pub fn create(&self, kind: &str, max_block: usize) -> Option<Box<dyn NodeDsp>> {
        Some(match kind {
            "bd2" => Box::new(Bd2Node {
                bd2: Bd2::new(max_block),
            }),
            "deluxe" => {
                let fs = BASE_RATE as f64;
                let mut amp = Box::new(Deluxe::new(fs, max_block));
                let knobs = DeluxeKnobs {
                    volume: DELUXE_PARAMS[0].default,
                    treble: DELUXE_PARAMS[1].default,
                    bass: DELUXE_PARAMS[2].default,
                };
                amp.set_knobs(knobs);
                amp.preroll(AMP_PREROLL_SEC, fs);
                Box::new(DeluxeNode { amp, knobs })
            }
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
            "cab_eq" => {
                let mut cab = Box::new(Cab::new());
                cab.init(BASE_RATE as i32);
                Box::new(CabEqNode { cab })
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
                    Box::new(NamNode {
                        model: m.clone(),
                        in_gain: 1.0,
                        out_gain: 1.0,
                        x: vec![0.0; max_block],
                        y: vec![0.0; max_block],
                    })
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
