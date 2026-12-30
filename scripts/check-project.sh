#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

echo "==> Checking shell scripts syntax"
bash -n scripts/*.sh

echo "==> Checking version sync (Cargo.toml / Info.plist / CHANGELOG.md)"
python3 - <<'PY'
import plistlib
import re
import sys

with open("Cargo.toml", encoding="utf-8") as f:
    cargo_text = f.read()
ws_match = re.search(r'(?ms)^\[workspace\.package\]\s*(.*?)(?=^\[|\Z)', cargo_text)
if not ws_match:
    sys.exit("error: [workspace.package] section not found in Cargo.toml")
ver_match = re.search(r'(?m)^version\s*=\s*"([^"]+)"\s*$', ws_match.group(1))
if not ver_match:
    sys.exit("error: version not found in [workspace.package] of Cargo.toml")
cargo_ver = ver_match.group(1)

with open("assets/Info.plist", "rb") as f:
    plist = plistlib.load(f)
plist_ver = str(plist.get("CFBundleShortVersionString", ""))
bundle_ver = str(plist.get("CFBundleVersion", ""))

if cargo_ver != plist_ver:
    sys.exit(f"error: version mismatch: Cargo.toml={cargo_ver} vs Info.plist={plist_ver}")
if not re.fullmatch(r"[1-9]\d*", bundle_ver):
    sys.exit(f"error: CFBundleVersion must be a positive integer, got {bundle_ver!r}")

with open("CHANGELOG.md", encoding="utf-8") as f:
    changelog = f.read()
sections = list(re.finditer(r'(?m)^##\s+(v\d+\.\d+\.\d+)\s*$', changelog))
if not sections:
    sys.exit("error: no '## vX.Y.Z' heading found in CHANGELOG.md")
top = sections[0]
top_ver = top.group(1)
expected_top = f"v{cargo_ver}"
if top_ver != expected_top:
    sys.exit(f"error: CHANGELOG.md top heading is {top_ver}, expected {expected_top}")
end = sections[1].start() if len(sections) > 1 else len(changelog)
body = changelog[top.end():end].strip()
if not body:
    sys.exit(f"error: CHANGELOG.md section {top_ver} is empty")

print(f"    ok: version={cargo_ver} (CFBundleVersion={bundle_ver})")
PY

echo "==> Checking production file LOC baseline guard"
python3 - <<'PY'
import glob
import sys

DEFAULT_MAX = 1000
BASELINES = {
    "crates/inspector-app/src/views/hierarchy_tree.rs": 1113,
    "crates/inspector-app/src/state/session.rs": 1037,
    "crates/inspector-app/src/views/property_panel.rs": 1017,
}
EXEMPT = {
    # Java HttpsURLConnection single-inheritance delegation boilerplate
    "agent-android/src/dev/aui/agent/UrlConnectionHook.java",
}

def production_loc(path: str) -> int:
    with open(path, encoding="utf-8") as f:
        lines = f.readlines()
    if path.endswith(".rs"):
        for idx, line in enumerate(lines):
            stripped = line.strip()
            if stripped == "mod tests {" or stripped.startswith("mod tests{"):
                return idx
            if stripped == "#[cfg(test)]":
                # Look past attributes/blank lines for top-level `mod tests`
                for j in range(idx + 1, min(idx + 4, len(lines))):
                    nxt = lines[j].strip()
                    if not nxt or nxt.startswith("#["):
                        continue
                    if nxt == "mod tests {" or nxt.startswith("mod tests{") or nxt.startswith("mod tests "):
                        return idx
                    break
    return len(lines)

paths = sorted(set(
    glob.glob("crates/**/*.rs", recursive=True)
    + glob.glob("agent-android/src/**/*.java", recursive=True)
    + glob.glob("agent-native/*.c")
))

violations = []
for path in paths:
    if path in EXEMPT:
        continue
    loc = production_loc(path)
    limit = BASELINES.get(path, DEFAULT_MAX)
    if loc > limit:
        violations.append(f"  {path}: {loc} lines > limit {limit}")

