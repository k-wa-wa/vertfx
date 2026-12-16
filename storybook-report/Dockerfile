# -----------------
# 1. Storybook ビルド・全画面撮影・単体ギャラリー生成ステージ
# -----------------
FROM node:22-bookworm-slim AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates \
        fonts-noto-cjk \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /src

COPY tools/storybook-gallery/package.json tools/storybook-gallery/package-lock.json ./tools/storybook-gallery/
RUN npm --prefix tools/storybook-gallery ci \
    && npx --prefix tools/storybook-gallery playwright install --with-deps chromium

COPY web/package.json web/package-lock.json ./web/
RUN npm --prefix web ci

COPY web/index.html web/tsconfig.json web/vite.config.ts ./web/
COPY web/src ./web/src
COPY web/public ./web/public
COPY web/.storybook ./web/.storybook
COPY resources/gear ./resources/gear
COPY tools/storybook-gallery ./tools/storybook-gallery
COPY scripts/storybook-gallery.sh ./scripts/storybook-gallery.sh

RUN npm --prefix web run build-storybook \
    && ./scripts/storybook-gallery.sh single \
        --storybook-dir /src/web/storybook-static \
        --out-dir /out/gallery \
        --storybook-url /storybook/

# -----------------
# 2. 静的配信ステージ
# -----------------
FROM nginx/nginx-unprivileged:1.31.10-alpine-slim

LABEL org.opencontainers.image.source="https://github.com/k-wa-wa/vertfx"

COPY storybook-report/nginx.conf /etc/nginx/nginx.conf
COPY --from=builder /src/web/storybook-static/ /usr/share/nginx/html/storybook/
COPY --from=builder /out/gallery/ /usr/share/nginx/html/gallery/

EXPOSE 8080
