// BOSS BD-2 Blues Driver の後段（トーン回路・LEVEL・ピークフィルタの出力段）。
// 歪みの後なので、オーバーサンプリングせず 48kHz で回す。
// 入力はゲイン段2の出力電圧、出力はボルト。部品番号は resources/gear/bd2/model.md を参照。
declare name "bd2_post";
declare author "vertfx";

import("stdfaust.lib");
cm = library("common.lib");

// ---------------------------------------------------------------- パラメータ
tone = hslider("tone", 0.5, 0, 1, 0.001) : cm.smooth(0.02);
level = hslider("level", 0.5, 0, 1, 0.001) : cm.smooth(0.02);
// トーン回路の C15（純正 18nF、Keeley Phat Mod で増やすコンデンサ）[nF]
toneCap = hslider("tone_cap_nf", 18, 10, 150, 0.1) : cm.smooth(0.05) : *(1e-9) : max(1e-9); // 起動直後の 0F を避ける

// ---------------------------------------------------------------- 定数
RTONE = 250e3; // TONE ポット（B250K と仮定）
RVOL = 100e3;  // LEVEL ポット（A100K と仮定）
RMIN = 1.0;    // ポットの端で抵抗が 0 にならないように

// ---------------------------------------------------------------- トーン回路＋LEVEL（WDF）
//  vin -[R20 5k6 || C13 5n6]- A
//  A -C24 5n6- GND
//  A -C15- P -Rt1- W -Rt2- Q -C16 18n- GND     （TONE ポット: P-W-Q）
//  W -Rv1- V -Rv2- GND                          （LEVEL ポット: W-V-GND）
//  V -C17 47n- X -R21 470k- GND(4V)             X: ピークフィルタ段の + 入力
toneNet(vin) = wd.buildtree(tree)
with {
  rt1 = max(RTONE * (1.0 - tone), RMIN);
  rt2 = max(RTONE * tone, RMIN);
  rv2 = max(RVOL * cm.ataper(level), RMIN);
  rv1 = max(RVOL - rv2, RMIN);

  vs(i) = wd.u_voltage(i, vin);
  r20(i) = wd.resistor(i, 5.6e3);
  c13(i) = wd.capacitor(i, 5.6e-9);
  c24(i) = wd.capacitor(i, 5.6e-9);
  c15(i) = wd.capacitor(i, toneCap);
  t1(i) = wd.resistor(i, rt1);
  t2(i) = wd.resistor(i, rt2);
  c16(i) = wd.capacitor(i, 18e-9);
  v1(i) = wd.resistor(i, rv1);
  v2(i) = wd.resistor(i, rv2);
  c17(i) = wd.capacitor(i, 47e-9);
  r21(i) = wd.resistor_Vout(i, 470e3);

  s1(i) = wd.series(i);
  s2(i) = wd.series(i);
  s3(i) = wd.series(i);
  s4(i) = wd.series(i);
  s5(i) = wd.series(i);
  s6(i) = wd.series(i);
  p1(i) = wd.parallel(i);
  p2(i) = wd.parallel(i);
  p3(i) = wd.parallel(i);
  p4(i) = wd.parallel(i);

  // Faust では "," が ":" より強く結びつくので、部分木はすべて括弧で囲む
  tree = vs : (s1 : (
    (p1 : (r20, c13)),
    (p2 : (c24, (s2 : (c15, (s3 : (t1, (p3 : (
      (s4 : (t2, c16)),
      (s5 : (v1, (p4 : (v2, (s6 : (c17, r21))))))
    ))))))))
  ));
};

// ---------------------------------------------------------------- ピークフィルタ段（X1）
// 非反転増幅: H = 1 + Zf / Zg
//   Zf = R24 6k8 || C20 2n2
//   Zg = 1/(s C21) + Z_G,  Z_G = R25 (1 + s C22 R26) / (1 + s C22 R25)（Q3 のジャイレータ。約 32H の模擬インダクタ）
// H = 1 + G,  G = s R24 C21 (1 + s tau25) / ((1 + s tau20)(1 + s (tau25 + C21 R25) + s^2 C21 R25 tau26))
// C22 は参照した回路図では 5n6 だが、56n とする（resources/gear/bd2/model.md の「回路図との相違」）。
// 56n なら共振は約 119Hz で、記事の周波数特性の「130Hz 付近のこぶ」と合う。5n6 だと約 378Hz になる
R24 = 6.8e3; C20 = 2.2e-9; C21 = 56e-9; C22 = 56e-9; R25 = 1.2e3; R26 = 470e3;
tau20 = R24 * C20;
tau25 = C22 * R25;
tau26 = C22 * R26;
peakG = cm.bq(0.0, R24 * C21, R24 * C21 * tau25, 1.0, tau25 + C21 * R25, C21 * R25 * tau26) : cm.lp1(tau20);
peakStage = _ <: _, peakG :> _;

// X1 の出力は電源 0〜8V の内側でしか振れない（4V 中心）。なめらかに頭打ちにする
RAIL = 3.6;
rail(x) = x / pow(1.0 + pow(abs(x / RAIL), 8.0), 0.125);

process = toneNet : peakStage : rail;
