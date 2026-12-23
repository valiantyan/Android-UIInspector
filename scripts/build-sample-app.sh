#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
SAMPLE_DIR="$ROOT_DIR/sample-app"
BUILD_DIR="$ROOT_DIR/target/sample-app"
OUT_APK="$BUILD_DIR/inspector-demo-debug.apk"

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
mkdir -p "$BUILD_DIR/compiled" "$BUILD_DIR/gen" "$BUILD_DIR/classes" "$BUILD_DIR/dex"

echo "[1/4] Compiling & linking resources with aapt2..."
"$AAPT2" compile --dir "$SAMPLE_DIR/res" -o "$BUILD_DIR/compiled/res.zip"
"$AAPT2" link \
  -I "$ANDROID_JAR" \
  --manifest "$SAMPLE_DIR/AndroidManifest.xml" \
  --java "$BUILD_DIR/gen" \
  -o "$BUILD_DIR/unaligned.apk" \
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

echo "[3/4] Packaging & aligning APK..."
(
  cd "$BUILD_DIR/dex"
  zip -q -u "$BUILD_DIR/unaligned.apk" classes.dex
)
"$ZIPALIGN" -f 4 "$BUILD_DIR/unaligned.apk" "$OUT_APK"

echo "[4/4] Signing debug APK..."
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

"$APKSIGNER" sign \
  --ks "$KEYSTORE" \
  --ks-pass pass:android \
  --key-pass pass:android \
  --ks-key-alias androiddebugkey \
  "$OUT_APK"

ls -lh "$OUT_APK"
