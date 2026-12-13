//! Neural Amp Modeler（NAM）のモデル（`.nam`）を読み込んで実行する。
//!
//! 公式の実装 NeuralAmpModelerCore（MIT）の計算を Rust に移したもので、出回っているモデルの大半を占める
//! 2 つの形式だけを扱う。
//!
//! - WaveNet（古典的な設定: 層の並びごとに 1x1 の入力変換、膨張畳み込みの層、ヘッドの 1x1）
//! - LSTM（層を重ねた LSTM と、線形のヘッド）
//!
//! それ以外の形式・設定（A2、FiLM、slimmable、ヘッドの畳み込みなど）は、読み込み時にエラーにする。
//! 計算は公式と同じ f32 で行う。process はヒープを確保しない。

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde_json::Value;

/// 1 回の process で扱う最大のフレーム数の何倍まで、履歴バッファを巻き戻さずに書き進めるか
const REWIND_FACTOR: usize = 8;
/// 既定のサンプリング周波数（古い形式のモデルには書かれていない）
pub const DEFAULT_SAMPLE_RATE: f64 = 48000.0;

/// 音量を測る試験信号のピーク（ボルト）。既定の BD-2 の出力（ギターの単音・和音で 0.2V 前後）に合わせる
pub const PROBE_PEAK_VOLTS: f64 = 0.25;
/// 音量をそろえる倍率の上下限（dB）。無音に近いモデルで倍率が暴れないようにする
const NORM_LIMIT_DB: f64 = 30.0;

/// モデルに書かれた付加情報
#[derive(Clone, Debug, Default)]
pub struct NamInfo {
    /// フルスケールの正弦波に当たる入力のレベル（dBu RMS）
    pub input_level_dbu: Option<f64>,
    /// フルスケールの正弦波に当たる出力のレベル（dBu RMS）
    pub output_level_dbu: Option<f64>,
    /// 出力の大きさ（dB。学習ツールが書く。ここでは使わず、読み込み時に測り直す）
    pub loudness: Option<f64>,
    /// 学習したサンプリング周波数（書かれていなければ None）
    pub sample_rate: Option<f64>,
    pub architecture: String,
}

/// 読み込み済みのモデル（状態を持つ）
#[derive(Clone)]
pub struct NamModel {
    pub name: String,
    pub info: NamInfo,
    net: Net,
    /// 落ち着かせた直後の状態（reset で戻す）
    pristine: Box<Net>,
    prewarm: usize,
    /// 試験信号で測った、出力の大きさを入力（アンプ OFF）にそろえる倍率
    norm_gain: f64,
}

#[derive(Clone)]
enum Net {
    WaveNet(WaveNet),
    Lstm(Lstm),
}

