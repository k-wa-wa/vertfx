//! Neural Amp Modeler（NAM）のモデル（`.nam`）を読み込んで実行する。
//!
//! 公式の実装 NeuralAmpModelerCore（MIT）の計算を Rust に移したもので、次の形式を扱う。
//!
//! - WaveNet（古典的な A1 の Standard・Lite・Feather・Nano などに加え、A2 の層ごとのカーネル長・活性化とヘッドの畳み込み）
//! - SlimmableContainer（A2 などの入れ物。公式の既定と同じく、最後の submodel = Full だけを使う）
//! - LSTM（層を重ねた LSTM と、線形のヘッド）
//!
//! FiLM・gating_mode（`"none"` 以外）・head1x1・slimmable・layer1x1 の無効化・bottleneck != channels など、
//! 未対応の拡張が有効になっているモデルや知らないキーは、読み込み時にエラーにする。
//! 計算は公式と同じ f32 で行う。process はヒープを確保しない。

use anyhow::{Context, Result, bail};
use serde_json::Value;

/// 1 回の process で扱う最大のフレーム数の何倍まで、履歴バッファを巻き戻さずに書き進めるか
const REWIND_FACTOR: usize = 8;
/// 既定のサンプリング周波数（古い形式のモデルには書かれていない）
pub const DEFAULT_SAMPLE_RATE: f64 = 48000.0;
/// 受け入れるサンプリング周波数の上限（異常値によるメモリ確保の溢れを防ぐ）
const MAX_SAMPLE_RATE: f64 = 384_000.0;

/// 音量を測る試験信号のピーク（ボルト）。既定の BD-2 の出力（ギターの単音・和音で 0.2V 前後）に合わせる
pub const PROBE_PEAK_VOLTS: f64 = 0.25;
/// 音量をそろえる倍率の上下限（dB）。無音に近いモデルで倍率が暴れないようにする
const NORM_LIMIT_DB: f64 = 30.0;

/// 負荷推定・重み表で使う NAM モデルの種別（アーキテクチャと規模の区分）。
/// 計算量の目安は 1 サンプルあたりの概算積和演算数（MAC/sample）。
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NamProfile {
    /// 小型 WaveNet（A1 Nano / Feather 相当、4,000 MAC/sample 以下）
    WaveNetSmall,
    /// 軽量 WaveNet（A1 Lite 相当、4,001〜9,000 MAC/sample）
    WaveNetLite,
    /// A2 SlimmableContainer Full 相当（9,001〜12,500 MAC/sample。同梱 JCM800 / Deluxe Reverb）
    WaveNetA2,
    /// 標準以上の WaveNet（A1 Standard 相当、12,501 MAC/sample 以上）
    WaveNetStandard,
    /// 小型 LSTM（3,000 MAC/sample 以下）
    LstmSmall,
    /// 標準以上の LSTM（3,001 MAC/sample 以上）
    LstmStandard,
}

impl NamProfile {
    pub const ALL: &'static [Self] = &[
        Self::WaveNetSmall,
        Self::WaveNetLite,
        Self::WaveNetA2,
        Self::WaveNetStandard,
        Self::LstmSmall,
        Self::LstmStandard,
    ];

    /// 波形種別と概算 MAC/sample から区分を決める
    const fn from_wavenet_macs(macs: usize) -> Self {
        if macs <= 4_000 {
            Self::WaveNetSmall
        } else if macs <= 9_000 {
            Self::WaveNetLite
        } else if macs <= 12_500 {
            Self::WaveNetA2
        } else {
            Self::WaveNetStandard
        }
    }

    const fn from_lstm_macs(macs: usize) -> Self {
        if macs <= 3_000 {
            Self::LstmSmall
        } else {
            Self::LstmStandard
        }
    }

    /// 表や CLI の指定で使う安定した識別子
    pub const fn id(self) -> &'static str {
        match self {
            Self::WaveNetSmall => "nam:wavenet_small",
            Self::WaveNetLite => "nam:wavenet_lite",
            Self::WaveNetA2 => "nam:wavenet_a2",
            Self::WaveNetStandard => "nam:wavenet_standard",
            Self::LstmSmall => "nam:lstm_small",
            Self::LstmStandard => "nam:lstm_standard",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::WaveNetSmall => "WaveNet Small",
            Self::WaveNetLite => "WaveNet Lite",
            Self::WaveNetA2 => "WaveNet A2 Full",
            Self::WaveNetStandard => "WaveNet Standard",
            Self::LstmSmall => "LSTM Small",
            Self::LstmStandard => "LSTM Standard",
        }
    }
}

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
    /// クリーンチャンネル（付けたモデルだけ）
    clean: Option<CleanChannel>,
}

/// 同じモデルを小さい入力で使い、歪みを減らしたチャンネル
#[derive(Copy, Clone)]
struct CleanChannel {
    /// モデルへ渡す前の入力に掛ける倍率
    in_gain: f64,
    /// その大きさで測り直した、音量をそろえる倍率
    norm_gain: f64,
}

#[derive(Clone)]
enum Net {
    WaveNet(WaveNet),
    Lstm(Lstm),
}

impl NamModel {
    pub fn from_json(name: &str, text: &str, max_block: usize) -> Result<Self> {
        Self::from_json_inner(name, text, max_block, None)
    }

    /// 期待するサンプリング周波数を指定して読み込む。不一致ならネットワーク構築・音量測定の前にエラーにする
    pub fn from_json_at_rate(
        name: &str,
        text: &str,
        max_block: usize,
        required_sr: f64,
    ) -> Result<Self> {
        Self::from_json_inner(name, text, max_block, Some(required_sr))
    }

    fn from_json_inner(
        name: &str,
        text: &str,
        max_block: usize,
        required_sr: Option<f64>,
    ) -> Result<Self> {
        let v: Value = serde_json::from_str(text).context("JSON として読めない")?;
        let arch = v["architecture"]
            .as_str()
            .context("architecture が無い")?
            .to_string();
        let meta = &v["metadata"];
        let sample_rate = parse_sample_rate(&v, "モデル")?;
        let mut info = NamInfo {
            input_level_dbu: meta["input_level_dbu"].as_f64(),
            output_level_dbu: meta["output_level_dbu"].as_f64(),
            loudness: meta["loudness"].as_f64(),
            sample_rate,
            architecture: arch.clone(),
        };
        let (net, prewarm, effective_sr) =
            parse_top_model(&v, info.sample_rate, required_sr, max_block)?;
        info.sample_rate = effective_sr;
        let mut m = Self {
            name: name.to_string(),
            info,
            pristine: Box::new(net.clone()),
            net,
            prewarm,
            norm_gain: 1.0,
            clean: None,
        };
        m.prewarm(max_block);
        m.net.compact();
        m.pristine = Box::new(m.net.clone());
        m.norm_gain = m.measure_norm_gain(1.0, max_block);
        m.reset();
        Ok(m)
    }

