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

/// 出力の大きさをそろえる目標（dB。公式のプラグインの「Normalize」と同じ）
pub const TARGET_LOUDNESS_DB: f64 = -18.0;

/// モデルに書かれた付加情報
#[derive(Clone, Debug, Default)]
pub struct NamInfo {
    /// フルスケールの正弦波に当たる入力のレベル（dBu RMS）
    pub input_level_dbu: Option<f64>,
    /// フルスケールの正弦波に当たる出力のレベル（dBu RMS）
    pub output_level_dbu: Option<f64>,
    /// 出力の大きさ（dB。公式のプラグインが音量をそろえるのに使う）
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
        };
        m.prewarm(max_block);
        m.net.compact();
        m.pristine = Box::new(m.net.clone());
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

    /// 出力の大きさを TARGET_LOUDNESS_DB にそろえる倍率（loudness が無ければ 1）
    pub fn loudness_gain(&self) -> f64 {
        match self.info.loudness {
            Some(l) => 10f64.powf((TARGET_LOUDNESS_DB - l) / 20.0),
            None => 1.0,
        }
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
            Self::Tanh => x.tanh(),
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

#[inline]
fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// 行列（行優先、out × in）とベクトルの積を out に足す
#[inline]
fn matvec_add(w: &[f32], x: &[f32], out: &mut [f32]) {
    let n_in = x.len();
    for (o, row) in out.iter_mut().zip(w.chunks_exact(n_in)) {
        let mut s = 0.0f32;
        for (a, b) in row.iter().zip(x) {
            s += a * b;
        }
        *o += s;
    }
}

/// 1x1 の畳み込み（線形変換）
#[derive(Clone)]
struct Conv1x1 {
    /// out × in（行優先）
    w: Vec<f32>,
    bias: Option<Vec<f32>>,
}

impl Conv1x1 {
    fn new(n_in: usize, n_out: usize, bias: bool, ws: &mut Weights) -> Result<Self> {
        let w = ws.take(n_in * n_out)?;
        let bias = if bias { Some(ws.take(n_out)?) } else { None };
        Ok(Self { w, bias })
    }

    /// out = W x + b
    #[inline]
    fn apply(&self, x: &[f32], out: &mut [f32]) {
        match &self.bias {
            Some(b) => out.copy_from_slice(b),
            None => out.fill(0.0),
        }
        matvec_add(&self.w, x, out);
    }
}

/// WaveNet の 1 層: 膨張畳み込み + 条件の混ぜ込み → 活性化 → ヘッドへ足す・1x1 で残差に足す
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
    /// この層への入力の履歴（フレームごとに channels 個並ぶ）
    hist: Vec<f32>,
    /// 次に書くフレームの位置
    pos: usize,
    lookback: usize,
    capacity: usize,
    z: Vec<f32>,
    tmp: Vec<f32>,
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
        let capacity = lookback + REWIND_FACTOR * max_block.max(1);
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
            z: vec![0.0; zc],
            tmp: vec![0.0; ch],
        })
    }

    /// 直近の lookback フレームを先頭へ移す
    fn compact(&mut self) {
        let ch = self.channels;
        let src = (self.pos - self.lookback) * ch;
        self.hist.copy_within(src..src + self.lookback * ch, 0);
        self.pos = self.lookback;
    }

    /// 先頭に寄せた src の履歴を写す
    fn restore(&mut self, src: &Layer) {
        debug_assert_eq!(src.pos, src.lookback);
        let k = self.lookback * self.channels;
        self.hist[..k].copy_from_slice(&src.hist[..k]);
        self.pos = self.lookback;
    }

    /// n フレームを書く場所を空ける（足りなければ直近の lookback フレームを先頭へ移す）。書き始めの位置を返す
    fn prepare(&mut self, n: usize) -> usize {
        if self.pos + n > self.capacity {
            self.compact();
        }
        self.pos
    }

    /// 履歴の start から n フレームを処理する。cond は条件（入力）、head は n × channels に足し込む。
    /// 次の層への出力（残差）を out（n × channels）に書く
    fn process(&mut self, start: usize, n: usize, cond: &[f32], head: &mut [f32], out: &mut [f32]) {
        let ch = self.channels;
        let zc = self.z.len();
        for t in 0..n {
            let frame = start + t;
            // 畳み込み: z = b + Σ_k W_k x[t - d (K-1-k)] + mixin · cond
            self.z.copy_from_slice(&self.conv_b);
            for k in 0..self.kernel {
                let f = frame - self.dilation * (self.kernel - 1 - k);
                let x = &self.hist[f * ch..(f + 1) * ch];
                matvec_add(&self.conv_w[k * zc * ch..(k + 1) * zc * ch], x, &mut self.z);
            }
            matvec_add(
                &self.mixin,
                &cond[t * self.cond_size..(t + 1) * self.cond_size],
                &mut self.z,
            );
            // 活性化（gated なら上半分を act、下半分を sigmoid にして掛ける）
            if self.gated {
                for c in 0..ch {
                    self.z[c] = self.act.apply(self.z[c]) * sigmoid(self.z[c + ch]);
                }
            } else {
                for v in &mut self.z {
                    *v = self.act.apply(*v);
                }
            }
            let zt = &self.z[..ch];
            for (h, v) in head[t * ch..(t + 1) * ch].iter_mut().zip(zt) {
                *h += v;
            }
            self.layer1x1.apply(zt, &mut self.tmp);
            let x = &self.hist[frame * ch..(frame + 1) * ch];
            for ((o, a), b) in out[t * ch..(t + 1) * ch].iter_mut().zip(x).zip(&self.tmp) {
                *o = a + b;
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
    /// 最後の層の出力（n × channels）
    out: Vec<f32>,
    /// ヘッドへの入力の積算（n × channels）
    head_acc: Vec<f32>,
    /// ヘッドの出力（n × head_size）
    head_out: Vec<f32>,
    /// 層の間の受け渡し（n × channels）
    buf: Vec<f32>,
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
            buf: vec![0.0; max_block * ch],
            rechannel,
            layers,
            head_rechannel,
            p,
        })
    }

    fn receptive_field(&self) -> usize {
        self.layers.iter().map(|l| l.lookback).sum()
    }

    /// input: n × input_size、cond: n × cond_size、head_in: 前の並びのヘッドの出力（n × channels）。
    /// 結果は self.out と self.head_out に入る
    fn process(&mut self, n: usize, input: &[f32], cond: &[f32], head_in: Option<&[f32]>) {
        let ch = self.p.channels;
        match head_in {
            Some(h) => self.head_acc[..n * ch].copy_from_slice(&h[..n * ch]),
            None => self.head_acc[..n * ch].fill(0.0),
        }
        // 入力の 1x1 を最初の層の履歴へ書く
        let start = self.layers[0].prepare(n);
        {
            let l0 = &mut self.layers[0];
            for t in 0..n {
                let f = start + t;
                self.rechannel.apply(
                    &input[t * self.p.input_size..(t + 1) * self.p.input_size],
                    &mut l0.hist[f * ch..(f + 1) * ch],
                );
            }
        }
        let count = self.layers.len();
        let mut start = start;
        for i in 0..count {
            let next_start = if i + 1 < count {
                Some(self.layers[i + 1].prepare(n))
            } else {
                None
            };
            self.layers[i].process(start, n, cond, &mut self.head_acc, &mut self.buf);
            match next_start {
                Some(s) => {
                    let next = &mut self.layers[i + 1];
                    next.hist[s * ch..(s + n) * ch].copy_from_slice(&self.buf[..n * ch]);
                    start = s;
                }
                None => self.out[..n * ch].copy_from_slice(&self.buf[..n * ch]),
            }
        }
        let hs = self.p.head_size;
        for t in 0..n {
            self.head_rechannel.apply(
                &self.head_acc[t * ch..(t + 1) * ch],
                &mut self.head_out[t * hs..(t + 1) * hs],
            );
        }
    }
}

