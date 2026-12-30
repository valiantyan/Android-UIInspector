#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 2 ]; then
  echo "用法: ./scripts/new-task.sh <id> <slug>" >&2
  echo "示例: ./scripts/new-task.sh 0001 user-login" >&2
  exit 1
fi

TASK_NUM="$1"
TASK_SLUG="$2"

if [[ ! "$TASK_NUM" =~ ^[0-9]{1,6}$ ]]; then
  echo "错误: <id> 必须为 1-6 位数字，收到: $TASK_NUM" >&2
  exit 1
fi

if [[ ! "$TASK_SLUG" =~ ^[a-z0-9][a-z0-9-]*$ ]]; then
  echo "错误: <slug> 必须仅包含小写字母、数字与连字符（且不以连字符开头），收到: $TASK_SLUG" >&2
  exit 1
fi

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
TEMPLATE_DIR="$REPO_ROOT/docs/tasks/.templates"
TASK_ID="${TASK_NUM}-${TASK_SLUG}"
TARGET_DIR="$REPO_ROOT/docs/tasks/$TASK_ID"

if [ ! -d "$TEMPLATE_DIR" ]; then
  echo "错误: 找不到模板目录 $TEMPLATE_DIR" >&2
  exit 1
fi

if [ -e "$TARGET_DIR" ]; then
  echo "错误: 任务目录已存在: $TARGET_DIR" >&2
  exit 1
fi

mkdir -p "$TARGET_DIR/evidence"

for tmpl in 01-clarification.md 02-requirements.md 03-execution-plan.md 04-acceptance.md; do
  if [ ! -f "$TEMPLATE_DIR/$tmpl" ]; then
    echo "错误: 缺少模板文件 $TEMPLATE_DIR/$tmpl" >&2
    exit 1
  fi
  sed "s/{{TASK_ID}}/$TASK_ID/g" "$TEMPLATE_DIR/$tmpl" > "$TARGET_DIR/$tmpl"
done

echo "已创建任务目录: docs/tasks/$TASK_ID"
echo "下一步: 填写 01-clarification.md 并经人工确认（Status: Confirmed），再进入 02-requirements.md 冻结。"
