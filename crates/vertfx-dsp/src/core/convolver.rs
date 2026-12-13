//! キャビネットのインパルス応答（IR）の畳み込み。
//!
//! 一様分割の FFT 畳み込み（overlap-save）を使う。入力のスペクトルを分割の数だけ遅延線に溜め、
//! IR の各分割のスペクトルと掛けて足す。遅延は分割の長さ（PART）ぶん。
//! 複数の IR を起動時に読み込んでおき、入力の遅延線を共有する。切り替えるときは、
//! 新旧両方の出力を 1 分割のあいだ並べて計算し、クロスフェードする。

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};

/// 分割の長さ（サンプル）。処理の遅延もこの長さになる
pub const PART: usize = 128;
const FFT: usize = 2 * PART;
const BINS: usize = FFT / 2 + 1;
/// IR をこの長さで打ち切る（48kHz で約 170ms。キャビの響きには十分）
pub const MAX_IR: usize = 8192;
/// 打ち切りの手前でなめらかに落とす長さ
const FADE: usize = 1024;
/// 音量をそろえるときに見る帯域（Hz）
const NORM_LO: f64 = 200.0;
const NORM_HI: f64 = 4000.0;

/// 読み込み済みの IR（分割ごとのスペクトル）
pub struct Ir {
    pub name: String,
    parts: Vec<Vec<Complex<f64>>>,
}

impl Ir {
    /// 時間領域の IR から作る。帯域内の平均パワーで正規化し、MAX_IR で打ち切る
    pub fn from_samples(name: &str, ir: &[f64], fs: f64) -> Result<Self> {
        if ir.is_empty() {
            bail!("IR が空: {name}");
        }
        let mut h: Vec<f64> = ir.iter().take(MAX_IR).copied().collect();
        if ir.len() > MAX_IR {
            for k in 0..FADE {
                let i = MAX_IR - FADE + k;
                let w = 0.5 * (1.0 + (std::f64::consts::PI * (k as f64 + 0.5) / FADE as f64).cos());
                h[i] *= w;
            }
        }
        let gain = band_gain(&h, fs);
        if !(gain.is_finite() && gain > 0.0) {
            bail!("IR の帯域内の利得が求まらない: {name}");
        }
        for v in &mut h {
            *v /= gain;
        }
        let mut planner = RealFftPlanner::<f64>::new();
        let fwd = planner.plan_fft_forward(FFT);
        let nparts = h.len().div_ceil(PART);
        let mut parts = Vec::with_capacity(nparts);
        let mut buf = vec![0.0; FFT];
        for p in 0..nparts {
            buf.fill(0.0);
            let seg = &h[p * PART..((p + 1) * PART).min(h.len())];
            buf[..seg.len()].copy_from_slice(seg);
            let mut spec = vec![Complex::new(0.0, 0.0); BINS];
            fwd.process(&mut buf, &mut spec)
                .map_err(|e| anyhow::anyhow!("FFT に失敗: {e}"))?;
            // 逆変換の 1/FFT をここで掛けておく
            for c in &mut spec {
                *c /= FFT as f64;
            }
            parts.push(spec);
        }
        Ok(Self {
            name: name.to_string(),
            parts,
        })
    }

    /// WAV ファイルから読む。多チャンネルなら最初のチャンネルを使う。サンプリング周波数は fs と一致すること
    pub fn load(path: &Path, fs: u32) -> Result<Self> {
        let mut reader = hound::WavReader::open(path)
            .with_context(|| format!("IR を開けない: {}", path.display()))?;
        let spec = reader.spec();
        if spec.sample_rate != fs {
            bail!(
                "IR のサンプリング周波数が {} Hz で、{} Hz ではない: {}",
                spec.sample_rate,
                fs,
                path.display()
            );
        }
        let ch = spec.channels as usize;
        let data: Vec<f64> = match spec.sample_format {
            hound::SampleFormat::Float => reader
                .samples::<f32>()
                .map(|s| s.map(|v| v as f64))
                .collect::<Result<_, _>>()?,
            hound::SampleFormat::Int => {
                let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f64;
                reader
                    .samples::<i32>()
                    .map(|s| s.map(|v| v as f64 * scale))
                    .collect::<Result<_, _>>()?
            }
        };
        let mono: Vec<f64> = data.chunks(ch).map(|f| f[0]).collect();
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self::from_samples(&name, &mono, fs as f64)
    }

