#!/usr/bin/env bash
# Dockerfile が参照するビルド済み Faust イメージが GHCR から取得できるまで待機・確認する。
set -euo pipefail

DOCKERFILE="${1:-Dockerfile}"
REPO="${REPO:?REPO が未設定である}"
TARGET_SHA="${TARGET_SHA:?TARGET_SHA が未設定である}"

FAUST_IMAGE=$(sed -nE 's/^FROM (ghcr\.io\/[^ ]*-faust:[^ ]+) AS faust-builder$/\1/p' "$DOCKERFILE" | head -n 1)
if [ -z "$FAUST_IMAGE" ]; then
  echo "::error::${DOCKERFILE} から vertfx-faust イメージ参照を取得できない。"
  exit 1
fi

if docker manifest inspect "$FAUST_IMAGE" >/dev/null 2>&1; then
  echo "ビルド済み Faust イメージを確認した: ${FAUST_IMAGE}"
  exit 0
fi

echo "${FAUST_IMAGE} が未公開のため faust-image ワークフロー (${TARGET_SHA}) の完了を待つ..."
seen_run=false
completed=false
deadline=$((SECONDS + 600))
while [ "$SECONDS" -lt "$deadline" ]; do
  run_info=$(gh api "repos/${REPO}/actions/workflows/faust-image.yml/runs?head_sha=${TARGET_SHA}&per_page=10" \
    | jq -r '[.workflow_runs[]] | sort_by(.created_at, .id) | last // empty | "\(.status // "")\t\(.conclusion // "")"')
  if [ -n "$run_info" ]; then
    seen_run=true
    run_status="${run_info%%	*}"
    run_conclusion="${run_info#*	}"
    if [ "$run_status" = "completed" ]; then
      if [ "$run_conclusion" != "success" ]; then
        echo "::error::faust-image.yml が失敗したため中断する (conclusion=${run_conclusion})。"
        exit 1
      fi
      completed=true
      break
    fi
  elif [ "$seen_run" = "false" ] && [ "$SECONDS" -ge 90 ]; then
    echo "::error::${FAUST_IMAGE} が GHCR に存在せず、faust-image.yml の実行も見つからない。"
    exit 1
  fi
  sleep 5
done

if [ "$completed" != "true" ]; then
  echo "::error::faust-image.yml の完了待ちが 600 秒でタイムアウトしたため中断する。"
  exit 1
fi

if ! docker manifest inspect "$FAUST_IMAGE" >/dev/null 2>&1; then
  echo "::error::faust-image.yml 完了後も ${FAUST_IMAGE} を取得できない（GHCR の公開設定を確認すること）。"
  exit 1
fi

echo "ビルド済み Faust イメージを確認した: ${FAUST_IMAGE}"
