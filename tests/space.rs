//! 空間系（リバーブ・ディレイ）の部品が、つまみどおりに鳴るかを確かめる。

use vertfx::dsp::nodes::{NodeDsp, Resources};

const FS: usize = 48000;

fn res() -> Resources {
    Resources {
        nams: vec![],
        irs: vec![],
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
