// ディレイ（48kHz、モノラル）。
// 繰り返しの経路に 1 次のローパスを入れ、繰り返すたびに高域が落ちるようにする（アナログ風）。
// 時間をなめらかに動かすので、回すと音程が揺れる（テープ・BBD と同じふるまい）。
declare name "delay";
declare author "vertfx";

import("stdfaust.lib");

// 遅れ [ms]
time = hslider("time", 400, 20, 2000, 1) : si.smoo : max(20);
// 繰り返しの量 0〜0.95
feedback = hslider("feedback", 0.35, 0, 0.95, 0.001) : si.smoo;
// 繰り返しの明るさ 0〜1。ローパスを 1.5k〜12kHz の対数で動かす
tone = hslider("tone", 0.5, 0, 1, 0.001) : si.smoo;
// 原音と繰り返しの混ぜ具合 0〜1
mix = hslider("mix", 0.3, 0, 1, 0.001) : si.smoo;

// 最大 2 秒（48kHz）を入れられる 2 のべき
maxdel = 131072;
samples = time * ma.SR / 1000;
lp_fc = 1500 * pow(8, tone);

// y = delay(x + feedback · lowpass(y))
echo = (+ : de.fdelay(maxdel, samples)) ~ (fi.lowpass(1, lp_fc) : *(feedback));

process = _ <: *(1 - mix), (echo : *(mix)) :> _;
