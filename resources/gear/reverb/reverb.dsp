// リバーブ（48kHz、モノラル入出力）。
// 残響は stdfaust の zita-rev1（Fons Adriaensen の Zita-Rev1 の移植。8 本の遅延線の FDN）で作る。
// モノラルの入力を左右の両方に入れ、左右の出力の平均を取る。
declare name "reverb";
declare author "vertfx";

import("stdfaust.lib");

// 中域の残響時間 [s]。なめらか化は 0 から始まるので、下限で止める（0 だと係数が 0 で割られて NaN になり、残響に残り続ける）
decay = hslider("decay", 2.5, 0.3, 10, 0.01) : si.smoo : max(0.3);
// 明るさ 0〜1。高域の残響を短くし始める周波数を 1k〜20kHz の対数で動かす
tone = hslider("tone", 0.5, 0, 1, 0.001) : si.smoo;
// 原音と残響の混ぜ具合 0〜1
mix = hslider("mix", 0.25, 0, 1, 0.001) : si.smoo;

predelay_ms = 20;
lf_cross = 200;
// 低域は中域より少し長く残す
t60dc = decay * 1.2;
hf_damp = 1000 * pow(20, tone);

wet = _ <: re.zita_rev1_stereo(predelay_ms, lf_cross, hf_damp, t60dc, decay, 48000) :> *(0.5);

process = _ <: *(1 - mix), (wet : *(mix)) :> _;
