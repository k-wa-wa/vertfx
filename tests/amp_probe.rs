use std::f64::consts::PI;
use std::time::{Duration, Instant};
use vertfx_dsp::circuits::deluxe::{AMP_FACTOR, Deluxe, DeluxeKnobs};

#[test]
#[ignore]
fn probe() {
    let fs = 48000.0;
    for &(vol, amp_in) in &[(0.3, 0.1), (0.5, 0.1), (0.7, 0.3), (1.0, 0.3), (1.0, 1.0)] {
        let mut a = Deluxe::new(fs, 256);
        a.set_knobs(DeluxeKnobs {
            volume: vol,
            treble: 0.6,
            bass: 0.4,
        });
        a.preroll(0.3, fs);
        let n = 48000;
        let x: Vec<f64> = (0..n)
            .map(|i| amp_in * (2.0 * PI * 220.0 * i as f64 / fs).sin())
            .collect();
        let mut y = vec![0.0; n];
        let it0 = a.newton_iters();
        let f0 = a.newton_factors();
        let t = Instant::now();
        for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
            a.process(xi, yi);
        }
        let el = t.elapsed().as_secs_f64();
        let tail = &y[n / 2..];
        let rms = (tail.iter().map(|v| v * v).sum::<f64>() / tail.len() as f64).sqrt();
        // 220Hz の基本波と高調波
        let h = |k: f64| {
            let (mut c, mut s) = (0.0, 0.0);
            for (i, v) in tail.iter().enumerate() {
                let ph = 2.0 * PI * 220.0 * k * (i + n / 2) as f64 / fs;
                c += v * ph.cos();
                s += v * ph.sin();
            }
            (c * c + s * s).sqrt() * 2.0 / tail.len() as f64
        };
        let f1 = h(1.0);
        let thd = ((2..10).map(|k| h(k as f64).powi(2)).sum::<f64>()).sqrt() / f1;
        let iters = (a.newton_iters() - it0) as f64 / (n * AMP_FACTOR) as f64;
        let factors = (a.newton_factors() - f0) as f64 / (n * AMP_FACTOR) as f64;
        eprintln!(
            "vol {vol} in {amp_in}V: out {rms:.5}Vrms ({:.1}W), THD {:.5}%, H2/H3 {:.4}/{:.4} dB, iters {iters:.2}, LU {factors:.2}, fail {}, x{:.1} realtime",
            rms * rms / 8.0,
            thd * 100.0,
            20.0 * (h(2.0) / f1).log10(),
            20.0 * (h(3.0) / f1).log10(),
            a.newton_failures(),
            1.0 / el
        );
    }
}

/// 1500Hz（48000 サンプルにちょうど 1500 周期）を強く歪ませ、高調波以外の成分（折り返し）の大きさを見る
#[test]
#[ignore]
fn aliasing() {
    let fs = 48000.0;
    for &(vol, amp_in) in &[(0.5, 0.3), (1.0, 1.0)] {
        let mut a = Deluxe::new(fs, 256);
        a.set_knobs(DeluxeKnobs {
            volume: vol,
            treble: 0.6,
            bass: 0.4,
        });
        a.preroll(0.3, fs);
        let n = 96000;
        let x: Vec<f64> = (0..n)
            .map(|i| amp_in * (2.0 * PI * 1500.0 * i as f64 / fs).sin())
            .collect();
        let mut y = vec![0.0; n];
        for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
            a.process(xi, yi);
        }
        let tail = &y[48000..];
        let total: f64 = tail.iter().map(|v| v * v).sum::<f64>() / tail.len() as f64;
        let mut harm = 0.0;
        for k in 0..16 {
            let f = 1500.0 * k as f64;
            let (mut c, mut s) = (0.0, 0.0);
            for (i, v) in tail.iter().enumerate() {
                let ph = 2.0 * PI * f * i as f64 / fs;
                c += v * ph.cos();
                s += v * ph.sin();
            }
            let m = if k == 0 { 1.0 } else { 2.0 };
            harm += m * (c * c + s * s) / (tail.len() as f64).powi(2);
        }
        eprintln!(
            "vol {vol} in {amp_in}: 高調波以外 {:.1} dB（全体比）, fail {}",
            10.0 * ((total - harm).max(1e-30) / total).log10(),
            a.newton_failures()
        );
    }
}

#[test]
#[ignore]
fn dump() {
    let fs = 48000.0;
    let mut a = Deluxe::new(fs, 256);
    let vol: f64 = std::env::var("VOL")
        .map(|v| v.parse().unwrap())
        .unwrap_or(1.0);
    let amp: f64 = std::env::var("AMPIN")
        .map(|v| v.parse().unwrap())
        .unwrap_or(1.0);
    let f0: f64 = std::env::var("F0")
        .map(|v| v.parse().unwrap())
        .unwrap_or(1500.0);
    a.set_knobs(DeluxeKnobs {
        volume: vol,
        treble: 0.6,
        bass: 0.4,
    });
    a.preroll(0.3, fs);
    let n = 96000;
    let x: Vec<f64> = (0..n)
        .map(|i| amp * (2.0 * PI * f0 * i as f64 / fs).sin())
        .collect();
    let mut y = vec![0.0; n];
    let t = Instant::now();
    for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
        a.process(xi, yi);
    }
    eprintln!("x{:.1} realtime", n as f64 / fs / t.elapsed().as_secs_f64());
    let bytes: Vec<u8> = y.iter().flat_map(|v| v.to_le_bytes()).collect();
    std::fs::write(std::env::var("DUMP").unwrap(), bytes).unwrap();
    eprintln!(
        "fail {} continuation {}",
        a.newton_failures(),
        a.continuations()
    );
}

