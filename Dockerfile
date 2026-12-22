# -----------------
# 1. Web UI ビルドステージ
# -----------------
FROM node:22-bookworm-slim AS web-builder

WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci

COPY web/index.html web/tsconfig.json web/vite.config.ts ./
COPY web/src ./src
COPY web/public ./public
COPY web/icons ./icons
COPY resources/gear /src/resources/gear
RUN npm run build

# -----------------
# 2. Faust コンパイラ取得ステージ（ビルド済みイメージ）
# -----------------
# docker/faust.Dockerfile の内容に対応した事前ビルド済みイメージを参照する。
# Faust の版やビルド方法を変えたときは docker/faust.Dockerfile を更新し、このタグも合わせる。
FROM ghcr.io/k-wa-wa/vertfx-faust:2.95.5-6a38a1370ecd AS faust-builder

# -----------------
# 3. Rust ビルドステージ
# -----------------
FROM rust:1-slim-bookworm AS rust-builder

RUN apt-get update && apt-get install -y --no-install-recommends \
        libasound2-dev \
        pkg-config \
    && rm -rf /var/lib/apt/lists/*

COPY --from=faust-builder /usr/local/bin/faust /usr/local/bin/faust
COPY --from=faust-builder /usr/local/share/faust /usr/local/share/faust

WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs rustfmt.toml ./
COPY src ./src
COPY crates ./crates
COPY dsp ./dsp
COPY resources/gear ./resources/gear
COPY --from=web-builder /src/web/dist ./web/dist

RUN cargo build --release --locked --bin vertfx

# -----------------
# 4. 実行ステージ
# -----------------
FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get upgrade -y \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        libasound2 \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 vertfx \
    && useradd --system --uid 10001 --gid vertfx --home-dir /nonexistent --no-create-home --shell /usr/sbin/nologin vertfx

COPY --from=rust-builder /src/target/release/vertfx /usr/local/bin/vertfx

# 同梱対象として確認済みの CC0 サンプル音源・キャビ IR と MIT の NAM モデルのみを配置する
RUN mkdir -p /usr/local/share/vertfx/samples /usr/local/share/vertfx/irs /usr/local/share/vertfx/nams/bundled
COPY resources/samples/README.md \
    resources/samples/riff1.wav \
    resources/samples/riff2.wav \
    resources/samples/riff3.wav \
    resources/samples/riff4.wav \
    /usr/local/share/vertfx/samples/
COPY resources/irs/README.md \
    resources/irs/01-greenback-sm57-a.wav \
    resources/irs/04-greenback-e606.wav \
    /usr/local/share/vertfx/irs/
COPY resources/nams/README.md /usr/local/share/vertfx/nams/
COPY resources/nams/bundled /usr/local/share/vertfx/nams/bundled/

ENV VERTFX_LISTEN=0.0.0.0:8787 \
    VERTFX_SAMPLES=/usr/local/share/vertfx/samples \
    VERTFX_IRS=/usr/local/share/vertfx/irs \
    VERTFX_BUNDLED_NAMS=/usr/local/share/vertfx/nams/bundled \
    VERTFX_NAMS=/usr/local/share/vertfx/nams \
    VERTFX_GRAPH=/tmp/graph.json

EXPOSE 8787
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/vertfx"]
CMD ["serve"]