#[derive(Clone)]
struct WaveNet {
    arrays: Vec<LayerArray>,
    head_scale: f32,
    cond: Vec<f32>,
    /// 並びの間の受け渡し（入力とヘッド）
    xfer_in: Vec<f32>,
    xfer_head: Vec<f32>,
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
        let mut ws = Weights { w: weights, pos: 0 };
        let arrays = params
            .into_iter()
            .map(|p| LayerArray::new(p, max_block, &mut ws))
            .collect::<Result<Vec<_>>>()?;
        let head_scale = ws.take(1)?[0];
        ws.finish()?;
        let widest = arrays
            .iter()
            .map(|a| a.p.channels.max(a.p.head_size))
            .max()
            .unwrap_or(1);
        Ok(Self {
            arrays,
            head_scale,
            cond: vec![0.0; max_block],
            xfer_in: vec![0.0; max_block * widest],
            xfer_head: vec![0.0; max_block * widest],
            max_block,
        })
    }

    fn receptive_field(&self) -> usize {
        self.arrays.iter().map(|a| a.receptive_field()).sum()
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
            if i == 0 {
                let a = &mut self.arrays[0];
                a.process(n, &self.cond[..n], &self.cond[..n], None);
            } else {
                // 前の並びの出力とヘッドを受け渡す（借用を分けるため一度写す）
                let (prev_ch, prev_hs) = {
                    let p = &self.arrays[i - 1];
                    (p.p.channels, p.p.head_size)
                };
                self.xfer_in[..n * prev_ch].copy_from_slice(&self.arrays[i - 1].out[..n * prev_ch]);
                self.xfer_head[..n * prev_hs]
                    .copy_from_slice(&self.arrays[i - 1].head_out[..n * prev_hs]);
                let a = &mut self.arrays[i];
                a.process(
                    n,
                    &self.xfer_in[..n * prev_ch],
                    &self.cond[..n],
                    Some(&self.xfer_head[..n * prev_hs]),
                );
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
    /// (4 hidden) × (input + hidden)、行優先
    w: Vec<f32>,
    b: Vec<f32>,
    /// [x; h]
    xh: Vec<f32>,
    c: Vec<f32>,
    ifgo: Vec<f32>,
}

impl LstmCell {
    fn new(input_size: usize, hidden: usize, ws: &mut Weights) -> Result<Self> {
        let w = ws.take(4 * hidden * (input_size + hidden))?;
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

    const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/nam");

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