/// BD-2 全開に近い両極性の矩形波で、録音ファイルを使わずに導通の切り替わりを試す。
#[test]
fn overdriven_square_converges() {
    const BLOCK: usize = 256;
    const BLOCKS: usize = 24;
    let fs = 48000.0;
    let mut amp = Deluxe::new(fs, BLOCK);
    amp.set_knobs(DeluxeKnobs {
        volume: 1.0,
        ..DeluxeKnobs::default()
    });
    amp.preroll(0.3, fs);
    let before = amp.newton_failures();
    let mut y = [0.0; BLOCK];
    for block in 0..BLOCKS {
        let x: [f64; BLOCK] = std::array::from_fn(|i| {
            if (block * BLOCK + i) % 330 < 165 {
                3.0
            } else {
                -3.0
            }
        });
        amp.process(&x, &mut y);
        assert!(y.iter().all(|v| v.is_finite()));
    }
    let failures = amp.newton_failures() - before;
    let internal = (BLOCKS * BLOCK * AMP_FACTOR) as u64;
    assert!(failures * 1000 < internal, "未収束 {failures}/{internal}");
}

/// 実際のギター録音を BD-2 → アンプに通して、収束の失敗と処理速度を見る
#[test]
#[ignore]
fn real_riffs() {
    use vertfx_dsp::circuits::bd2::{Bd2, Bd2Param};
    let fs = 48000.0;
    let settings: &[(&str, f64, f64, f64, f64)] = &[
        // 名前, BD-2 を使う(1)か, GAIN, LEVEL, アンプ VOLUME
        ("クリーン vol3", 0.0, 0.0, 0.0, 0.3),
        ("クリーン vol6", 0.0, 0.0, 0.0, 0.6),
        ("クリーン vol10", 0.0, 0.0, 0.0, 1.0),
        ("BD-2 中 + vol5", 1.0, 0.5, 0.5, 0.5),
        ("BD-2 全開 + vol5", 1.0, 1.0, 1.0, 0.5),
        ("BD-2 全開 + vol10", 1.0, 1.0, 1.0, 1.0),
    ];
    for f in ["riff2", "riff4"] {
        let s =
            vertfx::assets::wav::load(std::path::Path::new(&format!("resources/samples/{f}.wav")))
                .unwrap();
        let lim: usize = std::env::var("SECS")
            .map(|v| (v.parse::<f64>().unwrap() * 48000.0) as usize)
            .unwrap_or(usize::MAX);
        let x: Vec<f64> = s.frames.iter().take(lim).map(|v| *v as f64).collect();
        for &(name, use_bd2, gain, level, vol) in settings {
            let mut bd2 = Bd2::new(256);
            bd2.set(Bd2Param::Gain, gain);
            bd2.set(Bd2Param::Level, level);
            let mut amp = Deluxe::new(fs, 256);
            amp.set_knobs(DeluxeKnobs {
                volume: vol,
                treble: 0.6,
                bass: 0.4,
            });
            amp.preroll(0.3, fs);
            let mut mid = vec![0.0; 256];
            let mut y = vec![0.0; x.len()];
            let mut ped_peak = 0.0f64;
            let it0 = amp.newton_iters();
            let f0 = amp.newton_factors();
            let failures0 = amp.newton_failures();
            let cont0 = amp.continuations();
            let mut amp_time = Duration::ZERO;
            let t = Instant::now();
            for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
                let n = xi.len();
                if use_bd2 > 0.0 {
                    bd2.process(xi, &mut mid[..n]);
                } else {
                    mid[..n].copy_from_slice(xi);
                }
                ped_peak = mid[..n].iter().fold(ped_peak, |m, v| m.max(v.abs()));
                let start = Instant::now();
                amp.process(&mid[..n], yi);
                amp_time += start.elapsed();
            }
            let el = t.elapsed().as_secs_f64();
            let peak = y.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            let internal = (x.len() * AMP_FACTOR) as f64;
            let failures = amp.newton_failures() - failures0;
            assert!(y.iter().all(|v| v.is_finite()));
            eprintln!(
                "{f} {name}: 入力ピーク {ped_peak:.2}V 出力ピーク {peak:.1}V 失敗 {failures} ({:.5}%) 立て直し {} 評価 {:.2} LU {:.2} アンプ x{:.3} 全体 x{:.3}",
                100.0 * failures as f64 / internal,
                amp.continuations() - cont0,
                (amp.newton_iters() - it0) as f64 / internal,
                (amp.newton_factors() - f0) as f64 / internal,
                x.len() as f64 / fs / amp_time.as_secs_f64(),
                x.len() as f64 / fs / el
            );
            assert!(
                (failures as f64) < 0.001 * internal,
                "{f} {name} の未収束率が 0.1% 以上である"
            );
        }
    }
}
