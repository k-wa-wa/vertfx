//! 回路図をそのまま解く汎用のソルバ。DK 法（Holters & Zölzer の非線形状態空間モデル）による。
//!
//! 線形の素子（抵抗・コンデンサ・コイル・電源・理想トランス）は修正節点解析（MNA）で組み、
//! コンデンサとコイルを台形則で離散化して状態空間の行列にする。
//! 真空管などの非線形素子は「ポート」（2 端子間の電圧と、そこを流れる電流）として外に出し、
//! サンプルごとにニュートン法で解く。
//!
//! 可変抵抗（ポット）を動かしたときは行列を組み直す（`set_resistance` → `rebuild`）。
//! 組み直しも 1 サンプルの計算もヒープを確保しない。確保するのは `Dk::new` だけである。

/// 節点の番号。0 は接地
pub type Node = usize;
pub const GND: Node = 0;

/// 電源の値
#[derive(Copy, Clone, Debug)]
pub enum Source {
    /// 入力信号（サンプルごとに与える）
    Input,
    /// 一定値
    Dc(f64),
}

/// 抵抗の番号（`Dk::set_resistance` で値を変えるときに使う）
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ResId(usize);

/// 回路図。素子を足していき、最後に `Dk::new` に渡す
#[derive(Default, Clone, Debug)]
pub struct Circuit {
    names: Vec<&'static str>,
    resistors: Vec<(Node, Node, f64)>,
    /// コンデンサとコイル: (a, b, 値, コイルなら true)
    reactive: Vec<(Node, Node, f64, bool)>,
    vsources: Vec<(Node, Node, Source)>,
    /// 電流源: a から外部を通って b へ流す（b に流れ込む）
    isources: Vec<(Node, Node, Source)>,
    /// 理想トランス: 巻線ごとに (a, b, 巻数)
    transformers: Vec<Vec<(Node, Node, f64)>>,
    ports: Vec<(Node, Node)>,
    outputs: Vec<(Node, Node)>,
}

impl Circuit {
    pub fn new() -> Self {
        Self {
            names: vec!["gnd"],
            ..Default::default()
        }
    }

    pub fn node(&mut self, name: &'static str) -> Node {
        self.names.push(name);
        self.names.len() - 1
    }

    pub fn node_name(&self, n: Node) -> &'static str {
        self.names[n]
    }

    pub fn resistor(&mut self, a: Node, b: Node, ohms: f64) -> ResId {
        assert!(ohms > 0.0, "抵抗は正の値: {ohms}");
        self.resistors.push((a, b, ohms));
        ResId(self.resistors.len() - 1)
    }

    pub fn capacitor(&mut self, a: Node, b: Node, farads: f64) {
        self.reactive.push((a, b, farads, false));
    }

    pub fn inductor(&mut self, a: Node, b: Node, henries: f64) {
        self.reactive.push((a, b, henries, true));
    }

    /// v(a) - v(b) = 値 にする電圧源
    pub fn vsource(&mut self, a: Node, b: Node, src: Source) {
        self.vsources.push((a, b, src));
    }

    /// b に流れ込む電流源
    pub fn isource(&mut self, a: Node, b: Node, src: Source) {
        self.isources.push((a, b, src));
    }

    /// 理想トランス。巻線の電圧は巻数に比例し、アンペアターンの和が 0 になる
    pub fn transformer(&mut self, windings: &[(Node, Node, f64)]) {
        assert!(windings.len() >= 2);
        self.transformers.push(windings.to_vec());
    }

    /// 非線形素子のポート。電圧は v(a) - v(b)、電流は a から素子を通って b へ流れる向きを正とする
    pub fn port(&mut self, a: Node, b: Node) -> usize {
        self.ports.push((a, b));
        self.ports.len() - 1
    }

    /// 出力として読む電圧 v(a) - v(b)
    pub fn output(&mut self, a: Node, b: Node) -> usize {
        self.outputs.push((a, b));
        self.outputs.len() - 1
    }

    pub fn ports(&self) -> usize {
        self.ports.len()
    }
}

