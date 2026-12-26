//! 回路図をそのまま解く汎用のソルバ。DK 法（Holters & Zölzer の非線形状態空間モデル）による。
//!
//! 線形の素子（抵抗・コンデンサ・コイル・電源・電圧制御電圧源・理想トランス）は修正節点解析（MNA）で組み、
//! コンデンサとコイルを台形則で離散化して状態空間の行列にする。
//! 真空管などの非線形素子は「ポート」（2 端子間の電圧と、そこを流れる電流）として外に出し、
//! サンプルごとにニュートン法で解く。
//!
//! 可変抵抗（ポット）を動かしたときは行列を組み直す（`set_resistance` → `rebuild`）。
//! コンデンサの値を変えるとき（部品の交換）も同じく組み直す（`set_capacitance` → `rebuild`）。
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

/// コンデンサの番号（`Dk::set_capacitance` で値を変えるときに使う）
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CapId(usize);

/// 回路図。素子を足していき、最後に `Dk::new` に渡す
#[derive(Default, Clone, Debug)]
pub struct Circuit {
    names: Vec<&'static str>,
    resistors: Vec<(Node, Node, f64)>,
    /// コンデンサとコイル: (a, b, 値, コイルなら true)
    reactive: Vec<(Node, Node, f64, bool)>,
    vsources: Vec<(Node, Node, Source)>,
    /// 電圧制御電圧源: v(a) - v(b) = 利得 × (v(c) - v(d))
    vcvs: Vec<(Node, Node, Node, Node, f64)>,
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

    pub fn capacitor(&mut self, a: Node, b: Node, farads: f64) -> CapId {
        assert!(farads > 0.0, "容量は正の値: {farads}");
        self.reactive.push((a, b, farads, false));
        CapId(self.reactive.len() - 1)
    }

    pub fn inductor(&mut self, a: Node, b: Node, henries: f64) {
        self.reactive.push((a, b, henries, true));
    }

    /// v(a) - v(b) = 値 にする電圧源
    pub fn vsource(&mut self, a: Node, b: Node, src: Source) {
        self.vsources.push((a, b, src));
    }

    /// 電圧制御電圧源。v(a) - v(b) = gain × (v(c) - v(d)) にする。
    /// オペアンプ（出力 a、接地 b、+ 入力 c、− 入力 d、大きな利得）やバッファ（利得 1）に使う
    pub fn vcvs(&mut self, a: Node, b: Node, c: Node, d: Node, gain: f64) {
        self.vcvs.push((a, b, c, d, gain));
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

/// 過渡解析の試行電圧をポートごとに制限する関数（ポート番号、現在の電圧、提案電圧 → 試行電圧）
pub type VoltageLimiter = fn(usize, f64, f64) -> f64;

/// 非線形素子のまとめ。ポートの電圧から電流とヤコビアンを返す
pub trait Devices {
    /// v: ポート電圧（nn 個）。i に電流、jac（nn×nn、行優先）に ∂i/∂v を書く。
    /// jac は呼び出し側で 0 にしてある
    fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]);
    /// ニュートン法の 1 回の更新でポート電圧を動かしてよい幅（発散を防ぐ）
    fn step_limit(&self, port: usize) -> f64;
    /// 過渡解析で電圧を直接解き、ポートごとに試行電圧を制限する場合に指定する。
    /// この場合、新しいヤコビアンによる更新では残差の一時的な増加を許す。
    fn voltage_limiter(&self) -> Option<VoltageLimiter> {
        None
    }
    /// ポートの電流が自分の電圧だけで決まり、電圧について単調増加する（グリッド電流など）とき、
    /// 電圧 v での電流とその微分を返す。こうしたポートは、ニュートン法で
    /// 「自分の電流が回路に作る電圧降下を含めた変数」w = v + R i(v) に置き換えて動かす
    /// （R は回路がそのポートに見せる抵抗）。導通の膝を外側の反復が線形に予測しなくて済む
    fn self_current(&self, _port: usize, _v: f64) -> Option<(f64, f64)> {
        None
    }
}

