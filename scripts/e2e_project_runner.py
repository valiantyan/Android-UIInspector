#!/usr/bin/env python3
"""Android UI Inspector 项目级 E2E 执行器：读取 <task-dir>/e2e-plan.json 并产出 evidence/e2e-results.json。"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import datetime
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tempfile
from typing import Dict, List, Optional, Sequence, Tuple

import task_contract

VALID_MODES = {"desktop", "probe", "command"}
STEP_ID_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]*$")
PROBE_PASS_RE = re.compile(r"=== E2E PASSED \(target PID \d+ alive\) ===")
FORBIDDEN_DESKTOP_ARGS = {
    "--pass-with-no-tests",
    "--output",
    "-o",
    "--grep",
    "--grep-invert",
    "--only",
}
FORBIDDEN_DESKTOP_PREFIXES = (
    "--output=",
    "-o=",
    "--grep=",
    "--grep-invert=",
    "--only=",
)
DEFAULT_TIMEOUTS = {
    "desktop": 600.0,
    "probe": 600.0,
    "command": 300.0,
}


@dataclass(frozen=True)
class PlanStep:
    step_id: str
    mode: str
    ac_ids: Tuple[str, ...]
    log_rel: str
    test: Optional[str]
    args: Tuple[str, ...]
    argv: Tuple[str, ...]
    pass_pattern: Optional[re.Pattern[str]]
    pass_patterns: Dict[str, re.Pattern[str]]
    summary: str
    summaries: Dict[str, str]
    timeout_sec: float
    cwd: Optional[str]
    env: Dict[str, str]


def _compile_regex(pattern: object, label: str) -> Tuple[Optional[re.Pattern[str]], Optional[str]]:
    if not isinstance(pattern, str) or not pattern.strip():
        return None, f"{label} 必须为非空正则字符串"
    try:
        return re.compile(pattern, re.MULTILINE), None
    except re.error as exc:
        return None, f"{label} 正则无效 ({exc})"


def _validate_log_rel(task_dir: Path, raw_rel: str, label: str) -> Tuple[Optional[str], Optional[str]]:
    rel_text = raw_rel.strip()
    if not rel_text:
        return None, f"{label}: log 路径不能为空"
    rel_path = Path(rel_text)
    if rel_path.is_absolute():
        return None, f"{label}: log 禁止使用绝对路径 '{rel_text}'"
    if ".." in rel_path.parts:
        return None, f"{label}: log 禁止包含 '..': '{rel_text}'"

    evidence_root = (task_dir.resolve() / "evidence").resolve()
    candidate = (task_dir.resolve() / rel_path).resolve()
    try:
        rel_inside = candidate.relative_to(evidence_root)
    except ValueError:
        return None, f"{label}: log 必须位于 evidence/ 目录内 '{rel_text}'"

    if len(rel_inside.parts) == 1 and rel_inside.name in task_contract.RESERVED_EVIDENCE_NAMES:
        return None, f"{label}: log 不能使用保留文件名 '{rel_text}'"
    if not rel_inside.parts:
        return None, f"{label}: log 必须指向具体文件 '{rel_text}'"
    return (Path("evidence") / rel_inside).as_posix(), None


def _validate_str_list(raw: object, label: str, allow_empty: bool = True) -> Tuple[Tuple[str, ...], Optional[str]]:
    if raw is None and allow_empty:
        return (), None
    if not isinstance(raw, list) or (not allow_empty and not raw):
        kind = "非空字符串数组" if not allow_empty else "字符串数组"
        return (), f"{label} 必须为{kind}"
    out: List[str] = []
    for idx, item in enumerate(raw, start=1):
        if not isinstance(item, str) or not item:
            return (), f"{label}[{idx}] 必须为非空字符串"
        out.append(item)
    return tuple(out), None


def load_e2e_plan(
    task_dir: Path,
    repo_root: Path,
    e2e_ac_ids: Sequence[str],
    all_ac_ids: Sequence[str],
) -> Tuple[List[PlanStep], List[str]]:
    plan_path = task_dir / "e2e-plan.json"
    if not plan_path.is_file():
        return [], [
            f"缺少 {plan_path}。请按 docs/e2e-testing.md 为本任务的 verify=e2e 验收项编写 e2e-plan.json。"
        ]

    try:
        raw = json.loads(plan_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        return [], [f"e2e-plan.json 解析失败: {exc}"]

    if not isinstance(raw, dict):
        return [], ["e2e-plan.json 顶层必须为 JSON 对象"]

    errors: List[str] = []
    if raw.get("version") != 1:
        errors.append(f"e2e-plan.json version 必须为 1，收到: {raw.get('version')!r}")

    raw_steps = raw.get("steps")
    if not isinstance(raw_steps, list) or not raw_steps:
        errors.append("e2e-plan.json steps 必须为非空数组")
        return [], errors

    e2e_set = set(e2e_ac_ids)
    all_set = set(all_ac_ids)
    seen_step_ids: set[str] = set()
    covered_acs: set[str] = set()
    steps: List[PlanStep] = []

    for idx, entry in enumerate(raw_steps, start=1):
        prefix = f"steps[{idx}]"
        if not isinstance(entry, dict):
            errors.append(f"{prefix} 必须为对象")
            continue

        step_id = entry.get("id")
        if not isinstance(step_id, str) or not STEP_ID_RE.match(step_id):
            errors.append(f"{prefix}.id 无效（仅允许字母/数字/._-）: {step_id!r}")
            continue
        if step_id in seen_step_ids:
            errors.append(f"e2e-plan.json 存在重复 step id: '{step_id}'")
            continue
        seen_step_ids.add(step_id)

        mode = entry.get("mode")
        if not isinstance(mode, str) or mode not in VALID_MODES:
            errors.append(f"{step_id}.mode 仅允许 {sorted(VALID_MODES)}，收到: {mode!r}")
            continue

        raw_ac_ids = entry.get("ac_ids")
        if not isinstance(raw_ac_ids, list) or not raw_ac_ids:
            errors.append(f"{step_id}.ac_ids 必须为非空 AC-ID 数组")
            continue
        step_acs: List[str] = []
        ac_err = False
        for ac in raw_ac_ids:
            if not isinstance(ac, str) or not task_contract.AC_ID_RE.match(ac):
                errors.append(f"{step_id}.ac_ids 包含非法 AC-ID: {ac!r}")
                ac_err = True
                continue
            if ac not in all_set:
                errors.append(f"{step_id}.ac_ids 引用了未在 04-acceptance.md 登记的 AC: {ac}")
                ac_err = True
                continue
            if ac not in e2e_set:
                errors.append(f"{step_id}.ac_ids 不应包含 verify=manual 的条目: {ac}")
                ac_err = True
                continue
            if ac in covered_acs or ac in step_acs:
                errors.append(f"e2e-plan.json 重复覆盖 AC: {ac}")
                ac_err = True
                continue
            step_acs.append(ac)
        if ac_err:
            continue

        default_log = f"evidence/{step_acs[0]}.log" if len(step_acs) == 1 else f"evidence/{step_id}.log"
        raw_log = entry.get("log", default_log)
        if not isinstance(raw_log, str):
            errors.append(f"{step_id}.log 必须为字符串")
            continue
        log_rel, log_err = _validate_log_rel(task_dir, raw_log, step_id)
        if log_err or log_rel is None:
            errors.append(log_err or f"{step_id}.log 路径无效")
            continue

        pass_pattern: Optional[re.Pattern[str]] = None
        if "pass_pattern" in entry and entry["pass_pattern"] is not None:
            pass_pattern, pat_err = _compile_regex(entry["pass_pattern"], f"{step_id}.pass_pattern")
            if pat_err:
                errors.append(pat_err)
                continue

        pass_patterns: Dict[str, re.Pattern[str]] = {}
        if "pass_patterns" in entry and entry["pass_patterns"] is not None:
            raw_pats = entry["pass_patterns"]
            if not isinstance(raw_pats, dict):
                errors.append(f"{step_id}.pass_patterns 必须为对象")
                continue
            pat_failed = False
            for k, v in raw_pats.items():
                if k not in step_acs:
                    errors.append(f"{step_id}.pass_patterns 包含不属于本步骤 ac_ids 的键: {k}")
                    pat_failed = True
                    continue
                compiled, pat_err = _compile_regex(v, f"{step_id}.pass_patterns[{k}]")
                if pat_err or compiled is None:
                    errors.append(pat_err or f"{step_id}.pass_patterns[{k}] 无效")
                    pat_failed = True
                    continue
                pass_patterns[k] = compiled
            if pat_failed:
                continue

        summary = entry.get("summary", "")
        if not isinstance(summary, str):
            errors.append(f"{step_id}.summary 必须为字符串")
            continue

        summaries: Dict[str, str] = {}
        if "summaries" in entry and entry["summaries"] is not None:
            raw_sums = entry["summaries"]
            if not isinstance(raw_sums, dict):
                errors.append(f"{step_id}.summaries 必须为对象")
                continue
            sum_failed = False
            for k, v in raw_sums.items():
                if k not in step_acs or not isinstance(v, str):
                    errors.append(f"{step_id}.summaries 条目无效: {k!r}")
                    sum_failed = True
                    continue
                summaries[k] = v.strip()
            if sum_failed:
                continue

        raw_timeout = entry.get("timeout_sec", DEFAULT_TIMEOUTS[mode])
        if isinstance(raw_timeout, bool) or not isinstance(raw_timeout, (int, float)) or raw_timeout <= 0:
            errors.append(f"{step_id}.timeout_sec 必须为正数")
            continue

        cwd_rel: Optional[str] = None
        if "cwd" in entry and entry["cwd"] is not None:
            raw_cwd = entry["cwd"]
            if not isinstance(raw_cwd, str) or not raw_cwd.strip():
                errors.append(f"{step_id}.cwd 必须为非空相对路径")
                continue
            cwd_path = Path(raw_cwd.strip())
            if cwd_path.is_absolute() or ".." in cwd_path.parts:
                errors.append(f"{step_id}.cwd 禁止使用绝对路径或 '..': {raw_cwd!r}")
                continue
            resolved_cwd = (repo_root / cwd_path).resolve()
            try:
                resolved_cwd.relative_to(repo_root.resolve())
            except ValueError:
                errors.append(f"{step_id}.cwd 越出仓库根目录: {raw_cwd!r}")
                continue
            if not resolved_cwd.is_dir():
                errors.append(f"{step_id}.cwd 目录不存在: {raw_cwd!r}")
                continue
            cwd_rel = raw_cwd.strip()

        env_extra: Dict[str, str] = {}
        if "env" in entry and entry["env"] is not None:
            raw_env = entry["env"]
            if not isinstance(raw_env, dict):
                errors.append(f"{step_id}.env 必须为字符串键值对象")
                continue
            env_bad = False
            for k, v in raw_env.items():
                if not isinstance(k, str) or not k or not isinstance(v, str):
                    errors.append(f"{step_id}.env 仅允许非空字符串键与字符串值")
                    env_bad = True
                    break
                env_extra[k] = v
            if env_bad:
                continue

        test_target: Optional[str] = None
        args: Tuple[str, ...] = ()
        argv: Tuple[str, ...] = ()

        if mode == "desktop":
            raw_test = entry.get("test")
            if raw_test is not None:
                if not isinstance(raw_test, str) or not raw_test.strip():
                    errors.append(f"{step_id}.test 必须为非空字符串")
                    continue
                test_target = raw_test.strip()
            args, args_err = _validate_str_list(entry.get("args"), f"{step_id}.args", allow_empty=True)
            if args_err:
                errors.append(args_err)
                continue
            bad_flag = next(
                (
                    a
                    for a in args
                    if a in FORBIDDEN_DESKTOP_ARGS
                    or any(a.startswith(pref) for pref in FORBIDDEN_DESKTOP_PREFIXES)
                ),
                None,
            )
            if bad_flag is not None:
                errors.append(f"{step_id}.args 禁止包含 '{bad_flag}'（输出目录、过滤与空跑校验由执行器托管）")
                continue
            if len(step_acs) > 1:
                uncovered_desktop_pats = [ac for ac in step_acs if ac not in pass_patterns]
                if uncovered_desktop_pats:
                    errors.append(
                        f"{step_id} (mode=desktop, 多 AC) 必须提供覆盖全部 ac_ids 的 pass_patterns"
                        f"（缺失: {', '.join(uncovered_desktop_pats)}）"
                    )
                    continue
        elif mode == "probe":
            args, args_err = _validate_str_list(entry.get("args"), f"{step_id}.args", allow_empty=True)
            if args_err:
                errors.append(args_err)
                continue
        else:
            argv, argv_err = _validate_str_list(entry.get("argv"), f"{step_id}.argv", allow_empty=False)
            if argv_err:
                errors.append(argv_err)
                continue
            uncovered_pats = [
                ac for ac in step_acs if pass_pattern is None and ac not in pass_patterns
            ]
            if uncovered_pats:
                errors.append(
                    f"{step_id} (mode=command) 必须提供 pass_pattern 或覆盖全部 ac_ids 的 pass_patterns"
                    f"（缺失: {', '.join(uncovered_pats)}），禁止仅凭退出码 0 判 PASS"
                )
                continue

        covered_acs.update(step_acs)
        steps.append(
            PlanStep(
                step_id=step_id,
                mode=mode,
                ac_ids=tuple(step_acs),
                log_rel=log_rel,
                test=test_target,
                args=args,
                argv=argv,
                pass_pattern=pass_pattern,
                pass_patterns=pass_patterns,
                summary=summary.strip(),
                summaries=summaries,
                timeout_sec=float(raw_timeout),
                cwd=cwd_rel,
                env=env_extra,
            )
        )

    missing_acs = sorted(e2e_set - covered_acs)
    if missing_acs:
        errors.append(f"e2e-plan.json 遗漏了 04-acceptance.md 中的 verify=e2e 条目: {', '.join(missing_acs)}")

    return steps, errors


def _format_cmd(argv: Sequence[str]) -> str:
    return " ".join(shlex.quote(tok) for tok in argv)


def _run_subprocess(
    argv: Sequence[str],
    cwd: Path,
    env: Dict[str, str],
    timeout_sec: float,
) -> Tuple[int, str, Optional[str]]:
    try:
        proc = subprocess.run(
            list(argv),
            cwd=cwd,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout_sec,
        )
        return proc.returncode, proc.stdout, None
    except subprocess.TimeoutExpired as exc:
        partial = exc.stdout if isinstance(exc.stdout, str) else (exc.stdout.decode("utf-8", errors="replace") if exc.stdout else "")
        return 124, partial, f"执行超时（>{timeout_sec:.0f}s）"
    except OSError as exc:
        return 127, "", f"启动命令失败: {exc}"


def _find_disallowed_skip(run: dict) -> Optional[str]:
    """Inspect report.json results/serialGroups for .only / focus / grep skips."""
    skip_nodes: List[dict] = []

    def _collect(item: object) -> None:
        if not isinstance(item, dict):
            return
        skip_obj = item.get("skip")
        if isinstance(skip_obj, dict):
            skip_nodes.append(skip_obj)
        for nested_key in ("attempts", "members"):
            nested = item.get(nested_key)
            if isinstance(nested, list):
                for child in nested:
                    _collect(child)

    for top_key in ("results", "serialGroups"):
        entries = run.get(top_key)
        if isinstance(entries, list):
            for entry in entries:
                _collect(entry)

    for skip in skip_nodes:
        cause = str(skip.get("cause") or "").strip().lower()
        reason = str(skip.get("reason") or "").strip()
        reason_lower = reason.lower()
        if cause == "only":
            return 'skip.cause == "only"'
        if cause == "filtered" and any(
            marker in reason_lower for marker in (".only", "not focused", "--grep")
        ):
            return f'skip.cause == "filtered" ({reason})'
    return None


def _verify_desktop_report(report_path: Path) -> Tuple[bool, str]:
    if not report_path.is_file():
        return False, f"缺少 e2e 结构化报告 {report_path.name}，无法核验真实执行用例数"
    try:
        data = json.loads(report_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        return False, f"e2e report.json 解析失败: {exc}"

    run = data.get("run") if isinstance(data, dict) else None
    summary = run.get("summary") if isinstance(run, dict) else None
    if not isinstance(run, dict) or not isinstance(summary, dict):
        return False, "e2e report.json 缺少 run.summary 结构"

    status = run.get("status")
    exit_code = run.get("exitCode")
    required_int_keys = ("executed", "passed", "failed", "interrupted", "flaky", "skipped")
    counts: Dict[str, int] = {}
    for key in required_int_keys:
        val = summary.get(key)
        if isinstance(val, bool) or not isinstance(val, int) or val < 0:
            return False, f"e2e report.json summary.{key} 无效: {val!r}"
        counts[key] = val

    detail = (
        f"status={status} exitCode={exit_code} executed={counts['executed']} "
        f"passed={counts['passed']} failed={counts['failed']} "
        f"flaky={counts['flaky']} skipped={counts['skipped']} interrupted={counts['interrupted']}"
    )
    disallowed_skip = _find_disallowed_skip(run)
    if disallowed_skip is not None:
        return False, f"e2e 检测到聚焦/过滤跳过 ({disallowed_skip})，禁止使用 .only 或 --grep ({detail})"
    if status != "passed" or exit_code != 0:
        return False, f"e2e 运行状态非 passed ({detail})"
    if counts["executed"] < 1:
        return False, f"e2e 执行用例数为 0，拒绝空跑通过 ({detail})"
    if counts["failed"] > 0 or counts["interrupted"] > 0:
        return False, f"e2e 存在失败或中断用例 ({detail})"
    if counts["skipped"] > 0:
        return False, f"e2e 存在跳过用例，违反反作弊红线 ({detail})"
    if counts["flaky"] > 0:
        return False, f"e2e 存在重试后才通过的不稳定用例，不算修复完成 ({detail})"
    if counts["passed"] != counts["executed"]:
        return False, f"e2e passed({counts['passed']}) != executed({counts['executed']}) ({detail})"
    return True, detail


def _resolve_desktop_cmd(repo_root: Path) -> List[str]:
    override = os.environ.get("AUI_E2E_DESKTOP_BIN", "").strip()
    if override:
        return shlex.split(override)
    local_bin = repo_root / "node_modules" / ".bin" / "e2e"
    if local_bin.is_file() and os.access(local_bin, os.X_OK):
        return [str(local_bin), "run"]
    return ["npx", "--no-install", "e2e", "run"]


def _resolve_probe_cmd() -> List[str]:
    override = os.environ.get("AUI_E2E_PROBE_CMD", "").strip()
    if override:
        return shlex.split(override)
    return ["cargo", "run", "-p", "inspector-app", "--example", "e2e", "--"]


def _ensure_agent_probe_built(repo_root: Path, base_env: Dict[str, str]) -> Tuple[bool, str]:
    if base_env.get("AUI_E2E_SKIP_AGENT_BUILD", "").strip() == "1":
        return True, "AUI_E2E_SKIP_AGENT_BUILD=1，跳过探针增量校验"
    override = base_env.get("AUI_E2E_AGENT_BUILD_CMD", "").strip()
    argv = (
        shlex.split(override)
        if override
        else [str(repo_root / "scripts" / "build-agent.sh"), "--if-needed"]
    )
    rc, output, err = _run_subprocess(argv, cwd=repo_root, env=base_env, timeout_sec=300.0)
    if rc == 0 and err is None:
        return True, f"探针增量构建校验通过 ({_format_cmd(argv)})"
    tail = "\n".join(output.splitlines()[-20:]) if output else (err or "")
    return False, f"探针增量构建失败 (exit={rc}): {tail}".strip()


def _ensure_desktop_app_built(repo_root: Path, base_env: Dict[str, str]) -> Tuple[bool, str]:
    if base_env.get("AUI_E2E_SKIP_BUILD", "").strip() == "1":
        return True, "AUI_E2E_SKIP_BUILD=1，跳过桌面 App 预构建"
    build_cmd_override = base_env.get("AUI_E2E_BUILD_CMD", "").strip()
    argv = shlex.split(build_cmd_override) if build_cmd_override else [str(repo_root / "scripts" / "build-desktop-app.sh")]
    rc, output, err = _run_subprocess(argv, cwd=repo_root, env=base_env, timeout_sec=600.0)
    if rc == 0 and err is None:
        return True, f"桌面 App 预构建通过 ({_format_cmd(argv)})"
    tail = "\n".join(output.splitlines()[-20:]) if output else (err or "")
    return False, f"桌面 App 预构建失败 (exit={rc}): {tail}".strip()


def execute_plan(task_dir: Path, repo_root: Path) -> int:
    acceptance_path = task_dir / "04-acceptance.md"
    items, parse_errors = task_contract.load_acceptance_items(acceptance_path, "验收清单")
    if parse_errors:
        print("04-acceptance.md 解析失败:", file=sys.stderr)
        for err in parse_errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    all_ac_ids = [item.ac_id for item in items]
    e2e_ac_ids = [item.ac_id for item in items if item.verify == "e2e"]
    if not e2e_ac_ids:
        print("04-acceptance.md 无 verify=e2e 验收项，跳过项目 E2E 执行。")
        return 0

    steps, plan_errors = load_e2e_plan(task_dir, repo_root, e2e_ac_ids, all_ac_ids)
    if plan_errors:
        print("e2e-plan.json 校验失败:", file=sys.stderr)
        for err in plan_errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    evidence_dir = task_dir / "evidence"
    evidence_dir.mkdir(parents=True, exist_ok=True)

    base_env = dict(os.environ)
    agent_build_checked = False
    agent_build_ok = True
    agent_build_msg = ""
    desktop_build_checked = False
    desktop_build_ok = True
    desktop_build_msg = ""

    ac_results: Dict[str, dict] = {}
    any_failed = False

    for step in steps:
        log_path = task_dir / step.log_rel
        log_path.parent.mkdir(parents=True, exist_ok=True)
        step_cwd = (repo_root / step.cwd).resolve() if step.cwd else repo_root
        step_env = dict(base_env)
        step_env.update(step.env)

        report_dir_ctx: Optional[tempfile.TemporaryDirectory[str]] = None
        step_fail_reason: Optional[str] = None
        extra_footer = ""
        argv: List[str] = []
        rc = 0
        output = ""

        if step.mode in ("desktop", "probe") and not agent_build_checked:
            agent_build_checked = True
            agent_build_ok, agent_build_msg = _ensure_agent_probe_built(repo_root, base_env)

        if step.mode == "desktop":
            if not agent_build_ok:
                rc = 1
                step_fail_reason = agent_build_msg
            else:
                if not desktop_build_checked:
                    desktop_build_checked = True
                    desktop_build_ok, desktop_build_msg = _ensure_desktop_app_built(repo_root, base_env)
                if not desktop_build_ok:
                    rc = 1
                    step_fail_reason = desktop_build_msg
                else:
                    e2e_tmp_root = repo_root / ".e2e"
                    e2e_tmp_root.mkdir(parents=True, exist_ok=True)
                    report_dir_ctx = tempfile.TemporaryDirectory(
                        prefix=f"run-{step.step_id}-",
                        dir=e2e_tmp_root,
                    )
                    argv = _resolve_desktop_cmd(repo_root)
                    if step.test:
                        argv.append(step.test)
                    argv.extend(step.args)
                    out_dir_abs = str(Path(report_dir_ctx.name).resolve())
                    argv.extend(["--output", out_dir_abs])
                    rc, output, exec_err = _run_subprocess(
                        argv, cwd=step_cwd, env=step_env, timeout_sec=step.timeout_sec
                    )
                    if exec_err:
                        step_fail_reason = exec_err
                    elif rc != 0:
                        step_fail_reason = f"desktop E2E 退出码非 0 (exit={rc})"
                    else:
                        ok_rep, rep_detail = _verify_desktop_report(
                            Path(report_dir_ctx.name) / "report.json"
                        )
                        extra_footer = f"[e2e-project] report.json: {rep_detail}"
                        if not ok_rep:
                            step_fail_reason = rep_detail
        elif step.mode == "probe":
            if not agent_build_ok:
                rc = 1
                step_fail_reason = agent_build_msg
            else:
                argv = _resolve_probe_cmd()
                argv.extend(step.args)
                rc, output, exec_err = _run_subprocess(
                    argv, cwd=step_cwd, env=step_env, timeout_sec=step.timeout_sec
                )
                if exec_err:
                    step_fail_reason = exec_err
                elif rc != 0:
                    step_fail_reason = f"probe E2E 退出码非 0 (exit={rc})"
                elif not PROBE_PASS_RE.search(output):
                    step_fail_reason = "probe E2E 日志缺少通过标记 '=== E2E PASSED (target PID ... alive) ==='"
        else:
            argv = list(step.argv)
            rc, output, exec_err = _run_subprocess(argv, cwd=step_cwd, env=step_env, timeout_sec=step.timeout_sec)
            if exec_err:
                step_fail_reason = exec_err
            elif rc != 0:
                step_fail_reason = f"命令退出码非 0 (exit={rc})"

        if report_dir_ctx is not None:
            report_dir_ctx.cleanup()

        # Detect 0-test runner signatures strictly on raw command output BEFORE appending [e2e-project] metadata.
        log_path.write_text(output, encoding="utf-8")
        zero_reason = task_contract.detect_zero_test_log(log_path)
        if step_fail_reason is None and zero_reason is not None:
            step_fail_reason = f"证据日志命中 0 用例空跑特征 ({zero_reason})"

        header_lines = [
            f"[e2e-project] step={step.step_id} mode={step.mode} ac_ids={','.join(step.ac_ids)}",
            f"[e2e-project] cwd={step_cwd}",
            f"[e2e-project] cmd={_format_cmd(argv) if argv else '(skipped due to preflight failure)'}",
            "",
        ]
        footer_lines = [
            "",
            f"[e2e-project] exit_code={rc}",
        ]
        if extra_footer:
            footer_lines.append(extra_footer)
        if step_fail_reason:
            footer_lines.append(f"[e2e-project] failure={step_fail_reason}")

        full_log = "\n".join(header_lines) + (output if output.endswith("\n") or not output else output + "\n") + "\n".join(footer_lines) + "\n"
        log_path.write_text(full_log, encoding="utf-8")

        for ac_id in step.ac_ids:
            ac_fail = step_fail_reason
            if ac_fail is None:
                patterns_to_check = [
                    pat
                    for pat in (step.pass_pattern, step.pass_patterns.get(ac_id))
                    if pat is not None
                ]
                for pattern in patterns_to_check:
                    if not pattern.search(output):
                        ac_fail = f"日志未命中通过正则 /{pattern.pattern}/"
                        break

            if ac_fail is None:
                status = "PASS"
                summary_text = step.summaries.get(ac_id) or step.summary or f"{step.mode}:{step.step_id} 通过"
            else:
                status = "FAIL"
                any_failed = True
                summary_text = ac_fail

            ac_results[ac_id] = {
                "ac_id": ac_id,
                "status": status,
                "log": step.log_rel,
                "summary": summary_text,
            }
            print(f"[{status}] {ac_id} ({step.mode}:{step.step_id}) -> {step.log_rel}: {summary_text}")

    try:
        rel_task_dir = task_dir.resolve().relative_to(repo_root.resolve()).as_posix()
    except ValueError:
        rel_task_dir = task_dir.as_posix()

    modes_used = sorted({s.mode for s in steps})
    results_payload = {
        "runner": "+".join(modes_used),
        "command": f"./scripts/e2e-project.sh {rel_task_dir}",
        "executed_at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "results": [ac_results[ac_id] for ac_id in e2e_ac_ids],
    }

    results_path = evidence_dir / "e2e-results.json"
    results_path.write_text(json.dumps(results_payload, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(f"已写入执行结果: {results_path}")
    return 1 if any_failed else 0


def main(argv: Optional[Sequence[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="执行任务级 e2e-plan.json 并输出 evidence/e2e-results.json")
    parser.add_argument("task_dir", help="任务目录路径（如 docs/tasks/0001-feature）")
    parser.add_argument(
        "--repo-root",
        default=str(Path(__file__).resolve().parents[1]),
        help="仓库根目录（默认脚本上级目录）",
    )
    args = parser.parse_args(argv)

    task_dir = Path(args.task_dir)
    if not task_dir.is_dir():
        print(f"错误: 任务目录不存在: {task_dir}", file=sys.stderr)
        return 1
    return execute_plan(task_dir, Path(args.repo_root).resolve())


if __name__ == "__main__":
    raise SystemExit(main())
