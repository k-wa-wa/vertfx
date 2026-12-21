#!/usr/bin/env python3
"""ケースの図面を、色付きの 3D ビューとしてブラウザーで見るための簡易サーバー。

nix develop .#cad -c ./scripts/view_enclosure.py

開発サーバー（scripts/dev.sh）と同じく、8787〜8797 の空きポートで LAN に公開する。
図面（*.scad）を直してページを読み込み直すと、形を作り直す。Ctrl+C で止まる。
"""

import concurrent.futures as cf
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

SRC = Path(__file__).resolve().parent.parent / "hardware" / "enclosure"
PORTS = range(8787, 8798)


def openscad(scad, out, *args):
    r = subprocess.run(
        ["openscad", "--backend=Manifold", *args, "-o", str(out), str(scad)],
        capture_output=True,
        text=True,
    )
    log = r.stdout + r.stderr
    if r.returncode or re.search("ERROR|WARNING", log):
        raise RuntimeError(f"{scad.name} {' '.join(args)}: {log.strip()}")


def read_stl(path):
    """バイナリ STL を、頂点の一覧と三角形の番号に直す。"""
    b = path.read_bytes()
    index, v, t = {}, [], []
    for i in range(struct.unpack_from("<I", b, 80)[0]):
        c = struct.unpack_from("<9f", b, 84 + i * 50 + 12)
        for k in (0, 3, 6):
            p = tuple(round(x, 2) for x in c[k : k + 3])
            if p not in index:
                index[p] = len(index)
                v += p
            t.append(index[p])
    return v, t


def build():
    """図面から、部品の形と色、札の位置をまとめた JSON を作る。"""
    scene = (SRC / "scene.scad").read_text()
    colors = dict(re.findall(r'^show\("(\w+)", "(#[0-9a-f]{6})"', scene, re.M))
    if len(colors) != len(re.findall(r"^show\(", scene, re.M)):
        raise RuntimeError("scene.scad に、名前と色を読み取れない show() がある")
    with tempfile.TemporaryDirectory() as d, cf.ThreadPoolExecutor(4) as ex:
        tmp = Path(d)

        def part(name):
            stl = tmp / f"{name}.stl"
            openscad(SRC / "scene.scad", stl, "--export-format", "binstl", "-D", f'part="{name}"')
            v, t = read_stl(stl)
            return name, {"color": colors[name], "v": v, "t": t}

        parts = dict(ex.map(part, colors))
        openscad(SRC / "viewer" / "labels.scad", tmp / "labels.echo")
        labels = {
            m[0]: [float(x) for x in m[1].split()]
            for m in re.findall(r'LABEL (\w+) ([^"]+)"', (tmp / "labels.echo").read_text())
        }
    size = labels.pop("size")
    return json.dumps({"size": size, "labels": labels, "parts": parts}, separators=(",", ":")).encode()


class Models:
    """図面が変わったときだけ作り直す。"""

    def __init__(self):
        self.lock = threading.Lock()
        self.stamp = None
        self.data = b""

    def get(self):
        with self.lock:
            stamp = {p: p.stat().st_mtime_ns for p in SRC.rglob("*.scad")}
            if stamp != self.stamp:
                print("図面から形を作っている…", flush=True)
                self.data = build()
                self.stamp = stamp
            return self.data


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        path = self.path.split("?")[0]
        code, kind = 200, "text/html; charset=utf-8"
        if path == "/":
            body = (SRC / "viewer" / "index.html").read_bytes()
        elif path == "/models.json":
            kind = "application/json"
            try:
                body = self.server.models.get()
            except Exception as e:  # 図面の書き間違いを、端末とページの両方に出す
                print(f"エラー: {e}", file=sys.stderr, flush=True)
                code, kind, body = 500, "text/plain; charset=utf-8", str(e).encode()
        else:
            code, body = 404, b""
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


class Server(ThreadingHTTPServer):
    allow_reuse_address = False  # 使用中のポートを重ねて掴まないようにする
    daemon_threads = True


def main():
    if not shutil.which("openscad"):
        sys.exit("openscad が無い。nix develop .#cad の中で実行する")
    models = Models()
    try:
        models.get()
    except RuntimeError as e:
        sys.exit(f"エラー: {e}")
    for port in PORTS:
        try:
            server = Server(("0.0.0.0", port), Handler)
            break
        except OSError:
            continue
    else:
        sys.exit("エラー: 8787〜8797 のポートがすべて使用中である")
    server.models = models
    host = os.environ.get("VERTFX_DEV_LAN_HOST", "192.168.5.252")
    print(f"http://{host}:{port}/ （この端末からは http://localhost:{port}/）", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
