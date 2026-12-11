//! 真空管の電流の式。どれも滑らか（微分が連続）で、ニュートン法に使うヤコビアンも返す。
//!
//! - 12AX7: Dempwolf & Zölzer, "A Physically-motivated Triode Model for Circuit Simulations",
//!   DAFx-11。表 1 の RSD-1 の値を使う。グリッド電流も実測に合わせてある。
//! - 12AT7: Koren の式。値は Koren のライブラリ（Koren_Tubes.cir）の `12AT7`（Tom Mitchell の当てはめ）。
//! - 6V6GT: Koren の五極管の式（PENTODE1）。値は同ライブラリの `6V6-GTA`（GE のデータシート）。
//! - Koren の式のグリッド電流（ダイオード + RGI 2kΩ）は、同じ形のなめらかな式で近似する。

#[inline]
pub fn softplus(z: f64) -> f64 {
    if z > 30.0 {
        z
    } else if z < -30.0 {
        z.exp()
    } else {
        z.exp().ln_1p()
    }
}

#[inline]
pub fn sigmoid(z: f64) -> f64 {
    1.0 / (1.0 + (-z).exp())
}

/// softplus(z) と sigmoid(z)（softplus の微分）を、指数関数 1 回で求める
#[inline]
pub fn softplus_d(z: f64) -> (f64, f64) {
    if z > 30.0 {
        (z, 1.0)
    } else if z < -30.0 {
        let e = z.exp();
        (e, e)
    } else {
        let e = z.exp();
        let one_e = 1.0 + e;
        // e が小さいときだけ精度のよい ln_1p を使う（ln の方が速い）
        let sp = if e < 1e-4 { e.ln_1p() } else { one_e.ln() };
        (sp, e / one_e)
    }
}

/// x^e とその微分（x <= 0 では 0）。powf より速い exp(e ln x) で求める
#[inline]
fn pow_d(x: f64, e: f64) -> (f64, f64) {
    if x <= 0.0 {
        (0.0, 0.0)
    } else {
        let y = (e * x.ln()).exp();
        (y, e * y / x)
    }
}

/// 三極管の電流と微分
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TriodeOut {
    /// グリッド電流（グリッド → カソード）
    pub ig: f64,
    pub dig_dvg: f64,
    /// プレート電流（プレート → カソード）
    pub ip: f64,
    pub dip_dvg: f64,
    pub dip_dvp: f64,
}

/// Dempwolf の三極管モデル
#[derive(Copy, Clone, Debug)]
pub struct Dempwolf {
    pub g: f64,
    pub mu: f64,
    pub gamma: f64,
    pub c: f64,
    pub gg: f64,
    pub xi: f64,
    pub cg: f64,
    pub ig0: f64,
}

/// 論文の表 1、RSD-1 の 12AX7
pub const TUBE_12AX7: Dempwolf = Dempwolf {
    g: 2.242e-3,
    mu: 103.2,
    gamma: 1.26,
    c: 3.40,
    gg: 6.177e-4,
    xi: 1.314,
    cg: 9.901,
    ig0: 8.025e-8,
};

impl Dempwolf {
    /// グリッド電流とその微分（グリッド・カソード間電圧だけで決まる）
    #[inline]
    pub fn grid(&self, vgk: f64) -> (f64, f64) {
        let (spg, sgg) = softplus_d(self.cg * vgk);
        let (bg, dbg) = pow_d(spg / self.cg, self.xi);
        (self.gg * bg + self.ig0, self.gg * dbg * sgg)
    }

    /// Ik = G (log(1 + e^{C (Vp/µ + Vg)}) / C)^γ,  Ig = Gg (log(1 + e^{Cg Vg}) / Cg)^ξ + Ig0,  Ip = Ik - Ig
    #[inline]
    pub fn eval(&self, vgk: f64, vpk: f64) -> TriodeOut {
        let (spk, sgk) = softplus_d(self.c * (vpk / self.mu + vgk));
        let (bk, dbk) = pow_d(spk / self.c, self.gamma);
        let ik = self.g * bk;
        let dik = self.g * dbk * sgk;
        let (spg, sgg) = softplus_d(self.cg * vgk);
        let (bg, dbg) = pow_d(spg / self.cg, self.xi);
        let ig = self.gg * bg + self.ig0;
        let dig = self.gg * dbg * sgg;
        TriodeOut {
            ig,
            dig_dvg: dig,
            ip: ik - ig,
            dip_dvg: dik - dig,
            dip_dvp: dik / self.mu,
        }
    }
}

/// Koren のモデルのグリッド電流（ダイオード + 直列抵抗 RGI）のなめらかな近似
#[derive(Copy, Clone, Debug)]
pub struct GridDiode {
    /// 直列抵抗 RGI
    pub r: f64,
    /// 立ち上がりの電圧
    pub v0: f64,
    /// 立ち上がりの鋭さ（1/V）
    pub k: f64,
}