if violations:
    sys.exit("error: production file LOC baseline exceeded:\n" + "\n".join(violations))
print(f"    ok: checked {len(paths)} files ({len(EXEMPT)} exempt, {len(BASELINES)} shrink-only baselines)")
PY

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
JAVA="${JAVA:-$(command -v java || true)}"
ANDROID_JAR="$ANDROID_SDK/platforms/android-35/android.jar"
if [[ ! -f "$ANDROID_JAR" ]]; then
  ANDROID_JAR="$(ls -d "$ANDROID_SDK"/platforms/android-*/android.jar 2>/dev/null | sort -V | tail -n 1 || true)"
fi
if [[ -z "$JAVAC" || ! -x "$JAVAC" || -z "$JAVA" || ! -x "$JAVA" || ! -f "$ANDROID_JAR" ]]; then
  echo "error: javac/java/android.jar required for host-side AgentPureSelfTest (ANDROID_SDK=$ANDROID_SDK)" >&2
  exit 1
fi

echo "==> Running host-side C native loader sanitizer tests"
HOST_CC="${CC:-$(command -v clang || command -v cc || true)}"
JDK_INCLUDE=""
for cand in \
  "${JAVA_HOME:-}/include" \
  "$(/usr/libexec/java_home 2>/dev/null || true)/include" \
  "$(cd "$(dirname "$JAVAC")/.." 2>/dev/null && pwd)/include"; do
  if [[ -f "$cand/jvmti.h" && -f "$cand/jni.h" ]]; then
    JDK_INCLUDE="$cand"
    break
  fi
done
if [[ -z "$HOST_CC" || ! -x "$HOST_CC" || -z "$JDK_INCLUDE" ]]; then
  echo "error: host C compiler (clang/cc) and JDK jni.h/jvmti.h required for agent-native/test_jvmti_loader_host.c" >&2
  exit 1
fi
JDK_PLATFORM_INCLUDE="$JDK_INCLUDE/linux"
if [[ "$(uname -s)" == "Darwin" ]]; then
  JDK_PLATFORM_INCLUDE="$JDK_INCLUDE/darwin"
fi
if [[ ! -d "$JDK_PLATFORM_INCLUDE" ]]; then
  echo "error: JDK platform include directory not found: $JDK_PLATFORM_INCLUDE" >&2
  exit 1
fi
NATIVE_HOST_BIN="$ROOT_DIR/target/agent-native-host-test"
NATIVE_HOST_PROBE_SRC="$ROOT_DIR/target/asan-probe.c"
NATIVE_HOST_PROBE_BIN="$ROOT_DIR/target/asan-probe"
mkdir -p "$ROOT_DIR/target"
"$HOST_CC" -std=c11 -Wall -Wextra -Werror -O1 -g -fno-omit-frame-pointer \
  -fsanitize=address,undefined -pthread \
  -I"$JDK_INCLUDE" -I"$JDK_PLATFORM_INCLUDE" \
  "$ROOT_DIR/agent-native/test_jvmti_loader_host.c" \
  -o "$NATIVE_HOST_BIN"
printf 'int main(void){return 0;}\n' > "$NATIVE_HOST_PROBE_SRC"
ASAN_RUNTIME_OK=0
if "$HOST_CC" -fsanitize=address,undefined "$NATIVE_HOST_PROBE_SRC" -o "$NATIVE_HOST_PROBE_BIN" 2>/dev/null; then
  if python3 - "$NATIVE_HOST_PROBE_BIN" <<'PY'
import subprocess, sys
try:
    rc = subprocess.run([sys.argv[1]], timeout=3, check=False).returncode
    sys.exit(0 if rc == 0 else 1)
except subprocess.TimeoutExpired:
    sys.exit(124)
PY
  then
    ASAN_RUNTIME_OK=1
  fi
fi
rm -f "$NATIVE_HOST_PROBE_SRC" "$NATIVE_HOST_PROBE_BIN"
if [[ "$ASAN_RUNTIME_OK" -eq 1 ]]; then
  "$NATIVE_HOST_BIN"
