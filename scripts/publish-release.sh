#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="$(python3 - <<'PY'
import re, sys
text = open("Cargo.toml", encoding="utf-8").read()
ws = re.search(r'(?ms)^\[workspace\.package\]\s*(.*?)(?=^\[|\Z)', text)
m = ws and re.search(r'(?m)^version\s*=\s*"([^"]+)"\s*$', ws.group(1))
if not m:
    sys.exit(1)
print(m.group(1))
PY
)"
if [[ -z "$VERSION" ]]; then
  echo "错误：无法从 Cargo.toml 解析版本号" >&2
  exit 1
fi
TAG="v${VERSION}"

BRANCH="$(git rev-parse --abbrev-ref HEAD)"
if [[ "$BRANCH" != "main" ]]; then
  echo "错误：只能在 main 分支执行发版（当前为 ${BRANCH}）" >&2
  exit 1
fi
if [[ -n "$(git status --porcelain)" ]]; then
  echo "错误：工作区存在未提交改动，请先提交并合入 main 后再发版" >&2
  exit 1
fi

git fetch --no-tags origin main
if ! git merge-base --is-ancestor HEAD origin/main; then
  echo "错误：当前 HEAD 尚未合入 origin/main" >&2
  exit 1
fi

if [[ ! -f CHANGELOG.md ]]; then
  echo "错误：仓库根目录缺少 CHANGELOG.md，无法发布 ${TAG}" >&2
  exit 1
fi

SECTION_FILE="$(mktemp)"
NOTES_FILE="$(mktemp)"
trap 'rm -f "$SECTION_FILE" "$NOTES_FILE"' EXIT

awk -v tag="$TAG" '
  $0 == "## " tag { in_sec = 1; next }
  in_sec && /^## / { exit }
  in_sec { print }
' CHANGELOG.md > "$SECTION_FILE"

if ! grep -q '[^[:space:]]' "$SECTION_FILE"; then
  echo "错误：CHANGELOG.md 中缺少非空的 \"## ${TAG}\" 更新日志章节，阻断发版。" >&2
  exit 1
fi

echo "==> Checking GitHub CLI authentication before building or tagging"
gh auth status

echo "==> Running full quality gates (./scripts/check.sh)"
./scripts/check.sh

./scripts/build-release-dmg.sh

DMG="target/release-dist/Android-UI-Inspector-${VERSION}-macos-arm64.dmg"
SUMS="target/release-dist/SHA256SUMS"
APP_BIN="target/release-dist/Android UI Inspector.app/Contents/MacOS/inspector-app"
if [[ ! -f "$DMG" || ! -f "$SUMS" || ! -f "$APP_BIN" ]]; then
  echo "错误：缺少发布产物 $DMG、$SUMS 或 $APP_BIN" >&2
  exit 1
fi

echo "==> Verifying packaged Mach-O architecture and SHA256SUMS before tagging"
ARCHS="$(lipo -archs "$APP_BIN")"
if [[ " ${ARCHS} " != *" arm64 "* ]]; then
  echo "错误：打包产物缺少 arm64 架构（lipo -archs=${ARCHS}），阻断打标推送" >&2
  exit 1
fi
(
  cd target/release-dist
  shasum -a 256 -c SHA256SUMS
)

if ! git rev-parse -q --verify "refs/tags/${TAG}" >/dev/null; then
  git tag -a "$TAG" -m "Release ${TAG}"
fi
git push origin "$TAG"

{
  echo "## Android UI Inspector ${TAG} 更新说明"
  echo ""
  cat "$SECTION_FILE"
  echo ""
  echo "---"
  echo ""
  cat <<EOF
## 安装说明（macOS Apple Silicon / arm64）

1. 下载下方 \`Android-UI-Inspector-${VERSION}-macos-arm64.dmg\`，双击挂载后将 **Android UI Inspector.app** 拖入 **Applications（应用程序）** 文件夹。
2. 当前版本使用 ad-hoc 本地签名（未经 Apple 付费公证），首次从浏览器下载打开若触发 macOS Gatekeeper 提示「无法验证开发者 / 已损坏」，请在终端执行一次：
   \`\`\`bash
   xattr -cr "/Applications/Android UI Inspector.app"
   \`\`\`
3. 启动前请确保本机已安装 Android SDK Platform-Tools（\`adb\`）并在手机端开启 USB 调试（未安装时应用启动会显示内置 ADB 配置引导与健康检查）。
EOF
} > "$NOTES_FILE"

if gh release view "$TAG" >/dev/null 2>&1; then
  gh release edit "$TAG" --title "Android UI Inspector ${TAG}" --notes-file "$NOTES_FILE" --draft=false
  gh release upload "$TAG" "$DMG" "$SUMS" --clobber
else
  gh release create "$TAG" "$DMG" "$SUMS" \
    --title "Android UI Inspector ${TAG}" \
    --notes-file "$NOTES_FILE"
fi

echo "==> Verifying published GitHub Release ${TAG}"
gh release view "$TAG"