/// 非線形素子のまとめ。ポートの電圧から電流とヤコビアンを返す
pub trait Devices {
    /// v: ポート電圧（nn 個）。i に電流、jac（nn×nn、行優先）に ∂i/∂v を書く。
    /// jac は呼び出し側で 0 にしてある
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]);
    /// ニュートン法の 1 回の更新でポート電圧を動かしてよい幅（発散を防ぐ）
    fn step_limit(&self, port: usize) -> f64;
}

/// 小さな密行列の LU 分解（部分ピボット選択）。a は n×n 行優先で上書きする
fn lu_factor(a: &mut [f64], n: usize, piv: &mut [usize]) -> bool {
    for (i, p) in piv.iter_mut().enumerate().take(n) {
        *p = i;
    }
    for k in 0..n {
        let mut best = k;
        let mut max = a[k * n + k].abs();
        for r in k + 1..n {
            let v = a[r * n + k].abs();
            if v > max {
                max = v;
                best = r;
            }
        }
        if max == 0.0 || !max.is_finite() {
            return false;
        }
        if best != k {
            for c in 0..n {
                a.swap(k * n + c, best * n + c);
            }
            piv.swap(k, best);
        }
        let d = a[k * n + k];
        for r in k + 1..n {
            let f = a[r * n + k] / d;
            a[r * n + k] = f;
            if f != 0.0 {
                for c in k + 1..n {
                    a[r * n + c] -= f * a[k * n + c];
                }
            }
        }
    }
    true
}

/// lu_factor の結果で a x = b を解く。b を x で上書きする（tmp は長さ n の作業域）
fn lu_solve(lu: &[f64], n: usize, piv: &[usize], b: &mut [f64], tmp: &mut [f64]) {
    for i in 0..n {
        tmp[i] = b[piv[i]];
    }
    for i in 0..n {
        let mut s = tmp[i];
        for k in 0..i {
            s -= lu[i * n + k] * tmp[k];
        }
        tmp[i] = s;
    }
    for i in (0..n).rev() {
        let mut s = tmp[i];
        for k in i + 1..n {
            s -= lu[i * n + k] * tmp[k];
        }
        tmp[i] = s / lu[i * n + i];
    }
    b[..n].copy_from_slice(&tmp[..n]);
}

/// ニュートン法の打ち切り（ボルト）
const NEWTON_TOL: f64 = 1e-7;
const NEWTON_MAX_ITER: usize = 16;
/// 直流解析でコイルを短絡とみなすときのコンダクタンス
const DC_SHORT: f64 = 1e4;

/// 離散化した回路
pub struct Dk<D: Devices> {
    pub devices: D,
    circuit: Circuit,
    fs: f64,
    /// 接地を除いた節点数・電圧源数・トランス巻線数・MNA の大きさ
    n: usize,
    nv: usize,
    nw: usize,
    size: usize,
    /// 状態・ポート・出力の数
    ns: usize,
    nn: usize,
    ny: usize,
    /// 抵抗の現在値
    res: Vec<f64>,
    /// 状態ごとの台形則コンダクタンスと符号（コンデンサ +1、コイル -1）
    g: Vec<f64>,
    sigma: Vec<f64>,
    // 組み直し用の作業域
    s: Vec<f64>,
    piv: Vec<usize>,
    /// S⁻¹ に右辺の列を掛けたもの。列優先: cols 列 × size 行
    t: Vec<f64>,
    tmp: Vec<f64>,
    // 状態空間の行列（行優先）
    a: Vec<f64>,
    b: Vec<f64>,
    bc: Vec<f64>,
    c: Vec<f64>,
    d: Vec<f64>,
    e: Vec<f64>,
    ec: Vec<f64>,
    k: Vec<f64>,
    dy: Vec<f64>,
    ey: Vec<f64>,
    eyc: Vec<f64>,
    fy: Vec<f64>,
    // サンプルごとの状態と作業域
    x: Vec<f64>,
    x_next: Vec<f64>,
    p: Vec<f64>,
    v: Vec<f64>,
    i: Vec<f64>,
    ji: Vec<f64>,
    jn: Vec<f64>,
    fv: Vec<f64>,
    piv_n: Vec<usize>,
    tmp_n: Vec<f64>,
    y: Vec<f64>,
    /// 最後のサンプルでニュートン法が収束しなかった回数の累計
    pub newton_failures: u64,
    /// ニュートン法の反復回数の累計
    pub newton_iters: u64,
}