else
  echo "    warn: host ASan runtime failed/deadlocked during dyld init probe (known macOS 27 + CLT 17 issue); ASan+UBSan compilation succeeded, executing with UBSan + stack-protector + GuardMalloc" >&2
  "$HOST_CC" -std=c11 -Wall -Wextra -Werror -O1 -g -fno-omit-frame-pointer \
    -fsanitize=undefined -fstack-protector-strong -pthread \
    -I"$JDK_INCLUDE" -I"$JDK_PLATFORM_INCLUDE" \
    "$ROOT_DIR/agent-native/test_jvmti_loader_host.c" \
    -o "$NATIVE_HOST_BIN"
  if [[ -f /usr/lib/libgmalloc.dylib ]]; then
    DYLD_INSERT_LIBRARIES=/usr/lib/libgmalloc.dylib MallocScribble=1 MallocPreScribble=1 "$NATIVE_HOST_BIN"
  else
    MallocGuardEdges=1 MallocScribble=1 MallocPreScribble=1 "$NATIVE_HOST_BIN"
  fi
fi

echo "==> Running host-side Java agent pure-logic self-tests"
AGENT_TEST_DIR="$ROOT_DIR/target/agent-test-classes"
AGENT_TEST_SHIM_DIR="$ROOT_DIR/target/agent-test-shim-classes"
CONTRACT_JSON="$AGENT_TEST_DIR/snapshot_contract.json"
NET_CONTRACT_JSON="$AGENT_TEST_DIR/network_contract.json"
FRAME_CONTRACT_BIN="$AGENT_TEST_DIR/frame_contract.bin"
rm -rf "$AGENT_TEST_DIR" "$AGENT_TEST_SHIM_DIR"
mkdir -p "$AGENT_TEST_DIR" "$AGENT_TEST_SHIM_DIR"
TEST_JAVA_FILES=()
while IFS= read -r -d '' f; do
  TEST_JAVA_FILES+=("$f")
done < <(find "$ROOT_DIR/agent-android/src" "$ROOT_DIR/agent-android/test" -name '*.java' ! -path "$ROOT_DIR/agent-android/test/org/*" -print0)
SHIM_JAVA_FILES=()
while IFS= read -r -d '' f; do
  SHIM_JAVA_FILES+=("$f")
done < <(find "$ROOT_DIR/agent-android/test/org" -name '*.java' -print0)
# Compile production + test classes against official android.jar to keep Android API type checks strict.
"$JAVAC" --release 11 -Xlint:unchecked -Werror -cp "$ANDROID_JAR" -d "$AGENT_TEST_DIR" "${TEST_JAVA_FILES[@]}"
"$JAVAC" --release 11 -Xlint:unchecked -Werror -d "$AGENT_TEST_SHIM_DIR" "${SHIM_JAVA_FILES[@]}"
# Prepend test-only org.json runtime shim ahead of android.jar stub classes on Host-JVM execution.
"$JAVA" -cp "$AGENT_TEST_SHIM_DIR:$AGENT_TEST_DIR:$ANDROID_JAR" dev.aui.agent.AgentPureSelfTest "$CONTRACT_JSON" "$NET_CONTRACT_JSON" "$FRAME_CONTRACT_BIN"

echo "==> Checking rustfmt"
cargo fmt --all -- --check

echo "==> Checking clippy (-D warnings)"
cargo clippy --workspace --all-targets -- -D warnings

if [[ "$(uname -s)" == "Darwin" ]] && xcrun -sdk macosx --find metal >/dev/null 2>&1; then
  echo "==> Checking precompiled Metal shaders build (--no-default-features)"
  cargo check -p inspector-app --no-default-features
fi

echo "==> Running workspace unit tests (with Java->Rust contract fixtures)"
AUI_JAVA_CONTRACT_JSON="$CONTRACT_JSON" \
AUI_JAVA_NETWORK_CONTRACT_JSON="$NET_CONTRACT_JSON" \
AUI_JAVA_FRAME_CONTRACT_BIN="$FRAME_CONTRACT_BIN" \
  cargo test --workspace

echo "==> All checks passed"