impl NamModel {
    /// ファイルから読む。name はファイル名（拡張子なし）
    pub fn load(path: &Path, max_block: usize) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("NAM のモデルを読めない: {}", path.display()))?;
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self::from_json(&name, &text, max_block)
            .with_context(|| format!("NAM のモデルを使えない: {}", path.display()))
    }

    pub fn from_json(name: &str, text: &str, max_block: usize) -> Result<Self> {
        let v: Value = serde_json::from_str(text).context("JSON として読めない")?;
        let arch = v["architecture"]
            .as_str()
            .context("architecture が無い")?
            .to_string();
        let config = &v["config"];
        let weights: Vec<f32> = v["weights"]
            .as_array()
            .context("weights が無い")?
            .iter()
            .map(|w| {
                w.as_f64()
                    .map(|x| x as f32)
                    .context("weights に数値でないものがある")
            })
            .collect::<Result<_>>()?;
        let meta = &v["metadata"];
        let info = NamInfo {
            input_level_dbu: meta["input_level_dbu"].as_f64(),
            output_level_dbu: meta["output_level_dbu"].as_f64(),
            loudness: meta["loudness"].as_f64(),
            sample_rate: v["sample_rate"].as_f64(),
            architecture: arch.clone(),
        };
        let (net, prewarm) = match arch.as_str() {
            "WaveNet" => {
                let w = WaveNet::new(config, &weights, max_block)?;
                let p = w.receptive_field() + 1;
                (Net::WaveNet(w), p)
            }
            "LSTM" => {
                let l = Lstm::new(config, &weights)?;
                // 公式と同じく 0.5 秒
                let sr = info.sample_rate.unwrap_or(DEFAULT_SAMPLE_RATE);
                (Net::Lstm(l), ((0.5 * sr) as usize).max(1))
            }
            other => bail!("未対応の形式: {other}（WaveNet と LSTM だけを扱う）"),
        };
        let mut m = Self {
            name: name.to_string(),
            info,
            pristine: Box::new(net.clone()),
            net,
            prewarm,
            norm_gain: 1.0,
        };
        m.prewarm(max_block);
        m.net.compact();
        m.pristine = Box::new(m.net.clone());
        m.norm_gain = m.measure_norm_gain(max_block);
        m.reset();
        Ok(m)
    }

    /// 無音を流して内部の状態を落ち着かせる（公式の Reset と同じ。ヒープを確保しない）
    pub fn prewarm(&mut self, max_block: usize) {
        let zeros = [0f32; 64];
        let mut sink = [0f32; 64];
        let step = 64.min(max_block.max(1));
        let mut left = self.prewarm;
        while left > 0 {
            let n = left.min(step);
            self.process(&zeros[..n], &mut sink[..n]);
            left -= n;
        }
    }

    /// モデルのデジタルのフルスケール 1.0 が何ボルト（ピーク）に当たるか。
    /// input_level_dbu（フルスケールの正弦波の RMS）があればそれから求め、無ければ 1V とする
    pub fn volts_per_fs(&self) -> f64 {
        match self.info.input_level_dbu {
            Some(dbu) => 0.774_596_7 * 10f64.powf(dbu / 20.0) * std::f64::consts::SQRT_2,
            None => 1.0,
        }
    }

    /// 出力の大きさを、アンプ OFF（入力のボルトをそのままデジタルの値にしたもの）にそろえる倍率
    pub fn loudness_gain(&self) -> f64 {
        self.norm_gain
    }

    /// 試験信号（probe_signal）を通し、出力の RMS が入力の RMS（ボルト）と同じになる倍率を求める。
    /// 状態は変わるので、呼んだ後に reset する
    fn measure_norm_gain(&mut self, max_block: usize) -> f64 {
        let fs = self.info.sample_rate.unwrap_or(DEFAULT_SAMPLE_RATE);
        let volts = probe_signal(fs);
        let g = 1.0 / self.volts_per_fs();
        let x: Vec<f32> = volts.iter().map(|v| (v * g) as f32).collect();
        let mut y = vec![0f32; x.len()];
        for (xi, yi) in x
            .chunks(max_block.max(1))
            .zip(y.chunks_mut(max_block.max(1)))
        {
            self.process(xi, yi);
        }
        let rms = |v: &mut dyn Iterator<Item = f64>| {
            let (s, n) = v.fold((0.0, 0usize), |(s, n), a| (s + a * a, n + 1));
            (s / n.max(1) as f64).sqrt()
        };
        let rin = rms(&mut volts.iter().copied());
        let rout = rms(&mut y.iter().map(|a| *a as f64));
        let lim = 10f64.powf(NORM_LIMIT_DB / 20.0);
        if !(rout.is_finite() && rout > 0.0) {
            return lim;
        }
        (rin / rout).clamp(1.0 / lim, lim)
    }

    /// 読み込んだ直後（無音で落ち着かせた状態）に戻す。ヒープを確保しない
    pub fn reset(&mut self) {
        self.net.restore(&self.pristine);
    }

    /// 無音から落ち着くまでに要るサンプル数（受容野）
    pub fn prewarm_samples(&self) -> usize {
        self.prewarm
    }

    /// input と output は同じ長さで、max_block 以下であること
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) {
        match &mut self.net {
            Net::WaveNet(w) => w.process(input, output),
            Net::Lstm(l) => l.process(input, output),
        }
    }
}

impl Net {
    /// 履歴を先頭に寄せる（restore で写す量を受容野ぶんだけにする）
    fn compact(&mut self) {
        if let Net::WaveNet(w) = self {
            for l in w.arrays.iter_mut().flat_map(|a| a.layers.iter_mut()) {
                l.compact();
            }
        }
    }

    /// 状態だけを src から写す（重みは同じものの前提）。ヒープを確保しない
    fn restore(&mut self, src: &Net) {
        match (self, src) {
            (Net::WaveNet(w), Net::WaveNet(s)) => {
                for (a, b) in w.arrays.iter_mut().zip(&s.arrays) {
                    for (l, m) in a.layers.iter_mut().zip(&b.layers) {
                        l.restore(m);
                    }
                }
            }
            (Net::Lstm(l), Net::Lstm(s)) => {
                for (a, b) in l.layers.iter_mut().zip(&s.layers) {
                    a.xh.copy_from_slice(&b.xh);
                    a.c.copy_from_slice(&b.c);
                }
            }
            _ => unreachable!("同じモデルの状態どうしで写す"),
        }
    }
}

/// 音量を測る試験信号（ボルト）。ギターの撥弦に近い、倍音を持ち減衰する音を 6 つ鳴らす（約 1.2 秒）
pub fn probe_signal(fs: f64) -> Vec<f64> {
    const NOTES: [f64; 6] = [82.41, 110.0, 146.83, 196.0, 246.94, 329.63];
    let per = (0.2 * fs) as usize;
    let mut x = vec![0.0; per * NOTES.len()];
    for (k, f) in NOTES.iter().enumerate() {
        for i in 0..per {
            let t = i as f64 / fs;
            let env = (-6.0 * t).exp() * (1.0 - (-t * 400.0).exp());
            let mut v = 0.0;
            for h in 1..=8 {
                v += (2.0 * std::f64::consts::PI * f * h as f64 * t).sin() / h as f64;
            }
            x[k * per + i] = env * v;
        }
    }
    let peak = x.iter().fold(0f64, |a, v| a.max(v.abs()));
    for v in &mut x {
        *v *= PROBE_PEAK_VOLTS / peak;
    }
    x
}