impl<D: Devices> Dk<D> {
    /// fs: サンプリング周波数。直流の動作点を解いて状態を初期化する
    pub fn new(circuit: Circuit, devices: D, fs: f64) -> Self {
        let n = circuit.names.len() - 1;
        let nv = circuit.vsources.len();
        let nw: usize = circuit.transformers.iter().map(|t| t.len()).sum();
        let size = n + nv + nw;
        let ns = circuit.reactive.len();
        let nn = circuit.ports.len();
        let ny = circuit.outputs.len();
        let cols = ns + 2 + nn;
        let t_step = 1.0 / fs;
        let mut g = Vec::with_capacity(ns);
        let mut sigma = Vec::with_capacity(ns);
        for &(_, _, val, is_l) in &circuit.reactive {
            if is_l {
                g.push(t_step / (2.0 * val));
                sigma.push(-1.0);
            } else {
                g.push(2.0 * val / t_step);
                sigma.push(1.0);
            }
        }
        let res = circuit.resistors.iter().map(|r| r.2).collect();
        let mut dk = Self {
            devices,
            fs,
            n,
            nv,
            nw,
            size,
            ns,
            nn,
            ny,
            res,
            g,
            sigma,
            s: vec![0.0; size * size],
            piv: vec![0; size],
            t: vec![0.0; cols * size],
            tmp: vec![0.0; size],
            a: vec![0.0; ns * ns],
            b: vec![0.0; ns],
            bc: vec![0.0; ns],
            c: vec![0.0; ns * nn],
            d: vec![0.0; nn * ns],
            e: vec![0.0; nn],
            ec: vec![0.0; nn],
            k: vec![0.0; nn * nn],
            dy: vec![0.0; ny * ns],
            ey: vec![0.0; ny],
            eyc: vec![0.0; ny],
            fy: vec![0.0; ny * nn],
            x: vec![0.0; ns],
            x_next: vec![0.0; ns],
            p: vec![0.0; nn],
            v: vec![0.0; nn],
            i: vec![0.0; nn],
            ji: vec![0.0; nn * nn],
            jn: vec![0.0; nn * nn],
            fv: vec![0.0; nn],
            piv_n: vec![0; nn],
            tmp_n: vec![0.0; nn],
            y: vec![0.0; ny],
            newton_failures: 0,
            newton_iters: 0,
            circuit,
        };
        dk.rebuild();
        dk.init_dc();
        dk
    }

    pub fn sample_rate(&self) -> f64 {
        self.fs
    }

    pub fn ports(&self) -> usize {
        self.nn
    }

    /// 抵抗の値を変える。反映は `rebuild` を呼んだとき
    pub fn set_resistance(&mut self, id: ResId, ohms: f64) {
        self.res[id.0] = ohms.max(1e-3);
    }

    /// 節点の行番号（接地は None）
    fn row(node: Node) -> Option<usize> {
        node.checked_sub(1)
    }

