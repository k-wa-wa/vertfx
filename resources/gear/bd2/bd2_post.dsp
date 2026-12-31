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
RTONE = 10e3;  // TONE ポット（B10K）
RVOL = 100e3;  // LEVEL ポット（A100K）
VB = 4.0;      // バイアス電圧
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
//   Zg = 1/(s C21) + 1/Y,  Y は Q3 のジャイレータ（約 25H の模擬インダクタ）を C21 の側から見たアドミタンス
// Q3 は小信号モデル（rpi と電流増幅率）で解く。理想のエミッタフォロワ（利得 1）とすると山が 6dB ほど高くなる。
//   ベース: s C22 (vn - vb) = vb / R26 + (vb - ve) / rpi
//   エミッタ: (Q3_BF + 1) (vb - ve) / rpi + (vn - ve) / R25 = ve / R27
// から Y = (y0 + y1 s) / (p + s C22) となり、
// H = 1 + s R24 C21 (y0 + y1 s) / ((1 + s tau20) (y0 + (y1 + C21 p) s + C21 C22 s^2))
// C22 は参照した回路図では 5n6 だが、56n とする（resources/gear/bd2/model.md の「回路図との相違」）。
R24 = 6.8e3; C20 = 2.2e-9; C21 = 56e-9; C22 = 56e-9; R25 = 1.2e3; R26 = 470e3; R27 = 10e3;
tau20 = R24 * C20;
Q3_BF = 300.0; // 電流増幅率（仮定。100〜600 で山の高さは 1.2dB しか変わらない）
Q3_VBE = 0.62; // バイアス点のベース・エミッタ間電圧
q3Ie = (VB - Q3_VBE) / (R27 + R26 / (Q3_BF + 1.0));
gpi = q3Ie / ((Q3_BF + 1.0) * cm.VT); // 1 / rpi
gsum = (Q3_BF + 1.0) * gpi + 1.0 / R25 + 1.0 / R27;
qn = gpi / R25 / gsum;
qp = 1.0 / R26 + gpi * (1.0 / R25 + 1.0 / R27) / gsum;
qa = (Q3_BF + 1.0) * gpi / gsum;
y0 = ((1.0 - 1.0 / R25 / gsum) * qp - qa * qn) / R25;
y1 = C22 * (qp - qn + 1.0 / R27 / gsum / R25);
peakG = cm.bq(0.0, R24 * C21 * y0, R24 * C21 * y1, y0, y1 + C21 * qp, C21 * C22) : cm.lp1(tau20);
peakStage = _ <: _, peakG :> _;

// X1 の出力は電源 0〜8V の内側でしか振れない（4V 中心）。なめらかに頭打ちにする
RAIL = 3.6;
rail(x) = x / pow(1.0 + pow(abs(x / RAIL), 8.0), 0.125);

process = toneNet : peakStage : rail;