/// 重みを先頭から順に取り出す
struct Weights<'a> {
    w: &'a [f32],
    pos: usize,
}

impl Weights<'_> {
    fn take(&mut self, n: usize) -> Result<Vec<f32>> {
        if self.pos + n > self.w.len() {
            bail!("weights の数が足りない（{} 個しか無い）", self.w.len());
        }
        let v = self.w[self.pos..self.pos + n].to_vec();
        self.pos += n;
        Ok(v)
    }

    fn finish(&self) -> Result<()> {
        if self.pos != self.w.len() {
            bail!(
                "weights の数が合わない（{} 個使い、{} 個ある）",
                self.pos,
                self.w.len()
            );
        }
        Ok(())
    }
}

fn get_usize(v: &Value, key: &str) -> Result<usize> {
    v[key]
        .as_u64()
        .map(|x| x as usize)
        .with_context(|| format!("{key} が無いか整数でない"))
}

/// 知らないキーがあればエラーにする（未対応の拡張を黙って無視しない）
fn check_keys(v: &Value, allowed: &[&str], what: &str) -> Result<()> {
    let obj = v
        .as_object()
        .with_context(|| format!("{what} がオブジェクトでない"))?;
    for (k, val) in obj {
        if !allowed.contains(&k.as_str()) && !val.is_null() {
            bail!("{what} の未対応の設定: {k}");
        }
    }
    Ok(())
}

#[derive(Copy, Clone, Debug)]
enum Activation {
    Tanh,
    Hardtanh,
    Relu,
    LeakyRelu,
    Sigmoid,
}

impl Activation {
    fn parse(v: &Value) -> Result<Self> {
        let s = v
            .as_str()
            .context("activation が文字列でない（未対応の形式）")?;
        Ok(match s {
            // Fasttanh は公式では近似式だが、ここでは正確な tanh を使う（差は 1e-3 程度）
            "Tanh" | "Fasttanh" => Self::Tanh,
            "Hardtanh" => Self::Hardtanh,
            "ReLU" => Self::Relu,
            "LeakyReLU" => Self::LeakyRelu,
            "Sigmoid" => Self::Sigmoid,
            other => bail!("未対応の活性化関数: {other}"),
        })
    }

    #[inline]
    fn apply(self, x: f32) -> f32 {
        match self {
            Self::Tanh => tanh_approx(x),
            Self::Hardtanh => x.clamp(-1.0, 1.0),
            Self::Relu => x.max(0.0),
            Self::LeakyRelu => {
                if x > 0.0 {
                    x
                } else {
                    0.01 * x
                }
            }
            Self::Sigmoid => sigmoid(x),
        }
    }
}

/// tanh の有理式の近似（Eigen の ptanh_float と同じ係数。誤差は f32 の数 ulp）。
/// 標準の tanh より速く、ループの中で SIMD にできる
#[inline]
fn tanh_approx(x: f32) -> f32 {
    const CLAMP: f32 = 7.905_311;
    const A1: f32 = 4.893_524_6e-3;
    const A3: f32 = 6.372_619_3e-4;
    const A5: f32 = 1.485_722_4e-5;
    const A7: f32 = 5.122_297e-8;
    const A9: f32 = -8.604_672e-11;
    const A11: f32 = 2.000_188e-13;
    const A13: f32 = -2.760_768_5e-16;
    const B0: f32 = 4.893_525e-3;
    const B2: f32 = 2.268_434_6e-3;
    const B4: f32 = 1.185_347e-4;
    const B6: f32 = 1.198_258_4e-6;
    let x = x.clamp(-CLAMP, CLAMP);
    let x2 = x * x;
    let p = ((((((A13 * x2 + A11) * x2 + A9) * x2 + A7) * x2 + A5) * x2 + A3) * x2 + A1) * x;
    let q = ((B6 * x2 + B4) * x2 + B2) * x2 + B0;
    p / q
}

#[inline]
fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// 行列（列優先: 入力ごとに out 個並ぶ）とベクトルの積を out に足す。
/// 内積の形だと足す順を変えられず SIMD にならないため、列を x の各要素倍して足し込む形にする
#[inline]
fn matvec_add(w: &[f32], x: &[f32], out: &mut [f32]) {
    let n_out = out.len();
    for (xi, col) in x.iter().zip(w.chunks_exact(n_out)) {
        for (o, c) in out.iter_mut().zip(col) {
            *o += c * xi;
        }
    }
}

/// 行優先（out × in）で並んだ重みを、列優先（in × out）に並べ替える
fn transpose(raw: &[f32], n_out: usize, n_in: usize) -> Vec<f32> {
    let mut w = vec![0.0; n_out * n_in];
    for o in 0..n_out {
        for i in 0..n_in {
            w[i * n_out + o] = raw[o * n_in + i];
        }
    }
    w
}