    /// MNA の行列 S を組む。dc が真なら直流解析用（コンデンサは開放、コイルは短絡）
    fn stamp(&mut self, dc: bool) {
        let size = self.size;
        let n = self.n;
        let s = &mut self.s;
        s.fill(0.0);
        let cond = |s: &mut [f64], a: Node, b: Node, gv: f64| {
            let (ra, rb) = (Self::row(a), Self::row(b));
            if let Some(i) = ra {
                s[i * size + i] += gv;
            }
            if let Some(j) = rb {
                s[j * size + j] += gv;
            }
            if let (Some(i), Some(j)) = (ra, rb) {
                s[i * size + j] -= gv;
                s[j * size + i] -= gv;
            }
        };
        for (r, &(a, b, _)) in self.circuit.resistors.iter().enumerate() {
            cond(s, a, b, 1.0 / self.res[r]);
        }
        for (k, &(a, b, _, is_l)) in self.circuit.reactive.iter().enumerate() {
            let gv = if dc {
                if is_l { DC_SHORT } else { 0.0 }
            } else {
                self.g[k]
            };
            if gv != 0.0 {
                cond(s, a, b, gv);
            }
        }
        // 電圧源: 電流の未知数を足し、v(a) - v(b) = u の行を足す
        for (k, &(a, b, _)) in self.circuit.vsources.iter().enumerate() {
            let col = n + k;
            if let Some(i) = Self::row(a) {
                s[i * size + col] += 1.0;
                s[col * size + i] += 1.0;
            }
            if let Some(j) = Self::row(b) {
                s[j * size + col] -= 1.0;
                s[col * size + j] -= 1.0;
            }
        }
        // 理想トランス: 巻線ごとに電流の未知数を足す。
        // 行は「巻線 0 との電圧比」(巻線数 - 1 本) と「アンペアターンの和 = 0」(1 本)
        let mut col = n + self.nv;
        for tr in &self.circuit.transformers {
            let base = col;
            let (a0, b0, n0) = tr[0];
            for (w, &(a, b, nk)) in tr.iter().enumerate() {
                let cw = base + w;
                if let Some(i) = Self::row(a) {
                    s[i * size + cw] += 1.0;
                }
                if let Some(j) = Self::row(b) {
                    s[j * size + cw] -= 1.0;
                }
                if w > 0 {
                    // n0 (v(a) - v(b)) - nk (v(a0) - v(b0)) = 0 を行 base + w - 1 に置く
                    let r = base + w - 1;
                    if let Some(i) = Self::row(a) {
                        s[r * size + i] += n0;
                    }
                    if let Some(j) = Self::row(b) {
                        s[r * size + j] -= n0;
                    }
                    if let Some(i) = Self::row(a0) {
                        s[r * size + i] -= nk;
                    }
                    if let Some(j) = Self::row(b0) {
                        s[r * size + j] += nk;
                    }
                }
            }
            let r = base + tr.len() - 1;
            for (w, &(_, _, nk)) in tr.iter().enumerate() {
                s[r * size + base + w] += nk;
            }
            col += tr.len();
        }
        let _ = self.nw;
    }

    /// 右辺の列を t に並べる: [状態 ns 列 | 入力 | 一定値 | ポート nn 列]
    fn fill_rhs(&mut self, dc: bool) {
        let size = self.size;
        let ns = self.ns;
        self.t.fill(0.0);
        let put = |t: &mut [f64], col: usize, node: Node, v: f64| {
            if let Some(r) = Self::row(node) {
                t[col * size + r] += v;
            }
        };
        if !dc {
            for (k, &(a, b, _, _)) in self.circuit.reactive.iter().enumerate() {
                put(&mut self.t, k, a, 1.0);
                put(&mut self.t, k, b, -1.0);
            }
        }
        let (col_u, col_c) = (ns, ns + 1);
        for (k, &(_, _, src)) in self.circuit.vsources.iter().enumerate() {
            let r = self.n + k;
            match src {
                Source::Input => self.t[col_u * size + r] += 1.0,
                Source::Dc(v) => self.t[col_c * size + r] += v,
            }
        }
        for &(a, b, src) in &self.circuit.isources {
            let (col, v) = match src {
                Source::Input => (col_u, 1.0),
                Source::Dc(v) => (col_c, v),
            };
            put(&mut self.t, col, a, -v);
            put(&mut self.t, col, b, v);
        }
        for (k, &(a, b)) in self.circuit.ports.iter().enumerate() {
            let col = ns + 2 + k;
            put(&mut self.t, col, a, 1.0);
            put(&mut self.t, col, b, -1.0);
        }
    }

    /// S を分解し、t の各列を S⁻¹ 倍する
    fn solve_columns(&mut self) {
        let size = self.size;
        assert!(
            lu_factor(&mut self.s, size, &mut self.piv),
            "回路の行列が特異（浮いた節点がないか確認）"
        );
        let cols = self.t.len() / size;
        for c in 0..cols {
            let col = &mut self.t[c * size..(c + 1) * size];
            if col.iter().all(|v| *v == 0.0) {
                continue;
            }
            lu_solve(&self.s, size, &self.piv, col, &mut self.tmp);
        }
    }

    /// 2 節点の差 (a, b) について、t の列 col の値を返す
    fn tdiff(&self, col: usize, a: Node, b: Node) -> f64 {
        let size = self.size;
        let at = |n: Node| Self::row(n).map_or(0.0, |r| self.t[col * size + r]);
        at(a) - at(b)
    }