#[inline]
fn dot(a: &[f64], b: &[f64]) -> f64 {
    debug_assert_eq!(a.len(), b.len());
    // 4 本の部分和を独立に積算し、短い行の内積をベクトル化する。
    let (a4, rest_a) = a.as_chunks::<4>();
    let (b4, rest_b) = b.as_chunks::<4>();
    let mut sums = [0.0; 4];
    for (x, y) in a4.iter().zip(b4) {
        for j in 0..4 {
            sums[j] += x[j] * y[j];
        }
    }
    sums.iter().sum::<f64>() + rest_a.iter().zip(rest_b).map(|(x, y)| x * y).sum::<f64>()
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
        let (head, tail) = a.split_at_mut((k + 1) * n);
        let pivot = &head[k * n..];
        for row in tail.chunks_exact_mut(n) {
            let f = row[k] / pivot[k];
            row[k] = f;
            if f != 0.0 {
                for (x, y) in row[k + 1..].iter_mut().zip(&pivot[k + 1..]) {
                    *x -= f * y;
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
    for (i, row) in lu.chunks_exact(n).enumerate() {
        tmp[i] -= dot(&row[..i], &tmp[..i]);
    }
    for (i, row) in lu.chunks_exact(n).enumerate().rev() {
        tmp[i] = (tmp[i] - dot(&row[i + 1..], &tmp[i + 1..n])) / row[i];
    }
    b[..n].copy_from_slice(&tmp[..n]);
}

/// ニュートン法の打ち切り: 更新幅が NEWTON_TOL + NEWTON_RTOL × |電圧| を下回ったら止める
/// （グリッドの数ボルトには 10µV、プレートの 400V には 50µV。どちらも -100dB 以下の誤差）
const NEWTON_TOL: f64 = 1e-5;
const NEWTON_RTOL: f64 = 1e-7;
const NEWTON_MAX_ITER: usize = 12;
/// 1 回の解で素子を評価する回数の上限（直線探索を含む）。実時間に収めるため
const NEWTON_MAX_EVALS: u64 = 24;
/// 評価回数の予算が尽きていても、1 回の解で試す評価の回数
const MIN_EVALS: u64 = 3;
/// 置き換えたポートの電圧を解き直すときの反復の上限と許容誤差（ボルト）
const SELF_MAX_ITER: usize = 30;
const SELF_TOL: f64 = 1e-10;
/// 反復を使い切っても、残差（ボルト）がこれ以下なら解けたとみなす
const ACCEPT_RESIDUAL: f64 = 1e-3;
/// 立て直しで p を動かす刻みの下限（全体を 1 として）
const CONTINUATION_MIN_STEP: f64 = 1.0 / 256.0;
/// 直線探索で更新幅を半分にする回数の上限
const MAX_HALVINGS: usize = 12;
/// 離散化の θ（0.5 で台形則、1 で後退オイラー）
const THETA: f64 = 0.55;
/// 直流解析でコイルを短絡とみなすときのコンダクタンス
const DC_SHORT: f64 = 1e4;
/// 連続して収束しなかったときに直流の動作点へ復帰するまでの時間（秒）
const RECOVERY_SECS: f64 = 0.001;
/// 一定時間内の失敗割合が高い（間欠的に壊れ続けている）ときに自動復帰する窓の長さ（秒）
const RECOVERY_WINDOW_SECS: f64 = 0.020;
/// 直流の動作点へ復帰するときに直前の出力から滑らかにつなぐ時間（秒）
const RECOVERY_FADE_SECS: f64 = 0.005;
/// 無音で安定した状態を検知して直流の動作点の控えを更新する条件
const DC_SETTLE_SECS: f64 = 0.05;
/// 無音とみなす入力振幅の上限（約 -66dB）。実機の無音ノイズ（約 -80dB）でも更新を止めない
const DC_SETTLE_INPUT: f64 = 5e-4;
/// 連続する 2 つの無音窓の平均値で許容する電圧の変化（V）とコイル電流の変化（A）
const DC_SETTLE_VTOL: f64 = 5e-4;
const DC_SETTLE_ITOL: f64 = 5e-7;
const DC_SETTLE_RTOL: f64 = 1e-6;

/// 離散化した回路
pub struct Dk<D: Devices> {
    pub devices: D,
    circuit: Circuit,
    fs: f64,
    /// 接地を除いた節点数・電圧源数（電圧制御電圧源を含む）・トランス巻線数・MNA の大きさ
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
    /// 状態ごとのコンパニオンモデルのコンダクタンスと、状態の更新 x' = upd_a·g·v + upd_b·x の係数
    g: Vec<f64>,
    upd_a: Vec<f64>,
    upd_b: Vec<f64>,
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
    /// 一つ前と二つ前のサンプルのポート電圧（外挿に使う）
    p_prev: Vec<f64>,
    /// 一つ前のサンプルの p と、立て直しのときの目標の p
    p_last: Vec<f64>,
    p_target: Vec<f64>,
    /// 立て直しで最後に解けた点
    v_good: Vec<f64>,
    p_prev2: Vec<f64>,
    /// 直前に整合した（収束した）ポート電圧・電流。失敗したサンプルで状態を壊さないために保つ
    v_last: Vec<f64>,
    i_last: Vec<f64>,
    /// 起動時（または無音で安定した時点）に求めた直流の動作点（自動復帰でヒープを確保せずに戻すために控える）。
    /// 抵抗変更・部品交換の直後でまだ無音安定していない時点に復帰した場合は直前の控えへ戻る
    x_dc: Vec<f64>,
    v_dc: Vec<f64>,
    i_dc: Vec<f64>,
    p_dc: Vec<f64>,
    y_dc: Vec<f64>,
    v: Vec<f64>,
    i: Vec<f64>,
    ji: Vec<f64>,
    jn: Vec<f64>,
    fv: Vec<f64>,
    piv_n: Vec<usize>,
    tmp_n: Vec<f64>,
    /// jn に有効な LU 分解が入っていないとき true（次の反復で分解し直す）
    need_factor: bool,
    dv: Vec<f64>,
    /// self_current を持つポートの、回路が見せる抵抗 R（-K の対角。置き換えないポートは 0）
    self_r: Vec<f64>,
    /// 直線探索で試す点と、そこでの電流・ヤコビアン・残差
    v_try: Vec<f64>,
    i_t: Vec<f64>,
    ji_t: Vec<f64>,
    fv_t: Vec<f64>,
    y: Vec<f64>,
    y_raw: Vec<f64>,
    /// 復帰時のフェードで直前の出力を覚える領域と残りサンプル数
    fade_from: Vec<f64>,
    fade_len: usize,
    fade_left: usize,
    /// 連続して失敗したときに自動復帰する回数
    recovery_threshold: u64,
    consecutive_failures: u64,
    /// 一定時間内の失敗割合で自動復帰する窓（間欠的に壊れ続ける状態も拾う）。
    /// 窓復帰した後は、失敗率が再アームしきい値未満の健全な窓を通過するまで再復帰を抑止する
    window_len: u64,
    window_fail_threshold: u64,
    window_rearm_threshold: u64,
    window_samples: u64,
    window_failures: u64,
    window_armed: bool,
    /// 無音で安定した状態を 2 つの窓の平均値の差で判定し、直流の動作点の控えを更新する
    dc_settle_len: u64,
    dc_settle_inv: f64,
    dc_settle_count: u64,
    dc_prev_valid: bool,
    dc_acc_x: Vec<f64>,
    dc_acc_v: Vec<f64>,
    dc_acc_i: Vec<f64>,
    dc_acc_p: Vec<f64>,
    dc_acc_y: Vec<f64>,
    dc_prev_x: Vec<f64>,
    dc_prev_v: Vec<f64>,
    dc_prev_y: Vec<f64>,
    dc_tol_x: Vec<f64>,
    /// 最後のサンプルでニュートン法が収束しなかった回数の累計
    pub newton_failures: u64,
    /// 直流の動作点へ自動復帰した回数の累計
    pub recoveries: u64,
    /// ニュートン法の反復回数の累計
    pub newton_iters: u64,
    /// ヤコビアンを分解した回数の累計
    pub newton_factors: u64,
    /// 立て直し（continuation）をした回数の累計
    pub continuations: u64,
    /// 素子を評価してよい残り回数（呼び出し側がブロックごとに `set_eval_budget` で与える）。
    /// 尽きると、ニュートン法は MIN_EVALS 回で打ち切り、立て直しはせずに前のサンプルの解を保つ
    eval_budget: u64,
    /// ニュートン法の打ち切りの絶対幅（既定は NEWTON_TOL。`set_newton_tol` で変える）
    newton_tol: f64,
}

impl<D: Devices> Dk<D> {
    /// fs: サンプリング周波数。直流の動作点を解いて状態を初期化する
    pub fn new(circuit: Circuit, devices: D, fs: f64) -> Self {
        let n = circuit.names.len() - 1;
        let nv = circuit.vsources.len() + circuit.vcvs.len();
        let nw: usize = circuit.transformers.iter().map(Vec::len).sum();
        let size = n + nv + nw;
        let ns = circuit.reactive.len();
        let nn = circuit.ports.len();
        let ny = circuit.outputs.len();
        let cols = ns + 2 + nn;
        let t_step = 1.0 / fs;
        // θ 法: θ = 0.5 が台形則。少し大きくして、時定数が 1 サンプルより短い素子が
        // ナイキスト周波数で振動し続ける（台形則のリンギング）のを抑える
        let beta = (1.0 - THETA) / THETA;
        let mut g = Vec::with_capacity(ns);
        let mut upd_a = Vec::with_capacity(ns);
        let mut upd_b = Vec::with_capacity(ns);
        for &(_, _, val, is_l) in &circuit.reactive {
            if is_l {
                g.push(THETA * t_step / val);
                upd_a.push(-(1.0 + beta));
                upd_b.push(1.0);
            } else {
                g.push(val / (THETA * t_step));
                upd_a.push(1.0 + beta);
                upd_b.push(-beta);
            }
        }
        let res = circuit.resistors.iter().map(|r| r.2).collect();
        let window_len = (RECOVERY_WINDOW_SECS * fs).round().max(1.0) as u64;
        let dc_settle_len = (DC_SETTLE_SECS * fs).round().max(1.0) as u64;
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
            upd_a,
            upd_b,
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
            p_prev: vec![0.0; nn],
            p_last: vec![0.0; nn],
            p_target: vec![0.0; nn],
            v_good: vec![0.0; nn],
            p_prev2: vec![0.0; nn],
            v_last: vec![0.0; nn],
            i_last: vec![0.0; nn],
            x_dc: vec![0.0; ns],
            v_dc: vec![0.0; nn],
            i_dc: vec![0.0; nn],
            p_dc: vec![0.0; nn],
            y_dc: vec![0.0; ny],
            v: vec![0.0; nn],
            i: vec![0.0; nn],
            ji: vec![0.0; nn * nn],
            jn: vec![0.0; nn * nn],
            fv: vec![0.0; nn],
            piv_n: vec![0; nn],
            tmp_n: vec![0.0; nn],
            need_factor: true,
            dv: vec![0.0; nn],
            v_try: vec![0.0; nn],
            self_r: vec![0.0; nn],
            i_t: vec![0.0; nn],
            ji_t: vec![0.0; nn * nn],
            fv_t: vec![0.0; nn],
            y: vec![0.0; ny],
            y_raw: vec![0.0; ny],
            fade_from: vec![0.0; ny],
            fade_len: (RECOVERY_FADE_SECS * fs).round().max(1.0) as usize,
            fade_left: 0,
            recovery_threshold: (RECOVERY_SECS * fs).round().max(1.0) as u64,
            consecutive_failures: 0,
            window_len,
            window_fail_threshold: (window_len / 4).max(1),
            window_rearm_threshold: (window_len / 20).max(1),
            window_samples: 0,
            window_failures: 0,
            window_armed: true,
            dc_settle_len,
            dc_settle_inv: 1.0 / dc_settle_len as f64,
            dc_settle_count: 0,
            dc_prev_valid: false,
            dc_acc_x: vec![0.0; ns],
            dc_acc_v: vec![0.0; nn],
            dc_acc_i: vec![0.0; nn],
            dc_acc_p: vec![0.0; nn],
            dc_acc_y: vec![0.0; ny],
            dc_prev_x: vec![0.0; ns],
            dc_prev_v: vec![0.0; nn],
            dc_prev_y: vec![0.0; ny],
            dc_tol_x: vec![0.0; ns],
            newton_failures: 0,
            recoveries: 0,
            newton_iters: 0,
            newton_factors: 0,
            continuations: 0,
            eval_budget: u64::MAX,
            newton_tol: NEWTON_TOL,
            circuit,
        };
        dk.rebuild();
        dk.init_dc();
        dk
    }

    /// 素子を評価してよい回数を決める。実時間の処理ではブロックごとに与え、計算量の上限にする
    pub fn set_eval_budget(&mut self, n: u64) {
        self.eval_budget = n;
    }

    /// ニュートン法の打ち切りの絶対幅（ボルト）を変える。既定の 10µV は実時間の処理に合わせた値で、
    /// ポート電圧の振れがそれより小さい小信号の測定（SPICE の .ac との突き合わせ）では締める必要がある
    pub fn set_newton_tol(&mut self, volts: f64) {
        self.newton_tol = volts;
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

    /// コンデンサの値を変える。反映は `rebuild` を呼んだとき（次の `step` の前に必ず呼ぶ）。
    /// 状態 x は「コンパニオンモデルのコンダクタンス × 電圧の履歴」なので、コンダクタンスの比で直し、
    /// コンデンサの両端の電圧を保ったまま値だけを替える（部品を差し替えた瞬間に電圧が跳ばない）。
    /// ヒープを確保しない
    pub fn set_capacitance(&mut self, id: CapId, farads: f64) {
        let k = id.0;
        debug_assert!(!self.circuit.reactive[k].3, "CapId はコンデンサだけを指す");
        let farads = farads.max(1e-15);
        let g_new = farads * self.fs / THETA;
        let ratio = g_new / self.g[k];
        self.x[k] *= ratio;
        self.x_dc[k] *= ratio;
        self.g[k] = g_new;
        self.circuit.reactive[k].2 = farads;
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
        // 電圧制御電圧源: 電圧源の後ろに電流の未知数を足し、v(a) - v(b) - 利得 (v(c) - v(d)) = 0 の行を足す
        let nsrc = self.circuit.vsources.len();
        for (k, &(a, b, c, d, gain)) in self.circuit.vcvs.iter().enumerate() {
            let col = n + nsrc + k;
            if let Some(i) = Self::row(a) {
                s[i * size + col] += 1.0;
                s[col * size + i] += 1.0;
            }
            if let Some(j) = Self::row(b) {
                s[j * size + col] -= 1.0;
                s[col * size + j] -= 1.0;
            }
            if let Some(i) = Self::row(c) {
                s[col * size + i] -= gain;
            }
            if let Some(j) = Self::row(d) {
                s[col * size + j] += gain;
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
        self.need_factor = true;
        self.stamp(false);
        self.fill_rhs(false);
        self.solve_columns();
        let (ns, nn, ny) = (self.ns, self.nn, self.ny);
        let (cu, cc, cn) = (ns, ns + 1, ns + 2);
        for k in 0..ns {
            let (a, b, _, _) = self.circuit.reactive[k];
            let f = self.upd_a[k] * self.g[k];
            for j in 0..ns {
                let w = self.tdiff(j, a, b);
                self.a[k * ns + j] = f * w + if j == k { self.upd_b[k] } else { 0.0 };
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
        for q in 0..nn {
            let r = -self.k[q * nn + q];
            self.self_r[q] = if r > 0.0 && self.devices.self_current(q, 0.0).is_some() {
                r
            } else {
                0.0
            };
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
        for k in 0..ns {
            let is_l = self.circuit.reactive[k].3;
            self.dc_tol_x[k] = if is_l {
                DC_SETTLE_ITOL
            } else {
                self.g[k] * DC_SETTLE_VTOL
            };
        }
        self.reset_dc_settle();
    }

    /// 今の v で素子を評価し、-F = v - p - K i と残差の 2 乗和を ji_t / i_t / fv_t に入れる
    fn eval_at(&mut self, k: &[f64], trial: bool) -> f64 {
        let nn = self.nn;
        let (v, i, ji, fv) = if trial {
            (&self.v_try, &mut self.i_t, &mut self.ji_t, &mut self.fv_t)
        } else {
            (&self.v, &mut self.i, &mut self.ji, &mut self.fv)
        };
        ji.fill(0.0);
        self.devices.eval(v, i, ji);
        let mut norm = 0.0;
        for (r, (fr, krow)) in fv.iter_mut().zip(k.chunks_exact(nn)).enumerate() {
            *fr = v[r] - self.p[r] - dot(krow, i);
            norm += *fr * *fr;
        }
        self.newton_iters += 1;
        if norm.is_finite() {
            norm
        } else {
            f64::INFINITY
        }
    }

    /// 今の点の ji からヤコビアン J = K ∂i/∂v - I を作り、その場で部分ピボット付き LU 分解を行う
    fn factor_jacobian(&mut self, k: &[f64]) -> bool {
        let nn = self.nn;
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
            return false;
        }
        self.need_factor = false;
        self.newton_factors += 1;
        true
    }

    /// v = p + K i(v) を解く（v は予測値から始める）。収束したら true。
    ///
    /// 前のサンプルの LU 因子を使い回し、残差が減らなければ現在の点で分解し直す。
    /// ポート別の制限を持つ回路では、新しいヤコビアンで導通の境目を越える際に
    /// 残差の一時的な増加を許す。直流解析および制限を指定しない回路では直線探索を行う。
    fn newton(&mut self, k_mat_is_dc: bool, kdc: &[f64]) -> bool {
        let nn = self.nn;
        if nn == 0 {
            return true;
        }
        let kbuf = std::mem::take(&mut self.k);
        let k: &[f64] = if k_mat_is_dc { kdc } else { &kbuf };
        // 直流の解析では K が違うので、変数の置き換えはしない
        let limiter = if k_mat_is_dc {
            None
        } else {
            self.devices.voltage_limiter()
        };
        let transform = !k_mat_is_dc && limiter.is_none();
        let evals_start = self.newton_iters;
        // 評価回数の上限。予算が尽きかけていても、最低 MIN_EVALS 回は試す
        let cap = NEWTON_MAX_EVALS.min(self.eval_budget.max(MIN_EVALS));
        let mut norm = self.eval_at(k, false);
        let mut converged = false;
        let mut prev_step = f64::INFINITY;
        'outer: for _ in 0..NEWTON_MAX_ITER {
            if norm < self.newton_tol * self.newton_tol {
                converged = true;
                break;
            }
            let mut fresh = false;
            if self.need_factor {
                if !self.factor_jacobian(k) {
                    break;
                }
                fresh = true;
            }
            // 方向 Δ = J⁻¹ (-F) と、ポートごとの上限に収まる最大の倍率
            let mut s = self.direction(transform, limiter.is_some());
            let mut halvings = 0;
            loop {
                let (max_step, small) = self.make_trial(s, transform, limiter);
                if small && s == 1.0 && norm < ACCEPT_RESIDUAL * ACCEPT_RESIDUAL {
                    // 全幅の更新が十分小さい: 線形近似で反映して終わる（評価を 1 回省く）
                    self.accept_linear();
                    converged = true;
                    break 'outer;
                }
                if self.newton_iters - evals_start >= cap {
                    break 'outer;
                }
                let norm_t = self.eval_at(k, true);
                if norm_t < norm || (limiter.is_some() && fresh && norm_t.is_finite()) {
                    self.accept_trial();
                    norm = norm_t;
                    if small && s == 1.0 && norm < ACCEPT_RESIDUAL * ACCEPT_RESIDUAL {
                        converged = true;
                        break 'outer;
                    }
                    // 導通が切り替わる間は傾きも大きく変わる。小さく縮む更新だけ LU を使い回す。
                    if (limiter.is_some() && max_step > 0.5)
                        || ((limiter.is_some() || !fresh) && max_step > 0.1 * prev_step)
                    {
                        self.need_factor = true;
                    }
                    prev_step = max_step;
                    continue 'outer;
                }
                if !fresh {
                    // 使い回したヤコビアンが悪かった: 今の点で作り直して方向を決め直す
                    if !self.factor_jacobian(k) {
                        break 'outer;
                    }
                    fresh = true;
                    s = self.direction(transform, limiter.is_some());
                    continue;
                }
                halvings += 1;
                if halvings > MAX_HALVINGS {
                    break 'outer;
                }
                s *= 0.5;
            }
        }
        self.k = kbuf;
        self.eval_budget = self
            .eval_budget
            .saturating_sub(self.newton_iters - evals_start);
        if !converged && norm.sqrt() < ACCEPT_RESIDUAL {
            // 更新幅の条件には届かないが、式の食い違いは十分小さい（悪条件で進みが止まっただけ）
            converged = true;
        }
        if !converged {
            // 次の立て直しは別の点から始めるため、ここでの分解は使わない。
            self.need_factor = true;
        }
        converged
    }

    /// ニュートン方向 dv = J⁻¹ (-F) を作り、ポートごとの上限に収まる最大の倍率（1 以下）を返す。
    /// 置き換えたポートは導通の膝を自分で越えられるので、上限をかけない
    fn direction(&mut self, transform: bool, per_port: bool) -> f64 {
        let nn = self.nn;
        self.dv.copy_from_slice(&self.fv);
        lu_solve(&self.jn, nn, &self.piv_n, &mut self.dv, &mut self.tmp_n);
        if per_port {
            return 1.0;
        }
        let mut scale = 1.0f64;
        for q in 0..nn {
            let d = self.dv[q];
            if transform && self.self_r[q] > 0.0 {
                continue;
            }
            let lim = self.devices.step_limit(q);
            if d.abs() * scale > lim {
                scale = lim / d.abs();
            }
        }
        scale
    }

    /// 倍率 s で試す点を v_try に作る。置き換えたポートは w = v + R i(v) を線形に動かし、
    /// そこから v を解き直す。返り値は（いちばん大きく動いたポートの幅, すべて許容誤差内か）
    fn make_trial(
        &mut self,
        s: f64,
        transform: bool,
        limiter: Option<VoltageLimiter>,
    ) -> (f64, bool) {
        let nn = self.nn;
        let mut max_step = 0.0f64;
        let mut small = true;
        for q in 0..nn {
            let v = self.v[q];
            let r = if transform { self.self_r[q] } else { 0.0 };
            let proposal = v + s * self.dv[q];
            let vt = if let Some(limit) = limiter {
                limit(q, v, proposal)
            } else if r > 0.0 {
                let gq = self.ji[q * nn + q];
                let w = v + r * self.i[q];
                let dw = self.dv[q] * (1.0 + r * gq);
                self.solve_self(q, r, w + s * dw, proposal)
            } else {
                proposal
            };
            self.v_try[q] = vt;
            let step = (vt - v).abs();
            max_step = max_step.max(step);
            if !step.is_finite()
                || step >= self.newton_tol + NEWTON_RTOL * v.abs()
                || (limiter.is_some() && vt != proposal)
            {
                small = false;
            }
        }
        (max_step, small)
    }

    /// v + r i(v) = w を v について解く（左辺は単調増加なので解は 1 つ）
    fn solve_self(&self, q: usize, r: f64, w: f64, guess: f64) -> f64 {
        let mut v = guess;
        for _ in 0..SELF_MAX_ITER {
            let Some((i, di)) = self.devices.self_current(q, v) else {
                return guess;
            };
            let d = (v + r * i - w) / (1.0 + r * di);
            v -= d;
            if d.abs() < SELF_TOL {
                break;
            }
        }
        v
    }

    /// 試した点を受け入れる
    fn accept_trial(&mut self) {
        std::mem::swap(&mut self.v, &mut self.v_try);
        std::mem::swap(&mut self.i, &mut self.i_t);
        std::mem::swap(&mut self.ji, &mut self.ji_t);
        std::mem::swap(&mut self.fv, &mut self.fv_t);
    }

    /// 試した点を、素子を評価せずに線形近似で受け入れる（更新が十分小さいとき）
    fn accept_linear(&mut self) {
        let nn = self.nn;
        for q in 0..nn {
            self.dv[q] = self.v_try[q] - self.v[q];
            self.v[q] = self.v_try[q];
        }
        for (iq, row) in self.i.iter_mut().zip(self.ji.chunks_exact(nn)) {
            *iq += dot(row, &self.dv);
        }
    }

    /// ニュートン法が収束しなかったときの立て直し。前のサンプルの解（p_last で成り立っている）から始め、
    /// p を今の値へ動かしながら解き直す。解けなければ刻みを半分にし、解ければ倍にする。
    /// 収束したら true。素子の評価回数が予算を超えたか刻みが下限を下回ったら途中でやめ、
    /// 状態更新をしないよう false を返す（step 側で直前の整合した状態を保つ）
    fn continuation(&mut self) -> bool {
        let nn = self.nn;
        self.continuations += 1;
        self.p_target.copy_from_slice(&self.p);
        self.v_good.copy_from_slice(&self.p_prev);
        let mut lam = 0.0f64;
        let mut h = 0.25f64;
        let mut ok = false;
        while self.eval_budget > 0 {
            let next = (lam + h).min(1.0);
            for q in 0..nn {
                self.p[q] = self.p_last[q] + next * (self.p_target[q] - self.p_last[q]);
            }
            self.v.copy_from_slice(&self.v_good);
            self.need_factor = true;
            let solved = self.newton(false, &[]);
            if solved {
                lam = next;
                self.v_good.copy_from_slice(&self.v);
                if lam >= 1.0 {
                    ok = true;
                    break;
                }
                h *= 2.0;
            } else {
                h *= 0.5;
                if h < CONTINUATION_MIN_STEP {
                    break;
                }
            }
        }
        if !ok {
            // 途中で失敗した解（lam < 1）をそのまま状態更新へ渡すとコンデンサが暴走するため、
            // step 側で直前の整合した状態へ戻せるよう分解フラグだけ立てる
            self.need_factor = true;
        }
        ok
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
            self.need_factor = true;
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
        self.p_prev.copy_from_slice(&self.v);
        self.p_prev2.copy_from_slice(&self.v);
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
        // 直流の状態で過渡の式の p と出力を求めておく（最初のサンプルの立て直しと自動復帰に使う）
        for q in 0..nn {
            self.p_last[q] = self.ec[q] + dot(&self.d[q * ns..(q + 1) * ns], &self.x);
        }
        for o in 0..self.ny {
            self.y_dc[o] = self.eyc[o]
                + dot(&self.dy[o * ns..(o + 1) * ns], &self.x)
                + dot(&self.fy[o * nn..(o + 1) * nn], &self.i);
        }
        self.y.copy_from_slice(&self.y_dc);
        self.y_raw.copy_from_slice(&self.y_dc);
        self.x_dc.copy_from_slice(&self.x);
        self.v_dc.copy_from_slice(&self.v);
        self.i_dc.copy_from_slice(&self.i);
        self.p_dc.copy_from_slice(&self.p_last);
        self.v_last.copy_from_slice(&self.v);
        self.i_last.copy_from_slice(&self.i);
        self.consecutive_failures = 0;
        self.window_samples = 0;
        self.window_failures = 0;
        self.window_armed = true;
        self.reset_dc_settle();
        self.fade_left = 0;
    }

    /// 無音安定の積算を初期化する
    #[inline]
    fn reset_dc_settle(&mut self) {
        if self.dc_settle_count > 0 || self.dc_prev_valid {
            self.dc_acc_x.fill(0.0);
            self.dc_acc_v.fill(0.0);
            self.dc_acc_i.fill(0.0);
            self.dc_acc_p.fill(0.0);
            self.dc_acc_y.fill(0.0);
            self.dc_settle_count = 0;
            self.dc_prev_valid = false;
        }
    }

    /// 状態・ポート電圧・電流を直流の動作点へ戻す。ヒープを確保しない
    fn recover_to_dc(&mut self) {
        for o in 0..self.ny {
            self.fade_from[o] = if self.y[o].is_finite() {
                self.y[o]
            } else {
                self.y_dc[o]
            };
        }
        self.fade_left = self.fade_len;
        self.y_raw.copy_from_slice(&self.y_dc);
        self.x.copy_from_slice(&self.x_dc);
        self.v.copy_from_slice(&self.v_dc);
        self.i.copy_from_slice(&self.i_dc);
        self.v_last.copy_from_slice(&self.v_dc);
        self.i_last.copy_from_slice(&self.i_dc);
        self.p_last.copy_from_slice(&self.p_dc);
        self.p_prev.copy_from_slice(&self.v_dc);
        self.p_prev2.copy_from_slice(&self.v_dc);
        self.need_factor = true;
        self.consecutive_failures = 0;
        self.window_samples = 0;
        self.window_failures = 0;
        self.reset_dc_settle();
        self.recoveries += 1;
    }

    /// 復帰後のフェード中であれば、直近の有効な出力（復帰直後は y_dc）へ向けて滑らかにつなぐ。
    /// 成功時と失敗時で目標を切り替えないことで、フェード中の往復（段差）を防ぐ
    #[inline]
    fn finish_fade(&mut self) {
        if self.fade_left > 0 {
            let alpha = self.fade_left as f64 / self.fade_len as f64;
            for o in 0..self.ny {
                self.y[o] = self.y_raw[o] + alpha * (self.fade_from[o] - self.y_raw[o]);
            }
            self.fade_left -= 1;
        }
    }

    /// 窓を 1 サンプル進め、満了時に窓復帰の発火または再アームを判定する
    #[inline]
    fn advance_window(&mut self) -> bool {
        self.window_samples += 1;
        if self.window_samples < self.window_len {
            return false;
        }
        let failures = self.window_failures;
        self.window_samples = 0;
        self.window_failures = 0;
        if failures >= self.window_fail_threshold {
            if self.window_armed {
                self.window_armed = false;
                return true;
            }
        } else if failures < self.window_rearm_threshold {
            self.window_armed = true;
        }
        false
    }

    /// 失敗を記録し、連続回数または窓満了時の失敗割合がしきい値を超えたら true を返す。
    /// 窓による復帰が一度発火した後は、再アームしきい値未満の健全な窓を通過するまで
    /// 窓による再復帰を抑止し、強い高音の持続中に直流への巻き戻しを繰り返すのを防ぐ
    #[inline]
    fn record_failure(&mut self) -> bool {
        self.newton_failures += 1;
        self.consecutive_failures += 1;
        self.window_failures += 1;
        let window_tripped = self.advance_window();
        self.consecutive_failures >= self.recovery_threshold || window_tripped
    }

    /// 無音中の状態平均を積算し、連続する 2 窓の差が小さければ直流の動作点の控えを更新する
    #[inline]
    fn update_dc_snapshot(&mut self) {
        for (a, &v) in self.dc_acc_x.iter_mut().zip(&self.x_next) {
            *a += v;
        }
        for (a, &v) in self.dc_acc_v.iter_mut().zip(&self.v) {
            *a += v;
        }
        for (a, &v) in self.dc_acc_i.iter_mut().zip(&self.i) {
            *a += v;
        }
        for (a, &v) in self.dc_acc_p.iter_mut().zip(&self.p) {
            *a += v;
        }
        for (a, &v) in self.dc_acc_y.iter_mut().zip(&self.y_raw) {
            *a += v;
        }
        self.dc_settle_count += 1;
        if self.dc_settle_count < self.dc_settle_len {
            return;
        }
        let inv = self.dc_settle_inv;
        let mut stable = self.dc_prev_valid;
        if stable {
            for ((&acc, &prev), &tol) in self
                .dc_acc_x
                .iter()
                .zip(&self.dc_prev_x)
                .zip(&self.dc_tol_x)
            {
                let cur = acc * inv;
                if (cur - prev).abs() > tol + DC_SETTLE_RTOL * prev.abs() {
                    stable = false;
                    break;
                }
            }
        }
        if stable {
            for (&acc, &prev) in self.dc_acc_v.iter().zip(&self.dc_prev_v) {
                let cur = acc * inv;
                if (cur - prev).abs() > DC_SETTLE_VTOL + DC_SETTLE_RTOL * prev.abs() {
                    stable = false;
                    break;
                }
            }
        }
        if stable {
            for (&acc, &prev) in self.dc_acc_y.iter().zip(&self.dc_prev_y) {
                let cur = acc * inv;
                if (cur - prev).abs() > DC_SETTLE_VTOL + DC_SETTLE_RTOL * prev.abs() {
                    stable = false;
                    break;
                }
            }
        }
        if stable {
            for (dst, &acc) in self.x_dc.iter_mut().zip(&self.dc_acc_x) {
                *dst = acc * inv;
            }
            for (dst, &acc) in self.v_dc.iter_mut().zip(&self.dc_acc_v) {
                *dst = acc * inv;
            }
            for (dst, &acc) in self.i_dc.iter_mut().zip(&self.dc_acc_i) {
                *dst = acc * inv;
            }
            for (dst, &acc) in self.p_dc.iter_mut().zip(&self.dc_acc_p) {
                *dst = acc * inv;
            }
            for (dst, &acc) in self.y_dc.iter_mut().zip(&self.dc_acc_y) {
                *dst = acc * inv;
            }
        }
        for (prev, &acc) in self.dc_prev_x.iter_mut().zip(&self.dc_acc_x) {
            *prev = acc * inv;
        }
        for (prev, &acc) in self.dc_prev_v.iter_mut().zip(&self.dc_acc_v) {
            *prev = acc * inv;
        }
        for (prev, &acc) in self.dc_prev_y.iter_mut().zip(&self.dc_acc_y) {
            *prev = acc * inv;
        }
        self.dc_prev_valid = true;
        self.dc_acc_x.fill(0.0);
        self.dc_acc_v.fill(0.0);
        self.dc_acc_i.fill(0.0);
        self.dc_acc_p.fill(0.0);
        self.dc_acc_y.fill(0.0);
        self.dc_settle_count = 0;
    }

    /// 1 サンプル進める。u は入力信号。出力は `output(k)` で読む。ヒープを確保しない
    #[inline]
    pub fn step(&mut self, u: f64) {
        let (ns, nn, ny) = (self.ns, self.nn, self.ny);
        if !u.is_finite() {
            let tripped = self.record_failure();
            if tripped || !self.y.iter().all(|v| v.is_finite()) {
                self.recover_to_dc();
            }
            self.finish_fade();
            return;
        }
        for q in 0..nn {
            let s = self.e[q] * u + self.ec[q] + dot(&self.d[q * ns..(q + 1) * ns], &self.x);
            self.p[q] = s;
            // 初期値: 直前 3 サンプルの解から 2 次式で外挿する
            let (v1, v2, v3) = (self.v[q], self.p_prev[q], self.p_prev2[q]);
            let pred = 3.0 * (v1 - v2) + v3;
            self.v[q] = if pred.is_finite() {
                pred
            } else {
                self.v_last[q]
            };
            self.p_prev2[q] = v2;
            self.p_prev[q] = v1;
        }
        let solved = if nn == 0 {
            true
        } else {
            self.newton(false, &[]) || self.continuation()
        };
        if !solved {
            let tripped = self.record_failure();
            let mut sum = 0.0;
            for &v in &self.v {
                sum += v;
            }
            for &v in &self.i {
                sum += v;
            }
            for &v in &self.x {
                sum += v;
            }
            for &v in &self.y {
                sum += v;
            }
            if !sum.is_finite() || tripped {
                self.recover_to_dc();
            } else {
                // 食い違った (u, i) で状態 x を進めるとコンデンサが暴走するため、
                // 失敗したサンプルは直前の整合した状態を保つ
                self.v.copy_from_slice(&self.v_last);
                self.i.copy_from_slice(&self.i_last);
                self.p_prev.copy_from_slice(&self.v_last);
                self.p_prev2.copy_from_slice(&self.v_last);
                self.need_factor = true;
                self.reset_dc_settle();
            }
            self.finish_fade();
            return;
        }
        let mut finite_sum = 0.0;
        for o in 0..ny {
            let val = self.ey[o] * u
                + self.eyc[o]
                + dot(&self.dy[o * ns..(o + 1) * ns], &self.x)
                + dot(&self.fy[o * nn..(o + 1) * nn], &self.i);
            self.y_raw[o] = val;
            finite_sum += val;
        }
        for k in 0..ns {
            let val = self.b[k] * u
                + self.bc[k]
                + dot(&self.a[k * ns..(k + 1) * ns], &self.x)
                + dot(&self.c[k * nn..(k + 1) * nn], &self.i);
            self.x_next[k] = val;
            finite_sum += val;
        }
        if nn > 0 {
            for &v in &self.v {
                finite_sum += v;
            }
            for &v in &self.i {
                finite_sum += v;
            }
        }
        if !finite_sum.is_finite() {
            self.newton_failures += 1;
            self.recover_to_dc();
            self.finish_fade();
            return;
        }
        self.consecutive_failures = 0;
        if (nn > 0 || self.window_samples > 0) && self.advance_window() {
            self.recover_to_dc();
            self.finish_fade();
            return;
        }
        if u.abs() < DC_SETTLE_INPUT && self.fade_left == 0 {
            self.update_dc_snapshot();
        } else if self.dc_settle_count > 0 || self.dc_prev_valid {
            self.reset_dc_settle();
        }
        if nn > 0 {
            std::mem::swap(&mut self.p_last, &mut self.p);
            self.v_last.copy_from_slice(&self.v);
            self.i_last.copy_from_slice(&self.i);
        }
        std::mem::swap(&mut self.x, &mut self.x_next);
        if self.fade_left > 0 {
            self.finish_fade();
        } else {
            std::mem::swap(&mut self.y, &mut self.y_raw);
        }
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
    fn capacitance_change_moves_corner_and_keeps_voltage() {
        // 直流 1V で充電した RC ローパス（約 1kHz）の容量を 1/4 にすると、角周波数が 4 倍になる。
        // 替えた瞬間にコンデンサの電圧（出力）は跳ばない
        let mut c = Circuit::new();
        let i = c.node("in");
        let o = c.node("out");
        let vb = c.node("vb");
        c.vsource(vb, GND, Source::Dc(1.0));
        c.vsource(i, vb, Source::Input);
        c.resistor(i, o, 1e3);
        let cap = c.capacitor(o, GND, 159.155e-9);
        c.output(o, GND);
        let mut dk = Dk::new(c, NoDevices, 96000.0);
        dk.step(0.0);
        let before = dk.output(0);
        dk.set_capacitance(cap, 159.155e-9 / 4.0);
        dk.rebuild();
        dk.step(0.0);
        assert!(
            (dk.output(0) - before).abs() < 1e-9,
            "{before} → {}",
            dk.output(0)
        );
        for f in [400.0, 2000.0, 4000.0] {
            let want = 1.0 / (1.0 + (f / 4000.0f64).powi(2)).sqrt();
            // 直流の 1V を除いた交流分の利得
            let n = 48000;
            let (mut acc, mut accx) = (0.0, 0.0);
            for t in 0..n {
                let u = (2.0 * PI * f * t as f64 / 96000.0).sin();
                dk.step(u);
                if t > n / 2 {
                    acc += (dk.output(0) - 1.0).powi(2);
                    accx += u * u;
                }
            }
            let got = (acc / accx).sqrt();
            assert!((got - want).abs() < 0.01, "f={f} want={want} got={got}");
        }
    }

    #[test]
    fn vcvs_makes_a_non_inverting_amplifier() {
        // 利得 1e5 のオペアンプで 1 + 9k/1k = 10 倍の非反転増幅
        let mut c = Circuit::new();
        let i = c.node("in");
        let o = c.node("out");
        let m = c.node("minus");
        c.vsource(i, GND, Source::Input);
        c.vcvs(o, GND, i, m, 1e5);
        c.resistor(o, m, 9e3);
        c.resistor(m, GND, 1e3);
        c.output(o, GND);
        let mut dk = Dk::new(c, NoDevices, 48000.0);
        let got = sine_gain(&mut dk, 1000.0);
        assert!((got - 10.0).abs() < 1e-2, "{got}");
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

    #[test]
    fn recovers_to_dc_after_nan_device_and_consecutive_failures() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct FaultyDiodes {
            broken: AtomicBool,
        }
        impl Devices for FaultyDiodes {
            fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
                if self.broken.load(Ordering::Relaxed) {
                    i[0] = f64::NAN;
                    jac[0] = f64::NAN;
                    return;
                }
                let (is, vt) = (1e-9, 0.02585 * 1.75);
                let (a, b) = ((v[0] / vt).exp(), (-v[0] / vt).exp());
                i[0] = is * (a - b);
                jac[0] = is * (a + b) / vt;
            }
            fn step_limit(&self, _port: usize) -> f64 {
                0.1
            }
        }
        let mut c = Circuit::new();
        let i = c.node("in");
        let o = c.node("out");
        c.vsource(i, GND, Source::Input);
        c.resistor(i, o, 2.2e3);
        c.capacitor(o, GND, 10e-9);
        c.port(o, GND);
        c.output(o, GND);
        let mut dk = Dk::new(
            c,
            FaultyDiodes {
                broken: AtomicBool::new(false),
            },
            48000.0,
        );
        dk.step(0.5);
        let before = dk.output(0);
        assert!(before.is_finite() && before > 0.0);

        // 非有限が返る失敗は隠さず数えつつ即座に直流へ戻し、段差なく減衰させる
        dk.devices.broken.store(true, Ordering::Relaxed);
        dk.step(0.5);
        assert_eq!(dk.newton_failures, 1);
        assert_eq!(dk.recoveries, 1);
        assert!((dk.output(0) - before).abs() < 1e-12);

        dk.devices.broken.store(false, Ordering::Relaxed);
        let mut prev = dk.output(0);
        let mut max_step = 0.0f64;
        for _ in 0..1000 {
            dk.step(0.0);
            let y = dk.output(0);
            assert!(y.is_finite());
            max_step = max_step.max((y - prev).abs());
            prev = y;
        }
        assert_eq!(dk.newton_failures, 1, "正常復帰後は失敗が増えない");
        assert!(
            dk.output(0).abs() < 1e-9,
            "無音で 0 へ戻る: {}",
            dk.output(0)
        );
        assert!(max_step < 0.05, "復帰時の段差が小さい: {max_step}");
    }

    #[test]
    fn recovers_after_bad_nan_input() {
        let mut c = Circuit::new();
        let i = c.node("in");
        let o = c.node("out");
        c.vsource(i, GND, Source::Input);
        c.resistor(i, o, 2.2e3);
        c.capacitor(o, GND, 10e-9);
        c.port(o, GND);
        c.output(o, GND);
        let mut dk = Dk::new(c, Diodes, 48000.0);
        for _ in 0..60 {
            dk.step(f64::NAN);
            assert!(dk.output(0).is_finite());
        }
        assert_eq!(dk.newton_failures, 60);
        assert!(dk.recoveries >= 1);
        for _ in 0..500 {
            dk.step(0.0);
        }
        assert_eq!(dk.newton_failures, 60);
        assert!(dk.output(0).abs() < 1e-9);
    }

    #[test]
    fn recovers_after_consecutive_and_intermittent_finite_failures() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct FiniteStuck {
            stuck: AtomicBool,
        }
        impl Devices for FiniteStuck {
            fn eval(&self, v: &[f64], i: &mut [f64], jac: &mut [f64]) {
                if self.stuck.load(Ordering::Relaxed) {
                    // 有限だが物理的に解を持たない大きな電流を返し、ニュートン法を必ず失敗させる
                    i[0] = 1e6;
                    jac[0] = 0.0;
                    return;
                }
                let (is, vt) = (1e-9, 0.02585 * 1.75);
                let (a, b) = ((v[0] / vt).exp(), (-v[0] / vt).exp());
                i[0] = is * (a - b);
                jac[0] = is * (a + b) / vt;
            }
            fn step_limit(&self, _port: usize) -> f64 {
                0.1
            }
        }
        let make = || {
            let mut c = Circuit::new();
            let i = c.node("in");
            let o = c.node("out");
            c.vsource(i, GND, Source::Input);
            c.resistor(i, o, 2.2e3);
            c.capacitor(o, GND, 10e-9);
            c.port(o, GND);
            c.output(o, GND);
            Dk::new(
                c,
                FiniteStuck {
                    stuck: AtomicBool::new(false),
                },
                48000.0,
            )
        };

        // 1) 連続 1ms（48kHz で 48 サンプル）の有限失敗で自動復帰する
        let mut dk = make();
        dk.devices.stuck.store(true, Ordering::Relaxed);
        for _ in 0..dk.recovery_threshold {
            dk.step(0.2);
            assert!(dk.output(0).is_finite());
        }
        assert_eq!(dk.newton_failures, dk.recovery_threshold);
        assert_eq!(dk.recoveries, 1, "連続失敗のしきい値で直流へ戻る");
        dk.devices.stuck.store(false, Ordering::Relaxed);
        for _ in 0..500 {
            dk.step(0.0);
        }
        assert_eq!(dk.newton_failures, dk.recovery_threshold);
        assert!(dk.output(0).abs() < 1e-9);

        // 2) 成功を挟む間欠的（50%）な有限失敗でも窓の割合で自動復帰し、
        // 再アームしきい値（5%）未満の健全な窓を通るまで再発火しない
        let mut dk = make();
        for t in 0..dk.window_len {
            dk.devices.stuck.store(t % 2 == 0, Ordering::Relaxed);
            dk.step(0.1);
            assert!(dk.output(0).is_finite());
        }
        assert_eq!(dk.recoveries, 1, "間欠的な失敗割合でも直流へ戻る");
        // 50% 失敗が続いても、健全な窓を通るまでは繰り返さない
        for t in 0..dk.window_len * 3 {
            dk.devices.stuck.store(t % 2 == 0, Ordering::Relaxed);
            dk.step(0.1);
        }
        assert_eq!(dk.recoveries, 1, "失敗が続く間は窓復帰を繰り返さない");
        // 20% 失敗（発火しきい値 25% 未満だが再アームしきい値 5% 以上）でも再アームされない
        for t in 0..dk.window_len {
            dk.devices.stuck.store(t % 5 == 0, Ordering::Relaxed);
            dk.step(0.1);
        }
        for t in 0..dk.window_len {
            dk.devices.stuck.store(t % 2 == 0, Ordering::Relaxed);
            dk.step(0.1);
        }
        assert_eq!(dk.recoveries, 1, "境界付近の失敗率では再アームされない");
        // 健全な窓（失敗 0）を 1 回通過すると再アームされ、次の 50% 失敗で再び復帰する
        dk.devices.stuck.store(false, Ordering::Relaxed);
        for _ in 0..dk.window_len {
            dk.step(0.0);
        }
        for t in 0..dk.window_len {
            dk.devices.stuck.store(t % 2 == 0, Ordering::Relaxed);
            dk.step(0.1);
        }
        assert_eq!(dk.recoveries, 2, "健全な窓を通過した後は再び復帰できる");
        dk.devices.stuck.store(false, Ordering::Relaxed);
        let f_before = dk.newton_failures;
        for _ in 0..500 {
            dk.step(0.0);
        }
        assert_eq!(dk.newton_failures, f_before);
        assert!(dk.output(0).abs() < 1e-9);
    }

    #[test]
    fn fade_does_not_jump_on_alternating_failures() {
        let mut c = Circuit::new();
        let i = c.node("in");
        let o = c.node("out");
        c.vsource(i, GND, Source::Input);
        c.resistor(i, o, 2.2e3);
        c.capacitor(o, GND, 10e-9);
        c.port(o, GND);
        c.output(o, GND);
        let fs = 48000.0;
        let mut dk = Dk::new(c, Diodes, fs);
        // 0.5V・196Hz で出力を立たせてから NaN 1 回で復帰させ、フェード中に失敗を挟む
        let mut t = 0usize;
        while t < 400 {
            dk.step(0.5 * (2.0 * PI * 196.0 * t as f64 / fs).sin());
            t += 1;
        }
        for _ in 0..dk.recovery_threshold {
            dk.step(f64::NAN);
        }
        assert_eq!(dk.recoveries, 1);
        let mut prev = dk.output(0);
        let mut max_step = 0.0f64;
        for k in 0..300 {
            let u = if k % 20 == 19 {
                f64::NAN
            } else {
                0.5 * (2.0 * PI * 196.0 * (t + k) as f64 / fs).sin()
            };
            dk.step(u);
            let y = dk.output(0);
            max_step = max_step.max((y - prev).abs());
            prev = y;
        }
        assert!(
            max_step < 0.02,
            "フェード中に失敗が混ざっても出力が跳ばない: {max_step}"
        );
    }

    #[test]
    fn dc_snapshot_updates_after_settling_in_silence() {
        // 時定数が長い回路（4k // 1k = 800Ω、C = 100µF → τ = 80ms）で検証する。
        // 控えの更新が働かず古い 1.0V へ戻ると、フェード完了直後も 0.9V 以上に留まって落ちる
        let fs = 48000.0;
        let mut c = Circuit::new();
        let s = c.node("s");
        let o = c.node("o");
        c.vsource(s, GND, Source::Dc(2.0));
        let r_top = c.resistor(s, o, 1e3);
        c.resistor(o, GND, 1e3);
        c.capacitor(o, GND, 100e-6);
        c.output(o, GND);
        let mut dk = Dk::new(c, NoDevices, fs);
        assert!((dk.output(0) - 1.0).abs() < 1e-6);
        dk.set_resistance(r_top, 4e3);
        dk.rebuild();

        // 放電途中（100ms 後、出力がまだ 0.57V 付近で降下中）の強制復帰では、
        // 途中値を直流の動作点として保存せず古い 1.0V 側へ戻る
        for _ in 0..(fs * 0.1) as usize {
            dk.step(0.0);
        }
        let mid_y = dk.output(0);
        assert!(mid_y > 0.5 && mid_y < 0.7, "放電途中の値: {mid_y}");
        for _ in 0..dk.recovery_threshold {
            dk.step(f64::NAN);
        }
        assert_eq!(dk.recoveries, 1);
        for _ in 0..dk.fade_len {
            dk.step(0.0);
        }
        assert!(
            dk.output(0) > 0.85,
            "放電途中の値 {mid_y} を動作点として保存した: {}",
            dk.output(0)
        );

        // 十分に落ち着いた後（1.5s）なら、-80dB のノイズ下でも控えが 0.4V に更新される
        let mut state: u64 = 0x1234_5678_9abc_def0;
        let mut next_noise = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (((state >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0) * 1e-4
        };
        for _ in 0..(fs * 1.5) as usize {
            dk.step(next_noise());
        }
        assert!(
            (dk.output(0) - 0.4).abs() < 1e-3,
            "収束後: {}",
            dk.output(0)
        );
        for _ in 0..dk.recovery_threshold {
            dk.step(f64::NAN);
        }
        assert_eq!(dk.recoveries, 2);
        // フェード完了直後（時定数 80ms に対して 5ms）に更新後の 0.4V を保つことを確認する
        for _ in 0..dk.fade_len {
            dk.step(0.0);
        }
        assert!(
            (dk.output(0) - 0.4).abs() < 1e-2,
            "古い動作点へ戻っている: {}",
            dk.output(0)
        );
    }
}
