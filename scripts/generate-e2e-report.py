#!/usr/bin/env python3
"""根据 04-acceptance.md 与 evidence/ 确定性生成 05-e2e-report.md。"""

from __future__ import annotations

import argparse
from pathlib import Path
import sys

import task_contract


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="生成确定性 05-e2e-report.md")
    parser.add_argument("task_dir", help="任务目录路径（如 docs/tasks/0001-user-login）")
    args = parser.parse_args(argv)

    task_dir = Path(args.task_dir)
    if not task_dir.is_dir():
        print(f"错误: 任务目录不存在: {task_dir}", file=sys.stderr)
        return 1

    report, errors, all_pass = task_contract.render_e2e_report(task_dir)
    if report is not None:
        output_path = task_dir / "05-e2e-report.md"
        output_path.write_text(report, encoding="utf-8")
        print(f"已生成报告: {output_path}")

    if errors:
        print("证据校验发现以下问题:", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    if not all_pass:
        print("报告已生成，但存在未通过（FAIL）的验收项。", file=sys.stderr)
        return 1

    print("所有验收项均已通过，报告校验一致。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
