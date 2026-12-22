#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="$ROOT_DIR/assets/agent"
BUILD_DIR="$ROOT_DIR/target/agent-build"

ANDROID_SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
if [[ -z "${JAVA_HOME:-}" && -d "/Applications/Android Studio.app/Contents/jbr/Contents/Home" ]]; then
  export JAVA_HOME="/Applications/Android Studio.app/Contents/jbr/Contents/Home"
  export PATH="$JAVA_HOME/bin:$PATH"
fi
JAVAC="${JAVAC:-$(command -v javac || true)}"
if [[ -z "$JAVAC" || ! -x "$JAVAC" ]]; then
  echo "error: javac not found (set JAVA_HOME/JAVAC or install Android Studio JBR)" >&2
  exit 1
fi

# Pick newest installed Android NDK, build-tools d8, and platform android.jar
NDK_DIR="${ANDROID_NDK_LATEST_HOME:-${ANDROID_NDK_HOME:-$(ls -d "$ANDROID_SDK"/ndk/* 2>/dev/null | sort -V | tail -n 1 || true)}}"
BUILD_TOOLS_DIR="$(ls -d "$ANDROID_SDK"/build-tools/* 2>/dev/null | sort -V | tail -n 1 || true)"
ANDROID_JAR="$ANDROID_SDK/platforms/android-35/android.jar"
if [[ ! -f "$ANDROID_JAR" ]]; then
  ANDROID_JAR="$(ls -d "$ANDROID_SDK"/platforms/android-*/android.jar 2>/dev/null | sort -V | tail -n 1 || true)"
fi
TOOLCHAIN_BIN="$(ls -d "$NDK_DIR"/toolchains/llvm/prebuilt/*/bin 2>/dev/null | head -n 1 || true)"

if [[ -z "$NDK_DIR" || -z "$BUILD_TOOLS_DIR" || -z "$ANDROID_JAR" || -z "$TOOLCHAIN_BIN" ]]; then
  echo "error: missing Android SDK/NDK components under $ANDROID_SDK" >&2
  exit 1
fi

mkdir -p "$OUT_DIR" "$BUILD_DIR/classes"

echo "[1/2] Compiling native JVMTI loaders (zero-PLT, 16KB page aligned)..."
CFLAGS="-shared -fPIC -O2 -fno-builtin -fno-stack-protector -Wall -Wextra -Wl,-z,max-page-size=16384 -Wl,-z,common-page-size=4096"

"$TOOLCHAIN_BIN/aarch64-linux-android29-clang" $CFLAGS \
  "$ROOT_DIR/agent-native/jvmti_loader.c" \
  -o "$OUT_DIR/libaui_loader_arm64-v8a.so"

"$TOOLCHAIN_BIN/armv7a-linux-androideabi29-clang" $CFLAGS \
  "$ROOT_DIR/agent-native/jvmti_loader.c" \
  -o "$OUT_DIR/libaui_loader_armeabi-v7a.so"

"$TOOLCHAIN_BIN/x86_64-linux-android29-clang" $CFLAGS \
  "$ROOT_DIR/agent-native/jvmti_loader.c" \
  -o "$OUT_DIR/libaui_loader_x86_64.so"

echo "[2/2] Compiling Java agent -> aui_agent.dex..."
rm -rf "$BUILD_DIR/classes"/*
JAVA_FILES=$(find "$ROOT_DIR/agent-android/src" -name '*.java')
"$JAVAC" --release 11 -Xlint:unchecked -cp "$ANDROID_JAR" -d "$BUILD_DIR/classes" $JAVA_FILES

CLASS_FILES=$(find "$BUILD_DIR/classes" -name '*.class')
"$BUILD_TOOLS_DIR/d8" --min-api 26 --lib "$ANDROID_JAR" --output "$OUT_DIR" $CLASS_FILES
mv -f "$OUT_DIR/classes.dex" "$OUT_DIR/aui_agent.dex"

ls -lh "$OUT_DIR"/libaui_loader_*.so "$OUT_DIR/aui_agent.dex"
