//! 空間系（リバーブ・ディレイ）の部品が、つまみどおりに鳴るかを確かめる。

use vertfx::nodes::{NodeDsp, Resources};

const FS: usize = 48000;

fn res() -> Resources {
    Resources {
        nams: vec![],
        irs: vec![],
        nam_packs: vec![],
    }
}

/// インパルスを入れ、secs 秒の応答を返す
fn impulse_response(dsp: &mut dyn NodeDsp, secs: f64) -> Vec<f64> {
    let n = (secs * FS as f64) as usize;
    let mut x = vec![0.0; n];
    x[0] = 1.0;
    let mut y = vec![0.0; n];
    for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
        dsp.process(xi, yi);
    }
    y
}

fn energy(v: &[f64]) -> f64 {
    v.iter().map(|x| x * x).sum()
}

/// つまみの値を入れてから、なめらか化が落ち着くまで無音を流す
fn settle(dsp: &mut dyn NodeDsp, params: &[(usize, f64)]) {
    for (i, v) in params {
        dsp.set_param(*i, *v);
    }
    let z = vec![0.0; 256];
    let mut o = vec![0.0; 256];
    for _ in 0..(FS / 256) {
        dsp.process(&z, &mut o);
    }
}

#[test]
fn reverb_tail_follows_decay_and_mix() {
    let r = res();
    let tail = |decay: f64| {
        let mut d = r.create("reverb", 256).unwrap();
        settle(&mut *d, &[(0, decay), (2, 1.0)]);
        let y = impulse_response(&mut *d, 3.0);
        assert!(y.iter().all(|v| v.is_finite()));
        // 1〜2 秒の残響のエネルギー
        energy(&y[FS..2 * FS])
    };
    let short = tail(0.5);
    let long = tail(5.0);
    assert!(
        long > short * 100.0,
        "長さを伸ばすと残響が長く残る（{short:e} → {long:e}）"
    );

    // ミックス 0 は原音だけ
    let mut d = r.create("reverb", 256).unwrap();
    settle(&mut *d, &[(2, 0.0)]);
    let y = impulse_response(&mut *d, 0.5);
    assert!((y[0] - 1.0).abs() < 1e-9 && energy(&y[1..]) < 1e-12);
}

#[test]
fn delay_echoes_at_the_set_time() {
    let r = res();
    let mut d = r.create("delay", 256).unwrap();
    // 時間 250ms、繰り返し 0.5（つまみ）、ミックス 1（繰り返しだけ）
    settle(&mut *d, &[(0, 250.0), (1, 0.5), (3, 1.0)]);
    let y = impulse_response(&mut *d, 1.0);
    let peak_at = |from: usize, to: usize| {
        (from..to)
            .max_by(|a, b| y[*a].abs().total_cmp(&y[*b].abs()))
            .unwrap()
    };
    let t1 = peak_at(1, FS * 3 / 8);
    let t2 = peak_at(FS * 3 / 8, FS * 5 / 8);
    assert!((t1 as i64 - 12000).abs() <= 2, "1 回目は 250ms（{t1}）");
    assert!((t2 as i64 - 24000).abs() <= 4, "2 回目は 500ms（{t2}）");
    // 2 回目は小さく、高域が落ちて山がなまる
    assert!(y[t2].abs() < y[t1].abs() * 0.6);
    assert!(
        y[..t1 - 2].iter().all(|v| v.abs() < 1e-9),
        "最初の繰り返しより前は無音"
    );

    // 繰り返しを最大にしても発散しない
    let mut d = r.create("delay", 256).unwrap();
    settle(&mut *d, &[(0, 20.0), (1, 1.0), (2, 1.0), (3, 1.0)]);
    let y = impulse_response(&mut *d, 10.0);
    assert!(y.iter().all(|v| v.is_finite() && v.abs() < 1.5));
    assert!(energy(&y[9 * FS..]) < energy(&y[..FS]), "減っていく");
}

