#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

if [[ ! -f "assets/agent/aui_agent.dex" || ! -f "assets/agent/libaui_loader_arm64-v8a.so" ]]; then
  ./scripts/build-agent.sh
fi

cargo build -p inspector-app

APP_DIR="$ROOT_DIR/target/e2e/AndroidUIInspector.app"
rm -rf "$APP_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"
cp "$ROOT_DIR/target/debug/inspector-app" "$APP_DIR/Contents/MacOS/inspector-app"
chmod +x "$APP_DIR/Contents/MacOS/inspector-app"

if [[ -f "$ROOT_DIR/assets/icon/AppIcon.icns" ]]; then
  cp "$ROOT_DIR/assets/icon/AppIcon.icns" "$APP_DIR/Contents/Resources/AppIcon.icns"
fi

cp "$ROOT_DIR/assets/Info.plist" "$APP_DIR/Contents/Info.plist"

echo "Built $APP_DIR"