    /// 現在の抵抗値で状態空間の行列を組み直す。ヒープを確保しない
    pub fn rebuild(&mut self) {
        self.stamp(false);
        self.fill_rhs(false);
        self.solve_columns();
        let (ns, nn, ny) = (self.ns, self.nn, self.ny);
        let (cu, cc, cn) = (ns, ns + 1, ns + 2);
        for k in 0..ns {
            let (a, b, _, _) = self.circuit.reactive[k];
            let f = self.sigma[k] * 2.0 * self.g[k];
            for j in 0..ns {
                let w = self.tdiff(j, a, b);
                self.a[k * ns + j] = f * w - if j == k { self.sigma[k] } else { 0.0 };
            }
            self.b[k] = f * self.tdiff(cu, a, b);
            self.bc[k] = f * self.tdiff(cc, a, b);
            for j in 0..nn {
                self.c[k * nn + j] = -f * self.tdiff(cn + j, a, b);
            }
        }
        for q in 0..nn {
            let (a, b) = self.circuit.ports[q];
            for j in 0..ns {
                self.d[q * ns + j] = self.tdiff(j, a, b);
            }
            self.e[q] = self.tdiff(cu, a, b);
            self.ec[q] = self.tdiff(cc, a, b);
            for j in 0..nn {
                self.k[q * nn + j] = -self.tdiff(cn + j, a, b);
            }
        }
        for o in 0..ny {
            let (a, b) = self.circuit.outputs[o];
            for j in 0..ns {
                self.dy[o * ns + j] = self.tdiff(j, a, b);
            }
            self.ey[o] = self.tdiff(cu, a, b);
            self.eyc[o] = self.tdiff(cc, a, b);
            for j in 0..nn {
                self.fy[o * nn + j] = -self.tdiff(cn + j, a, b);
            }
        }
    }

    /// v = p + K i(v) をニュートン法で解く（v は前回値から始める）。収束したら true
    fn newton(&mut self, k_mat_is_dc: bool, kdc: &[f64]) -> bool {
        let nn = self.nn;
        let k = if k_mat_is_dc { kdc } else { &self.k[..] };
        let mut converged = false;
        for _ in 0..NEWTON_MAX_ITER {
            self.newton_iters += 1;
            self.ji.fill(0.0);
            self.devices.eval(&self.v, &mut self.i, &mut self.ji);
            // F = p + K i - v,  J = K ji - I
            for r in 0..nn {
                let mut f = self.p[r] - self.v[r];
                for c in 0..nn {
                    f += k[r * nn + c] * self.i[c];
                }
                self.fv[r] = -f;
            }
            self.jn.fill(0.0);
            for r in 0..nn {
                self.jn[r * nn + r] = -1.0;
            }
            for q in 0..nn {
                for c in 0..nn {
                    let jv = self.ji[q * nn + c];
                    if jv != 0.0 {
                        for r in 0..nn {
                            self.jn[r * nn + c] += k[r * nn + q] * jv;
                        }
                    }
                }
            }
            if !lu_factor(&mut self.jn, nn, &mut self.piv_n) {
                break;
            }
            lu_solve(&self.jn, nn, &self.piv_n, &mut self.fv, &mut self.tmp_n);
            let mut max_step = 0.0f64;
            for q in 0..nn {
                let lim = self.devices.step_limit(q);
                let dv = self.fv[q].clamp(-lim, lim);
                self.fv[q] = dv;
                self.v[q] += dv;
                max_step = max_step.max(dv.abs());
            }
            if max_step < NEWTON_TOL {
                // 最後の小さな更新は線形近似で電流に反映する
                for q in 0..nn {
                    let mut di = 0.0;
                    for c in 0..nn {
                        di += self.ji[q * nn + c] * self.fv[c];
                    }
                    self.i[q] += di;
                }
                converged = true;
                break;
            }
        }
        if !converged {
            self.ji.fill(0.0);
            self.devices.eval(&self.v, &mut self.i, &mut self.ji);
        }
        converged
    }

