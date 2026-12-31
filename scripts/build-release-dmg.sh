#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="$(grep -m1 '^version = "' Cargo.toml | sed 's/version = "\(.*\)"/\1/')"
PLIST_VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$ROOT_DIR/assets/Info.plist")"
if [[ "$PLIST_VERSION" != "$VERSION" ]]; then
  echo "Version mismatch: Cargo.toml ($VERSION) != assets/Info.plist ($PLIST_VERSION)" >&2
  exit 1
fi
DIST_DIR="$ROOT_DIR/target/release-dist"
STAGE_DIR="$DIST_DIR/dmg-stage"
APP_NAME="Android UI Inspector.app"
APP_DIR="$DIST_DIR/$APP_NAME"
DMG_NAME="Android-UI-Inspector-${VERSION}-macos-arm64.dmg"
DMG_PATH="$DIST_DIR/$DMG_NAME"

./scripts/build-agent.sh --if-needed
CARGO_RELEASE_FLAGS=(--release -p inspector-app)
if [[ "${CI:-}" == "true" ]]; then
  CARGO_RELEASE_FLAGS+=(--locked)
fi
if [[ "$(uname -s)" == "Darwin" ]]; then
  if xcrun -sdk macosx --find metal >/dev/null 2>&1; then
    CARGO_RELEASE_FLAGS+=(--no-default-features)
    echo "==> Metal compiler found; precompiling shaders.metallib for release DMG"
  else
    echo "warn: xcrun -sdk macosx metal not found; release DMG will fall back to runtime-shaders" >&2
  fi
fi
cargo build "${CARGO_RELEASE_FLAGS[@]}"

rm -rf "$DIST_DIR"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources" "$STAGE_DIR"

cp "$ROOT_DIR/target/release/inspector-app" "$APP_DIR/Contents/MacOS/inspector-app"
chmod +x "$APP_DIR/Contents/MacOS/inspector-app"

ARCHS="$(lipo -archs "$APP_DIR/Contents/MacOS/inspector-app")"
if [[ " ${ARCHS} " != *" arm64 "* ]]; then
  echo "error: expected arm64 Mach-O slice, got '${ARCHS}'" >&2
  exit 1
fi

if [[ -f "$ROOT_DIR/assets/icon/AppIcon.icns" ]]; then
  cp "$ROOT_DIR/assets/icon/AppIcon.icns" "$APP_DIR/Contents/Resources/AppIcon.icns"
fi

cp "$ROOT_DIR/assets/Info.plist" "$APP_DIR/Contents/Info.plist"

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
  shasum -a 256 -c SHA256SUMS
)

echo "Built release DMG: $DMG_PATH"
cat "$DIST_DIR/SHA256SUMS"
