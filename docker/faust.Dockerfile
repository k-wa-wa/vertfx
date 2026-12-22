# -----------------
# Faust コンパイラ最小ビルドイメージ
# -----------------
# Debian bookworm 既定の faust は古く Rust 2024 edition の `unsafe extern` に対応していないため、
# nix/package.nix と同系列の Faust を最小構成（LLVM 無効・faust 実行ファイルのみ）でビルドする。
FROM debian:bookworm-slim AS builder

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

FROM debian:bookworm-slim

LABEL org.opencontainers.image.source="https://github.com/k-wa-wa/vertfx"

RUN apt-get update \
    && apt-get upgrade -y \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /usr/local/bin/faust /usr/local/bin/faust
COPY --from=builder /usr/local/share/faust /usr/local/share/faust

ENTRYPOINT ["/usr/local/bin/faust"]