    /// クリーンチャンネルを付ける。trim_db はモデルへ渡す入力の補正（負の値で歪みを減らす）
    pub fn with_clean_channel(mut self, trim_db: f64, max_block: usize) -> Self {
        let in_gain = 10f64.powf(trim_db / 20.0);
        self.reset();
        let norm_gain = self.measure_norm_gain(in_gain, max_block);
        self.reset();
        self.clean = Some(CleanChannel { in_gain, norm_gain });
        self
    }

    pub fn has_clean_channel(&self) -> bool {
        self.clean.is_some()
    }

    /// 入力（ボルト）に掛ける倍率と、出力に掛ける倍率。
    /// クリーンチャンネルの無いモデルでは、clean を無視する
    pub fn channel_gains(&self, clean: bool) -> (f64, f64) {
        let g = 1.0 / self.volts_per_fs();
        match self.clean {
            Some(c) if clean => (g * c.in_gain, c.norm_gain),
            _ => (g, self.norm_gain),
        }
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
    /// in_gain はモデルへ渡す前に掛ける倍率。
    /// 状態は変わるので、呼んだ後に reset する
    fn measure_norm_gain(&mut self, in_gain: f64, max_block: usize) -> f64 {
        let fs = self.info.sample_rate.unwrap_or(DEFAULT_SAMPLE_RATE);
        let volts = probe_signal(fs);
        let g = in_gain / self.volts_per_fs();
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

    /// 1 サンプルあたりの概算積和演算数（MAC/sample）
    pub fn macs_per_sample(&self) -> usize {
        self.net.macs_per_sample()
    }

    /// アーキテクチャと規模から分類した重み表用の種別
    pub fn profile(&self) -> NamProfile {
        let macs = self.net.macs_per_sample();
        match &self.net {
            Net::WaveNet(_) => NamProfile::from_wavenet_macs(macs),
            Net::Lstm(_) => NamProfile::from_lstm_macs(macs),
        }
    }

    /// モデル構造を識別する短い文字列（測定ログ用）
    pub fn shape_key(&self) -> String {
        self.net.shape_key()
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
            for a in &mut w.arrays {
                for l in &mut a.layers {
                    l.compact();
                }
                a.head_rechannel.compact();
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
                    a.head_rechannel.restore(&b.head_rechannel);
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

    fn macs_per_sample(&self) -> usize {
        match self {
            Net::WaveNet(w) => w.macs_per_sample(),
            Net::Lstm(l) => l.macs_per_sample(),
        }
    }

    fn shape_key(&self) -> String {
        match self {
            Net::WaveNet(w) => w.shape_key(),
            Net::Lstm(l) => l.shape_key(),
        }
    }
}

fn inspect_leaf_profile(v: &Value) -> Result<NamProfile> {
    let arch = v["architecture"].as_str().context("architecture が無い")?;
    let config = &v["config"];
    match arch {
        "WaveNet" => {
            let layers = config["layers"].as_array().context("layers が無い")?;
            if layers.is_empty() {
                bail!("layers が空");
            }
            let macs: usize = layers
                .iter()
                .map(|l| LayerArrayParams::parse(l).map(|p| p.macs_per_sample()))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .sum();
            Ok(NamProfile::from_wavenet_macs(macs))
        }
        "LSTM" => {
            let input_size = get_usize(config, "input_size")?;
            let hidden = get_usize(config, "hidden_size")?;
            let num_layers = get_usize(config, "num_layers")?;
            if num_layers == 0 || hidden == 0 {
                bail!("LSTM の層か隠れ状態が 0");
            }
            Ok(NamProfile::from_lstm_macs(lstm_macs_per_sample(
                input_size, hidden, num_layers,
            )))
        }
        other => bail!("未対応の形式: {other}（WaveNet・SlimmableContainer・LSTM だけを扱う）"),
    }
}

/// 重み構築・prewarm・音量計測を行わず、`architecture` と `config` だけから `NamProfile` を判定する。
pub fn inspect_profile(text: &str) -> Result<NamProfile> {
    let v: Value = serde_json::from_str(text).context("JSON として読めない")?;
    let arch = v["architecture"].as_str().context("architecture が無い")?;
    if arch == "SlimmableContainer" {
        let submodels = v["config"]["submodels"]
            .as_array()
            .context("SlimmableContainer の submodels が無い")?;
        let full = submodels
            .last()
            .context("SlimmableContainer の submodels が空")?;
        return inspect_leaf_profile(&full["model"]);
    }
    inspect_leaf_profile(&v)
}

fn lstm_macs_per_sample(input_size: usize, hidden: usize, num_layers: usize) -> usize {
    let mut total = 0usize;
    for i in 0..num_layers {
        let n_in = if i == 0 { input_size } else { hidden };
        total += (n_in + hidden) * 4 * hidden;
    }
    total + hidden
}

fn parse_weights(v: &Value) -> Result<Vec<f32>> {
    v.as_array()
        .context("weights が無い")?
        .iter()
        .map(|w| {
            w.as_f64()
                .map(|x| x as f32)
                .context("weights に数値でないものがある")
        })
        .collect()
}

fn parse_leaf_model(v: &Value, sample_rate: Option<f64>, max_block: usize) -> Result<(Net, usize)> {
    let arch = v["architecture"].as_str().context("architecture が無い")?;
    let config = &v["config"];
    let weights = parse_weights(&v["weights"])?;
    match arch {
        "WaveNet" => {
            let w = WaveNet::new(config, &weights, max_block)?;
            let p = w.receptive_field() + 1;
            Ok((Net::WaveNet(w), p))
        }
        "LSTM" => {
            let l = Lstm::new(config, &weights)?;
            // 公式と同じく 0.5 秒
            let sr = sample_rate.unwrap_or(DEFAULT_SAMPLE_RATE);
            Ok((Net::Lstm(l), ((0.5 * sr) as usize).max(1)))
        }
        other => bail!("未対応の形式: {other}（WaveNet・SlimmableContainer・LSTM だけを扱う）"),
    }
}

fn parse_sample_rate(v: &Value, what: &str) -> Result<Option<f64>> {
    match v.get("sample_rate") {
        None | Some(Value::Null) => Ok(None),
        Some(raw) => {
            let sr = raw
                .as_f64()
                .filter(|x| x.is_finite() && *x > 0.0 && *x <= MAX_SAMPLE_RATE)
                .with_context(|| {
                    format!(
                        "{what} の sample_rate ({raw}) が有効な正の数値でない（上限 {MAX_SAMPLE_RATE}Hz）"
                    )
                })?;
            Ok(Some(sr))
        }
    }
}

fn check_required_sample_rate(actual: Option<f64>, required: Option<f64>) -> Result<()> {
    if let (Some(req), Some(sr)) = (required, actual)
        && (sr - req).abs() > 0.5
    {
        bail!("{sr}Hz のモデル（{req}Hz のものだけを使う）");
    }
    Ok(())
}

fn parse_top_model(
    v: &Value,
    sample_rate: Option<f64>,
    required_sr: Option<f64>,
    max_block: usize,
) -> Result<(Net, usize, Option<f64>)> {
    let arch = v["architecture"].as_str().context("architecture が無い")?;
    if arch == "SlimmableContainer" {
        let weights = parse_weights(&v["weights"])?;
        if !weights.is_empty() {
            bail!(
                "SlimmableContainer の最上位 weights は空である必要がある（{} 個ある）",
                weights.len()
            );
        }
        return parse_slimmable_container(&v["config"], sample_rate, required_sr, max_block);
    }
    check_required_sample_rate(sample_rate, required_sr)?;
    let (net, prewarm) = parse_leaf_model(v, sample_rate, max_block)?;
    Ok((net, prewarm, sample_rate))
}

fn parse_slimmable_container(
    config: &Value,
    expected_sample_rate: Option<f64>,
    required_sr: Option<f64>,
    max_block: usize,
) -> Result<(Net, usize, Option<f64>)> {
    check_keys(config, &["submodels"], "SlimmableContainer の設定")?;
    let submodels = config["submodels"]
        .as_array()
        .context("SlimmableContainer の submodels が無い")?;
    if submodels.is_empty() {
        bail!("SlimmableContainer の submodels が空");
    }
    let mut prev_max = f64::NEG_INFINITY;
    let mut ref_sr = expected_sample_rate;
    let mut ref_from_top = expected_sample_rate.is_some();
    for (i, entry) in submodels.iter().enumerate() {
        check_keys(
            entry,
            &["max_value", "model"],
            "SlimmableContainer の submodel",
        )?;
        let max_value = entry["max_value"]
            .as_f64()
            .filter(|x| x.is_finite())
            .with_context(|| format!("submodels[{i}].max_value が有限の数値でない"))?;
        if max_value <= prev_max {
            bail!("SlimmableContainer の submodels は max_value の昇順である必要がある");
        }
        prev_max = max_value;
        let model = &entry["model"];
        if !model.is_object() {
            bail!("submodels[{i}].model がオブジェクトでない");
        }
        if model["architecture"].as_str() == Some("SlimmableContainer") {
            bail!("SlimmableContainer の入れ子は未対応");
        }
        if let Some(sr) =
            parse_sample_rate(model, &format!("SlimmableContainer の submodels[{i}]"))?
        {
            match ref_sr {
                Some(exp) if (sr - exp).abs() > 0.5 => {
                    if ref_from_top {
                        bail!(
                            "SlimmableContainer の submodels[{i}] の sample_rate ({sr}) が最上位 ({exp}) と合わない"
                        );
                    }
                    bail!(
                        "SlimmableContainer の submodels[{i}] の sample_rate ({sr}) が他の submodel ({exp}) と合わない"
                    );
                }
                Some(_) => {}
                None => {
                    ref_sr = Some(sr);
                    ref_from_top = false;
                }
            }
        }
    }
    if prev_max < 1.0 {
        bail!("SlimmableContainer の最後の submodel の max_value は 1.0 以上である必要がある");
    }
    let full = &submodels.last().expect("空でないことを確認済み")["model"];
    let sr = expected_sample_rate
        .or(parse_sample_rate(full, "SlimmableContainer の Full model")?)
        .or(ref_sr);
    check_required_sample_rate(sr, required_sr)?;
    let (net, prewarm) = parse_leaf_model(full, sr, max_block)?;
    Ok((net, prewarm, sr))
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
    LeakyRelu(f32),
    Sigmoid,
}

impl Activation {
    fn parse(v: &Value) -> Result<Self> {
        if let Some(s) = v.as_str() {
            return Self::from_name(s, 0.01);
        }
        if let Some(obj) = v.as_object() {
            let ty = obj
                .get("type")
                .and_then(Value::as_str)
                .context("activation.type が文字列でない")?;
            if ty == "LeakyReLU" {
                check_keys(v, &["type", "negative_slope"], "activation")?;
                let slope = match obj.get("negative_slope") {
                    Some(s) if !s.is_null() => {
                        let val = s
                            .as_f64()
                            .filter(|x| x.is_finite())
                            .context("activation.negative_slope が有限の数値でない")?;
                        val as f32
                    }
                    _ => 0.01,
                };
                return Ok(Self::LeakyRelu(slope));
            }
            check_keys(v, &["type"], "activation")?;
            return Self::from_name(ty, 0.01);
        }
        bail!("activation が文字列でもオブジェクトでもない（未対応の形式）")
    }

    fn from_name(s: &str, leaky_slope: f32) -> Result<Self> {
        Ok(match s {
            // Fasttanh は公式では近似式だが、ここでは正確な tanh を使う（差は 1e-3 程度）
            "Tanh" | "Fasttanh" => Self::Tanh,
            "Hardtanh" => Self::Hardtanh,
            "ReLU" => Self::Relu,
            "LeakyReLU" => Self::LeakyRelu(leaky_slope),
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
            Self::LeakyRelu(slope) => {
                if x > 0.0 {
                    x
                } else {
                    slope * x
                }
            }
            Self::Sigmoid => sigmoid(x),
        }
    }

    #[inline]
    fn apply_slice(self, xs: &mut [f32]) {
        match self {
            Self::Tanh => {
                for x in xs {
                    *x = tanh_approx(*x);
                }
            }
            Self::Hardtanh => {
                for x in xs {
                    *x = x.clamp(-1.0, 1.0);
                }
            }
            Self::Relu => {
                for x in xs {
                    *x = x.max(0.0);
                }
            }
            Self::LeakyRelu(slope) => {
                for x in xs {
                    *x = if *x > 0.0 { *x } else { slope * *x };
                }
            }
            Self::Sigmoid => {
                for x in xs {
                    *x = sigmoid(*x);
                }
            }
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

/// ヘッド出力の畳み込み（kernel == 1 なら 1x1、kernel > 1 なら履歴を持つ因果 Conv1D）
#[derive(Clone)]
struct HeadConv {
    n_in: usize,
    n_out: usize,
    kernel: usize,
    dilation: usize,
    /// [k][out][in]（kernel == 1 のときは out × in 行優先と同じ）
    w: Vec<f32>,
    bias: Option<Vec<f32>>,
    /// kernel > 1 のときだけ持つ入力履歴（n_in 行 × capacity）
    hist: Vec<f32>,
    pos: usize,
    lookback: usize,
    capacity: usize,
}

impl HeadConv {
    fn new(
        n_in: usize,
        n_out: usize,
        kernel: usize,
        dilation: usize,
        bias: bool,
        max_block: usize,
        ws: &mut Weights,
    ) -> Result<Self> {
        let w = take_conv_weights(n_out, n_in, kernel, ws)?;
        let bias = if bias { Some(ws.take(n_out)?) } else { None };
        let lookback = dilation * (kernel - 1);
        let (hist, capacity) = if lookback > 0 {
            let cap = lookback + REWIND_FACTOR * max_block;
            (vec![0.0; cap * n_in], cap)
        } else {
            (Vec::new(), 0)
        };
        Ok(Self {
            n_in,
            n_out,
            kernel,
            dilation,
            w,
            bias,
            hist,
            pos: lookback,
            lookback,
            capacity,
        })
    }

    fn compact(&mut self) {
        if self.lookback == 0 {
            return;
        }
        let (cap, lb, pos) = (self.capacity, self.lookback, self.pos);
        for r in 0..self.n_in {
            self.hist
                .copy_within(r * cap + pos - lb..r * cap + pos, r * cap);
        }
        self.pos = lb;
    }

    fn restore(&mut self, src: &HeadConv) {
        if self.lookback == 0 {
            return;
        }
        debug_assert_eq!(src.pos, src.lookback);
        let (cap, lb) = (self.capacity, self.lookback);
        for r in 0..self.n_in {
            self.hist[r * cap..r * cap + lb].copy_from_slice(&src.hist[r * cap..r * cap + lb]);
        }
        self.pos = lb;
    }

    fn apply(&mut self, x: &[f32], xs: usize, out: &mut [f32], os: usize, n: usize) {
        for o in 0..self.n_out {
            let b = self.bias.as_ref().map_or(0.0, |b| b[o]);
            out[o * os..o * os + n].fill(b);
        }
        if self.lookback == 0 {
            gemm_add(&self.w, self.n_in, x, xs, out, os, n);
            return;
        }
        if self.pos + n > self.capacity {
            self.compact();
        }
        let (start, cap, stride) = (self.pos, self.capacity, self.n_out * self.n_in);
        for c in 0..self.n_in {
            self.hist[c * cap + start..c * cap + start + n].copy_from_slice(&x[c * xs..c * xs + n]);
        }
        for k in 0..self.kernel {
            let off = start - self.dilation * (self.kernel - 1 - k);
            gemm_add(
                &self.w[k * stride..(k + 1) * stride],
                self.n_in,
                &self.hist[off..],
                cap,
                out,
                os,
                n,
            );
        }
        self.pos = start + n;
    }
}

/// 公式の Conv1D の重み並び [out][in][k] を、[k][out][in] に並べ替えて取り出す
fn take_conv_weights(
    n_out: usize,
    n_in: usize,
    kernel: usize,
    ws: &mut Weights,
) -> Result<Vec<f32>> {
    let raw = ws.take(n_out * n_in * kernel)?;
    if kernel == 1 {
        return Ok(raw);
    }
    let mut w = vec![0.0; kernel * n_out * n_in];
    for o in 0..n_out {
        for i in 0..n_in {
            for k in 0..kernel {
                w[(k * n_out + o) * n_in + i] = raw[(o * n_in + i) * kernel + k];
            }
        }
    }
    Ok(w)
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
        kernel: usize,
        dilation: usize,
        act: Activation,
        max_block: usize,
        ws: &mut Weights,
    ) -> Result<Self> {
        let ch = p.channels;
        let zc = if p.gated { 2 * ch } else { ch };
        let conv_w = take_conv_weights(zc, ch, kernel, ws)?;
        let conv_b = ws.take(zc)?;
        let mixin = ws.take(zc * p.cond_size)?;
        let layer1x1 = Conv1x1::new(ch, ch, true, ws)?;
        let lookback = dilation * (kernel - 1);
        let capacity = lookback + REWIND_FACTOR * max_block;
        Ok(Self {
            channels: ch,
            kernel,
            dilation,
            gated: p.gated,
            act,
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
                act.apply_slice(&mut self.z[c * mb..c * mb + n]);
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
    head_kernel: usize,
    head_dilation: usize,
    channels: usize,
    kernel_sizes: Vec<usize>,
    dilations: Vec<usize>,
    activations: Vec<Activation>,
    gated: bool,
    head_bias: bool,
}

fn check_disabled_film(v: &Value, key: &str) -> Result<()> {
    let Some(val) = v.get(key) else {
        return Ok(());
    };
    if val.is_null() || val.as_bool() == Some(false) {
        return Ok(());
    }
    if val.is_object() {
        check_keys(val, &["active", "shift", "groups"], key)?;
        if val.get("active").and_then(Value::as_bool) == Some(false) {
            return Ok(());
        }
        bail!("{key} が有効になっている（FiLM は未対応）");
    }
    bail!("{key} が未対応の形式");
}

impl LayerArrayParams {
    fn macs_per_sample(&self) -> usize {
        let mut total = self.input_size * self.channels;
        for &k in &self.kernel_sizes {
            total += self.channels * self.channels * k + self.cond_size * self.channels;
            if self.gated {
                total += self.channels * self.channels * k + self.cond_size * self.channels;
            }
            total += self.channels * self.channels;
        }
        total + self.channels * self.head_size * self.head_kernel
    }

    fn parse(v: &Value) -> Result<Self> {
        check_keys(
            v,
            &[
                "input_size",
                "condition_size",
                "head_size",
                "head_bias",
                "head",
                "channels",
                "kernel_size",
                "kernel_sizes",
                "dilations",
                "activation",
                "gated",
                "gating_mode",
                "secondary_activation",
                "bottleneck",
                "layer1x1",
                "head1x1",
                "groups_input",
                "groups_input_mixin",
                "conv_pre_film",
                "conv_post_film",
                "input_mixin_pre_film",
                "input_mixin_post_film",
                "activation_pre_film",
                "activation_post_film",
                "layer1x1_post_film",
                "head1x1_post_film",
                "slimmable",
            ],
            "WaveNet の層",
        )?;
        let dilations = v["dilations"]
            .as_array()
            .context("dilations が無い")?
            .iter()
            .map(|d| {
                let x = d
                    .as_u64()
                    .map(|n| n as usize)
                    .context("dilations が整数でない")?;
                if x == 0 {
                    bail!("dilations に 0 がある");
                }
                Ok(x)
            })
            .collect::<Result<Vec<_>>>()?;
        if dilations.is_empty() {
            bail!("dilations が空");
        }
        let num_layers = dilations.len();
        let channels = get_usize(v, "channels")?;
        if channels == 0 {
            bail!("channels が 0");
        }

        // kernel_size（全層共通）か kernel_sizes（層ごとの配列）のどちらか一方
        let has_ks = v.get("kernel_size").is_some_and(|x| !x.is_null());
        let has_kss = v.get("kernel_sizes").is_some_and(|x| !x.is_null());
        let kernel_sizes = match (has_ks, has_kss) {
            (true, true) => bail!("kernel_size と kernel_sizes の両方は指定できない"),
            (false, false) => bail!("kernel_size も kernel_sizes も無い"),
            (true, false) => {
                let k = get_usize(v, "kernel_size")?;
                if k == 0 {
                    bail!("kernel_size が 0");
                }
                vec![k; num_layers]
            }
            (false, true) => {
                let arr = v["kernel_sizes"]
                    .as_array()
                    .context("kernel_sizes が配列でない")?;
                if arr.len() != num_layers {
                    bail!(
                        "kernel_sizes の長さ ({}) が dilations の長さ ({num_layers}) と合わない",
                        arr.len()
                    );
                }
                arr.iter()
                    .map(|k| {
                        let x = k
                            .as_u64()
                            .map(|n| n as usize)
                            .context("kernel_sizes が整数でない")?;
                        if x == 0 {
                            bail!("kernel_sizes に 0 がある");
                        }
                        Ok(x)
                    })
                    .collect::<Result<Vec<_>>>()?
            }
        };

        // activation（単一値か層ごとの配列）
        let activations = if let Some(arr) = v["activation"].as_array() {
            if arr.len() != num_layers {
                bail!(
                    "activation の長さ ({}) が dilations の長さ ({num_layers}) と合わない",
                    arr.len()
                );
            }
            arr.iter()
                .map(Activation::parse)
                .collect::<Result<Vec<_>>>()?
        } else {
            vec![Activation::parse(&v["activation"])?; num_layers]
        };

        // head（A2: {out_channels, kernel_size, bias, head_dilation?}）か、旧 head_size + head_bias
        let has_head_obj = v.get("head").is_some_and(|x| !x.is_null());
        let has_legacy_head = v.get("head_size").is_some_and(|x| !x.is_null())
            || v.get("head_bias").is_some_and(|x| !x.is_null());
        let (head_size, head_kernel, head_dilation, head_bias) = match (
            has_head_obj,
            has_legacy_head,
        ) {
            (true, true) => bail!("head と head_size/head_bias の両方は指定できない"),
            (true, false) => {
                let h = &v["head"];
                check_keys(
                    h,
                    &["out_channels", "kernel_size", "bias", "head_dilation"],
                    "WaveNet の層の head",
                )?;
                let hs = get_usize(h, "out_channels")?;
                let hk = get_usize(h, "kernel_size")?;
                let hb = h["bias"].as_bool().context("head.bias が真偽値でない")?;
                let hd = match h.get("head_dilation") {
                    Some(d) if !d.is_null() => get_usize(h, "head_dilation")?,
                    _ => 1,
                };
                if hs == 0 || hk == 0 || hd == 0 {
                    bail!(
                        "head の out_channels・kernel_size・head_dilation は 1 以上である必要がある"
                    );
                }
                (hs, hk, hd, hb)
            }
            (false, _) => {
                let hs = get_usize(v, "head_size")?;
                let hb = v["head_bias"]
                    .as_bool()
                    .context("head_bias が真偽値でない")?;
                if hs == 0 {
                    bail!("head_size が 0");
                }
                (hs, 1, 1, hb)
            }
        };

        // bottleneck（省略可。指定時は channels と同じであること）
        if let Some(bn) = v.get("bottleneck").filter(|x| !x.is_null()) {
            let bn_val = bn
                .as_u64()
                .map(|x| x as usize)
                .context("bottleneck が整数でない")?;
            if bn_val != channels {
                bail!("bottleneck ({bn_val}) が channels ({channels}) と異なるモデルは未対応");
            }
        }

        // layer1x1（省略可。指定時は active: true, groups: 1 のみ）
        if let Some(l1) = v.get("layer1x1").filter(|x| !x.is_null()) {
            check_keys(l1, &["active", "groups"], "layer1x1")?;
            if l1["active"].as_bool() != Some(true) {
                bail!("layer1x1 が無効なモデルは未対応");
            }
            if l1["groups"].as_u64() != Some(1) {
                bail!("layer1x1 の groups が 1 以外のモデルは未対応");
            }
        }

        // head1x1（省略可。指定時は active: false のみ）
        if let Some(h1) = v.get("head1x1").filter(|x| !x.is_null()) {
            check_keys(h1, &["active", "out_channels", "groups"], "head1x1")?;
            if h1["active"].as_bool() != Some(false) {
                bail!("head1x1 が有効なモデルは未対応");
            }
        }

        // groups_input / groups_input_mixin（省略可。指定時は 1 のみ）
        for key in ["groups_input", "groups_input_mixin"] {
            if let Some(g) = v.get(key).filter(|x| !x.is_null())
                && g.as_u64() != Some(1)
            {
                bail!("{key} が 1 以外のモデルは未対応");
            }
        }

        // FiLM 8 種（無効のものだけ受け入れる）
        for key in [
            "conv_pre_film",
            "conv_post_film",
            "input_mixin_pre_film",
            "input_mixin_post_film",
            "activation_pre_film",
            "activation_post_film",
            "layer1x1_post_film",
            "head1x1_post_film",
        ] {
            check_disabled_film(v, key)?;
        }

        // gated（旧 bool）と gating_mode（新: "none" のみ受け入れる）
        let has_gated = v.get("gated").is_some_and(|x| !x.is_null());
        let has_gating_mode = v.get("gating_mode").is_some_and(|x| !x.is_null());
        let gated = match (has_gated, has_gating_mode) {
            (true, true) => bail!("gated と gating_mode の両方は指定できない"),
            (true, false) => v["gated"].as_bool().context("gated が真偽値でない")?,
            (false, true) => {
                let gm = &v["gating_mode"];
                if let Some(s) = gm.as_str() {
                    if s != "none" {
                        bail!("gating_mode が {s} のモデルは未対応（\"none\" のみ扱う）");
                    }
                } else if let Some(arr) = gm.as_array() {
                    if arr.len() != num_layers {
                        bail!(
                            "gating_mode の長さ ({}) が dilations の長さ ({num_layers}) と合わない",
                            arr.len()
                        );
                    }
                    for x in arr {
                        let s = x.as_str().context("gating_mode の要素が文字列でない")?;
                        if s != "none" {
                            bail!("gating_mode が {s} のモデルは未対応（\"none\" のみ扱う）");
                        }
                    }
                } else {
                    bail!("gating_mode が文字列でも配列でもない");
                }
                false
            }
            (false, false) => false,
        };

        // secondary_activation（省略・null・null のみの配列だけ受け入れる）
        if let Some(sa) = v.get("secondary_activation").filter(|x| !x.is_null()) {
            let arr = sa
                .as_array()
                .context("secondary_activation は未対応（null 以外）")?;
            if arr.len() != num_layers {
                bail!(
                    "secondary_activation の長さ ({}) が dilations の長さ ({num_layers}) と合わない",
                    arr.len()
                );
            }
            if arr.iter().any(|x| !x.is_null()) {
                bail!("secondary_activation は未対応（null 以外の要素がある）");
            }
        }

        // slimmable（省略・null のみ受け入れる）
        if v.get("slimmable").is_some_and(|x| !x.is_null()) {
            bail!("slimmable な WaveNet 層は未対応");
        }

        Ok(Self {
            input_size: get_usize(v, "input_size")?,
            cond_size: get_usize(v, "condition_size")?,
            head_size,
            head_kernel,
            head_dilation,
            channels,
            kernel_sizes,
            dilations,
            activations,
            gated,
            head_bias,
        })
    }
}

/// 層の並び: 入力の 1x1 → 層 → ヘッドの畳み込み（1x1 または因果 Conv1D）
#[derive(Clone)]
struct LayerArray {
    p: LayerArrayParams,
    rechannel: Conv1x1,
    layers: Vec<Layer>,
    head_rechannel: HeadConv,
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
            .zip(&p.kernel_sizes)
            .zip(&p.activations)
            .map(|((&d, &k), &act)| Layer::new(&p, k, d, act, max_block, ws))
            .collect::<Result<Vec<_>>>()?;
        let head_rechannel = HeadConv::new(
            p.channels,
            p.head_size,
            p.head_kernel,
            p.head_dilation,
            p.head_bias,
            max_block,
            ws,
        )?;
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
        self.layers.iter().map(|l| l.lookback).sum::<usize>() + self.head_rechannel.lookback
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

    fn macs_per_sample(&self) -> usize {
        self.arrays.iter().map(|a| a.p.macs_per_sample()).sum()
    }

    fn shape_key(&self) -> String {
        let parts: Vec<String> = self
            .arrays
            .iter()
            .map(|a| {
                let p = &a.p;
                let first_k = p.kernel_sizes.first().copied().unwrap_or(0);
                let uniform_k = p.kernel_sizes.iter().all(|&k| k == first_k);
                let k_part = if uniform_k {
                    format!("k{first_k}")
                } else {
                    format!("ks{}", p.kernel_sizes.iter().sum::<usize>())
                };
                let head = if p.head_kernel > 1 {
                    format!("+h{}", p.head_kernel)
                } else {
                    String::new()
                };
                let gated = if p.gated { "g" } else { "" };
                format!(
                    "c{}l{}{}{}{}",
                    p.channels,
                    p.kernel_sizes.len(),
                    k_part,
                    gated,
                    head
                )
            })
            .collect();
        format!("wavenet:{}", parts.join("-"))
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

    fn macs_per_sample(&self) -> usize {
        let input_size = self.layers.first().map_or(0, |l| l.input_size);
        let hidden = self.layers.first().map_or(0, |l| l.hidden);
        lstm_macs_per_sample(input_size, hidden, self.layers.len())
    }

    fn shape_key(&self) -> String {
        let hidden = self.layers.first().map_or(0, |l| l.hidden);
        format!("lstm:{}x{hidden}", self.layers.len())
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

    #[test]
    fn a2_full_matches_reference() {
        let text = std::fs::read_to_string(format!("{DIR}/A2.nam")).unwrap();
        let x = read_wav(&format!("{DIR}/in.wav"));
        let want = read_wav(&format!("{DIR}/out_A2_full.wav"));
        let peak = want.iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!(peak > 1e-3, "A2 full: 参照の出力が小さすぎる");
        for block in [256, 37, 1] {
            let mut m = NamModel::from_json("A2", &text, block).unwrap();
            let mut y = vec![0f32; x.len()];
            for (xi, yi) in x.chunks(block).zip(y.chunks_mut(block)) {
                m.process(xi, yi);
            }
            let err = y
                .iter()
                .zip(&want)
                .fold(0f32, |a, (g, w)| a.max((g - w).abs()));
            assert!(
                err < 1e-4 * peak.max(1.0),
                "A2 full（ブロック {block}）: 最大誤差 {err}（ピーク {peak}）"
            );
        }
    }

    #[test]
    fn a2_lite_matches_reference() {
        let container: Value =
            serde_json::from_str(&std::fs::read_to_string(format!("{DIR}/A2.nam")).unwrap())
                .unwrap();
        let lite_text =
            serde_json::to_string(&container["config"]["submodels"][0]["model"]).unwrap();
        let x = read_wav(&format!("{DIR}/in.wav"));
        let want = read_wav(&format!("{DIR}/out_A2_lite.wav"));
        let peak = want.iter().fold(0f32, |a, v| a.max(v.abs()));
        assert!(peak > 1e-3, "A2 lite: 参照の出力が小さすぎる");
        for block in [256, 37] {
            let mut m = NamModel::from_json("A2_lite", &lite_text, block).unwrap();
            let mut y = vec![0f32; x.len()];
            for (xi, yi) in x.chunks(block).zip(y.chunks_mut(block)) {
                m.process(xi, yi);
            }
            let err = y
                .iter()
                .zip(&want)
                .fold(0f32, |a, (g, w)| a.max((g - w).abs()));
            assert!(
                err < 1e-4 * peak.max(1.0),
                "A2 lite（ブロック {block}）: 最大誤差 {err}（ピーク {peak}）"
            );
        }
    }

    /// ブロック長を変えても（compact が走っても）A2 の出力が一致する
    #[test]
    fn a2_block_sizes_match() {
        let text = std::fs::read_to_string(format!("{DIR}/A2.nam")).unwrap();
        let x = read_wav(&format!("{DIR}/in.wav"));
        let run = |block: usize| {
            let mut m = NamModel::from_json("A2", &text, block).unwrap();
            let mut y = vec![0f32; x.len()];
            for (xi, yi) in x.chunks(block).zip(y.chunks_mut(block)) {
                m.process(xi, yi);
            }
            y
        };
        let y_ref = run(256);
        for block in [16, 37] {
            let y = run(block);
            let err = y
                .iter()
                .zip(&y_ref)
                .fold(0f32, |a, (g, w)| a.max((g - w).abs()));
            assert!(err < 1e-5, "A2 ブロック長 {block} との差 {err}");
        }
    }

    /// reset すると、読み込んだ直後と同じ出力に戻る（ヘッド畳み込みの compact 後も含む）
    #[test]
    fn reset_restores_initial_state() {
        for model in ["wavenet_a1_standard", "A2", "lstm"] {
            let text = std::fs::read_to_string(format!("{DIR}/{model}.nam")).unwrap();
            let mut m = NamModel::from_json(model, &text, 64).unwrap();
            let x = read_wav(&format!("{DIR}/in.wav"));
            let mut first = vec![0f32; 640];
            for (xi, yi) in x[..640].chunks(64).zip(first.chunks_mut(64)) {
                m.process(xi, yi);
            }
            // compact が複数回走るよう REWIND_FACTOR * max_block を超える長さを通す
            let mut junk = vec![0f32; 2000];
            for (xi, yi) in x[3000..5000].chunks(50).zip(junk.chunks_mut(50)) {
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

    /// A2 の prewarm サンプル数にヘッド畳み込みの lookback が含まれる
    #[test]
    fn a2_prewarm_includes_head_conv() {
        let text = std::fs::read_to_string(format!("{DIR}/A2.nam")).unwrap();
        let m = NamModel::from_json("A2", &text, 64).unwrap();
        let v: Value = serde_json::from_str(&text).unwrap();
        let layer = &v["config"]["submodels"][1]["model"]["config"]["layers"][0];
        let layer_rf: usize = layer["dilations"]
            .as_array()
            .unwrap()
            .iter()
            .zip(layer["kernel_sizes"].as_array().unwrap())
            .map(|(d, k)| d.as_u64().unwrap() as usize * (k.as_u64().unwrap() as usize - 1))
            .sum();
        let head_rf = layer["head"]["kernel_size"].as_u64().unwrap() as usize - 1;
        assert_eq!(m.prewarm_samples(), layer_rf + head_rf + 1);
    }

    /// 音量をそろえると、試験信号での出力の RMS が入力と同じになる
    #[test]
    fn loudness_is_normalized() {
        let volts = probe_signal(48000.0);
        let rin = (volts.iter().map(|v| v * v).sum::<f64>() / volts.len() as f64).sqrt();
        for model in ["wavenet", "wavenet_a1_standard", "A2", "lstm"] {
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

    /// A2-Full の速さ（実時間の何倍か）
    #[test]
    #[ignore]
    fn bench_a2_full() {
        let text = std::fs::read_to_string(format!("{DIR}/A2.nam")).unwrap();
        let mut m = NamModel::from_json("a2", &text, 256).unwrap();
        let n = 48000 * 10;
        let x: Vec<f32> = (0..n).map(|i| (i as f32 * 0.0137).sin() * 0.3).collect();
        let mut y = vec![0f32; n];
        let t = std::time::Instant::now();
        for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
            m.process(xi, yi);
        }
        eprintln!(
            "A2-Full: 実時間の {:.1} 倍",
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
    fn leaky_relu_reads_negative_slope() {
        let act = Activation::parse(&serde_json::json!({
            "type": "LeakyReLU",
            "negative_slope": 0.2
        }))
        .unwrap();
        assert!((act.apply(-1.0) - (-0.2)).abs() < 1e-6);
        assert!((act.apply(1.5) - 1.5).abs() < 1e-6);
        let mut xs = [-2.0f32, 0.0, 3.0];
        act.apply_slice(&mut xs);
        assert!((xs[0] - (-0.4)).abs() < 1e-6);
        assert!((xs[1] - 0.0).abs() < 1e-6);
        assert!((xs[2] - 3.0).abs() < 1e-6);

        let default_act = Activation::parse(&serde_json::json!({"type": "LeakyReLU"})).unwrap();
        assert!((default_act.apply(-1.0) - (-0.01)).abs() < 1e-6);
    }

    #[test]
    fn reads_metadata_and_rejects_unknown() {
        let text = std::fs::read_to_string(format!("{DIR}/wavenet.nam")).unwrap();
        let m = NamModel::from_json("w", &text, 64).unwrap();
        assert_eq!(m.info.input_level_dbu, Some(18.3));
        assert_eq!(m.info.sample_rate, Some(48000.0));
        let bad = text.replacen(
            "\"gated\": false",
            "\"gated\": false, \"unknown_opt\": 4",
            1,
        );
        assert!(NamModel::from_json("w", &bad, 64).is_err());
        let bad_bn = text.replacen("\"gated\": false", "\"gated\": false, \"bottleneck\": 4", 1);
        assert!(NamModel::from_json("w", &bad_bn, 64).is_err());
        let arch = text.replacen("\"WaveNet\"", "\"ConvNet\"", 1);
        assert!(NamModel::from_json("w", &arch, 64).is_err());
    }

    #[test]
    fn a2_reads_container_metadata_and_rejects_unsupported() {
        let text = std::fs::read_to_string(format!("{DIR}/A2.nam")).unwrap();
        let m = NamModel::from_json("A2", &text, 64).unwrap();
        assert_eq!(m.info.input_level_dbu, Some(14.76));
        assert_eq!(m.info.sample_rate, Some(48000.0));
        assert_eq!(m.info.architecture, "SlimmableContainer");

        let base: Value = serde_json::from_str(&text).unwrap();
        let reject = |label: &str, mutate: &dyn Fn(&mut Value)| {
            let mut v = base.clone();
            mutate(&mut v);
            let s = serde_json::to_string(&v).unwrap();
            assert!(
                NamModel::from_json("bad", &s, 64).is_err(),
                "{label} はエラーになるべき"
            );
        };
        fn layer_mut(v: &mut Value) -> &mut Value {
            &mut v["config"]["submodels"][1]["model"]["config"]["layers"][0]
        }

        reject("有効な conv_pre_film", &|v| {
            layer_mut(v)["conv_pre_film"]["active"] = Value::Bool(true);
        });
        reject("active 省略の film", &|v| {
            layer_mut(v)["conv_post_film"] = serde_json::json!({"shift": true, "groups": 1});
        });
        reject("film の未知キー", &|v| {
            layer_mut(v)["activation_pre_film"]["extra"] = Value::Bool(false);
        });
        reject("gating_mode が gated", &|v| {
            layer_mut(v)["gating_mode"][0] = Value::String("gated".into());
        });
        reject("gating_mode が blended", &|v| {
            layer_mut(v)["gating_mode"] = Value::String("blended".into());
        });
        reject("head1x1 が有効", &|v| {
            layer_mut(v)["head1x1"]["active"] = Value::Bool(true);
        });
        reject("layer1x1 が無効", &|v| {
            layer_mut(v)["layer1x1"]["active"] = Value::Bool(false);
        });
        reject("layer1x1 の groups != 1", &|v| {
            layer_mut(v)["layer1x1"]["groups"] = serde_json::json!(2);
        });
        reject("bottleneck != channels", &|v| {
            layer_mut(v)["bottleneck"] = serde_json::json!(4);
        });
        reject("groups_input != 1", &|v| {
            layer_mut(v)["groups_input"] = serde_json::json!(2);
        });
        reject("groups_input_mixin != 1", &|v| {
            layer_mut(v)["groups_input_mixin"] = serde_json::json!(2);
        });
        reject("secondary_activation が非 null", &|v| {
            layer_mut(v)["secondary_activation"][0] = Value::String("Sigmoid".into());
        });
        reject("slimmable が非 null", &|v| {
            layer_mut(v)["slimmable"] = serde_json::json!({"method": "slice_channels_uniform"});
        });
        reject("層の未知キー", &|v| {
            layer_mut(v)["unknown_layer_key"] = serde_json::json!(1);
        });
        reject("head の未知キー", &|v| {
            layer_mut(v)["head"]["unknown_head_key"] = serde_json::json!(1);
        });
        reject("head と head_size の同時指定", &|v| {
            layer_mut(v)["head_size"] = serde_json::json!(1);
        });
        reject("kernel_size と kernel_sizes の同時指定", &|v| {
            layer_mut(v)["kernel_size"] = serde_json::json!(6);
        });
        reject("kernel_sizes の長さ不一致", &|v| {
            layer_mut(v)["kernel_sizes"].as_array_mut().unwrap().pop();
        });
        reject("kernel_sizes に 0", &|v| {
            layer_mut(v)["kernel_sizes"][0] = serde_json::json!(0);
        });
        reject("activation の長さ不一致", &|v| {
            layer_mut(v)["activation"].as_array_mut().unwrap().pop();
        });
        reject("activation の未知キー", &|v| {
            layer_mut(v)["activation"][0]["extra"] = serde_json::json!(1);
        });
        reject("未対応の activation type", &|v| {
            layer_mut(v)["activation"][0] = serde_json::json!({"type": "SiLU"});
        });
        reject("gated と gating_mode の同時指定", &|v| {
            layer_mut(v)["gated"] = Value::Bool(false);
        });
        reject("container の未知キー", &|v| {
            v["config"]["extra"] = serde_json::json!(1);
        });
        reject("submodels が空", &|v| {
            v["config"]["submodels"] = serde_json::json!([]);
        });
        reject("submodels が昇順でない", &|v| {
            v["config"]["submodels"][0]["max_value"] = serde_json::json!(1.0);
        });
        reject("最後の max_value < 1.0", &|v| {
            v["config"]["submodels"][1]["max_value"] = serde_json::json!(0.9);
        });
        reject("最上位 weights が非空", &|v| {
            v["weights"] = serde_json::json!([0.0]);
        });
        reject("submodel の sample_rate 不一致", &|v| {
            v["config"]["submodels"][0]["model"]["sample_rate"] = serde_json::json!(44100);
        });
        reject("SlimmableContainer の入れ子", &|v| {
            v["config"]["submodels"][0]["model"]["architecture"] =
                Value::String("SlimmableContainer".into());
        });
        reject(
            "最上位 sample_rate なしで submodel どうしが不一致",
            &|v| {
                v.as_object_mut().unwrap().remove("sample_rate");
                v["config"]["submodels"][0]["model"]["sample_rate"] = serde_json::json!(96000);
                v["config"]["submodels"][1]["model"]["sample_rate"] = serde_json::json!(44100);
            },
        );

        reject("submodel の sample_rate が過大（1e18）", &|v| {
            v.as_object_mut().unwrap().remove("sample_rate");
            v["config"]["submodels"][0]["model"]["sample_rate"] = serde_json::json!(1e18);
            v["config"]["submodels"][1]["model"]["sample_rate"] = serde_json::json!(1e18);
        });
        reject("最上位の sample_rate が過大（1e18）", &|v| {
            v["sample_rate"] = serde_json::json!(1e18);
        });
        reject("最上位の sample_rate が 0", &|v| {
            v["sample_rate"] = serde_json::json!(0);
        });
        reject("最上位の sample_rate が負", &|v| {
            v["sample_rate"] = serde_json::json!(-48000);
        });
        reject("最上位の sample_rate が文字列", &|v| {
            v["sample_rate"] = serde_json::json!("48000");
        });
        reject("submodel の sample_rate が負", &|v| {
            v.as_object_mut().unwrap().remove("sample_rate");
            v["config"]["submodels"][0]["model"]["sample_rate"] = serde_json::json!(-1);
        });

        // 最上位に sample_rate が無くても、submodel 側の sample_rate を info に引き継ぐ
        let mut no_top_sr = base.clone();
        no_top_sr.as_object_mut().unwrap().remove("sample_rate");
        no_top_sr["config"]["submodels"][0]["model"]["sample_rate"] = serde_json::json!(44100);
        no_top_sr["config"]["submodels"][1]["model"]["sample_rate"] = serde_json::json!(44100);
        let s = serde_json::to_string(&no_top_sr).unwrap();
        let m44 = NamModel::from_json("A2_44", &s, 64).unwrap();
        assert_eq!(m44.info.sample_rate, Some(44100.0));
        assert!(NamModel::from_json_at_rate("A2_44", &s, 64, 48000.0).is_err());

        // Full に sample_rate が無く Lite だけにある場合も引き継ぐ
        let mut lite_only_sr = base.clone();
        lite_only_sr.as_object_mut().unwrap().remove("sample_rate");
        lite_only_sr["config"]["submodels"][0]["model"]["sample_rate"] = serde_json::json!(44100);
        lite_only_sr["config"]["submodels"][1]["model"]
            .as_object_mut()
            .unwrap()
            .remove("sample_rate");
        let s = serde_json::to_string(&lite_only_sr).unwrap();
        let m_lite_sr = NamModel::from_json("A2_lite_sr", &s, 64).unwrap();
        assert_eq!(m_lite_sr.info.sample_rate, Some(44100.0));
    }

    #[test]
    fn nam_profile_and_shape_key_classify_fixtures() {
        let load = |name: &str| {
            let text = std::fs::read_to_string(format!("{DIR}/{name}.nam")).unwrap();
            NamModel::from_json(name, &text, 64).unwrap()
        };
        let a2 = load("A2");
        assert_eq!(a2.profile(), NamProfile::WaveNetA2);
        assert_eq!(a2.macs_per_sample(), 11_776);
        assert_eq!(a2.shape_key(), "wavenet:c8l23ks156+h16");

        let std_wn = load("wavenet_a1_standard");
        assert_eq!(std_wn.profile(), NamProfile::WaveNetStandard);
        assert_eq!(std_wn.macs_per_sample(), 13_320);
        assert_eq!(std_wn.shape_key(), "wavenet:c16l10k3-c8l10k3");

        let tiny = load("wavenet");
        assert_eq!(tiny.profile(), NamProfile::WaveNetSmall);
        assert_eq!(tiny.shape_key(), "wavenet:c3l2k3-c2l1k3");

        let lstm = load("lstm");
        assert_eq!(lstm.profile(), NamProfile::LstmSmall);
        assert_eq!(lstm.shape_key(), "lstm:1x3");

        // inspect_profile が完全読み込みの profile() と一致すること
        for name in ["A2", "wavenet_a1_standard", "wavenet", "lstm"] {
            let text = std::fs::read_to_string(format!("{DIR}/{name}.nam")).unwrap();
            let full = NamModel::from_json(name, &text, 64).unwrap();
            assert_eq!(inspect_profile(&text).unwrap(), full.profile());
        }
    }
}
