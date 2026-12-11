// 簡易キャビネットフィルタ（48kHz）。
// 歪みの生音をスマホのスピーカーで聴くと耳障りなので、12 インチ1発のキャビの大まかな形を
// 双2次フィルタで作る。物理モデルではない（将来は IR 畳み込みに置き換える）。
declare name "cab";
declare author "vertfx";

import("stdfaust.lib");

process = fi.highpass(2, 85)
  : fi.peak_eq(3.0, 110, 70)     // 低域の箱鳴り
  : fi.peak_eq(-4.0, 650, 500)   // 中低域のくぼみ
  : fi.peak_eq(4.0, 2300, 1400)  // コーンの張り出し
  : fi.lowpass(4, 5200);          // スピーカーの高域落ち