    /// 直流の動作点を解き、状態とポート電圧の初期値にする。起動時にだけ呼ぶ（ヒープを確保する）
    fn init_dc(&mut self) {
        let (ns, nn, size) = (self.ns, self.nn, self.size);
        self.stamp(true);
        self.fill_rhs(true);
        self.solve_columns();
        let (cc, cn) = (ns + 1, ns + 2);
        let ports = self.circuit.ports.clone();
        let mut pdc = vec![0.0; nn];
        let mut kdc = vec![0.0; nn * nn];
        for (q, &(a, b)) in ports.iter().enumerate() {
            pdc[q] = self.tdiff(cc, a, b);
            for j in 0..nn {
                kdc[q * nn + j] = -self.tdiff(cn + j, a, b);
            }
        }
        // 電源を少しずつ上げて解く（いきなり全電圧だと真空管の式が発散しやすい）
        self.v.fill(0.0);
        let steps = 40;
        for s in 1..=steps {
            let lam = s as f64 / steps as f64;
            for (p, pd) in self.p.iter_mut().zip(&pdc) {
                *p = pd * lam;
            }
            let ok = self.newton(true, &kdc);
            assert!(ok || s < steps, "直流の動作点が求まらない");
        }
        // 節点電圧 z = T_c - T_n i を組み、コンデンサの電圧とコイルの電流から状態を作る
        let mut z = vec![0.0; size];
        for (r, zr) in z.iter_mut().enumerate() {
            let mut v = self.t[cc * size + r];
            for j in 0..nn {
                v -= self.t[(cn + j) * size + r] * self.i[j];
            }
            *zr = v;
        }
        let at = |n: Node| Self::row(n).map_or(0.0, |r| z[r]);
        for k in 0..ns {
            let (a, b, _, is_l) = self.circuit.reactive[k];
            let vab = at(a) - at(b);
            self.x[k] = if is_l {
                // 短絡とみなした抵抗を流れる電流 = コイルの電流。x = -(i + g v)、直流では v = 0
                -(DC_SHORT * vab)
            } else {
                self.g[k] * vab
            };
        }
        self.rebuild();
    }

    /// 1 サンプル進める。u は入力信号。出力は `output(k)` で読む。ヒープを確保しない
    #[inline]
    pub fn step(&mut self, u: f64) {
        let (ns, nn, ny) = (self.ns, self.nn, self.ny);
        for q in 0..nn {
            let mut s = self.e[q] * u + self.ec[q];
            let row = &self.d[q * ns..(q + 1) * ns];
            for (dv, xv) in row.iter().zip(&self.x) {
                s += dv * xv;
            }
            self.p[q] = s;
        }
        if !self.newton(false, &[]) {
            self.newton_failures += 1;
        }
        for o in 0..ny {
            let mut s = self.ey[o] * u + self.eyc[o];
            for (dv, xv) in self.dy[o * ns..(o + 1) * ns].iter().zip(&self.x) {
                s += dv * xv;
            }
            for (fv, iv) in self.fy[o * nn..(o + 1) * nn].iter().zip(&self.i) {
                s += fv * iv;
            }
            self.y[o] = s;
        }
        for k in 0..ns {
            let mut s = self.b[k] * u + self.bc[k];
            for (av, xv) in self.a[k * ns..(k + 1) * ns].iter().zip(&self.x) {
                s += av * xv;
            }
            for (cv, iv) in self.c[k * nn..(k + 1) * nn].iter().zip(&self.i) {
                s += cv * iv;
            }
            self.x_next[k] = s;
        }
        std::mem::swap(&mut self.x, &mut self.x_next);
    }

    /// 直前の step で計算した出力
    #[inline]
    pub fn output(&self, k: usize) -> f64 {
        self.y[k]
    }

    /// 直前の step のポート電圧と電流
    pub fn port_voltage(&self, q: usize) -> f64 {
        self.v[q]
    }

