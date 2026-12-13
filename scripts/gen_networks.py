#!/usr/bin/env python3
"""BD-2 の固定回路網（ゲイン段1の後の固定トーンスタック＋ダイオードクリッパー）を
状態空間に落とし、Faust のライブラリ (dsp/gen/tonestack_dk.lib) を生成する。

回路（resources/gear/bd2/model.md の図の部品番号）:

    O ──C6──n6──R13── T          O: ゲイン段1の出力（電圧源として扱う）
    O ──R10── M ──C7── T          T: クリッパーの節点
              M ──C8── B          B: R12 と R11 の接続点
    T ──R12── B ──R11── GND
    T ──[D1 D2 / D3 D4]── GND     ダイオードは各向き2本直列（WDF のルートで解く）
    T ──C9── N9 ──R14── GND(4V)   N9: ゲイン段2の + 入力（交流分）

ブリッジ構造で直並列に分解できないため、wdmodels.lib の直並列アダプタでは組めない。
代わりに、ダイオードの1ポートから見た線形部分をコンデンサ電圧を状態とする状態空間にし、
双一次変換（台形則）で離散化する。ダイオードの電流 i_d に対する直達項が
そのポートの抵抗 R0 になり、残りが入射波 a になる（K 法 / DK 法と同じ考え方）。
ダイオードそのものは wdmodels.lib の u_diodeAntiparallel_omega（WDF のルート）で解く。

使い方:
    nix develop -c python3 scripts/gen_networks.py [--fs 384000] [--check]
"""

from __future__ import annotations

import argparse
import pathlib

import numpy as np
from scipy import signal

# 部品定数（analogisnotdead.com の BD-2 回路図より。resources/gear/bd2/model.md 参照）
R10 = 100e3
R11 = 15e3
R12 = 1e6
R13 = 330e3
R14 = 1e6
C6 = 220e-12
C7 = 100e-9
C8 = 47e-9
C9 = 2.2e-9

NODES = ["M", "T", "B", "n6", "N9"]
# (節点p, 節点q, 抵抗値)。"O" は入力電圧源、"G" は交流的な接地
RESISTORS = [
    ("O", "M", R10),
    ("n6", "T", R13),
    ("T", "B", R12),
    ("B", "G", R11),
    ("N9", "G", R14),
]
# (節点p, 節点q, 容量)。状態は v_p - v_q
CAPACITORS = [
    ("O", "n6", C6),
    ("M", "T", C7),
    ("M", "B", C8),
    ("T", "N9", C9),
]
INPUTS = ["vo", "id"]  # vo: 節点 O の電圧, id: T からダイオードへ流れ出る電流
OUTPUTS = ["T", "N9"]


def continuous_state_space():
    """コンデンサ電圧を状態とする連続時間の状態空間 (A, B, C, D) を返す。"""
    n = len(NODES)
    m = len(CAPACITORS)
    idx = {name: i for i, name in enumerate(NODES)}
    # 未知数 y = [節点電圧 (n), コンデンサ電流 (m)]
    M = np.zeros((n + m, n + m))
    Px = np.zeros((n + m, m))  # 状態 x に掛かる係数
    Pu = np.zeros((n + m, len(INPUTS)))  # 入力 u に掛かる係数

    def stamp_g(p, q, g):
        # KCL: 節点から流れ出る電流の和 = 0
        for a, b in ((p, q), (q, p)):
            if a in idx:
                M[idx[a], idx[a]] += g
                if b in idx:
                    M[idx[a], idx[b]] -= g
                elif b == "O":
                    Pu[idx[a], 0] += g  # 右辺へ移す: g*vo
                # b == "G" は 0V

    for p, q, r in RESISTORS:
        stamp_g(p, q, 1.0 / r)

    for j, (p, q, _c) in enumerate(CAPACITORS):
        col = n + j
        # コンデンサ電流 i_j は p から q へ流れる
        if p in idx:
            M[idx[p], col] += 1.0
        if q in idx:
            M[idx[q], col] -= 1.0
        # 拘束: v_p - v_q = x_j
        row = n + j
        if p in idx:
            M[row, idx[p]] += 1.0
        elif p == "O":
            Pu[row, 0] -= 1.0  # vo - v_q = x  ->  -v_q = x - vo
        if q in idx:
            M[row, idx[q]] -= 1.0
        elif q == "O":
            Pu[row, 0] += 1.0
        Px[row, j] = 1.0

    # ダイオード電流: T から流れ出る -> KCL の左辺に +id、右辺へ移して -id
    Pu[idx["T"], 1] -= 1.0

    Minv = np.linalg.inv(M)
    Yx = Minv @ Px
    Yu = Minv @ Pu
    cinv = np.diag([1.0 / c for (_p, _q, c) in CAPACITORS])
    A = cinv @ Yx[n:, :]
    B = cinv @ Yu[n:, :]
    C = np.array([Yx[idx[o], :] for o in OUTPUTS])
    D = np.array([Yu[idx[o], :] for o in OUTPUTS])
    return A, B, C, D


