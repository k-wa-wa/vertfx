#!/usr/bin/env python3
"""LTspice の回路図（.asc）から、部品ごとの端子のつながり（ネットリスト）を読み起こす。

回路図のファイルには配線が座標でしか書かれていないので、線の端点・T 字の分岐・部品の端子の
座標を突き合わせて節点に分ける。名前の付いた節点（FLAG）はその名前を、他は N1, N2, … を使う。
端子がどの線にも触れていなければ「?浮」を付ける（読み違いか、描き損じ）。

使い方:
    python3 scripts/asc_netlist.py <回路図.asc>

対応する部品は PINS にあるもの（抵抗・コンデンサ・ダイオード・電圧源・NPN/PNP・5 ピンのオペアンプ）。
知らない部品が出たら、LTspice の部品の定義（.asy の PIN 行）を見て PINS に足す。
"""

import collections
import sys

# 部品の端子の位置（回転なしの座標、LTspice の .asy の PIN 行による）
PINS = {
    "res": [("1", 16, 16), ("2", 16, 96)],
    "cap": [("1", 16, 0), ("2", 16, 64)],
    "polcap": [("+", 16, 0), ("-", 16, 64)],
    "ind": [("1", 16, 16), ("2", 16, 96)],
    "diode": [("A", 16, 0), ("K", 16, 64)],
    "voltage": [("+", 0, 16), ("-", 0, 96)],
    "npn": [("C", 64, 0), ("B", 0, 48), ("E", 64, 96)],
    "pnp": [("C", 64, 96), ("B", 0, 48), ("E", 64, 0)],
    "opamp2": [("In+", -32, 80), ("In-", -32, 48), ("V+", 0, 32), ("V-", 0, 96), ("OUT", 32, 64)],
    "Opamps/LT1214": [("In+", -32, 80), ("In-", -32, 48), ("V+", 0, 32), ("V-", 0, 96), ("OUT", 32, 64)],
}


def rotate(r, x, y):
    """LTspice の向き（R0/R90/R180/R270、M は左右反転）を端子の座標に当てる"""
    if r.startswith("M"):
        x = -x
    for _ in range(int(r[1:]) // 90):
        x, y = -y, x
    return x, y


def main(path):
    text = open(path, encoding="latin-1").read().replace("\xb5", "u")
    wires, flags, syms = [], [], []
    for line in text.splitlines():
        p = line.split()
        if not p:
            continue
        if p[0] == "WIRE":
            wires.append(tuple(map(int, p[1:5])))
        elif p[0] == "FLAG":
            flags.append((int(p[1]), int(p[2]), p[3]))
        elif p[0] == "SYMBOL":
            syms.append({"t": p[1], "x": int(p[2]), "y": int(p[3]), "r": p[4], "n": "?", "v": ""})
        elif p[0] == "SYMATTR" and p[1] == "InstName":
            syms[-1]["n"] = p[2]
        elif p[0] == "SYMATTR" and p[1] == "Value":
            syms[-1]["v"] = " ".join(p[2:])

    unknown = sorted({s["t"] for s in syms if s["t"] not in PINS})
    if unknown:
        sys.exit(f"端子の位置を知らない部品がある: {unknown}（PINS に足す）")

    parent = {}

    def find(a):
        parent.setdefault(a, a)
        while parent[a] != a:
            parent[a] = parent[parent[a]]
            a = parent[a]
        return a

    def union(a, b):
        parent[find(a)] = find(b)

    def pins(s):
        for name, px, py in PINS[s["t"]]:
            dx, dy = rotate(s["r"], px, py)
            yield name, (s["x"] + dx, s["y"] + dy)

    for x1, y1, x2, y2 in wires:
        union((x1, y1), (x2, y2))
    points = {(x, y) for x, y, _ in flags}
    for s in syms:
        points |= {p for _, p in pins(s)}
    for x1, y1, x2, y2 in wires:
        points |= {(x1, y1), (x2, y2)}
    touched = set()
    for p in points:
        for x1, y1, x2, y2 in wires:
            on_v = x1 == x2 == p[0] and min(y1, y2) <= p[1] <= max(y1, y2)
            on_h = y1 == y2 == p[1] and min(x1, x2) <= p[0] <= max(x1, x2)
            if on_v or on_h:
                union(p, (x1, y1))
                touched.add(p)

    names = {}
    for x, y, n in flags:
        names.setdefault(find((x, y)), n)
    auto = collections.OrderedDict()

    def node(p):
        r = find(p)
        if r in names:
            return names[r]
        if r not in auto:
            auto[r] = f"N{len(auto) + 1}"
        return auto[r]

    # 部品の端子どうしが直接触れている（線なし）場合もつなぐ
    pin_points = [p for s in syms for _, p in pins(s)]
    for p in pin_points:
        for q in pin_points:
            if p == q:
                union(p, q)

    for s in syms:
        cols = []
        for name, p in pins(s):
            alone = p not in touched and sum(1 for q in pin_points if q == p) < 2 and p not in {(x, y) for x, y, _ in flags}
            cols.append(f"{name}={node(p)}{'?浮' if alone else ''}")
        print(f"{s['n']:6} {s['v']:24} " + "  ".join(cols))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
