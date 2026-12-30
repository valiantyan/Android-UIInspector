#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

PROFILE="debug"
CARGO_FLAGS=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --release)
      PROFILE="release"
      CARGO_FLAGS+=(--release)
      shift
      ;;
    *)
      echo "error: unknown argument '$1' (usage: $0 [--release])" >&2
      exit 1
      ;;
  esac
done

if [[ ! -f "assets/agent/aui_agent.dex" || ! -f "assets/agent/libaui_loader_arm64-v8a.so" ]]; then
  ./scripts/build-agent.sh
fi

if [[ "$PROFILE" == "release" && "$(uname -s)" == "Darwin" ]]; then
  if xcrun -sdk macosx --find metal >/dev/null 2>&1; then
    CARGO_FLAGS+=(--no-default-features)
    echo "==> Metal compiler found; building release with precompiled shaders.metallib"
  else
    echo "warn: xcrun -sdk macosx metal not found (CommandLineTools only); falling back to runtime-shaders" >&2
  fi
fi

cargo build -p inspector-app ${CARGO_FLAGS[@]+"${CARGO_FLAGS[@]}"}

APP_DIR="$ROOT_DIR/target/e2e/AndroidUIInspector.app"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"
cp "$ROOT_DIR/target/$PROFILE/inspector-app" "$APP_DIR/Contents/MacOS/inspector-app"
chmod +x "$APP_DIR/Contents/MacOS/inspector-app"

if [[ -f "$ROOT_DIR/assets/icon/AppIcon.icns" ]]; then
  cp "$ROOT_DIR/assets/icon/AppIcon.icns" "$APP_DIR/Contents/Resources/AppIcon.icns"
fi

cp "$ROOT_DIR/assets/Info.plist" "$APP_DIR/Contents/Info.plist"

echo "Built $APP_DIR"