/// 1 次バタワース相当の帯域抽出（前方・後方のゼロ位相で位相ずれを無くし、到着時刻を測る）
fn bandpass_zero_phase(sig: &[f64], f_lo: f64, f_hi: f64) -> Vec<f64> {
    let fs = FS as f64;
    let r_hp = (-2.0 * std::f64::consts::PI * f_lo / fs).exp();
    let p_lp = (-2.0 * std::f64::consts::PI * f_hi / fs).exp();
    let run = |input: &[f64]| -> Vec<f64> {
        let mut out = Vec::with_capacity(input.len());
        let mut x_prev = 0.0;
        let mut hp_y = 0.0;
        let mut lp_y = 0.0;
        for &x in input {
            hp_y = r_hp * (hp_y + x - x_prev);
            x_prev = x;
            lp_y = (1.0 - p_lp) * hp_y + p_lp * lp_y;
            out.push(lp_y);
        }
        out
    };
    let mut tmp = run(sig);
    tmp.reverse();
    let mut back = run(&tmp);
    back.reverse();
    back
}

fn energy_centroid_ms(sig: &[f64], from_ms: usize, to_ms: usize) -> f64 {
    let from = from_ms * FS / 1000;
    let to = to_ms * FS / 1000;
    let mut sum_t = 0.0;
    let mut sum_e = 0.0;
    for (i, &v) in sig[from..to].iter().enumerate() {
        let e = v * v;
        let t_ms = (from + i) as f64 * 1000.0 / FS as f64;
        sum_t += t_ms * e;
        sum_e += e;
    }
    sum_t / sum_e
}

#[test]
fn spring_shows_dispersion_chirp_and_expected_rt60() {
    let r = res();
    let mut d = r.create("spring", 256).unwrap();
    settle(&mut *d, &[(0, 0.5), (1, 1.0), (2, 0.8)]);
    let y = impulse_response(&mut *d, 6.0);
    assert!(y.iter().all(|v| v.is_finite()));

    // ばねの最初の到着より前（0〜15ms）はほぼ無音
    assert!(
        energy(&y[..FS * 15 / 1000]) < 1e-9,
        "最短経路より前は鳴らない"
    );

    // 1 回目の通過窓（28〜66ms）で主な chirp 系列（fC=4.0kHz 以下）は、低い音ほど速く届き、高い音ほど遅れて届く（上昇 chirp）
    let hi = bandpass_zero_phase(&y[..FS / 5], 2800.0, 3900.0);
    let lo = bandpass_zero_phase(&y[..FS / 5], 300.0, 700.0);
    let t_hi = energy_centroid_ms(&hi, 28, 66);
    let t_lo = energy_centroid_ms(&lo, 28, 66);
    eprintln!("spring chirp (Clf): t_lo={t_lo:.2}ms, t_hi={t_hi:.2}ms");
    assert!(
        t_lo + 4.0 < t_hi,
        "fC 以下の主な chirp は低い音ほど速く、高い音ほど遅れて届くはず（t_lo={t_lo:.2}ms, t_hi={t_hi:.2}ms）"
    );

    // Schroeder 後ろ向き積分で T30 換算の残響時間を測る（-5dB 〜 -35dB の 2 倍）
    let mut schroeder = vec![0.0; y.len()];
    let mut acc = 0.0;
    for i in (0..y.len()).rev() {
        acc += y[i] * y[i];
        schroeder[i] = acc;
    }
    let e0 = schroeder[0];
    let idx_db = |db: f64| -> usize {
        let target = e0 * 10f64.powf(db / 10.0);
        schroeder
            .iter()
            .position(|&e| e <= target)
            .unwrap_or(y.len() - 1)
    };
    let t5 = idx_db(-5.0) as f64 / FS as f64;
    let t35 = idx_db(-35.0) as f64 / FS as f64;
    let rt60 = 2.0 * (t35 - t5);
    eprintln!("spring RT60 (T30*2): {rt60:.3}s (t5={t5:.3}s, t35={t35:.3}s)");
    assert!(
        (2.4..=4.2).contains(&rt60),
        "残響時間が想定（Accutronics Long 2.75〜4.0s 付近）から外れた: {rt60:.3}s"
    );
}

