#!/usr/bin/env python3
"""校验四阶段任务文档、REQ->TASK->AC 追踪链、05-e2e-report.md 防伪与 PR 门禁。"""

from __future__ import annotations

import argparse
from pathlib import Path
import re
import subprocess
import sys
from typing import Dict, List, Set

import task_contract

EXEMPT_EXACT_PATHS = {
    "README.md",
    "AGENTS.md",
    "CLAUDE.md",
    "GLOSSARY.md",
    "GLOSSARY-MAP.md",
    "CODING_STANDARDS.md",
    "CHANGELOG.md",
    "version.txt",
    "release-please-config.json",
    ".release-please-manifest.json",
    ".gitignore",
    "docs/architecture.md",
    "docs/invariants.md",
    "docs/workflow.md",
    "docs/e2e-testing.md",
    "docs/tasks/.gitkeep",
    ".github/PULL_REQUEST_TEMPLATE.md",
}

EXEMPT_PREFIXES = (
    ".out-of-scope/",
    "docs/adr/",
    "docs/tasks/.templates/",
    ".github/ISSUE_TEMPLATE/",
)

EXEMPT_LABELS = {"skip-task-docs", "autorelease: pending"}

REQUIRED_FILES = (
    "01-clarification.md",
    "02-requirements.md",
    "03-execution-plan.md",
    "04-acceptance.md",
    "05-e2e-report.md",
)


def _normalize_repo_path(rel_path: str) -> str:
    return re.sub(r"^(?:\./)+", "", rel_path.replace("\\", "/")).lstrip("/")


def is_exempt_path(rel_path: str) -> bool:
    norm = _normalize_repo_path(rel_path)
    if norm in EXEMPT_EXACT_PATHS:
        return True
    return any(norm.startswith(prefix) for prefix in EXEMPT_PREFIXES)


def extract_task_dir_name(rel_path: str) -> str | None:
    norm = _normalize_repo_path(rel_path)
    parts = norm.split("/")
    if len(parts) >= 3 and parts[0] == "docs" and parts[1] == "tasks":
        candidate = parts[2]
        if task_contract.TASK_DIR_RE.match(candidate):
            return candidate
    return None


def _check_approval_meta(
    filename: str,
    meta: Dict[str, str],
    expected_status: str,
    by_key: str,
    at_key: str,
    errors: List[str],
) -> None:
    if meta.get("Status") != expected_status:
        errors.append(f"{filename} 状态必须为 {expected_status}，当前: '{meta.get('Status', '')}'")
    if task_contract.is_placeholder(meta.get(by_key, "")):
        errors.append(f"{filename} 缺少有效的 {by_key}")
    if not task_contract.is_valid_iso_date(meta.get(at_key, "")):
        errors.append(f"{filename} {at_key} 须为有效日期 YYYY-MM-DD，当前: '{meta.get(at_key, '')}'")


def _check_task_id_meta(filename: str, meta: Dict[str, str], task_name: str, errors: List[str]) -> None:
    if meta.get("Task-ID") != task_name:
        errors.append(f"{filename} Task-ID 必须与目录名 '{task_name}' 一致，当前: '{meta.get('Task-ID', '')}'")


def _verify_task_list(task_dirs: List[Path], repo_root: Path) -> int:
    failed = False
    for task_dir in task_dirs:
        label = task_dir.relative_to(repo_root)
        errs = verify_task(task_dir)
        if errs:
            failed = True
            print(f"[FAIL] {label}", file=sys.stderr)
            for err in errs:
                print(f"  - {err}", file=sys.stderr)
        else:
            print(f"[PASS] {label}")
    return 1 if failed else 0


