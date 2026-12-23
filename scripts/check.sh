#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> Checking shell scripts syntax"
bash -n scripts/build-agent.sh scripts/build-desktop-app.sh scripts/build-release-dmg.sh scripts/build-sample-app.sh scripts/check.sh

REQUIRED_ASSETS=(
  "assets/agent/aui_agent.dex"
  "assets/agent/libaui_loader_arm64-v8a.so"
  "assets/agent/libaui_loader_armeabi-v7a.so"
  "assets/agent/libaui_loader_x86_64.so"
)

NEEDS_BUILD=0
for asset in "${REQUIRED_ASSETS[@]}"; do
  if [[ ! -f "$asset" ]]; then
    NEEDS_BUILD=1
    break
  fi
done

if [[ "$NEEDS_BUILD" -eq 0 ]]; then
  if [[ -n "$(find agent-android/src -type f -name '*.java' -newer assets/agent/aui_agent.dex -print -quit)" ]]; then
    echo "==> Java agent sources newer than aui_agent.dex; rebuilding..."
    NEEDS_BUILD=1
  elif [[ agent-native/jvmti_loader.c -nt assets/agent/libaui_loader_arm64-v8a.so \
       || agent-native/jvmti_loader.c -nt assets/agent/libaui_loader_armeabi-v7a.so \
       || agent-native/jvmti_loader.c -nt assets/agent/libaui_loader_x86_64.so ]]; then
    echo "==> Native loader source newer than .so assets; rebuilding..."
    NEEDS_BUILD=1
  fi
fi

if [[ "$NEEDS_BUILD" -eq 1 ]]; then
  echo "==> Building agent probe assets via ./scripts/build-agent.sh"
  ./scripts/build-agent.sh
fi

echo "==> Checking rustfmt"
cargo fmt --all -- --check

echo "==> Checking clippy (-D warnings)"
cargo clippy --workspace --all-targets -- -D warnings

echo "==> Running workspace unit tests"
cargo test --workspace

echo "==> All checks passed"