#[test]
fn spring_knobs_and_silence_decay() {
    let r = res();

    // Mix 0 は原音だけ
    let mut d = r.create("spring", 256).unwrap();
    settle(&mut *d, &[(1, 0.0), (2, 0.1)]);
    let y_dry = impulse_response(&mut *d, 0.5);
    assert!((y_dry[0] - 1.0).abs() < 1e-9 && energy(&y_dry[1..]) < 1e-12);

    // Mix を上げると残響が増え、原音成分が減る
    let mut d = r.create("spring", 256).unwrap();
    settle(&mut *d, &[(0, 0.5), (1, 0.2), (2, 0.6)]);
    let y_mix_lo = impulse_response(&mut *d, 0.5);
    let mut d = r.create("spring", 256).unwrap();
    settle(&mut *d, &[(0, 0.5), (1, 0.8), (2, 0.6)]);
    let y_mix_hi = impulse_response(&mut *d, 0.5);
    assert!(y_mix_hi[0] < y_mix_lo[0]);
    assert!(energy(&y_mix_hi[FS / 20..]) > energy(&y_mix_lo[FS / 20..]) * 10.0);

    // Dwell 0 は無残響、Dwell を上げると残響が増える
    let mut d = r.create("spring", 256).unwrap();
    settle(&mut *d, &[(0, 0.0), (1, 1.0), (2, 0.6)]);
    let y_dw0 = impulse_response(&mut *d, 0.3);
    assert!(energy(&y_dw0) < 1e-12);

    let wet_energy = |dwell: f64| {
        let mut d = r.create("spring", 256).unwrap();
        settle(&mut *d, &[(0, dwell), (1, 1.0), (2, 0.6)]);
        let mut x = vec![0.0; FS / 2];
        x[0] = 0.1;
        let mut y = vec![0.0; FS / 2];
        for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
            d.process(xi, yi);
        }
        energy(&y)
    };
    let e_dw_lo = wet_energy(0.2);
    let e_dw_mid = wet_energy(0.5);
    let e_dw_hi = wet_energy(0.95);
    assert!(e_dw_lo < e_dw_mid && e_dw_mid < e_dw_hi);

    // Dwell を上げると駆動段の歪み（高調波比）が増える
    let thd_proxy = |dwell: f64| {
        let mut d = r.create("spring", 256).unwrap();
        settle(&mut *d, &[(0, dwell), (1, 1.0), (2, 0.9)]);
        let f0 = 400.0;
        let n = FS; // 1 秒
        let mut x = vec![0.0; n];
        for (i, s) in x.iter_mut().enumerate() {
            *s = 0.5 * (2.0 * std::f64::consts::PI * f0 * i as f64 / FS as f64).sin();
        }
        let mut y = vec![0.0; n];
        for (xi, yi) in x.chunks(256).zip(y.chunks_mut(256)) {
            d.process(xi, yi);
        }
        // 後半 0.5 秒（定常状態）の 400Hz と 800Hz+1200Hz の比
        let tail = &y[FS / 2..];
        let goertzel = |freq: f64| -> f64 {
            let w = 2.0 * std::f64::consts::PI * freq / FS as f64;
            let (mut s_re, mut s_im) = (0.0, 0.0);
            for (k, &v) in tail.iter().enumerate() {
                let a = w * k as f64;
                s_re += v * a.cos();
                s_im -= v * a.sin();
            }
            (s_re * s_re + s_im * s_im).sqrt()
        };
        let f1 = goertzel(400.0);
        let f2 = goertzel(800.0);
        let f3 = goertzel(1200.0);
        (f2 + f3) / f1
    };
    let dist_lo = thd_proxy(0.2);
    let dist_hi = thd_proxy(1.0);
    eprintln!(
        "spring driver harmonics ratio: dwell=0.2 -> {dist_lo:.4}, dwell=1.0 -> {dist_hi:.4}"
    );
    assert!(
        dist_hi > dist_lo * 5.0 && dist_hi > 0.05,
        "Dwell 最大で駆動段の歪みが増えるはず（{dist_lo:.4} → {dist_hi:.4}）"
    );

    // Tone を上げると高域の割合が増える
    let hf_ratio = |tone: f64| {
        let mut d = r.create("spring", 256).unwrap();
        settle(&mut *d, &[(0, 0.5), (1, 1.0), (2, tone)]);
        let y = impulse_response(&mut *d, 1.0);
        let hi = bandpass_zero_phase(&y, 1800.0, 6000.0);
        let lo = bandpass_zero_phase(&y, 150.0, 600.0);
        energy(&hi) / energy(&lo)
    };
    let r_dark = hf_ratio(0.1);
    let r_bright = hf_ratio(0.9);
    eprintln!("spring tone hf/lf ratio: tone=0.1 -> {r_dark:.4}, tone=0.9 -> {r_bright:.4}");
    assert!(
        r_bright > r_dark * 4.0,
        "Tone を上げると高域が増えるはず（{r_dark:.4} → {r_bright:.4}）"
    );

    // 無音に戻ること（最大 Dwell でも発散せず減衰する）
    let mut d = r.create("spring", 256).unwrap();
    settle(&mut *d, &[(0, 1.0), (1, 1.0), (2, 1.0)]);
    let y = impulse_response(&mut *d, 10.0);
    assert!(y.iter().all(|v| v.is_finite() && v.abs() < 2.0));
    let tail_e = energy(&y[9 * FS..]);
    let head_e = energy(&y[..FS]);
    eprintln!("spring decay 10s: head={head_e:e}, tail(9-10s)={tail_e:e}");
    assert!(tail_e < 1e-6 && tail_e < head_e * 1e-6);
}
#[test]
fn dm2_echoes_at_clock_delay_and_decays() {
    let r = res();
    let mut d = r.create("dm2", 256).unwrap();
    // repeat_rate = 0.5 -> (0.300 - 0.140) = 160ms, echo = 1.0, intensity = 0.45
    settle(&mut *d, &[(0, 0.5), (1, 1.0), (2, 0.45)]);
    let y = impulse_response(&mut *d, 0.6);
    assert!(y.iter().all(|v| v.is_finite()));
    let peak_at = |from: usize, to: usize| {
        (from..to)
            .max_by(|a, b| y[*a].abs().total_cmp(&y[*b].abs()))
            .unwrap()
    };
    let expected = (0.160 * FS as f64) as usize;
    let t1 = peak_at(expected - 400, expected + 400);
    let t2 = peak_at(expected * 2 - 600, expected * 2 + 600);
    assert!(
        (t1 as i64 - expected as i64).abs() <= 100,
        "1 回目は約 160ms（{t1}, expected {expected}）"
    );
    assert!(
        (t2 as i64 - 2 * expected as i64).abs() <= 200,
        "2 回目は約 320ms（{t2}）"
    );
    assert!(y[t2].abs() < y[t1].abs() * 0.85, "2 回目は減衰する");

    // echo = 0.0 は原音だけ（残響が出ず、intensity を上げても出力がまったく変わらない）
    let mut d0 = r.create("dm2", 256).unwrap();
    settle(&mut *d0, &[(0, 0.5), (1, 0.0), (2, 0.0)]);
    let y0 = impulse_response(&mut *d0, 0.4);
    let mut d0_fb = r.create("dm2", 256).unwrap();
    settle(&mut *d0_fb, &[(0, 0.5), (1, 0.0), (2, 0.8)]);
    let y0_fb = impulse_response(&mut *d0_fb, 0.4);
    let diff: f64 = y0.iter().zip(&y0_fb).map(|(a, b)| (a - b).powi(2)).sum();
    assert!(
        diff < 1e-24,
        "ECHO 0 でエコーや帰還が漏れない（diff={diff}）"
    );
    // 原音には結合コンデンサ（1µ と 47k で 47ms）のゆっくりした尾が残るので、隣り合う標本の差で比べる
    let rough = |y: &[f64]| -> f64 { y.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum() };
    let echo_range = expected - 400..expected + 400;
    assert!(
        rough(&y0[echo_range.clone()]) < rough(&y[echo_range]) * 1e-6,
        "ECHO 0 で 160ms のエコーが出ない"
    );
}
