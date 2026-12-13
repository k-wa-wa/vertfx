//! 下回り: どの層からも使う原子変数。

use std::sync::atomic::{AtomicU32, Ordering};

/// f32 を原子的に読み書きする
#[derive(Default)]
pub struct AtomicF32(AtomicU32);

impl AtomicF32 {
    pub fn new(v: f32) -> Self {
        Self(AtomicU32::new(v.to_bits()))
    }
    pub fn load(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }
    pub fn store(&self, v: f32) {
        self.0.store(v.to_bits(), Ordering::Relaxed);
    }
    /// 今より大きいときだけ書く
    pub fn fetch_max(&self, v: f32) {
        let mut cur = self.0.load(Ordering::Relaxed);
        while v > f32::from_bits(cur) {
            match self.0.compare_exchange_weak(
                cur,
                v.to_bits(),
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(c) => cur = c,
            }
        }
    }
    /// 読んでから `reset` に戻す
    pub fn take(&self, reset: f32) -> f32 {
        f32::from_bits(self.0.swap(reset.to_bits(), Ordering::Relaxed))
    }
}