def check_response(A, B, C, D, Ad, Bd, Cd, Dd, fs):
    """id = 0 のときの vo -> vT の応答を、連続系と離散系で比べて表示する。"""
    print("f[Hz]   |H_T| analog [dB]   discrete [dB]   |H_N9| analog [dB]")
    for f in (20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000):
        s = 2j * np.pi * f
        Hc = C @ np.linalg.solve(s * np.eye(A.shape[0]) - A, B) + D
        z = np.exp(1j * 2 * np.pi * f / fs)
        Hd = Cd @ np.linalg.solve(z * np.eye(Ad.shape[0]) - Ad, Bd) + Dd
        print(
            f"{f:6d}  {20*np.log10(abs(Hc[0,0])):10.2f}  {20*np.log10(abs(Hd[0,0])):14.2f}"
            f"  {20*np.log10(abs(Hc[1,0])):14.2f}"
        )
    # ダイオード端子から見た線形部の直流でのテブナン抵抗（参考）
    Z0 = -(C @ np.linalg.solve(-A, B) + D)[0, 1]
    print(f"Thevenin R at DC (from diode port): {Z0:.1f} ohm")


def fmt(x: float) -> str:
    return repr(float(x))


def emit_faust(Ad, Bd, Cd, Dd, fs) -> str:
    m = Ad.shape[0]
    R0 = -Dd[0, 1]
    assert R0 > 0, f"port resistance must be positive: {R0}"
    xs = [f"x{j}" for j in range(m)]

    def lin(row_x, cu=None, terms=()):
        parts = [f"({fmt(c)})*{v}" for c, v in zip(row_x, xs) if c != 0.0]
        parts += [f"({fmt(c)})*{v}" for c, v in terms if c != 0.0]
        return " + ".join(parts) if parts else "0"

    lines = []
    lines.append("// このファイルは scripts/gen_networks.py が生成する。手で編集しない。")
    lines.append(f"// 離散化のサンプリング周波数: {fs:.0f} Hz（このレート以外で動かすと特性がずれる）")
    lines.append("declare name \"bd2 tonestack + clipper (generated)\";")
    lines.append("wd = library(\"wdmodels.lib\");")
    lines.append("si = library(\"signals.lib\");")
    lines.append("")
    lines.append(f"ts_fs = {fmt(fs)};")
    lines.append(f"ts_R0 = {fmt(R0)};")
    lines.append("")
    lines.append("// 入力: vo（ゲイン段1の出力電圧）。出力: (vT, vN9)")
    lines.append("// Is: ダイオードの飽和電流、Vtd: 直列2本分の n*Vt の合計")
    lines.append(f"tonestack_clipper(Is, Vtd) = loop ~ si.bus({m}) : ({', '.join(['!'] * m)}, _, _)")
    lines.append("with {")
    lines.append(f"  loop({', '.join(xs)}, vo) = {', '.join(f'nx{j}' for j in range(m))}, vT, vN9")
    lines.append("  with {")
    lines.append(f"    a = {lin(Cd[0], terms=[(Dd[0,0], 'vo')])};")
    lines.append("    b = wd.u_diodeAntiparallel_omega(0, Is, Vtd, 1, 1)(ts_R0, a);")
    lines.append("    vT = (a + b) * 0.5;")
    lines.append("    id = (a - b) / (2.0 * ts_R0);")
    lines.append(f"    vN9 = {lin(Cd[1], terms=[(Dd[1,0], 'vo'), (Dd[1,1], 'id')])};")
    for j in range(m):
        lines.append(f"    nx{j} = {lin(Ad[j], terms=[(Bd[j,0], 'vo'), (Bd[j,1], 'id')])};")
    lines.append("  };")
    lines.append("};")
    lines.append("")
    return "\n".join(lines)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--fs", type=float, default=384000.0)
    ap.add_argument("--check", action="store_true")
    ap.add_argument(
        "--out",
        default=str(pathlib.Path(__file__).resolve().parent.parent / "dsp" / "gen" / "tonestack_dk.lib"),
    )
    args = ap.parse_args()

    A, B, C, D = continuous_state_space()
    Ad, Bd, Cd, Dd, _dt = signal.cont2discrete((A, B, C, D), 1.0 / args.fs, method="bilinear")
    if args.check:
        check_response(A, B, C, D, Ad, Bd, Cd, Dd, args.fs)
        print(f"R0 (port resistance at fs) = {-Dd[0,1]:.3f} ohm")
        print("eig(Ad) =", np.linalg.eigvals(Ad))
    out = pathlib.Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(emit_faust(Ad, Bd, Cd, Dd, args.fs))
    print(f"wrote {out}")


if __name__ == "__main__":
    main()