def verify_task(task_dir: Path) -> List[str]:
    errors: List[str] = []
    if task_dir.is_symlink():
        return [f"任务目录不能为符号链接: {task_dir}"]
    if not task_dir.is_dir():
        return [f"任务目录不存在: {task_dir}"]

    task_name = task_dir.resolve().name
    if not task_contract.TASK_DIR_RE.match(task_name):
        errors.append(f"任务目录名 '{task_name}' 不符合 <id>-<slug> 规范")

    missing = [name for name in REQUIRED_FILES if not (task_dir / name).is_file()]
    if missing:
        errors.extend(f"缺少必需文件: {name}" for name in missing)
        return errors

    # 1. 01-clarification.md 人工确认检查
    clar_meta = task_contract.parse_metadata((task_dir / "01-clarification.md").read_text(encoding="utf-8"))
    _check_task_id_meta("01-clarification.md", clar_meta, task_name, errors)
    _check_approval_meta("01-clarification.md", clar_meta, "Confirmed", "Confirmed-By", "Confirmed-At", errors)

    # 2. 02-requirements.md 人工冻结与 REQ/AC 校验
    req_path = task_dir / "02-requirements.md"
    req_text = req_path.read_text(encoding="utf-8")
    req_meta = task_contract.parse_metadata(req_text)
    _check_task_id_meta("02-requirements.md", req_meta, task_name, errors)
    _check_approval_meta("02-requirements.md", req_meta, "Approved", "Approved-By", "Approved-At", errors)

    req_headers, req_rows, req_table_err = task_contract.parse_table(req_text, "需求清单")
    req_ids: Set[str] = set()
    if req_table_err:
        errors.append(f"02-requirements.md: {req_table_err}")
    elif "REQ-ID" not in req_headers or "需求描述" not in req_headers:
        errors.append(f"02-requirements.md 需求清单表头必须包含 REQ-ID 与 需求描述，实际: {req_headers}")
    elif not req_rows:
        errors.append("02-requirements.md 需求清单至少需要一条 REQ 条目")
    else:
        for idx, row in enumerate(req_rows, start=1):
            rid = row["REQ-ID"]
            if not task_contract.REQ_ID_RE.match(rid):
                errors.append(f"02-requirements.md 第 {idx} 行 REQ-ID 格式无效: '{rid}'")
                continue
            if rid in req_ids:
                errors.append(f"02-requirements.md 存在重复 REQ-ID: {rid}")
                continue
            if not row["需求描述"]:
                errors.append(f"02-requirements.md {rid}: 需求描述不能为空")
                continue
            req_ids.add(rid)

    req_ac_items, req_ac_errors = task_contract.load_acceptance_items(req_path, "验收标准")
    errors.extend(req_ac_errors)

    if req_ids and req_ac_items:
        covered_by_ac: Set[str] = set()
        for item in req_ac_items:
            unknown = set(item.req_ids) - req_ids
            if unknown:
                errors.append(
                    f"02-requirements.md {item.ac_id} 引用了不存在的 REQ: {', '.join(sorted(unknown))}"
                )
            covered_by_ac.update(item.req_ids)
        uncovered = sorted(req_ids - covered_by_ac)
        if uncovered:
            errors.append(f"02-requirements.md 以下 REQ 未被任何 AC 覆盖: {', '.join(uncovered)}")

    # 3. 03-execution-plan.md TASK->REQ 覆盖检查
    exec_text = (task_dir / "03-execution-plan.md").read_text(encoding="utf-8")
    _check_task_id_meta("03-execution-plan.md", task_contract.parse_metadata(exec_text), task_name, errors)
    exec_headers, exec_rows, exec_table_err = task_contract.parse_table(exec_text, "执行步骤")
    if exec_table_err:
        errors.append(f"03-execution-plan.md: {exec_table_err}")
    elif "TASK-ID" not in exec_headers or "关联 REQ" not in exec_headers:
        errors.append(f"03-execution-plan.md 执行步骤表头必须包含 TASK-ID 与 关联 REQ，实际: {exec_headers}")
    elif not exec_rows:
        errors.append("03-execution-plan.md 执行步骤至少需要一条 TASK 条目")
    else:
        seen_tasks: Set[str] = set()
        covered_by_task: Set[str] = set()
        for idx, row in enumerate(exec_rows, start=1):
            tid = row["TASK-ID"]
            if not task_contract.TASK_ID_RE.match(tid):
                errors.append(f"03-execution-plan.md 第 {idx} 行 TASK-ID 格式无效: '{tid}'")
                continue
            if tid in seen_tasks:
                errors.append(f"03-execution-plan.md 存在重复 TASK-ID: {tid}")
                continue
            seen_tasks.add(tid)
            linked, link_err = task_contract.parse_req_ids(row["关联 REQ"])
            if link_err:
                errors.append(f"03-execution-plan.md {tid}: {link_err}")
                continue
            if req_ids:
                unknown = set(linked) - req_ids
                if unknown:
                    errors.append(
                        f"03-execution-plan.md {tid} 引用了不存在的 REQ: {', '.join(sorted(unknown))}"
                    )
            covered_by_task.update(linked)
        if req_ids:
            uncovered_tasks = sorted(req_ids - covered_by_task)
            if uncovered_tasks:
                errors.append(
                    f"03-execution-plan.md 以下 REQ 未被任何 TASK 覆盖: {', '.join(uncovered_tasks)}"
                )

    # 4. 04-acceptance.md 冻结状态与 02-requirements.md 严格一致
    acc_path = task_dir / "04-acceptance.md"
    acc_text = acc_path.read_text(encoding="utf-8")
    acc_meta = task_contract.parse_metadata(acc_text)
    _check_task_id_meta("04-acceptance.md", acc_meta, task_name, errors)
    if acc_meta.get("Status") not in {"Frozen", "Approved"}:
        errors.append(
            f"04-acceptance.md 状态必须为 Frozen 或 Approved，当前: '{acc_meta.get('Status', '')}'"
        )

    acc_items, acc_errors = task_contract.load_acceptance_items(acc_path, "验收清单")
    errors.extend(acc_errors)

    if req_ac_items and acc_items:
        req_map = {item.ac_id: item for item in req_ac_items}
        acc_map = {item.ac_id: item for item in acc_items}
        if req_map != acc_map:
            missing_in_acc = sorted(set(req_map) - set(acc_map))
            extra_in_acc = sorted(set(acc_map) - set(req_map))
            changed = sorted(aid for aid in (set(req_map) & set(acc_map)) if req_map[aid] != acc_map[aid])
            if missing_in_acc:
                errors.append(f"04-acceptance.md 缺失了 02 中的验收项: {', '.join(missing_in_acc)}")
            if extra_in_acc:
                errors.append(f"04-acceptance.md 多出了未在 02 冻结的验收项: {', '.join(extra_in_acc)}")
            if changed:
                errors.append(
                    f"04-acceptance.md 以下验收项与 02-requirements.md 不一致（描述/关联 REQ/验证方式/豁免理由）: {', '.join(changed)}"
                )

    # 5. 05-e2e-report.md 确定性逐字节核对与全 PASS 校验
    if not acc_errors:
        expected_report, report_errors, all_pass = task_contract.render_e2e_report(task_dir)
        errors.extend(report_errors)
        if expected_report is not None:
            actual_report = (task_dir / "05-e2e-report.md").read_text(encoding="utf-8")
            if actual_report != expected_report:
                errors.append(
                    "05-e2e-report.md 与 scripts/generate-e2e-report.py 生成结果不一致（疑似手改或证据/验收表已更新）"
                )
            if not report_errors and not all_pass:
                errors.append("存在未通过（FAIL）的验收项，不能合入")

    return errors


