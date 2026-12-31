#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

CARGO_LOCKED_FLAGS=()
if [[ "${CI:-}" == "true" ]]; then
  CARGO_LOCKED_FLAGS+=(--locked)
fi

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
import re
import sys

DEFAULT_MAX = 1000
BASELINES = {
    # Shrink-only baseline for Java HttpsURLConnection single-inheritance delegation boilerplate
    "agent-android/src/dev/aui/agent/UrlConnectionHook.java": 1224,
}
EXEMPT: set[str] = set()


def _tokenize_rust_with_lines(text: str):
    """Yield (kind, value, start_line, end_line) for Rust code ignoring comments/strings."""
    n = len(text)
    i = 0
    line = 1
    while i < n:
        ch = text[i]
        if ch == "\n":
            line += 1
            i += 1
            continue
        if ch.isspace():
            i += 1
            continue
        # Line comment
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            i += 2
            while i < n and text[i] != "\n":
                i += 1
            continue
        # Nested block comment
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            i += 2
            depth = 1
            while i < n and depth > 0:
                if text[i] == "\n":
                    line += 1
                    i += 1
                elif text[i] == "/" and i + 1 < n and text[i + 1] == "*":
                    depth += 1
                    i += 2
                elif text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    i += 1
            continue
        # Raw string literal: r#"..."# or br#"..."#
        raw_start = i
        if ch == "b" and i + 1 < n and text[i + 1] == "r":
            raw_start = i + 1
        if text[raw_start] == "r":
            j = raw_start + 1
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                start_line = line
                j += 1
                end_seq = '"' + ("#" * hashes)
                while j < n:
                    if text.startswith(end_seq, j):
                        j += len(end_seq)
                        break
                    if text[j] == "\n":
                        line += 1
                    j += 1
                yield ("LIT", "", start_line, line)
                i = j
                continue
        # Normal / byte string literal
        if ch == '"' or (ch == "b" and i + 1 < n and text[i + 1] == '"'):
            start_line = line
            j = i + (2 if ch == "b" else 1)
            while j < n:
                if text[j] == "\\":
                    if j + 1 < n and text[j + 1] == "\n":
                        line += 1
                    j += 2
                    continue
                if text[j] == '"':
                    j += 1
                    break
                if text[j] == "\n":
                    line += 1
                j += 1
            yield ("LIT", "", start_line, line)
            i = j
            continue
        # Char literal vs lifetime
        if ch == "'" or (ch == "b" and i + 1 < n and text[i + 1] == "'"):
            start_line = line
            j = i + (2 if ch == "b" else 1)
            if j < n and text[j] == "\\":
                j += 2
                while j < n and text[j] not in ("'", "\n"):
                    j += 1
                if j < n and text[j] == "'":
                    yield ("LIT", "", start_line, line)
                    i = j + 1
                    continue
            elif j + 1 < n and text[j] != "\n" and text[j + 1] == "'":
                yield ("LIT", "", start_line, line)
                i = j + 2
                continue
            yield ("PUNCT", ch, line, line)
            i += 1
            continue
        if ch in "#[](){};":
            yield ("PUNCT", ch, line, line)
            i += 1
            continue
        if ch.isalpha() or ch == "_":
            start = i
            i += 1
            while i < n and (text[i].isalnum() or text[i] == "_"):
                i += 1
            yield ("IDENT", text[start:i], line, line)
            continue
        yield ("OTHER", ch, line, line)
        i += 1


