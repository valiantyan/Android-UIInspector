#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> Checking shell scripts syntax"
bash -n scripts/build-agent.sh scripts/check.sh

REQUIRED_ASSETS=(
  "assets/agent/aui_agent.dex"
  "assets/agent/libaui_loader_arm64-v8a.so"
  "assets/agent/libaui_loader_armeabi-v7a.so"
  "assets/agent/libaui_loader_x86_64.so"
)

MISSING_ASSET=0
for asset in "${REQUIRED_ASSETS[@]}"; do
  if [[ ! -f "$asset" ]]; then
    MISSING_ASSET=1
    break
  fi
done

if [[ "$MISSING_ASSET" -eq 1 ]]; then
  echo "==> Agent probe assets missing; building via ./scripts/build-agent.sh"
  ./scripts/build-agent.sh
fi

echo "==> Checking rustfmt"
cargo fmt --all -- --check

echo "==> Checking clippy (-D warnings)"
cargo clippy --workspace --all-targets -- -D warnings

echo "==> Running workspace unit tests"
cargo test --workspace

echo "==> All checks passed"
