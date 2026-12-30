#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$REPO_ROOT"

echo "[1/5] Shell 语法检查..."
for sh_file in scripts/*.sh; do
  [ -f "$sh_file" ] || continue
  bash -n "$sh_file"
done

echo "[2/5] Python 语法检查..."
find scripts -name '*.py' -exec python3 -m py_compile {} +

echo "[3/5] 门禁脚本单元测试..."
python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v

echo "[4/5] 归档任务文档与 E2E 报告一致性校验..."
python3 scripts/verify-tasks.py --all --repo-root "$REPO_ROOT"

echo "[5/5] 项目自定义检查钩子..."
if [ -x "$REPO_ROOT/scripts/check-project.sh" ]; then
  "$REPO_ROOT/scripts/check-project.sh"
elif [ -e "$REPO_ROOT/scripts/check-project.sh" ]; then
  echo "错误: scripts/check-project.sh 存在但不可执行，请运行 chmod +x scripts/check-project.sh" >&2
  exit 1
else
  echo "未配置可执行的 scripts/check-project.sh，跳过项目级检查。"
fi

echo "全部门禁检查通过。"
