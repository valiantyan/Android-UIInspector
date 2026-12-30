#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -ne 1 ]; then
  echo "用法: ./scripts/e2e-project.sh <task-dir>" >&2
  echo "示例: ./scripts/e2e-project.sh docs/tasks/0001-feature-name" >&2
  exit 1
fi

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
exec python3 "$REPO_ROOT/scripts/e2e_project_runner.py" "$1"
