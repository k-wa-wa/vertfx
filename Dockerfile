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
# 2. Faust コンパイラビルドステージ
# -----------------
# Debian bookworm 既定の faust は古く Rust 2024 edition の `unsafe extern` に対応していないため、
# nix/package.nix と同系列の Faust を最小構成（LLVM 無効・faust 実行ファイルのみ）でビルドする。
FROM debian:bookworm-slim AS faust-builder

ARG FAUST_VERSION=2.95.5
ARG FAUST_SHA256=0ae56172af8b44199b7cecf4ac96fc613a6ead69b8e244bd524464e5e4a1b98e
RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential \
        ca-certificates \
        cmake \
        curl \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /tmp/faust
RUN curl -sSfL "https://github.com/grame-cncm/faust/releases/download/${FAUST_VERSION}/faust-${FAUST_VERSION}.tar.gz" -o /tmp/faust.tar.gz \
    && echo "${FAUST_SHA256}  /tmp/faust.tar.gz" | sha256sum -c - \
    && tar -xzf /tmp/faust.tar.gz --strip-components=1 \
    && rm -f /tmp/faust.tar.gz \
    && cmake -S build -B build/faustdir \
        -C build/backends/regular.cmake \
        -DINCLUDE_EXECUTABLE=ON \
        -DINCLUDE_STATIC=OFF \
        -DINCLUDE_DYNAMIC=OFF \
        -DINCLUDE_OSC=OFF \
        -DINCLUDE_HTTP=OFF \
        -DINCLUDE_ITP=OFF \
        -DINCLUDE_EMCC=OFF \
        -DINCLUDE_WASM_GLUE=OFF \
        -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_INSTALL_PREFIX=/usr/local \
    && cmake --build build/faustdir -j"$(nproc)" \
    && cmake --install build/faustdir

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

# 同梱対象として確認済みの CC0 サンプル音源とキャビ IR のみを配置する（NAM モデルはライセンス上同梱しない）
RUN mkdir -p /usr/local/share/vertfx/samples /usr/local/share/vertfx/irs /usr/local/share/vertfx/nams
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

ENV VERTFX_LISTEN=0.0.0.0:8787 \
    VERTFX_SAMPLES=/usr/local/share/vertfx/samples \
    VERTFX_IRS=/usr/local/share/vertfx/irs \
    VERTFX_NAMS=/usr/local/share/vertfx/nams \
    VERTFX_GRAPH=/tmp/graph.json

EXPOSE 8787
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/vertfx"]
CMD ["serve"]
