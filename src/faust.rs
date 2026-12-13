//! `faust -lang rust` が生成するコードが前提とする型・トレイトと、生成コードの取り込み。

#![allow(dead_code)]

use std::collections::HashMap;

pub type FaustFloat = f64;
pub type F32 = f32;
pub type F64 = f64;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ParamIndex(pub i32);

pub trait Meta {
    fn declare(&mut self, key: &str, value: &str);
}

pub trait UI<T> {
    fn open_tab_box(&mut self, _label: &str) {}
    fn open_horizontal_box(&mut self, _label: &str) {}
    fn open_vertical_box(&mut self, _label: &str) {}
    fn close_box(&mut self) {}
    fn add_button(&mut self, _label: &str, _param: ParamIndex) {}
    fn add_check_button(&mut self, _label: &str, _param: ParamIndex) {}
    fn add_vertical_slider(
        &mut self,
        label: &str,
        param: ParamIndex,
        init: T,
        min: T,
        max: T,
        step: T,
    );
    fn add_horizontal_slider(
        &mut self,
        label: &str,
        param: ParamIndex,
        init: T,
        min: T,
        max: T,
        step: T,
    );
    fn add_num_entry(&mut self, label: &str, param: ParamIndex, init: T, min: T, max: T, step: T);
    fn add_horizontal_bargraph(&mut self, _label: &str, _param: ParamIndex, _min: T, _max: T) {}
    fn add_vertical_bargraph(&mut self, _label: &str, _param: ParamIndex, _min: T, _max: T) {}
    fn declare(&mut self, _param: Option<ParamIndex>, _key: &str, _value: &str) {}
}

/// 生成コードが実装するトレイト（faust-types クレートと同じ形）
pub trait FaustDsp {
    type T;
    fn new() -> Self
    where
        Self: Sized;
    fn metadata(&self, m: &mut dyn Meta);
    fn get_sample_rate(&self) -> i32;
    fn get_num_inputs(&self) -> i32;
    fn get_num_outputs(&self) -> i32;
    fn class_init(sample_rate: i32)
    where
        Self: Sized;
    fn instance_reset_params(&mut self);
    fn instance_clear(&mut self);
    fn instance_constants(&mut self, sample_rate: i32);
    fn instance_init(&mut self, sample_rate: i32);
    fn init(&mut self, sample_rate: i32);
    fn build_user_interface(&self, ui_interface: &mut dyn UI<Self::T>);
    fn build_user_interface_static(ui_interface: &mut dyn UI<Self::T>)
    where
        Self: Sized;
    fn get_param(&self, param: ParamIndex) -> Option<Self::T>;
    fn set_param(&mut self, param: ParamIndex, value: Self::T);
    fn compute(&mut self, count: i32, inputs: &[&[Self::T]], outputs: &mut [&mut [Self::T]]);
}

/// Faust のパラメータ名から ParamIndex を引く表を作る。
#[derive(Default, Debug)]
pub struct ParamMap {
    pub params: HashMap<String, (ParamIndex, FaustFloat)>,
}

impl ParamMap {
    pub fn index(&self, name: &str) -> ParamIndex {
        self.params
            .get(name)
            .unwrap_or_else(|| panic!("Faust のパラメータ {name} が無い"))
            .0
    }
}

impl UI<FaustFloat> for ParamMap {
    fn add_vertical_slider(
        &mut self,
        label: &str,
        p: ParamIndex,
        init: f64,
        _: f64,
        _: f64,
        _: f64,
    ) {
        self.params.insert(label.to_string(), (p, init));
    }
    fn add_horizontal_slider(
        &mut self,
        label: &str,
        p: ParamIndex,
        init: f64,
        _: f64,
        _: f64,
        _: f64,
    ) {
        self.params.insert(label.to_string(), (p, init));
    }
    fn add_num_entry(&mut self, label: &str, p: ParamIndex, init: f64, _: f64, _: f64, _: f64) {
        self.params.insert(label.to_string(), (p, init));
    }
}

macro_rules! faust_module {
    ($modname:ident, $file:literal) => {
        // Faust の生成コードは手で直せないため、生成コード向けの警告を抑止する
        #[allow(
            non_snake_case,
            non_camel_case_types,
            non_upper_case_globals,
            unused_parens,
            unused_mut,
            unused_variables,
            unused_imports,
            dead_code,
            clippy::all,
            clippy::pedantic,
            clippy::undocumented_unsafe_blocks,
            clippy::dbg_macro,
            clippy::todo
        )]
        pub mod $modname {
            use super::*;
            include!(concat!(env!("OUT_DIR"), "/", $file));
        }
    };
}

faust_module!(bd2_core, "bd2_core.rs");
faust_module!(bd2_post, "bd2_post.rs");
faust_module!(cab, "cab.rs");
faust_module!(reverb, "reverb.rs");
faust_module!(delay, "delay.rs");

/// Faust が生成した部品を、0 で埋めた状態でヒープに直接作る。
/// 遅延線の配列が大きい（ディレイは約 1MB）ので、`Box::new(T::new())` だとスタックで組み立てるときにあふれることがある。
///
/// # Safety
/// T は Faust が生成した構造体（数値と数値の配列だけを持つ）に限る。0 のビット列がどの欄にも正しい値になる。
/// 作った後に `init` を呼んで、全部の欄を設定し直す。
pub unsafe fn boxed_zeroed<T>() -> Box<T> {
    // SAFETY: 呼ぶ側が、T が数値だけからなる構造体であることを保証する
    unsafe { Box::<T>::new_zeroed().assume_init() }
}