    pub fn port_current(&self, q: usize) -> f64 {
        self.i[q]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    struct NoDevices;
    impl Devices for NoDevices {
        fn eval(&self, _v: &[f64], _i: &mut [f64], _jac: &mut [f64]) {}
        fn step_limit(&self, _port: usize) -> f64 {
            1.0
        }
    }

    fn sine_gain<D: Devices>(dk: &mut Dk<D>, f: f64) -> f64 {
        let fs = dk.sample_rate();
        let n = (fs * 0.5) as usize;
        let mut acc = 0.0;
        let mut accx = 0.0;
        for t in 0..n {
            let u = (2.0 * PI * f * t as f64 / fs).sin();
            dk.step(u);
            if t > n / 2 {
                acc += dk.output(0).powi(2);
                accx += u * u;
            }
        }
        (acc / accx).sqrt()
    }

    #[test]
    fn rc_lowpass_matches_analytic() {
        // 1k と 159nF で約 1kHz の 1 次ローパス
        let mut c = Circuit::new();
        let i = c.node("in");
        let o = c.node("out");
        c.vsource(i, GND, Source::Input);
        c.resistor(i, o, 1e3);
        c.capacitor(o, GND, 159.155e-9);
        c.output(o, GND);
        let mut dk = Dk::new(c, NoDevices, 96000.0);
        for f in [100.0, 1000.0, 5000.0] {
            let want = 1.0 / (1.0 + (f / 1000.0f64).powi(2)).sqrt();
            let got = sine_gain(&mut dk, f);
            assert!((got - want).abs() < 0.01, "f={f} want={want} got={got}");
        }
    }

    #[test]
    fn rl_highpass_and_transformer() {
        // 1:2 の理想トランスで電圧が 2 倍になり、二次側の負荷が一次側に 1/4 で見える
        let mut c = Circuit::new();
        let i = c.node("in");
        let p = c.node("pri");
        let s = c.node("sec");
        c.vsource(i, GND, Source::Input);
        c.resistor(i, p, 100.0);
        c.transformer(&[(p, GND, 1.0), (s, GND, 2.0)]);
        c.resistor(s, GND, 400.0);
        c.output(s, GND);
        let mut dk = Dk::new(c, NoDevices, 48000.0);
        // 一次側から見た負荷は 100Ω。分圧で 0.5、巻数比で 2 倍 → 1.0
        let g = sine_gain(&mut dk, 1000.0);
        assert!((g - 1.0).abs() < 1e-6, "g={g}");
    }

    #[test]
    fn dc_operating_point_charges_capacitors() {
        // 直流 10V を 1k:1k で分けた点にコンデンサとコイル。直流ではコイルが短絡するので、
        // 初期化直後から 0V で落ち着いている（コンデンサの充電の過渡が出ない）
        let mut c = Circuit::new();
        let s = c.node("s");
        let m = c.node("m");
        c.vsource(s, GND, Source::Dc(10.0));
        c.resistor(s, m, 1e3);
        c.resistor(m, GND, 1e3);
        c.capacitor(m, GND, 1e-6);
        c.inductor(m, GND, 1e3);
        c.output(m, GND);
        let mut dk = Dk::new(c, NoDevices, 48000.0);
        dk.step(0.0);
        assert!(dk.output(0).abs() < 1e-3, "{}", dk.output(0));
    }

    /// 逆並列ダイオード（電流 = Is (e^{v/Vt} - e^{-v/Vt})）
    struct Diodes;
    impl Devices for Diodes {
        fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
            let (is, vt) = (1e-9, 0.02585 * 1.75);
            let (a, b) = ((v[0] / vt).exp(), (-v[0] / vt).exp());
            i[0] = is * (a - b);
            jac[0] = is * (a + b) / vt;
        }
        fn step_limit(&self, _port: usize) -> f64 {
            0.1
        }
    }

    #[test]
    fn diode_clipper_limits_and_converges() {
        let mut c = Circuit::new();
        let i = c.node("in");
        let o = c.node("out");
        c.vsource(i, GND, Source::Input);
        c.resistor(i, o, 2.2e3);
        c.capacitor(o, GND, 10e-9);
        c.port(o, GND);
        c.output(o, GND);
        let mut dk = Dk::new(c, Diodes, 192000.0);
        let mut peak = 0.0f64;
        for t in 0..19200 {
            dk.step(5.0 * (2.0 * PI * 200.0 * t as f64 / 192000.0).sin());
            peak = peak.max(dk.output(0).abs());
        }
        assert_eq!(dk.newton_failures, 0);
        assert!(peak > 0.5 && peak < 1.2, "peak={peak}");
    }
}
