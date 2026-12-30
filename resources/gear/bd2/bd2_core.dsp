// BOSS BD-2 Blues Driver の歪み部（入力バッファ〜ゲイン段2）。
// 8倍オーバーサンプリング（384kHz）で回す前提である。
// 入力・出力の単位はボルト。部品番号と近似の説明は resources/gear/bd2/model.md にある。
declare name "bd2_core";
declare author "vertfx";

import("stdfaust.lib");
cm = library("common.lib");
ts = library("gen/tonestack_dk.lib");

// ---------------------------------------------------------------- パラメータ
// なめらか化のフィルタは 0 から立ち上がるため、0 で破綻する値には下限を付ける（起動時は Rust 側で空回しする）
// GAIN（2連 A250K、両ゲイン段の帰還抵抗）
gain = hslider("gain", 0.5, 0, 1, 0.001) : cm.smooth(0.02);
// クリップ用ダイオード (D1-D4) の飽和電流と放出係数。既定値は 1N4148 系（1SS133 の代用）
diodeIs = hslider("diode_is", 2.52e-9, 1e-20, 1e-4, 1e-20) : log : cm.smooth(0.02) : exp; // 桁をまたぐので対数でならす
diodeN = hslider("diode_n", 1.752, 1.0, 4.0, 0.001) : cm.smooth(0.02) : max(0.5);
// 差動対 JFET の IDSS [A] と |Vp| [V]。既定は純正の 2SK184-GR 相当
jIdss = hslider("jfet_idss", 4e-3, 0.1e-3, 10e-3, 1e-6) : cm.smooth(0.05) : max(1e-5);
jVp = hslider("jfet_vp", 0.8, 0.2, 3.0, 0.001) : cm.smooth(0.05) : max(0.1);

// ---------------------------------------------------------------- 定数
VB = 4.0;       // バイアス電圧（R32/R33 の分圧＋バッファ）
VSAT = 7.9;     // 出力段 PNP が飽和する手前の電圧（電源 8V）
Q_IS = 6.734e-15; // 2N5087 の飽和電流
Q_BF = 254.0;     // 2N5087 の電流増幅率

// ---------------------------------------------------------------- 入力バッファ
// R1 10k - C1 47n - R2 1M（4V へ）- J1 ソースフォロワ - C2 100n - R4 220k（4V へ）
R1 = 10e3; C1 = 47e-9; R2 = 1e6; C2 = 100e-9; R4 = 220e3;
FOLLOWER_GAIN = 0.95;
inputBuffer = cm.hp1(C1 * (R1 + R2)) : *(R2 / (R1 + R2) * FOLLOWER_GAIN) : cm.hp1(C2 * R4);

// ---------------------------------------------------------------- 差動対の末尾電流
// 共通ソースの電圧 4V + x を、2 * IDSS (1 - x/|Vp|)^2 = (4 + x) / Rtail から解く
tailCurrent(Rt, I0, P) = (VB + x) / Rt
with {
  qa = 2.0 * I0 / (P * P);
  qb = 4.0 * I0 / P + 1.0 / Rt;
  qc = 2.0 * I0 - VB / Rt;
  x = max(0.0, (qb - sqrt(max(qb * qb - 4.0 * qa * qc, 0.0))) / (2.0 * qa));
};