/// RGI = 2kΩ、IS = 1nA のダイオードを、0.33V から立ち上がる折れ線のなめらかな形で近似する
pub const GRID_RGI_2K: GridDiode = GridDiode {
    r: 2000.0,
    v0: 0.33,
    k: 20.0,
};

impl GridDiode {
    #[inline]
    pub fn eval(&self, vgk: f64) -> (f64, f64) {
        let (sp, sg) = softplus_d(self.k * (vgk - self.v0));
        (sp / (self.k * self.r), sg / self.r)
    }
}

/// Koren の三極管モデル（プレート電流のみ。グリッド電流は GridDiode で足す）
#[derive(Copy, Clone, Debug)]
pub struct KorenTriode {
    pub mu: f64,
    pub ex: f64,
    pub kg1: f64,
    pub kp: f64,
    pub kvb: f64,
    pub grid: GridDiode,
}

/// Koren_Tubes.cir の 12AT7（Tom Mitchell）
pub const TUBE_12AT7: KorenTriode = KorenTriode {
    mu: 67.49,
    ex: 1.234,
    kg1: 419.1,
    kp: 213.96,
    kvb: 300.0,
    grid: GRID_RGI_2K,
};

impl KorenTriode {
    /// E1 = Vp/kp log(1 + e^{kp (1/µ + Vg / sqrt(kvb + Vp²))}),  Ip = 2 E1^ex / kg1（E1 > 0）
    #[inline]
    pub fn eval(&self, vgk: f64, vpk: f64) -> TriodeOut {
        let s2 = self.kvb + vpk * vpk;
        let s = s2.sqrt();
        let (sp, sg) = softplus_d(self.kp * (1.0 / self.mu + vgk / s));
        let e1 = vpk / self.kp * sp;
        let de1_dvg = vpk * sg / s;
        let de1_dvp = sp / self.kp - vpk * vpk * vgk * sg / (s2 * s);
        let (pe, dpe) = pow_d(e1, self.ex);
        let f = 2.0 / self.kg1;
        let (ig, dig) = self.grid.eval(vgk);
        TriodeOut {
            ig,
            dig_dvg: dig,
            ip: f * pe,
            dip_dvg: f * dpe * de1_dvg,
            dip_dvp: f * dpe * de1_dvp,
        }
    }
}

/// 五極管（ビーム四極管）の電流と微分
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct PentodeOut {
    pub ig1: f64,
    pub dig1_dvg1: f64,
    pub ip: f64,
    pub dip_dvg1: f64,
    pub dip_dvg2: f64,
    pub dip_dvp: f64,
    pub ig2: f64,
    pub dig2_dvg1: f64,
    pub dig2_dvg2: f64,
}

/// Koren の五極管モデル（Koren_Tubes.cir の PENTODE1）
#[derive(Copy, Clone, Debug)]
pub struct KorenPentode {
    pub mu: f64,
    pub ex: f64,
    pub kg1: f64,
    pub kg2: f64,
    pub kp: f64,
    pub kvb: f64,
    pub grid: GridDiode,
}

/// Koren_Tubes.cir の 6V6-GTA（GE のデータシートから）
pub const TUBE_6V6GT: KorenPentode = KorenPentode {
    mu: 10.70,
    ex: 1.310,
    kg1: 1672.0,
    kg2: 4500.0,
    kp: 41.16,
    kvb: 12.7,
    grid: GRID_RGI_2K,
};

/// スクリーン電流の式を負の側でなめらかにする鋭さ（1/V）
const SCREEN_K: f64 = 1.0;
/// 五極管のプレート電圧を 0 以上へ丸める鋭さ（1/V）
const PLATE_K: f64 = 1.0;

