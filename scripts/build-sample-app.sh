#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
SAMPLE_DIR="$ROOT_DIR/sample-app"
BUILD_DIR="$ROOT_DIR/target/sample-app"
DEBUG_APK="$BUILD_DIR/inspector-demo-debug.apk"
RELEASE_APK="$BUILD_DIR/inspector-demo-release.apk"
STAMP_FILE="$BUILD_DIR/sample-inputs.sha256"

IF_NEEDED=0
INSTALL=0
SERIAL="${ANDROID_SERIAL:-}"
while [[ $# -gt 0 ]]; do
  case "$1" in
    --if-needed)
      IF_NEEDED=1
      shift
      ;;
    --install)
      INSTALL=1
      shift
      ;;
    --serial)
      SERIAL="${2:-}"
      shift 2
      ;;
    *)
      echo "error: unknown argument '$1' (usage: $0 [--if-needed] [--install] [--serial <adb-serial>])" >&2
      exit 1
      ;;
  esac
done

compute_sample_hash() {
  python3 - "$ROOT_DIR" "$SAMPLE_DIR" "$DEBUG_APK" "$RELEASE_APK" <<'PY'
import hashlib
from pathlib import Path
import sys

root = Path(sys.argv[1])
sample_dir = Path(sys.argv[2])
debug_apk = Path(sys.argv[3])
release_apk = Path(sys.argv[4])

inputs = sorted(p for p in sample_dir.rglob("*") if p.is_file())
inputs.append(root / "scripts" / "build-sample-app.sh")
h = hashlib.sha256()
for p in inputs:
    h.update(p.relative_to(root).as_posix().encode("utf-8"))
    h.update(b"\0")
    h.update(p.read_bytes())
    h.update(b"\0")

outputs_ok = (
    debug_apk.is_file() and debug_apk.stat().st_size > 0
    and release_apk.is_file() and release_apk.stat().st_size > 0
)
print(f"{h.hexdigest()} {'OK' if outputs_ok else 'MISSING'}")
PY
}

install_apks() {
  local adb_args=()
  if [[ -n "$SERIAL" ]]; then
    adb_args=(-s "$SERIAL")
  fi
  echo "==> Installing sample-app debug & release APKs via adb ${adb_args[*]:-(default device)}"
  adb ${adb_args[@]+"${adb_args[@]}"} install -r -t "$DEBUG_APK"
  adb ${adb_args[@]+"${adb_args[@]}"} install -r "$RELEASE_APK"
}

read -r CURRENT_HASH OUTPUTS_STATE < <(compute_sample_hash)
if [[ "$IF_NEEDED" -eq 1 && "$OUTPUTS_STATE" == "OK" && -f "$STAMP_FILE" ]]; then
  if [[ "$(cat "$STAMP_FILE")" == "$CURRENT_HASH" ]]; then
    echo "[build-sample-app] up-to-date (${CURRENT_HASH:0:12}); skipping rebuild"
    if [[ "$INSTALL" -eq 1 ]]; then
      install_apks
    fi
    exit 0
  fi
fi

DEFAULT_SDK="$HOME/Library/Android/sdk"
if [[ ! -d "$DEFAULT_SDK" && -d "$HOME/Android/Sdk" ]]; then
  DEFAULT_SDK="$HOME/Android/Sdk"
fi
ANDROID_SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$DEFAULT_SDK}}"

if [[ -z "${JAVA_HOME:-}" && -d "/Applications/Android Studio.app/Contents/jbr/Contents/Home" ]]; then
  export JAVA_HOME="/Applications/Android Studio.app/Contents/jbr/Contents/Home"
  export PATH="$JAVA_HOME/bin:$PATH"
fi

JAVAC="${JAVAC:-$(command -v javac || true)}"
KEYTOOL="${KEYTOOL:-$(command -v keytool || true)}"
BUILD_TOOLS_DIR="$(ls -d "$ANDROID_SDK"/build-tools/* 2>/dev/null | sort -V | tail -n 1 || true)"
ANDROID_JAR="$ANDROID_SDK/platforms/android-35/android.jar"
if [[ ! -f "$ANDROID_JAR" ]]; then
  ANDROID_JAR="$(ls -d "$ANDROID_SDK"/platforms/android-*/android.jar 2>/dev/null | sort -V | tail -n 1 || true)"