/// out の各行（行の間隔 os）の先頭 n 個に W x を足す。W は行優先（n_out × n_in）、x の行の間隔は xs。
/// 内側のループがフレーム方向の長い積和になるので SIMD にしやすい
#[inline]
#[allow(clippy::too_many_arguments)]
fn gemm_add(w: &[f32], n_in: usize, x: &[f32], xs: usize, out: &mut [f32], os: usize, n: usize) {
    let n_out = w.len() / n_in;
    for o in 0..n_out {
        let orow = &mut out[o * os..o * os + n];
        for i in 0..n_in {
            let wv = w[o * n_in + i];
            let xrow = &x[i * xs..i * xs + n];
            for (a, b) in orow.iter_mut().zip(xrow) {
                *a += wv * b;
            }
        }
    }
}

/// 1x1 の畳み込み（線形変換）
#[derive(Clone)]
struct Conv1x1 {
    n_in: usize,
    n_out: usize,
    /// out × in（行優先）
    w: Vec<f32>,
    bias: Option<Vec<f32>>,
}

impl Conv1x1 {
    fn new(n_in: usize, n_out: usize, bias: bool, ws: &mut Weights) -> Result<Self> {
        let w = ws.take(n_in * n_out)?;
        let bias = if bias { Some(ws.take(n_out)?) } else { None };
        Ok(Self {
            n_in,
            n_out,
            w,
            bias,
        })
    }

    /// out = W x + b（どちらも行ごとにフレームが並ぶ。行の間隔は xs・os）
    fn apply(&self, x: &[f32], xs: usize, out: &mut [f32], os: usize, n: usize) {
        for o in 0..self.n_out {
            let b = self.bias.as_ref().map_or(0.0, |b| b[o]);
            out[o * os..o * os + n].fill(b);
        }
        gemm_add(&self.w, self.n_in, x, xs, out, os, n);
    }
}

/// WaveNet の 1 層: 膨張畳み込み + 条件の混ぜ込み → 活性化 → ヘッドへ足す・1x1 で残差に足す。
/// 信号はチャンネルごとに時系列を並べて持つ（行 = チャンネル）
#[derive(Clone)]
struct Layer {
    channels: usize,
    kernel: usize,
    dilation: usize,
    gated: bool,
    act: Activation,
    /// conv の重み [k][out][in]（out は gated なら 2 倍）
    conv_w: Vec<f32>,
    conv_b: Vec<f32>,
    /// 条件（入力そのもの）の混ぜ込み [out][cond]
    mixin: Vec<f32>,
    cond_size: usize,
    layer1x1: Conv1x1,
    /// この層への入力の履歴（channels 行 × capacity）
    hist: Vec<f32>,
    /// 次に書くフレームの位置
    pos: usize,
    lookback: usize,
    capacity: usize,
    /// 畳み込みの結果（zc 行 × max_block）
    z: Vec<f32>,
    max_block: usize,
}

impl Layer {
    fn new(
        p: &LayerArrayParams,
        dilation: usize,
        max_block: usize,
        ws: &mut Weights,
    ) -> Result<Self> {
        let ch = p.channels;
        let zc = if p.gated { 2 * ch } else { ch };
        // 公式の並び: out, in, k の順に入っている。[k][out][in] へ並べ替える
        let raw = ws.take(zc * ch * p.kernel)?;
        let mut conv_w = vec![0.0; p.kernel * zc * ch];
        for o in 0..zc {
            for i in 0..ch {
                for k in 0..p.kernel {
                    conv_w[(k * zc + o) * ch + i] = raw[(o * ch + i) * p.kernel + k];
                }
            }
        }
        let conv_b = ws.take(zc)?;
        let mixin = ws.take(zc * p.cond_size)?;
        let layer1x1 = Conv1x1::new(ch, ch, true, ws)?;
        let lookback = dilation * (p.kernel - 1);
        let capacity = lookback + REWIND_FACTOR * max_block;
        Ok(Self {
            channels: ch,
            kernel: p.kernel,
            dilation,
            gated: p.gated,
            act: p.act,
            conv_w,
            conv_b,
            mixin,
            cond_size: p.cond_size,
            layer1x1,
            hist: vec![0.0; capacity * ch],
            pos: lookback,
            lookback,
            capacity,
            z: vec![0.0; zc * max_block],
            max_block,
        })
    }

    /// 直近の lookback フレームを各行の先頭へ移す
    fn compact(&mut self) {
        let (cap, lb, pos) = (self.capacity, self.lookback, self.pos);
        for r in 0..self.channels {
            self.hist
                .copy_within(r * cap + pos - lb..r * cap + pos, r * cap);
        }
        self.pos = lb;
    }