def production_loc(path: str) -> int:
    with open(path, encoding="utf-8") as f:
        text = f.read()
    total_lines = len(text.splitlines())
    if not path.endswith(".rs"):
        return total_lines

    tokens = list(_tokenize_rust_with_lines(text))
    test_lines: set[int] = set()
    idx = 0
    ntok = len(tokens)

    while idx < ntok:
        kind, val, start_line, _ = tokens[idx]
        # Detect outer attribute `#[ ... ]` whose body is `cfg(test)`
        if kind == "PUNCT" and val == "#" and idx + 1 < ntok and tokens[idx + 1][1] == "[":
            attr_start_line = start_line
            j = idx + 2
            bracket_depth = 1
            inner_vals = []
            while j < ntok and bracket_depth > 0:
                if tokens[j][1] == "[":
                    bracket_depth += 1
                elif tokens[j][1] == "]":
                    bracket_depth -= 1
                else:
                    inner_vals.append(tokens[j][1])
                j += 1
            is_cfg_test = inner_vals == ["cfg", "(", "test", ")"]
            if is_cfg_test:
                # Skip any stacked outer attributes (`#[allow(...)]`, `#[doc = ...]`, etc.)
                k = j
                while k < ntok and tokens[k][1] == "#" and k + 1 < ntok and tokens[k + 1][1] == "[":
                    k += 2
                    bd = 1
                    while k < ntok and bd > 0:
                        if tokens[k][1] == "[":
                            bd += 1
                        elif tokens[k][1] == "]":
                            bd -= 1
                        k += 1
                # Advance through the annotated item until matching `{ ... }` or top-level `;`
                brace_depth = 0
                paren_depth = 0
                bracket_d = 0
                seen_brace = False
                end_line = tokens[min(k, ntok - 1)][3] if k < ntok else total_lines
                while k < ntok:
                    tk_val = tokens[k][1]
                    end_line = tokens[k][3]
                    if tk_val == "(":
                        paren_depth += 1
                    elif tk_val == ")" and paren_depth > 0:
                        paren_depth -= 1
                    elif tk_val == "[":
                        bracket_d += 1
                    elif tk_val == "]" and bracket_d > 0:
                        bracket_d -= 1
                    elif tk_val == "{":
                        brace_depth += 1
                        seen_brace = True
                    elif tk_val == "}":
                        if brace_depth > 0:
                            brace_depth -= 1
                        if seen_brace and brace_depth == 0:
                            k += 1
                            break
                    elif tk_val == ";" and brace_depth == 0 and paren_depth == 0 and bracket_d == 0:
                        k += 1
                        break
                    k += 1
                for ln in range(attr_start_line, end_line + 1):
                    test_lines.add(ln)
                idx = k
                continue
        idx += 1

    return total_lines - len(test_lines)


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

echo "==> Checking docs/tasks/*/e2e-plan.json coverage"
python3 - <<'PY'
from pathlib import Path
import sys

repo_root = Path.cwd()
sys.path.insert(0, str(repo_root / "scripts"))
import e2e_project_runner
import task_contract

tasks_root = repo_root / "docs" / "tasks"
task_dirs = sorted(
    p for p in tasks_root.iterdir()
    if p.is_dir() and task_contract.TASK_DIR_RE.match(p.name)
)
checked = 0
errors = []
for task_dir in task_dirs:
    acc_path = task_dir / "04-acceptance.md"
    if not acc_path.is_file():
        continue
    meta = task_contract.parse_metadata(acc_path.read_text(encoding="utf-8"))
    if meta.get("Status") != "Frozen":
        continue
    items, parse_errs = task_contract.load_acceptance_items(acc_path, "验收清单")
    if parse_errs:
        errors.extend(f"{task_dir.name}: {e}" for e in parse_errs)
        continue
    all_ac_ids = [item.ac_id for item in items]
    e2e_ac_ids = [item.ac_id for item in items if item.verify == "e2e"]
    if not e2e_ac_ids:
        continue
    _, plan_errs = e2e_project_runner.load_e2e_plan(task_dir, repo_root, e2e_ac_ids, all_ac_ids)
    if plan_errs:
        errors.extend(f"{task_dir.name}: {e}" for e in plan_errs)
    else:
        checked += 1

if errors:
    sys.exit("error: e2e-plan.json coverage check failed:\n  - " + "\n  - ".join(errors))
print(f"    ok: validated e2e-plan.json coverage across {checked} frozen tasks")
PY

echo "==> Ensuring agent probe assets are up-to-date (--if-needed)"
./scripts/build-agent.sh --if-needed

echo "==> Verifying ELF 16KB alignment, Agent_OnAttach export, and zero business-function @plt"
python3 - <<'PY'
import glob
import os
from pathlib import Path
import shutil
import subprocess
import sys

root = Path.cwd()
default_sdk = Path.home() / "Library" / "Android" / "sdk"
if not default_sdk.is_dir() and (Path.home() / "Android" / "Sdk").is_dir():
    default_sdk = Path.home() / "Android" / "Sdk"