fi

if [[ -z "$JAVAC" || -z "$KEYTOOL" || -z "$BUILD_TOOLS_DIR" || ! -f "$ANDROID_JAR" ]]; then
  echo "error: missing javac/keytool or Android SDK build-tools/platforms under $ANDROID_SDK" >&2
  exit 1
fi

AAPT2="$BUILD_TOOLS_DIR/aapt2"
D8="$BUILD_TOOLS_DIR/d8"
ZIPALIGN="$BUILD_TOOLS_DIR/zipalign"
APKSIGNER="$BUILD_TOOLS_DIR/apksigner"

rm -rf "$BUILD_DIR"
mkdir -p "$BUILD_DIR/compiled" "$BUILD_DIR/gen" "$BUILD_DIR/classes" "$BUILD_DIR/dex" "$BUILD_DIR/release"

echo "[1/4] Compiling & linking resources with aapt2 (debug + release)..."
"$AAPT2" compile --dir "$SAMPLE_DIR/res" -o "$BUILD_DIR/compiled/res.zip"
"$AAPT2" link \
  -I "$ANDROID_JAR" \
  --manifest "$SAMPLE_DIR/AndroidManifest.xml" \
  --java "$BUILD_DIR/gen" \
  -o "$BUILD_DIR/unaligned-debug.apk" \
  "$BUILD_DIR/compiled/res.zip"

sed \
  -e 's/android:debuggable="true"/android:debuggable="false"/' \
  -e 's/android:label="UI Inspector Demo"/android:label="UI Inspector Demo (Release)"/' \
  "$SAMPLE_DIR/AndroidManifest.xml" > "$BUILD_DIR/release/AndroidManifest.xml"

"$AAPT2" link \
  -I "$ANDROID_JAR" \
  --manifest "$BUILD_DIR/release/AndroidManifest.xml" \
  --rename-manifest-package com.example.inspectordemo.release \
  -o "$BUILD_DIR/unaligned-release.apk" \
  "$BUILD_DIR/compiled/res.zip"

echo "[2/4] Compiling Java sources & dexing..."
JAVA_FILES=()
while IFS= read -r -d '' f; do
  JAVA_FILES+=("$f")
done < <(find "$SAMPLE_DIR/src" "$BUILD_DIR/gen" -name '*.java' -print0)

"$JAVAC" --release 11 -cp "$ANDROID_JAR" -d "$BUILD_DIR/classes" "${JAVA_FILES[@]}"

CLASS_FILES=()
while IFS= read -r -d '' f; do
  CLASS_FILES+=("$f")
done < <(find "$BUILD_DIR/classes" -name '*.class' -print0)

"$D8" --min-api 26 --lib "$ANDROID_JAR" --output "$BUILD_DIR/dex" "${CLASS_FILES[@]}"

echo "[3/4] Packaging & aligning debug + release APKs..."
(
  cd "$BUILD_DIR/dex"
  zip -q -u "$BUILD_DIR/unaligned-debug.apk" classes.dex
  zip -q -u "$BUILD_DIR/unaligned-release.apk" classes.dex
)
"$ZIPALIGN" -f 4 "$BUILD_DIR/unaligned-debug.apk" "$DEBUG_APK"
"$ZIPALIGN" -f 4 "$BUILD_DIR/unaligned-release.apk" "$RELEASE_APK"

echo "[4/4] Signing debug & release APKs..."
KEYSTORE="$BUILD_DIR/debug.keystore"
"$KEYTOOL" -genkeypair -noprompt \
  -keystore "$KEYSTORE" \
  -storepass android \
  -keypass android \
  -alias androiddebugkey \
  -keyalg RSA \
  -keysize 2048 \
  -validity 10000 \
  -dname "CN=Android Debug,O=Android,C=US" >/dev/null 2>&1

for apk in "$DEBUG_APK" "$RELEASE_APK"; do
  "$APKSIGNER" sign \
    --ks "$KEYSTORE" \
    --ks-pass pass:android \
    --key-pass pass:android \
    --ks-key-alias androiddebugkey \
    "$apk"
done

printf '%s\n' "$CURRENT_HASH" > "$STAMP_FILE"
ls -lh "$DEBUG_APK" "$RELEASE_APK"

if [[ "$INSTALL" -eq 1 ]]; then
  install_apks
fi