    /// 先頭に寄せた src の履歴を写す
    fn restore(&mut self, src: &Layer) {
        debug_assert_eq!(src.pos, src.lookback);
        let (cap, lb) = (self.capacity, self.lookback);
        for r in 0..self.channels {
            self.hist[r * cap..r * cap + lb].copy_from_slice(&src.hist[r * cap..r * cap + lb]);
        }
        self.pos = lb;
    }

    /// n フレームを書く場所を空ける（足りなければ先頭に寄せる）。書き始めの位置を返す
    fn prepare(&mut self, n: usize) -> usize {
        if self.pos + n > self.capacity {
            self.compact();
        }
        self.pos
    }

    /// 履歴の start から n フレームを処理する。cond は条件（cond_size 行、行の間隔 max_block）、
    /// head は channels 行（行の間隔 max_block）に足し込む。
    /// 次の層への出力（残差）を out（channels 行、行の間隔 os）に書く
    fn process(
        &mut self,
        start: usize,
        n: usize,
        cond: &[f32],
        head: &mut [f32],
        out: &mut [f32],
        os: usize,
    ) {
        let (ch, cap, mb) = (self.channels, self.capacity, self.max_block);
        let zc = self.conv_b.len();
        // 畳み込み: z = b + Σ_k W_k x[t - d (K-1-k)] + mixin · cond
        for (o, b) in self.conv_b.iter().enumerate() {
            self.z[o * mb..o * mb + n].fill(*b);
        }
        for k in 0..self.kernel {
            let off = start - self.dilation * (self.kernel - 1 - k);
            gemm_add(
                &self.conv_w[k * zc * ch..(k + 1) * zc * ch],
                ch,
                &self.hist[off..],
                cap,
                &mut self.z,
                mb,
                n,
            );
        }
        gemm_add(&self.mixin, self.cond_size, cond, mb, &mut self.z, mb, n);
        // 活性化（gated なら上半分を act、下半分を sigmoid にして掛ける）
        let act = self.act;
        if self.gated {
            let (top, bottom) = self.z.split_at_mut(ch * mb);
            for c in 0..ch {
                let a = &mut top[c * mb..c * mb + n];
                let g = &bottom[c * mb..c * mb + n];
                for (x, y) in a.iter_mut().zip(g) {
                    *x = act.apply(*x) * sigmoid(*y);
                }
            }
        } else {
            for c in 0..ch {
                for x in &mut self.z[c * mb..c * mb + n] {
                    *x = act.apply(*x);
                }
            }
        }
        for c in 0..ch {
            let h = &mut head[c * mb..c * mb + n];
            for (a, b) in h.iter_mut().zip(&self.z[c * mb..c * mb + n]) {
                *a += b;
            }
        }
        // 残差: 次の層の入力 = この層の入力 + 1x1(z)
        self.layer1x1.apply(&self.z, mb, out, os, n);
        for c in 0..ch {
            let o = &mut out[c * os..c * os + n];
            let x = &self.hist[c * cap + start..c * cap + start + n];
            for (a, b) in o.iter_mut().zip(x) {
                *a += b;
            }
        }
        self.pos = start + n;
    }
}

#[derive(Clone)]
struct LayerArrayParams {
    input_size: usize,
    cond_size: usize,
    head_size: usize,
    channels: usize,
    kernel: usize,
    dilations: Vec<usize>,
    act: Activation,
    gated: bool,
    head_bias: bool,
}

impl LayerArrayParams {
    fn parse(v: &Value) -> Result<Self> {
        check_keys(
            v,
            &[
                "input_size",
                "condition_size",
                "head_size",
                "channels",
                "kernel_size",
                "dilations",
                "activation",
                "gated",
                "head_bias",
            ],
            "WaveNet の層",
        )?;
        let dilations = v["dilations"]
            .as_array()
            .context("dilations が無い")?
            .iter()
            .map(|d| {
                d.as_u64()
                    .map(|x| x as usize)
                    .context("dilations が整数でない")
            })
            .collect::<Result<Vec<_>>>()?;
        if dilations.is_empty() {
            bail!("dilations が空");
        }
        let kernel = get_usize(v, "kernel_size")?;
        if kernel == 0 {
            bail!("kernel_size が 0");
        }
        Ok(Self {
            input_size: get_usize(v, "input_size")?,
            cond_size: get_usize(v, "condition_size")?,
            head_size: get_usize(v, "head_size")?,
            channels: get_usize(v, "channels")?,
            kernel,
            dilations,
            act: Activation::parse(&v["activation"])?,
            gated: v["gated"].as_bool().context("gated が真偽値でない")?,
            head_bias: v["head_bias"]
                .as_bool()
                .context("head_bias が真偽値でない")?,
        })
    }
}

/// 層の並び: 入力の 1x1 → 層 → ヘッドの 1x1
#[derive(Clone)]
struct LayerArray {
    p: LayerArrayParams,
    rechannel: Conv1x1,
    layers: Vec<Layer>,
    head_rechannel: Conv1x1,
    /// 最後の層の出力（channels 行 × max_block）
    out: Vec<f32>,
    /// ヘッドへの入力の積算（channels 行 × max_block）
    head_acc: Vec<f32>,
    /// ヘッドの出力（head_size 行 × max_block）
    head_out: Vec<f32>,
    max_block: usize,
}