impl KorenPentode {
    /// E1 = Vg2/kp log(1 + e^{kp (1/µ + Vg1/Vg2)}),  Ip = 2 E1^ex / kg1 · atan(Vp / kvb),
    /// Ig2 = (Vg2/µ + Vg1)^ex / kg2
    #[inline]
    pub fn eval(&self, vg1k: f64, vg2k: f64, vpk: f64) -> PentodeOut {
        // スクリーン電圧で割るので、起動直後の 0V 付近では下限を設ける
        let (vg2, clamped) = if vg2k < 1.0 {
            (1.0, true)
        } else {
            (vg2k, false)
        };
        let (sp, sg) = softplus_d(self.kp * (1.0 / self.mu + vg1k / vg2));
        let e1 = vg2 / self.kp * sp;
        let de1_dvg1 = sg;
        let de1_dvg2 = if clamped {
            0.0
        } else {
            sp / self.kp - sg * vg1k / vg2
        };
        let (pe, dpe) = pow_d(e1, self.ex);
        // atan(Vp/kvb) は Vp < 0 で負になり、プレートに逆向きの電流が流れてしまう。
        // Vp を 0 以上へなめらかに丸めてから使う（Vp が数ボルト以上ではもとの式と同じ）
        let (vpe, dvpe) = softplus_d(PLATE_K * vpk);
        let vpe = vpe / PLATE_K;
        let at = (vpe / self.kvb).atan();
        let dat = dvpe / (self.kvb * (1.0 + (vpe / self.kvb).powi(2)));
        let f = 2.0 / self.kg1;
        let (sps, sgs) = softplus_d(SCREEN_K * (vg2k / self.mu + vg1k));
        let (ps, dps) = pow_d(sps / SCREEN_K, self.ex);
        let dps = dps * sgs / self.kg2;
        let (ig1, dig1) = self.grid.eval(vg1k);
        PentodeOut {
            ig1,
            dig1_dvg1: dig1,
            ip: f * pe * at,
            dip_dvg1: f * dpe * de1_dvg1 * at,
            dip_dvg2: f * dpe * de1_dvg2 * at,
            dip_dvp: f * pe * dat,
            ig2: ps / self.kg2,
            dig2_dvg1: dps,
            dig2_dvg2: dps / self.mu,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 微分の比較: 相対誤差で見る（値そのものが小さいので絶対誤差では見逃す）
    fn close(a: f64, b: f64, tol: f64) -> bool {
        let ok = (a - b).abs() <= tol * a.abs().max(b.abs()) + 1e-12;
        if !ok {
            eprintln!("解析 {a:e} / 差分 {b:e}");
        }
        ok
    }

    #[test]
    fn derivatives_match_finite_differences() {
        let h = 1e-5;
        for &(vg, vp) in &[(-1.3, 180.0), (-3.0, 100.0), (0.5, 50.0), (2.0, 250.0)] {
            let t = TUBE_12AX7.eval(vg, vp);
            let tg = TUBE_12AX7.eval(vg + h, vp);
            let tp = TUBE_12AX7.eval(vg, vp + h);
            assert!(close(t.dig_dvg, (tg.ig - t.ig) / h, 1e-4));
            assert!(close(t.dip_dvg, (tg.ip - t.ip) / h, 1e-4));
            assert!(close(t.dip_dvp, (tp.ip - t.ip) / h, 1e-4));
            let k = TUBE_12AT7.eval(vg, vp);
            let kg = TUBE_12AT7.eval(vg + h, vp);
            let kp = TUBE_12AT7.eval(vg, vp + h);
            assert!(close(k.dip_dvg, (kg.ip - k.ip) / h, 1e-4));
            assert!(close(k.dip_dvp, (kp.ip - k.ip) / h, 1e-4));
        }
        for &(g1, g2, vp) in &[
            (-35.0, 415.0, 415.0),
            (-10.0, 400.0, 100.0),
            (0.5, 410.0, 60.0),
            (-28.6, 412.9, 262.7),
            (-41.9, 415.1, 576.6),
            (-5.0, 400.0, 2.0),
        ] {
            let p = TUBE_6V6GT.eval(g1, g2, vp);
            let a = TUBE_6V6GT.eval(g1 + h, g2, vp);
            let b = TUBE_6V6GT.eval(g1, g2 + h, vp);
            let c = TUBE_6V6GT.eval(g1, g2, vp + h);
            assert!(close(p.dip_dvg1, (a.ip - p.ip) / h, 1e-4));
            assert!(close(p.dip_dvg2, (b.ip - p.ip) / h, 1e-4));
            assert!(close(p.dip_dvp, (c.ip - p.ip) / h, 1e-4));
            assert!(close(p.dig2_dvg1, (a.ig2 - p.ig2) / h, 1e-4));
            assert!(close(p.dig2_dvg2, (b.ig2 - p.ig2) / h, 1e-4));
            assert!(close(p.dig1_dvg1, (a.ig1 - p.ig1) / h, 1e-4));
        }
    }

    #[test]
    fn operating_points_are_plausible() {
        // 12AX7: Vg = -1.3V, Vp = 180V（回路図の V1A）でおよそ 1mA
        let t = TUBE_12AX7.eval(-1.3, 178.7);
        assert!(t.ip > 0.7e-3 && t.ip < 1.2e-3, "12AX7 {}", t.ip);
        // 6V6GT データシート: Vp = Vg2 = 250V、Vg1 = -12.5V で 45mA
        let p = TUBE_6V6GT.eval(-12.5, 250.0, 250.0);
        assert!(p.ip > 35e-3 && p.ip < 55e-3, "6V6 {}", p.ip);
        // 負のグリッドではグリッド電流はほぼ流れない
        assert!(TUBE_6V6GT.eval(-35.0, 415.0, 415.0).ig1 < 1e-6);
    }
}
