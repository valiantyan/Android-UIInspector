#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="$ROOT_DIR/assets/agent"
BUILD_DIR="$ROOT_DIR/target/agent-build"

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
if [[ -z "$JAVAC" || ! -x "$JAVAC" ]]; then
  echo "error: javac not found (set JAVA_HOME/JAVAC or install Android Studio JBR)" >&2
  exit 1
fi

JDK_INCLUDE=""
for cand in \
  "${JAVA_HOME:-}/include" \
  "$(/usr/libexec/java_home 2>/dev/null || true)/include" \
  "$(cd "$(dirname "$JAVAC")/.." 2>/dev/null && pwd)/include"; do
  if [[ -f "$cand/jvmti.h" ]]; then
    JDK_INCLUDE="$cand"
    break
  fi
done
if [[ -z "$JDK_INCLUDE" ]]; then
  echo "error: jvmti.h not found under JAVA_HOME/include (needed to compile jvmti_loader.c)" >&2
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

D8_BIN="$BUILD_TOOLS_DIR/d8"
ARM64_CC="$TOOLCHAIN_BIN/aarch64-linux-android26-clang"
ARM32_CC="$TOOLCHAIN_BIN/armv7a-linux-androideabi26-clang"
X86_64_CC="$TOOLCHAIN_BIN/x86_64-linux-android26-clang"

for bin in "$D8_BIN" "$ARM64_CC" "$ARM32_CC" "$X86_64_CC"; do
  if [[ ! -x "$bin" ]]; then
    echo "error: required build tool not found or not executable: $bin" >&2
    exit 1
  fi
done

mkdir -p "$OUT_DIR" "$BUILD_DIR/classes" "$BUILD_DIR/dex"

echo "[1/2] Compiling native JVMTI loaders (API 26+, zero-PLT, 16KB page aligned)..."
CFLAGS=(
  -shared -fPIC -O2 -fno-builtin -fno-stack-protector
  -Wall -Wextra -Werror
  -idirafter "$JDK_INCLUDE"
  -Wl,-z,max-page-size=16384 -Wl,-z,common-page-size=4096
)

"$ARM64_CC" "${CFLAGS[@]}" \
  "$ROOT_DIR/agent-native/jvmti_loader.c" \
  -o "$OUT_DIR/libaui_loader_arm64-v8a.so"

"$ARM32_CC" "${CFLAGS[@]}" \
  "$ROOT_DIR/agent-native/jvmti_loader.c" \
  -o "$OUT_DIR/libaui_loader_armeabi-v7a.so"

"$X86_64_CC" "${CFLAGS[@]}" \
  "$ROOT_DIR/agent-native/jvmti_loader.c" \
  -o "$OUT_DIR/libaui_loader_x86_64.so"

echo "[2/2] Compiling Java agent (min-api 26) -> aui_agent.dex..."
rm -rf "$BUILD_DIR/classes" "$BUILD_DIR/dex"
mkdir -p "$BUILD_DIR/classes" "$BUILD_DIR/dex"

JAVA_FILES=()
while IFS= read -r -d '' f; do
  JAVA_FILES+=("$f")
done < <(find "$ROOT_DIR/agent-android/src" -name '*.java' -print0)

"$JAVAC" --release 11 -Xlint:unchecked -Werror -cp "$ANDROID_JAR" -d "$BUILD_DIR/classes" "${JAVA_FILES[@]}"

CLASS_FILES=()
while IFS= read -r -d '' f; do
  CLASS_FILES+=("$f")
done < <(find "$BUILD_DIR/classes" -name '*.class' -print0)

"$D8_BIN" --min-api 26 --lib "$ANDROID_JAR" --output "$BUILD_DIR/dex" "${CLASS_FILES[@]}"
mv -f "$BUILD_DIR/dex/classes.dex" "$OUT_DIR/aui_agent.dex"

ls -lh "$OUT_DIR"/libaui_loader_*.so "$OUT_DIR/aui_agent.dex"