impl LayerArray {
    fn new(p: LayerArrayParams, max_block: usize, ws: &mut Weights) -> Result<Self> {
        let rechannel = Conv1x1::new(p.input_size, p.channels, false, ws)?;
        let layers = p
            .dilations
            .iter()
            .map(|&d| Layer::new(&p, d, max_block, ws))
            .collect::<Result<Vec<_>>>()?;
        let head_rechannel = Conv1x1::new(p.channels, p.head_size, p.head_bias, ws)?;
        let ch = p.channels;
        Ok(Self {
            out: vec![0.0; max_block * ch],
            head_acc: vec![0.0; max_block * ch],
            head_out: vec![0.0; max_block * p.head_size],
            rechannel,
            layers,
            head_rechannel,
            p,
            max_block,
        })
    }

    fn receptive_field(&self) -> usize {
        self.layers.iter().map(|l| l.lookback).sum()
    }

    /// input: input_size 行、cond: cond_size 行、head_in: 前の並びのヘッドの出力（channels 行）。
    /// どれも行の間隔は max_block。結果は self.out と self.head_out に入る
    fn process(&mut self, n: usize, input: &[f32], cond: &[f32], head_in: Option<&[f32]>) {
        let (ch, mb) = (self.p.channels, self.max_block);
        match head_in {
            Some(h) => self.head_acc[..ch * mb].copy_from_slice(&h[..ch * mb]),
            None => self.head_acc.fill(0.0),
        }
        // 入力の 1x1 を最初の層の履歴へ書く
        let mut start = self.layers[0].prepare(n);
        {
            let l0 = &mut self.layers[0];
            self.rechannel
                .apply(input, mb, &mut l0.hist[start..], l0.capacity, n);
        }
        let count = self.layers.len();
        for i in 0..count {
            if i + 1 < count {
                let (a, b) = self.layers.split_at_mut(i + 1);
                let next = &mut b[0];
                let s = next.prepare(n);
                let cap = next.capacity;
                a[i].process(start, n, cond, &mut self.head_acc, &mut next.hist[s..], cap);
                start = s;
            } else {
                self.layers[i].process(start, n, cond, &mut self.head_acc, &mut self.out, mb);
            }
        }
        self.head_rechannel
            .apply(&self.head_acc, mb, &mut self.head_out, mb, n);
    }
}

#[derive(Clone)]
struct WaveNet {
    arrays: Vec<LayerArray>,
    head_scale: f32,
    cond: Vec<f32>,
    max_block: usize,
}

impl WaveNet {
    fn new(config: &Value, weights: &[f32], max_block: usize) -> Result<Self> {
        check_keys(config, &["layers", "head", "head_scale"], "WaveNet の設定")?;
        if !config["head"].is_null() {
            bail!("WaveNet のヘッド（head）は未対応");
        }
        let params = config["layers"]
            .as_array()
            .context("layers が無い")?
            .iter()
            .map(LayerArrayParams::parse)
            .collect::<Result<Vec<_>>>()?;
        if params.is_empty() {
            bail!("layers が空");
        }
        if params[0].input_size != 1 || params.iter().any(|p| p.cond_size != 1) {
            bail!("入力・条件が 1 チャンネルでないモデルは未対応");
        }
        for w in params.windows(2) {
            if w[1].input_size != w[0].channels || w[1].channels != w[0].head_size {
                bail!("層の並びどうしの大きさが合わない");
            }
        }
        if params.last().is_some_and(|p| p.head_size != 1) {
            bail!("出力が 1 チャンネルでないモデルは未対応");
        }
        let max_block = max_block.max(1);
        let mut ws = Weights { w: weights, pos: 0 };
        let arrays = params
            .into_iter()
            .map(|p| LayerArray::new(p, max_block, &mut ws))
            .collect::<Result<Vec<_>>>()?;
        let head_scale = ws.take(1)?[0];
        ws.finish()?;
        Ok(Self {
            arrays,
            head_scale,
            cond: vec![0.0; max_block],
            max_block,
        })
    }

    fn receptive_field(&self) -> usize {
        self.arrays.iter().map(LayerArray::receptive_field).sum()
    }

    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        for (xi, yi) in input
            .chunks(self.max_block)
            .zip(output.chunks_mut(self.max_block))
        {
            self.process_block(xi, yi);
        }
    }

    fn process_block(&mut self, input: &[f32], output: &mut [f32]) {
        let n = input.len();
        self.cond[..n].copy_from_slice(input);
        for i in 0..self.arrays.len() {
            let (done, rest) = self.arrays.split_at_mut(i);
            match done.last() {
                None => rest[0].process(n, &self.cond, &self.cond, None),
                Some(prev) => rest[0].process(n, &prev.out, &self.cond, Some(&prev.head_out)),
            }
        }
        let last = self.arrays.last().expect("層の並びがある");
        for (y, h) in output.iter_mut().zip(&last.head_out[..n]) {
            *y = self.head_scale * h;
        }
    }
}