android_sdk = Path(os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT") or str(default_sdk))

def pick_ndk_dir() -> Path | None:
    for env_key in ("ANDROID_NDK_LATEST_HOME", "ANDROID_NDK_HOME"):
        val = os.environ.get(env_key)
        if val and Path(val).is_dir():
            return Path(val)
    cands = sorted(
        (p for p in (android_sdk / "ndk").glob("*") if p.is_dir()),
        key=lambda p: [int(tok) if tok.isdigit() else tok for tok in p.name.replace("-", ".").split(".")],
    )
    return cands[-1] if cands else None

toolchain_bin = None
ndk_dir = pick_ndk_dir()
if ndk_dir is not None:
    bins = sorted((ndk_dir / "toolchains" / "llvm" / "prebuilt").glob("*/bin"))
    if bins:
        toolchain_bin = bins[0]

def resolve_tool(ndk_name: str, fallbacks: tuple[str, ...]) -> str:
    if toolchain_bin is not None:
        cand = toolchain_bin / ndk_name
        if cand.is_file() and os.access(cand, os.X_OK):
            return str(cand)
    for name in (ndk_name, *fallbacks):
        found = shutil.which(name)
        if found:
            return found
    sys.exit(f"error: required ELF inspection tool '{ndk_name}' not found (ANDROID_SDK={android_sdk})")

readelf = resolve_tool("llvm-readelf", ("readelf",))
objdump = resolve_tool("llvm-objdump", ("objdump",))

business_fns = {
    "Agent_OnAttach",
    "load_and_start",
    "init_jvmti",
    "spin_lock",
    "spin_unlock",
    "native_find_instances_of_class",
    "native_get_static_object_field",
    "tag_instance_callback",
    "register_native_bridge",
    "get_app_class_loader",
    "zero_bytes",
    "check_and_clear_exception",
}

expected_sos = [
    root / "assets" / "agent" / "libaui_loader_arm64-v8a.so",
    root / "assets" / "agent" / "libaui_loader_armeabi-v7a.so",
    root / "assets" / "agent" / "libaui_loader_x86_64.so",
]

for so in expected_sos:
    if not so.is_file():
        sys.exit(f"error: missing native loader {so}")
    ph = subprocess.check_output([readelf, "-l", str(so)], text=True)
    loads = [line.strip() for line in ph.splitlines() if line.strip().startswith("LOAD")]
    if not loads:
        sys.exit(f"error: {so.name} has no PT_LOAD segments")
    bad_align = [line for line in loads if line.split()[-1] != "0x4000"]
    if bad_align:
        sys.exit(f"error: {so.name} PT_LOAD p_align != 0x4000:\n" + "\n".join(bad_align))

    dynsyms = subprocess.check_output([readelf, "--dyn-syms", str(so)], text=True)
    exported_on_attach = any(
        "Agent_OnAttach" in line and " UND " not in line
        for line in dynsyms.splitlines()
    )
    if not exported_on_attach:
        sys.exit(f"error: {so.name} does not export defined Agent_OnAttach in .dynsym")

    dis = subprocess.check_output([objdump, "-d", str(so)], text=True)
    current_fn = None
    plt_hits = []
    for line in dis.splitlines():
        if line.endswith(">:") and "<" in line:
            current_fn = line.split("<", 1)[1].split(">", 1)[0]
        elif not line.strip():
            current_fn = None
        elif current_fn in business_fns and "@plt" in line:
            plt_hits.append(f"{current_fn}: {line.strip()}")
    if plt_hits:
        sys.exit(f"error: {so.name} has forbidden @plt calls in business functions:\n" + "\n".join(plt_hits))

print(f"    ok: verified 3 native loaders (PT_LOAD p_align=0x4000, Agent_OnAttach exported, 0 business @plt)")
PY

echo "==> Scanning tests/*.e2e.ts for anti-cheat patterns & running TypeScript type check"
python3 - <<'PY'
from pathlib import Path
import re
import sys

def strip_ts_comments(src: str) -> str:
    out = []
    i = 0
    n = len(src)
    while i < n:
        ch = src[i]
        # String or template literal (preserve contents/newlines so lines align)
        if ch in ("'", '"', "`"):
            quote = ch
            out.append(ch)
            i += 1
            while i < n:
                c = src[i]
                out.append(c)
                if c == "\\" and i + 1 < n:
                    out.append(src[i + 1])
                    i += 2
                    continue
                i += 1
                if c == quote:
                    break
            continue
        # Line comment
        if ch == "/" and i + 1 < n and src[i + 1] == "/":
            i += 2
            while i < n and src[i] != "\n":
                i += 1
            continue
        # Block comment (preserve newlines for accurate line numbers)
        if ch == "/" and i + 1 < n and src[i + 1] == "*":
            i += 2
            while i < n and not (src[i] == "*" and i + 1 < n and src[i + 1] == "/"):
                if src[i] == "\n":
                    out.append("\n")
                i += 1
            i += 2
            continue
        out.append(ch)
        i += 1
    return "".join(out)

FORBIDDEN = (
    ("test.only / describe.only", re.compile(r"\b(?:test|describe)\s*\.\s*only\b")),
    ("test.skip / describe.skip", re.compile(r"\b(?:test|describe)\s*\.\s*skip\b")),
    ("waitForTimeout", re.compile(r"\bwaitForTimeout\s*\(")),
)

e2e_files = sorted(Path("tests").glob("*.e2e.ts"))
if not e2e_files:
    sys.exit("error: no tests/*.e2e.ts files found")

violations = []
for path in e2e_files:
    cleaned = strip_ts_comments(path.read_text(encoding="utf-8"))
    for lineno, line in enumerate(cleaned.splitlines(), start=1):
        for label, pattern in FORBIDDEN:
            if pattern.search(line):
                violations.append(f"  {path.as_posix()}:{lineno}: forbidden '{label}' -> {line.strip()}")

if violations:
    sys.exit("error: forbidden anti-cheat E2E constructs detected:\n" + "\n".join(violations))
print(f"    ok: scanned {len(e2e_files)} E2E suites (0 .only/.skip/waitForTimeout)")
PY

TSC_BIN=""
if [[ -x "$ROOT_DIR/node_modules/.bin/tsc" ]]; then
  TSC_BIN="$ROOT_DIR/node_modules/.bin/tsc"
elif command -v tsc >/dev/null 2>&1; then
  TSC_BIN="$(command -v tsc)"
else
  echo "error: TypeScript compiler 'tsc' not found (run 'npm ci' to install devDependencies)" >&2
  exit 1
fi
"$TSC_BIN" --noEmit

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
WIRE_V2_CONTRACT_BIN="$AGENT_TEST_DIR/wire_v2_contract.bin"
WP13_CONTRACT_BIN="$AGENT_TEST_DIR/wp13_net_dirty_contract.bin"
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
"$JAVA" -cp "$AGENT_TEST_SHIM_DIR:$AGENT_TEST_DIR:$ANDROID_JAR" dev.aui.agent.AgentPureSelfTest "$CONTRACT_JSON" "$NET_CONTRACT_JSON" "$FRAME_CONTRACT_BIN" "$WIRE_V2_CONTRACT_BIN" "$WP13_CONTRACT_BIN"

echo "==> Checking rustfmt"
cargo fmt --all -- --check

echo "==> Checking clippy (-D warnings)"
cargo clippy --workspace --all-targets ${CARGO_LOCKED_FLAGS[@]+"${CARGO_LOCKED_FLAGS[@]}"} -- -D warnings

if [[ "$(uname -s)" == "Darwin" ]] && xcrun -sdk macosx --find metal >/dev/null 2>&1; then
  echo "==> Checking precompiled Metal shaders build (--no-default-features)"
  cargo check -p inspector-app --no-default-features ${CARGO_LOCKED_FLAGS[@]+"${CARGO_LOCKED_FLAGS[@]}"}
fi

echo "==> Running workspace unit tests (with Java->Rust contract fixtures)"
AUI_JAVA_CONTRACT_JSON="$CONTRACT_JSON" \
AUI_JAVA_NETWORK_CONTRACT_JSON="$NET_CONTRACT_JSON" \
AUI_JAVA_FRAME_CONTRACT_BIN="$FRAME_CONTRACT_BIN" \
AUI_JAVA_WIRE_V2_CONTRACT_BIN="$WIRE_V2_CONTRACT_BIN" \
AUI_JAVA_WP13_CONTRACT_BIN="$WP13_CONTRACT_BIN" \
  cargo test --workspace ${CARGO_LOCKED_FLAGS[@]+"${CARGO_LOCKED_FLAGS[@]}"}

echo "==> All checks passed"