    /// ディレクトリ内の *.wav を名前順にすべて読む
    pub fn load_dir(dir: &Path, fs: u32) -> Result<Vec<Self>> {
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .with_context(|| format!("IR のディレクトリを読めない: {}", dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")))
            .collect();
        paths.sort();
        paths.iter().map(|p| Self::load(p, fs)).collect()
    }
}

/// NORM_LO〜NORM_HI の平均パワーの平方根（振幅の利得）
fn band_gain(h: &[f64], fs: f64) -> f64 {
    let n = (h.len() * 2).next_power_of_two().max(4096);
    let mut planner = RealFftPlanner::<f64>::new();
    let fwd = planner.plan_fft_forward(n);
    let mut buf = vec![0.0; n];
    buf[..h.len()].copy_from_slice(h);
    let mut spec = vec![Complex::new(0.0, 0.0); n / 2 + 1];
    if fwd.process(&mut buf, &mut spec).is_err() {
        return f64::NAN;
    }
    let (mut sum, mut cnt) = (0.0, 0usize);
    for (k, c) in spec.iter().enumerate() {
        let f = k as f64 * fs / n as f64;
        if (NORM_LO..=NORM_HI).contains(&f) {
            sum += c.norm_sqr();
            cnt += 1;
        }
    }
    (sum / cnt.max(1) as f64).sqrt()
}

/// 畳み込みの実行部。音声スレッドで使い、process はヒープを確保しない
pub struct Convolver {
    irs: Vec<Arc<Ir>>,
    fwd: Arc<dyn RealToComplex<f64>>,
    inv: Arc<dyn ComplexToReal<f64>>,
    /// 入力スペクトルの遅延線（リングバッファ）。fdl[(head + p) % len] が p 分割前
    fdl: Vec<Vec<Complex<f64>>>,
    head: usize,
    /// 直近 2 分割ぶんの入力（overlap-save）
    in_buf: Vec<f64>,
    /// 今の分割に溜めた入力の数
    fill: usize,
    /// 1 分割前に計算した出力（遅延 PART で出していく）
    out_cur: Vec<f64>,
    out_pos: usize,
    acc: Vec<Complex<f64>>,
    time: Vec<f64>,
    tmp_out: Vec<f64>,
    fft_scratch: Vec<Complex<f64>>,
    spec_tmp: Vec<Complex<f64>>,
    /// 使っている IR と、切り替え先
    active: usize,
    target: usize,
}

impl Convolver {
    pub fn new(irs: Vec<Arc<Ir>>) -> Result<Self> {
        if irs.is_empty() {
            bail!("IR が 1 つも無い");
        }
        let mut planner = RealFftPlanner::<f64>::new();
        let fwd = planner.plan_fft_forward(FFT);
        let inv = planner.plan_fft_inverse(FFT);
        let len = irs.iter().map(|ir| ir.parts.len()).max().unwrap_or(1);
        let scratch = fwd.get_scratch_len().max(inv.get_scratch_len());
        Ok(Self {
            irs,
            fwd,
            inv,
            fdl: vec![vec![Complex::new(0.0, 0.0); BINS]; len],
            head: 0,
            in_buf: vec![0.0; FFT],
            fill: 0,
            out_cur: vec![0.0; PART],
            out_pos: 0,
            acc: vec![Complex::new(0.0, 0.0); BINS],
            time: vec![0.0; FFT],
            tmp_out: vec![0.0; PART],
            fft_scratch: vec![Complex::new(0.0, 0.0); scratch],
            spec_tmp: vec![Complex::new(0.0, 0.0); BINS],
            active: 0,
            target: 0,
        })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.irs.iter().map(|ir| ir.name.as_str())
    }

    pub fn len(&self) -> usize {
        self.irs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.irs.is_empty()
    }

    /// 使う IR を選ぶ。範囲外なら最後の IR にする。次の分割の境目からクロスフェードで切り替わる
    pub fn select(&mut self, index: usize) {
        self.target = index.min(self.irs.len() - 1);
    }

    /// 処理の遅延（サンプル）
    pub fn latency(&self) -> usize {
        PART
    }

    /// input と output は同じ長さ。長さは任意
    pub fn process(&mut self, input: &[f64], output: &mut [f64]) {
        for (x, y) in input.iter().zip(output.iter_mut()) {
            self.in_buf[PART + self.fill] = *x;
            *y = self.out_cur[self.out_pos];
            self.out_pos += 1;
            self.fill += 1;
            if self.fill == PART {
                self.run_partition();
                self.fill = 0;
                self.out_pos = 0;
            }
        }
    }

    /// 1 分割ぶんの入力が溜まったら、そのスペクトルを遅延線に入れて次の出力を計算する
    fn run_partition(&mut self) {
        let len = self.fdl.len();
        self.head = (self.head + len - 1) % len;
        self.time.copy_from_slice(&self.in_buf);
        // FFT は入力を書き換えるので time を使う
        let head = self.head;
        let _ = self.fwd.process_with_scratch(
            &mut self.time,
            &mut self.fdl[head],
            &mut self.fft_scratch,
        );
        // 次の分割のために、後半を前半へずらす
        self.in_buf.copy_within(PART.., 0);

        let switching = self.target != self.active;
        self.convolve(self.active);
        self.out_cur.copy_from_slice(&self.tmp_out);
        if switching {
            self.convolve(self.target);
            for (i, (o, n)) in self.out_cur.iter_mut().zip(&self.tmp_out).enumerate() {
                let w = (i as f64 + 0.5) / PART as f64;
                *o = *o * (1.0 - w) + n * w;
            }
            self.active = self.target;
        }
    }

    /// 指定した IR で、いまの遅延線から 1 分割ぶんの出力を tmp_out に作る
    fn convolve(&mut self, k: usize) {
        let len = self.fdl.len();
        self.acc.fill(Complex::new(0.0, 0.0));
        for (p, h) in self.irs[k].parts.iter().enumerate() {
            let x = &self.fdl[(self.head + p) % len];
            for ((a, xv), hv) in self.acc.iter_mut().zip(x).zip(h) {
                *a += xv * hv;
            }
        }
        self.spec_tmp.copy_from_slice(&self.acc);
        // 実信号の逆変換では、直流とナイキストの虚部は 0 でなければならない
        self.spec_tmp[0].im = 0.0;
        self.spec_tmp[BINS - 1].im = 0.0;
        let _ = self.inv.process_with_scratch(
            &mut self.spec_tmp,
            &mut self.time,
            &mut self.fft_scratch,
        );
        // overlap-save: 後半が有効な出力
        self.tmp_out.copy_from_slice(&self.time[PART..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct(x: &[f64], h: &[f64]) -> Vec<f64> {
        (0..x.len())
            .map(|n| {
                (0..h.len())
                    .filter(|&k| k <= n)
                    .map(|k| h[k] * x[n - k])
                    .sum()
            })
            .collect()
    }

    #[test]
    fn matches_direct_convolution_with_latency() {
        let fs = 48000.0;
        // 減衰する適当な IR（3 分割と少し）
        let h: Vec<f64> = (0..420)
            .map(|i| (-(i as f64) / 80.0).exp() * ((i * 7 % 13) as f64 - 6.0) / 6.0)
            .collect();
        let ir = Ir::from_samples("t", &h, fs).unwrap();
        let gain = band_gain(&h, fs);
        let mut conv = Convolver::new(vec![Arc::new(ir)]).unwrap();
        let x: Vec<f64> = (0..2000)
            .map(|i| ((i * 31 % 17) as f64 - 8.0) / 8.0)
            .collect();
        let mut y = vec![0.0; x.len()];
        // 長さがまちまちのブロックで流す
        let mut pos = 0;
        for &b in [37usize, 256, 1, 128, 500, 77].iter().cycle() {
            if pos >= x.len() {
                break;
            }
            let e = (pos + b).min(x.len());
            conv.process(&x[pos..e], &mut y[pos..e]);
            pos = e;
        }
        let want = direct(&x, &h);
        for n in PART..x.len() {
            let got = y[n] * gain;
            let exp = want[n - PART];
            assert!((got - exp).abs() < 1e-9, "n={n}: {got} != {exp}");
        }
    }

    #[test]
    fn normalizes_band_power() {
        let fs = 48000.0;
        // 単位インパルスを 0.25 倍した IR は、正規化すると利得 1 になる
        let mut h = vec![0.0; 300];
        h[0] = 0.25;
        let ir = Ir::from_samples("t", &h, fs).unwrap();
        let mut conv = Convolver::new(vec![Arc::new(ir)]).unwrap();
        let x: Vec<f64> = (0..1024).map(|i| (i as f64 * 0.1).sin()).collect();
        let mut y = vec![0.0; x.len()];
        conv.process(&x, &mut y);
        for n in PART..x.len() {
            assert!((y[n] - x[n - PART]).abs() < 1e-9);
        }
    }

    #[test]
    fn switching_crossfades_without_jump() {
        let fs = 48000.0;
        let mut a = vec![0.0; 200];
        a[0] = 1.0;
        let mut b = vec![0.0; 200];
        b[3] = 1.0;
        let mut conv = Convolver::new(vec![
            Arc::new(Ir::from_samples("a", &a, fs).unwrap()),
            Arc::new(Ir::from_samples("b", &b, fs).unwrap()),
        ])
        .unwrap();
        let x = vec![0.5; 4096];
        let mut y = vec![0.0; x.len()];
        conv.process(&x[..1000], &mut y[..1000]);
        conv.select(1);
        conv.process(&x[1000..], &mut y[1000..]);
        // 一定の入力なので、切り替えても出力は一定のまま
        for v in &y[PART + 10..] {
            assert!((v - 0.5).abs() < 1e-9, "{v}");
        }
    }
}