/// LSTM の 1 層
#[derive(Clone)]
struct LstmCell {
    input_size: usize,
    hidden: usize,
    /// (input + hidden) × (4 hidden)、列優先
    w: Vec<f32>,
    b: Vec<f32>,
    /// [x; h]
    xh: Vec<f32>,
    c: Vec<f32>,
    ifgo: Vec<f32>,
}

impl LstmCell {
    fn new(input_size: usize, hidden: usize, ws: &mut Weights) -> Result<Self> {
        let n_in = input_size + hidden;
        let w = transpose(&ws.take(4 * hidden * n_in)?, 4 * hidden, n_in);
        let b = ws.take(4 * hidden)?;
        let h0 = ws.take(hidden)?;
        let c = ws.take(hidden)?;
        let mut xh = vec![0.0; input_size + hidden];
        xh[input_size..].copy_from_slice(&h0);
        Ok(Self {
            input_size,
            hidden,
            w,
            b,
            xh,
            c,
            ifgo: vec![0.0; 4 * hidden],
        })
    }

    fn step(&mut self, x: &[f32]) {
        let (h, n_in) = (self.hidden, self.input_size);
        self.xh[..n_in].copy_from_slice(x);
        self.ifgo.copy_from_slice(&self.b);
        matvec_add(&self.w, &self.xh, &mut self.ifgo);
        for i in 0..h {
            let ig = sigmoid(self.ifgo[i]);
            let fg = sigmoid(self.ifgo[h + i]);
            let gg = self.ifgo[2 * h + i].tanh();
            self.c[i] = fg * self.c[i] + ig * gg;
        }
        for i in 0..h {
            let og = sigmoid(self.ifgo[3 * h + i]);
            self.xh[n_in + i] = og * self.c[i].tanh();
        }
    }

    fn hidden_state(&self) -> &[f32] {
        &self.xh[self.input_size..]
    }
}

#[derive(Clone)]
struct Lstm {
    layers: Vec<LstmCell>,
    head_w: Vec<f32>,
    head_b: f32,
    hbuf: Vec<f32>,
}