// ---------------------------------------------------------------- ディスクリートオペアンプのゲイン段
// J(+)/J(-) の差動対 → Rb で受ける → PNP の共通エミッタ → RL で出力。
// 帰還: 出力 -[rf || Cf]- (-入力) -[Rg + Cg]- GND。
// 帰還回路の直達項を b0 として、未知数 u（PNP の Veb）をニュートン法で毎サンプル解く。
// 入力 vpac は + 入力の交流分、出力は出力端子の絶対電圧。
dstage(Rb, RL, Rg, Cg, Cf, Rtail, rf) = (loop ~ (_, _, _)) : (!, !, !, _)
with {
  Iss = tailCurrent(Rtail, jIdss, jVp);
  bj = jIdss / (jVp * jVp);
  vmax = sqrt(Iss / bj);

  // beta(s) = v-/vout = N / D, N = (1 + s Rg Cg)(1 + s rf Cf), D = N + s Cg rf
  n0 = 1.0;
  n1 = Rg * Cg + rf * Cf;
  n2 = Rg * Cg * rf * Cf;
  d1 = n1 + Cg * rf;
  KK = cm.K * cm.K;
  A0 = n0 + d1 * cm.K + n2 * KK;
  b0 = (n0 + n1 * cm.K + n2 * KK) / A0;
  b1 = (2.0 * n0 - 2.0 * n2 * KK) / A0;
  b2 = (n0 - n1 * cm.K + n2 * KK) / A0;
  a1 = (2.0 * n0 - 2.0 * n2 * KK) / A0;
  a2 = (n0 - d1 * cm.K + n2 * KK) / A0;

  loop(z1p, z2p, up, vpac) = z1, z2, u, vo
  with {
    vp = VB + vpac;
    ic(x) = Q_IS * (exp(x / cm.VT) - 1.0);
    dic(x) = Q_IS * exp(x / cm.VT) / cm.VT;
    // なめらかな飽和（softplus）
    KS = 0.05;
    sp(y) = select2(y > 30.0, log(1.0 + exp(min(y, 30.0))), y);
    sg(y) = 1.0 / (1.0 + exp(0.0 - max(-30.0, min(30.0, y))));
    vout(x) = ic(x) * RL - KS * sp((ic(x) * RL - VSAT) / KS);
    dvout(x) = dic(x) * RL * (1.0 - sg((ic(x) * RL - VSAT) / KS));
    // JFET 差動対（2乗則）の電流差
    dI(vd) = bj * v * sqrt(max(2.0 * Iss / bj - v * v, 0.0))
    with { v = max(0.0 - vmax, min(vmax, vd)); };
    ddI(vd) = select2(abs(vd) < vmax, 0.0,
      bj * (2.0 * Iss / bj - 2.0 * vd * vd) / sqrt(max(2.0 * Iss / bj - vd * vd, 1e-12)));
    vdiff(x) = vp - (b0 * vout(x) + z1p);
    res(x) = Rb * ((Iss + dI(vdiff(x))) * 0.5 - ic(x) / Q_BF) - x;
    dres(x) = Rb * (ddI(vdiff(x)) * (0.0 - b0) * dvout(x) * 0.5 - dic(x) / Q_BF) - 1.0;
    step(x) = max(-0.3, min(0.95, x - max(-0.05, min(0.05, res(x) / dres(x)))));
    u = up : step : step : step : step;
    vo = vout(u);
    vm = b0 * vo + z1p;
    z1 = b1 * vo - a1 * vm + z2p;
    z2 = b2 * vo - a2 * vm;
  };
};

// ゲイン段1: J2/J3, Q1。R6 2k2, R7 2k2（次段の負荷 100k を並列）, R9 1k5, C5 150n, C4 47p, R8 22k, R5 4k7
rgain = 250e3 * cm.ataper(gain);
stage1 = dstage(2.2e3, 2.2e3 * 100e3 / (2.2e3 + 100e3), 1.5e3, 150e-9, 47e-12, 4.7e3, 22e3 + rgain);
// ゲイン段2: J4/J5, Q2。R16 2k2, R17 2k2（トーン回路の負荷 10k を並列）, R19 2k2, C12 1u, C11 100p, R18 33k, R15 4k7
stage2 = dstage(2.2e3, 2.2e3 * 10e3 / (2.2e3 + 10e3), 2.2e3, 1e-6, 100e-12, 4.7e3, 33e3 + rgain);

// 固定トーンスタック＋ダイオード (D1-D4, 各向き2本直列) → C9/R14 → ゲイン段2 の + 入力
clipper = ts.tonestack_clipper(diodeIs, 2.0 * diodeN * cm.VT) : (!, _);

process = inputBuffer : stage1 : clipper : stage2;
