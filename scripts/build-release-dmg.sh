#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="$(grep -m1 '^version = "' Cargo.toml | sed 's/version = "\(.*\)"/\1/')"
DIST_DIR="$ROOT_DIR/target/release-dist"
STAGE_DIR="$DIST_DIR/dmg-stage"
APP_NAME="Android UI Inspector.app"
APP_DIR="$DIST_DIR/$APP_NAME"
DMG_NAME="Android-UI-Inspector-${VERSION}-macos-arm64.dmg"
DMG_PATH="$DIST_DIR/$DMG_NAME"

./scripts/build-agent.sh
cargo build --release -p inspector-app

rm -rf "$DIST_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources" "$STAGE_DIR"

cp "$ROOT_DIR/target/release/inspector-app" "$APP_DIR/Contents/MacOS/inspector-app"
chmod +x "$APP_DIR/Contents/MacOS/inspector-app"

if [[ -f "$ROOT_DIR/assets/icon/AppIcon.icns" ]]; then
  cp "$ROOT_DIR/assets/icon/AppIcon.icns" "$APP_DIR/Contents/Resources/AppIcon.icns"
fi

cat > "$APP_DIR/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>zh_CN</string>
  <key>CFBundleExecutable</key>
  <string>inspector-app</string>
  <key>CFBundleIconFile</key>
  <string>AppIcon</string>
  <key>CFBundleIdentifier</key>
  <string>dev.aui.inspector</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>Android UI Inspector</string>
  <key>CFBundleDisplayName</key>
  <string>Android UI Inspector</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
PLIST

# Ad-hoc sign so Apple Silicon executes the bundle cleanly
codesign --force --deep --sign - "$APP_DIR"
codesign --verify --verbose=2 "$APP_DIR"

cp -R "$APP_DIR" "$STAGE_DIR/$APP_NAME"
ln -s /Applications "$STAGE_DIR/Applications"

hdiutil create \
  -volname "Android UI Inspector" \
  -srcfolder "$STAGE_DIR" \
  -ov \
  -format UDZO \
  "$DMG_PATH"

rm -rf "$STAGE_DIR"

(
  cd "$DIST_DIR"
  shasum -a 256 "$DMG_NAME" > SHA256SUMS
)

echo "Built release DMG: $DMG_PATH"
cat "$DIST_DIR/SHA256SUMS"