impl Lstm {
    fn new(config: &Value, weights: &[f32]) -> Result<Self> {
        check_keys(
            config,
            &["input_size", "hidden_size", "num_layers"],
            "LSTM の設定",
        )?;
        let input_size = get_usize(config, "input_size")?;
        let hidden = get_usize(config, "hidden_size")?;
        let num_layers = get_usize(config, "num_layers")?;
        if input_size != 1 {
            bail!("入力が 1 チャンネルでない LSTM は未対応");
        }
        if num_layers == 0 || hidden == 0 {
            bail!("LSTM の層か隠れ状態が 0");
        }
        let mut ws = Weights { w: weights, pos: 0 };
        let layers = (0..num_layers)
            .map(|i| LstmCell::new(if i == 0 { input_size } else { hidden }, hidden, &mut ws))
            .collect::<Result<Vec<_>>>()?;
        let head_w = ws.take(hidden)?;
        let head_b = ws.take(1)?[0];
        ws.finish()?;
        Ok(Self {
            layers,
            head_w,
            head_b,
            hbuf: vec![0.0; hidden],
        })
    }

    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        for (x, y) in input.iter().zip(output.iter_mut()) {
            self.layers[0].step(std::slice::from_ref(x));
            for i in 1..self.layers.len() {
                self.hbuf.copy_from_slice(self.layers[i - 1].hidden_state());
                self.layers[i].step(&self.hbuf);
            }
            let h = self.layers.last().expect("層がある").hidden_state();
            let mut s = self.head_b;
            for (a, b) in self.head_w.iter().zip(h) {
                s += a * b;
            }
            *y = s;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/nam");

    fn read_wav(path: &str) -> Vec<f32> {
        let mut r = hound::WavReader::open(path).unwrap();
        r.samples::<f32>().map(|s| s.unwrap()).collect()
    }

    /// 公式の実装（NeuralAmpModelerCore の tools/render）の出力と比べる
    fn check(model: &str, block: usize) {
        let text = std::fs::read_to_string(format!("{DIR}/{model}.nam")).unwrap();
        let mut m = NamModel::from_json(model, &text, block).unwrap();
        let x = read_wav(&format!("{DIR}/in.wav"));
        let want = read_wav(&format!("{DIR}/out_{model}.wav"));
        let mut y = vec![0f32; x.len()];
        for (xi, yi) in x.chunks(block).zip(y.chunks_mut(block)) {
            m.process(xi, yi);
        }
        let peak = want.iter().fold(0f32, |a, v| a.max(v.abs()));
        let err = y
            .iter()
            .zip(&want)
            .fold(0f32, |a, (g, w)| a.max((g - w).abs()));
        assert!(peak > 1e-3, "{model}: 参照の出力が小さすぎる");
        assert!(
            err < 1e-4 * peak.max(1.0),
            "{model}（ブロック {block}）: 最大誤差 {err}（ピーク {peak}）"
        );
    }

    #[test]
    fn wavenet_matches_reference() {
        check("wavenet", 256);
        check("wavenet", 37);
    }

    #[test]
    fn wavenet_standard_matches_reference() {
        check("wavenet_a1_standard", 256);
        check("wavenet_a1_standard", 1);
    }

    /// reset すると、読み込んだ直後と同じ出力に戻る
    #[test]
    fn reset_restores_initial_state() {
        for model in ["wavenet_a1_standard", "lstm"] {
            let text = std::fs::read_to_string(format!("{DIR}/{model}.nam")).unwrap();
            let mut m = NamModel::from_json(model, &text, 64).unwrap();
            let x = read_wav(&format!("{DIR}/in.wav"));
            let mut first = vec![0f32; 640];
            for (xi, yi) in x[..640].chunks(64).zip(first.chunks_mut(64)) {
                m.process(xi, yi);
            }
            let mut junk = vec![0f32; 1000];
            for (xi, yi) in x[3000..4000].chunks(50).zip(junk.chunks_mut(50)) {
                m.process(xi, yi);
            }
            m.reset();
            let mut again = vec![0f32; 640];
            for (xi, yi) in x[..640].chunks(64).zip(again.chunks_mut(64)) {
                m.process(xi, yi);
            }
            assert_eq!(first, again, "{model}");
        }
    }

    /// 音量をそろえると、試験信号での出力の RMS が入力と同じになる
    #[test]
    fn loudness_is_normalized() {
        let volts = probe_signal(48000.0);
        let rin = (volts.iter().map(|v| v * v).sum::<f64>() / volts.len() as f64).sqrt();
        for model in ["wavenet", "wavenet_a1_standard", "lstm"] {
            let text = std::fs::read_to_string(format!("{DIR}/{model}.nam")).unwrap();
            let mut m = NamModel::from_json(model, &text, 256).unwrap();
            let g = 1.0 / m.volts_per_fs();
            let x: Vec<f32> = volts.iter().map(|v| (v * g) as f32).collect();
            let mut y = vec![0f32; x.len()];
            for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
                m.process(xi, yi);
            }
            let rout = (y
                .iter()
                .map(|v| (*v as f64 * m.loudness_gain()).powi(2))
                .sum::<f64>()
                / y.len() as f64)
                .sqrt();
            let db = 20.0 * (rout / rin).log10();
            let gain_db = 20.0 * m.loudness_gain().log10();
            if gain_db.abs() >= NORM_LIMIT_DB - 1e-9 {
                // 倍率が上下限で止まったモデルは、そろえきれない（試験用の極小の LSTM がそう）
                assert!((db < 0.0) == (gain_db > 0.0), "{model}: 上下限の向きが逆");
                continue;
            }
            assert!(db.abs() < 0.01, "{model}: {db:.3} dB ずれる");
        }
    }

    #[test]
    fn lstm_matches_reference() {
        check("lstm", 256);
    }

    /// 標準サイズの WaveNet の速さ（実時間の何倍か）
    #[test]
    #[ignore]
    fn bench_standard() {
        let text = std::fs::read_to_string(format!("{DIR}/wavenet_a1_standard.nam")).unwrap();
        let mut m = NamModel::from_json("s", &text, 256).unwrap();
        let n = 48000 * 10;
        let x: Vec<f32> = (0..n).map(|i| (i as f32 * 0.0137).sin() * 0.3).collect();
        let mut y = vec![0f32; n];
        let t = std::time::Instant::now();
        for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
            m.process(xi, yi);
        }
        eprintln!(
            "標準 WaveNet: 実時間の {:.1} 倍",
            10.0 / t.elapsed().as_secs_f64()
        );
    }

    #[test]
    fn tanh_approx_is_accurate() {
        let mut worst = 0f64;
        for i in -20000..=20000 {
            let x = i as f64 * 0.001;
            let e = (tanh_approx(x as f32) as f64 - x.tanh()).abs();
            worst = worst.max(e);
        }
        assert!(worst < 1e-6, "tanh の近似の誤差 {worst}");
    }

    #[test]
    fn reads_metadata_and_rejects_unknown() {
        let text = std::fs::read_to_string(format!("{DIR}/wavenet.nam")).unwrap();
        let m = NamModel::from_json("w", &text, 64).unwrap();
        assert_eq!(m.info.input_level_dbu, Some(18.3));
        assert_eq!(m.info.sample_rate, Some(48000.0));
        let bad = text.replacen("\"gated\": false", "\"gated\": false, \"bottleneck\": 4", 1);
        assert!(NamModel::from_json("w", &bad, 64).is_err());
        let arch = text.replacen("\"WaveNet\"", "\"ConvNet\"", 1);
        assert!(NamModel::from_json("w", &arch, 64).is_err());
    }
}