def run_git_diff(base: str, head: str, repo_root: Path) -> List[str]:
    proc = subprocess.run(
        ["git", "diff", "--name-only", "--no-renames", "-z", f"{base}...{head}"],
        cwd=repo_root,
        check=True,
        capture_output=True,
        text=True,
    )
    return [path for path in proc.stdout.split("\0") if path]


def cmd_all(repo_root: Path) -> int:
    tasks_root = repo_root / "docs" / "tasks"
    if not tasks_root.is_dir():
        print("未找到 docs/tasks 目录，跳过任务校验。")
        return 0

    task_dirs = sorted(
        p for p in tasks_root.iterdir() if p.is_dir() and not p.name.startswith(".")
    )
    if not task_dirs:
        print("docs/tasks/ 暂无归档任务目录，校验通过。")
        return 0

    return _verify_task_list(task_dirs, repo_root)


def cmd_single(task_dir: Path) -> int:
    errs = verify_task(task_dir)
    if errs:
        print(f"[FAIL] {task_dir}", file=sys.stderr)
        for err in errs:
            print(f"  - {err}", file=sys.stderr)
        return 1
    print(f"[PASS] {task_dir}")
    return 0


def cmd_pr_gate(repo_root: Path, base: str, head: str, labels_csv: str) -> int:
    labels = {label.strip() for label in labels_csv.split(",") if label.strip()}
    matched_exempt = sorted(labels & EXEMPT_LABELS)
    if matched_exempt:
        print(f"PR 命中豁免标签 ({', '.join(matched_exempt)})，跳过任务文档强制门禁。")
        return 0

    changed_files = run_git_diff(base, head, repo_root)
    if not changed_files:
        print("PR 无文件变更，跳过任务文档门禁。")
        return 0

    touched_tasks = sorted(
        {name for path in changed_files if (name := extract_task_dir_name(path)) is not None}
    )
    non_exempt_files = [
        path
        for path in changed_files
        if not is_exempt_path(path) and extract_task_dir_name(path) is None
    ]

    if not non_exempt_files and not touched_tasks:
        print("PR 仅修改豁免文档/发版元数据，跳过任务文档强制门禁。")
        return 0

    if non_exempt_files and not touched_tasks:
        print("[FAIL] PR 变更了非豁免文件，但未关联任何任务目录 docs/tasks/<id>-<slug>/:", file=sys.stderr)
        for path in non_exempt_files[:20]:
            print(f"  - {path}", file=sys.stderr)
        if len(non_exempt_files) > 20:
            print(f"  ... 以及另外 {len(non_exempt_files) - 20} 个文件", file=sys.stderr)
        print(
            "请运行 ./scripts/new-task.sh <id> <slug> 补齐 01~05 文档与 evidence/；"
            "若属极小豁免改动，请在 PR 说明原因并添加 skip-task-docs 标签。",
            file=sys.stderr,
        )
        return 1

    return _verify_task_list([repo_root / "docs" / "tasks" / name for name in touched_tasks], repo_root)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="校验任务文档与 E2E 验收报告一致性")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--all", action="store_true", help="校验 docs/tasks/ 下所有归档任务目录")
    mode.add_argument("--task", help="校验单个任务目录")
    mode.add_argument("--pr-gate", action="store_true", help="执行 PR 级任务文档门禁")

    parser.add_argument("--base", help="PR base commit/ref（仅 --pr-gate）")
    parser.add_argument("--head", help="PR head commit/ref（仅 --pr-gate）")
    parser.add_argument("--labels", default="", help="逗号分隔的 PR 标签列表（仅 --pr-gate）")
    parser.add_argument("--repo-root", default=".", help="仓库根目录（默认当前目录）")
    args = parser.parse_args(argv)

    repo_root = Path(args.repo_root).resolve()
    if args.all:
        return cmd_all(repo_root)
    if args.task:
        return cmd_single(Path(args.task))

    if not args.base or not args.head:
        parser.error("--pr-gate 需要同时提供 --base 与 --head")
    return cmd_pr_gate(repo_root, args.base, args.head, args.labels)


if __name__ == "__main__":
    raise SystemExit(main())
