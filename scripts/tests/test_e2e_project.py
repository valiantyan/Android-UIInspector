#!/usr/bin/env python3
"""Android UI Inspector scripts/e2e-project.sh 与 e2e_project_runner.py 单元测试。"""

from __future__ import annotations

import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile
import textwrap
import unittest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
E2E_SH = SCRIPTS_DIR / "e2e.sh"
E2E_PROJECT_SH = SCRIPTS_DIR / "e2e-project.sh"
VERIFY_SCRIPT = SCRIPTS_DIR / "verify-tasks.py"

sys.path.insert(0, str(SCRIPTS_DIR))
import e2e_project_runner  # noqa: E402


def _write(path: Path, content: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


def _write_executable(path: Path, content: str) -> Path:
    _write(path, content)
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return path


def _create_task_docs(task_dir: Path, ac_rows: list[tuple[str, str, str, str, str]]) -> None:
    task_name = task_dir.name
    req_ids = sorted({req.strip() for _, reqs, _, _, _ in ac_rows for req in reqs.split(",")})
    req_lines = [f"| {rid} | 需求 {rid} | P0 |" for rid in req_ids]
    task_lines = [f"| TASK-{idx:02d} | {rid} | 实现 {rid} | crates/inspector-app/src/lib.rs |" for idx, rid in enumerate(req_ids, start=1)]
    ac_lines = [f"| {ac} | {req} | {desc} | {verify} | {reason} |" for ac, req, desc, verify, reason in ac_rows]

    _write(
        task_dir / "01-clarification.md",
        "\n".join(
            [
                f"- Task-ID: {task_name}",
                "- Status: Confirmed",
                "- Confirmed-By: @valiantyan",
                "- Confirmed-At: 2026-12-30",
                "",
                "# 01 需求澄清",
                "",
            ]
        ),
    )
    _write(
        task_dir / "02-requirements.md",
        "\n".join(
            [
                f"- Task-ID: {task_name}",
                "- Status: Approved",
                "- Approved-By: @valiantyan",
                "- Approved-At: 2026-12-30",
                "",
                "# 02 需求文档",
                "",
                "## 需求清单",
                "",
                "| REQ-ID | 需求描述 | 优先级 |",
                "| --- | --- | --- |",
                *req_lines,
                "",
                "## 验收标准",
                "",
                "| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |",
                "| --- | --- | --- | --- | --- |",
                *ac_lines,
                "",
            ]
        ),
    )
    _write(
        task_dir / "03-execution-plan.md",
        "\n".join(
            [
                f"- Task-ID: {task_name}",
                "",
                "# 03 执行计划",
                "",
                "## 执行步骤",
                "",
                "| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |",
                "| --- | --- | --- | --- |",
                *task_lines,
                "",
            ]
        ),
    )
    _write(
        task_dir / "04-acceptance.md",
        "\n".join(
            [
                f"- Task-ID: {task_name}",
                "- Status: Frozen",
                "",
                "# 04 验收文档",
                "",
                "## 验收清单",
                "",
                "| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |",
                "| --- | --- | --- | --- | --- |",
                *ac_lines,
                "",
            ]
        ),
    )


def _make_fake_desktop_bin(
    bin_dir: Path,
    summary: dict,
    status: str = "passed",
    exit_code: int = 0,
    write_report: bool = True,
    extra_stdout: str = "",
    results: list[dict] | None = None,
    serial_groups: list[dict] | None = None,
) -> Path:
    script = textwrap.dedent(
        f"""\
        #!{sys.executable}
        import json, sys
        from pathlib import Path

        args = sys.argv[1:]
        out_dir = None
        for i, tok in enumerate(args):
            if tok == "--output" and i + 1 < len(args):
                out_dir = Path(args[i + 1])
        print("fake-e2e argv:", " ".join(args))
        extra = {extra_stdout!r}
        if extra:
            print(extra)
        if out_dir is not None:
            resolved_out = out_dir.resolve()
            resolved_root = Path.cwd().resolve()
            try:
                resolved_out.relative_to(resolved_root)
            except ValueError:
                print(f"ERROR: --output {{resolved_out}} is outside project root {{resolved_root}}", file=sys.stderr)
                raise SystemExit(2)
        if {write_report!r} and out_dir is not None:
            out_dir.mkdir(parents=True, exist_ok=True)
            report = {{
                "schemaVersion": "report-1",
                "run": {{
                    "status": {status!r},
                    "exitCode": {exit_code!r},
                    "summary": {summary!r},
                    "results": {results or []!r},
                    "serialGroups": {serial_groups or []!r},
                }},
            }}
            (out_dir / "report.json").write_text(json.dumps(report), encoding="utf-8")
        raise SystemExit({exit_code!r})
        """
    )
    return _write_executable(bin_dir / "fake-desktop-e2e.py", script)


def _make_fake_probe_bin(bin_dir: Path, stdout_text: str, exit_code: int = 0) -> Path:
    script = textwrap.dedent(
        f"""\
        #!{sys.executable}
        print({stdout_text!r})
        raise SystemExit({exit_code!r})
        """
    )
    return _write_executable(bin_dir / "fake-probe-e2e.py", script)


def _make_counter_bin(path: Path, counter_file: Path, label: str, exit_code: int = 0) -> Path:
    script = textwrap.dedent(
        f"""\
        #!{sys.executable}
        from pathlib import Path
        import sys
        p = Path({str(counter_file)!r})
        count = int(p.read_text()) if p.exists() else 0
        p.write_text(str(count + 1))
        print({label!r})
        sys.exit({exit_code!r})
        """
    )
    return _write_executable(path, script)


class E2EProjectRunnerTests(unittest.TestCase):
    def test_end_to_end_multi_mode_with_e2e_sh_and_verify_tasks(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_root = Path(tmp)
            task_dir = tmp_root / "0001-multi-mode"
            bin_dir = tmp_root / "bin"
            agent_build_counter = tmp_root / "agent-build-count.txt"
            build_counter = tmp_root / "build-count.txt"

            _create_task_docs(
                task_dir,
                [
                    ("AC-01", "REQ-01", "桌面端主流程通过", "e2e", "-"),
                    ("AC-02", "REQ-01", "桌面端次流程通过", "e2e", "-"),
                    ("AC-03", "REQ-02", "桌面端二号套件通过", "e2e", "-"),
                    ("AC-04", "REQ-03", "探针实机冒烟通过", "e2e", "-"),
                    ("AC-05", "REQ-04", "自定义命令契约通过", "e2e", "-"),
                    ("AC-06", "REQ-04", "人工视觉验收通过", "manual", "真机视觉对比需人工签收"),
                ],
            )
            _write(task_dir / "evidence" / "AC-06-manual.md", "已核对深浅主题液态玻璃视觉效果。\n")
            _write(
                task_dir / "evidence" / "manual-signoff.json",
                json.dumps(
                    {
                        "results": [
                            {
                                "ac_id": "AC-06",
                                "status": "PASS",
                                "verified_by": "@valiantyan",
                                "verified_at": "2026-12-30",
                                "evidence": "evidence/AC-06-manual.md",
                                "summary": "视觉验收通过",
                            }
                        ]
                    },
                    ensure_ascii=False,
                ),
            )

            agent_build_bin = _make_counter_bin(
                bin_dir / "fake-agent-build.py", agent_build_counter, "[build-agent] up-to-date"
            )
            build_bin = _make_counter_bin(
                bin_dir / "fake-build.py", build_counter, "Built fake app bundle"
            )
            desktop_bin = _make_fake_desktop_bin(
                bin_dir,
                summary={"discovered": 2, "selected": 2, "executed": 2, "passed": 2, "failed": 0, "interrupted": 0, "flaky": 0, "skipped": 0},
                extra_stdout="CASE_ONE_OK\nCASE_TWO_OK",
            )
            probe_bin = _make_fake_probe_bin(
                bin_dir,
                stdout_text="=== Android UI Inspector E2E ===\n=== E2E PASSED (target PID 4321 alive) ===",
            )

            plan = {
                "version": 1,
                "steps": [
                    {
                        "id": "desktop-main",
                        "mode": "desktop",
                        "ac_ids": ["AC-01", "AC-02"],
                        "test": "tests/adb-command-center.e2e.ts",
                        "pass_patterns": {"AC-01": "CASE_ONE_OK", "AC-02": "CASE_TWO_OK"},
                        "summaries": {"AC-01": "AC-01 桌面通过", "AC-02": "AC-02 桌面通过"},
                    },
                    {
                        "id": "desktop-second",
                        "mode": "desktop",
                        "ac_ids": ["AC-03"],
                        "test": "tests/desktop-inspector.e2e.ts",
                        "summary": "AC-03 桌面套件通过",
                    },
                    {
                        "id": "probe-smoke",
                        "mode": "probe",
                        "ac_ids": ["AC-04"],
                        "args": ["--quick"],
                        "summary": "探针冒烟通过",
                    },
                    {
                        "id": "cmd-check",
                        "mode": "command",
                        "ac_ids": ["AC-05"],
                        "argv": [sys.executable, "-c", "print('CONTRACT_OK 42')"],
                        "pass_pattern": r"CONTRACT_OK \d+",
                        "summary": "自定义命令校验通过",
                    },
                ],
            }
            _write(task_dir / "e2e-plan.json", json.dumps(plan, ensure_ascii=False, indent=2))

            env = dict(os.environ)
            env["AUI_E2E_AGENT_BUILD_CMD"] = str(agent_build_bin)
            env["AUI_E2E_BUILD_CMD"] = str(build_bin)
            env["AUI_E2E_DESKTOP_BIN"] = str(desktop_bin)
            env["AUI_E2E_PROBE_CMD"] = str(probe_bin)

            proc = subprocess.run([str(E2E_SH), str(task_dir)], cwd=REPO_ROOT, env=env, capture_output=True, text=True)
            self.assertEqual(proc.returncode, 0, f"stdout:\n{proc.stdout}\nstderr:\n{proc.stderr}")

            # 探针增量校验与桌面预构建在多步骤下各自仅执行一次
            self.assertEqual(agent_build_counter.read_text().strip(), "1")
            self.assertEqual(build_counter.read_text().strip(), "1")

            verify = subprocess.run(
                [sys.executable, str(VERIFY_SCRIPT), "--task", str(task_dir)],
                cwd=REPO_ROOT,
                capture_output=True,
                text=True,
            )
            self.assertEqual(verify.returncode, 0, f"stdout:\n{verify.stdout}\nstderr:\n{verify.stderr}")

            report_text = (task_dir / "05-e2e-report.md").read_text(encoding="utf-8")
            self.assertIn("Overall: **PASS**", report_text)
            self.assertIn("evidence/desktop-main.log", report_text)
            self.assertIn("evidence/AC-04.log", report_text)

    def test_desktop_rejects_zero_executed_skipped_flaky_and_missing_report(self) -> None:
        cases = [
            ("zero_executed", {"executed": 0, "passed": 0, "failed": 0, "interrupted": 0, "flaky": 0, "skipped": 0}, True, "执行用例数为 0"),
            ("skipped", {"executed": 1, "passed": 1, "failed": 0, "interrupted": 0, "flaky": 0, "skipped": 1}, True, "跳过用例"),
            ("flaky", {"executed": 1, "passed": 1, "failed": 0, "interrupted": 0, "flaky": 1, "skipped": 0}, True, "不稳定用例"),
            ("missing_report", {"executed": 1, "passed": 1, "failed": 0, "interrupted": 0, "flaky": 0, "skipped": 0}, False, "缺少 e2e 结构化报告"),
        ]
        for label, summary, write_report, expected_err in cases:
            with self.subTest(label=label), tempfile.TemporaryDirectory() as tmp:
                tmp_root = Path(tmp)
                task_dir = tmp_root / f"0002-{label.replace('_', '-')}"
                bin_dir = tmp_root / "bin"
                _create_task_docs(task_dir, [("AC-01", "REQ-01", "测试桌面", "e2e", "-")])
                desktop_bin = _make_fake_desktop_bin(bin_dir, summary=summary, write_report=write_report)
                _write(
                    task_dir / "e2e-plan.json",
                    json.dumps(
                        {
                            "version": 1,
                            "steps": [
                                {"id": "d1", "mode": "desktop", "ac_ids": ["AC-01"], "test": "tests/a.e2e.ts"}
                            ],
                        }
                    ),
                )
                env = dict(os.environ)
                env["AUI_E2E_SKIP_AGENT_BUILD"] = "1"
                env["AUI_E2E_SKIP_BUILD"] = "1"
                env["AUI_E2E_DESKTOP_BIN"] = str(desktop_bin)

                proc = subprocess.run([str(E2E_PROJECT_SH), str(task_dir)], cwd=REPO_ROOT, env=env, capture_output=True, text=True)
                self.assertNotEqual(proc.returncode, 0)
                results = json.loads((task_dir / "evidence" / "e2e-results.json").read_text(encoding="utf-8"))
                self.assertEqual(results["results"][0]["status"], "FAIL")
                self.assertIn(expected_err, results["results"][0]["summary"])

    def test_desktop_rejects_only_and_focus_skips_but_allows_file_selection(self) -> None:
        summary_ok = {"executed": 1, "passed": 1, "failed": 0, "interrupted": 0, "flaky": 0, "skipped": 0}
        cases = [
            (
                "skip_cause_only",
                [{"status": "skipped", "skip": {"cause": "only", "reason": "focused"}}],
                False,
                'skip.cause == "only"',
            ),
            (
                "skip_filtered_dot_only",
                [{"status": "skipped", "skip": {"cause": "filtered", "reason": "not focused by .only"}}],
                False,
                "not focused by .only",
            ),
            (
                "skip_filtered_grep",
                [{"status": "skipped", "skip": {"cause": "filtered", "reason": "title does not match --grep"}}],
                False,
                "--grep",
            ),
            (
                "skip_filtered_other_file_allowed",
                [{"status": "skipped", "skip": {"cause": "filtered", "reason": "file not selected by a positional argument"}}],
                True,
                "",
            ),
        ]
        for label, report_results, should_pass, expected_substr in cases:
            with self.subTest(label=label), tempfile.TemporaryDirectory() as tmp:
                tmp_root = Path(tmp)
                task_dir = tmp_root / f"0007-{label.replace('_', '-')}"
                bin_dir = tmp_root / "bin"
                _create_task_docs(task_dir, [("AC-01", "REQ-01", "反作弊 report.json 校验", "e2e", "-")])
                desktop_bin = _make_fake_desktop_bin(bin_dir, summary=summary_ok, results=report_results)
                _write(
                    task_dir / "e2e-plan.json",
                    json.dumps(
                        {
                            "version": 1,
                            "steps": [
                                {"id": "d1", "mode": "desktop", "ac_ids": ["AC-01"], "test": "tests/a.e2e.ts"}
                            ],
                        }
                    ),
                )
                env = dict(os.environ)
                env["AUI_E2E_SKIP_AGENT_BUILD"] = "1"
                env["AUI_E2E_SKIP_BUILD"] = "1"
                env["AUI_E2E_DESKTOP_BIN"] = str(desktop_bin)

                proc = subprocess.run([str(E2E_PROJECT_SH), str(task_dir)], cwd=REPO_ROOT, env=env, capture_output=True, text=True)
                results = json.loads((task_dir / "evidence" / "e2e-results.json").read_text(encoding="utf-8"))
                if should_pass:
                    self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
                    self.assertEqual(results["results"][0]["status"], "PASS")
                else:
                    self.assertNotEqual(proc.returncode, 0)
                    self.assertEqual(results["results"][0]["status"], "FAIL")
                    self.assertIn(expected_substr, results["results"][0]["summary"])

    def test_probe_requires_passed_banner_even_on_exit_zero_and_runs_agent_build_preflight(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_root = Path(tmp)
            task_dir = tmp_root / "0003-probe-banner"
            bin_dir = tmp_root / "bin"
            agent_counter = tmp_root / "agent-count.txt"
            _create_task_docs(task_dir, [("AC-01", "REQ-01", "探针冒烟", "e2e", "-")])
            agent_bin = _make_counter_bin(bin_dir / "fake-agent.py", agent_counter, "[build-agent] ok")
            probe_bin = _make_fake_probe_bin(bin_dir, stdout_text="done without pass banner", exit_code=0)
            _write(
                task_dir / "e2e-plan.json",
                json.dumps(
                    {"version": 1, "steps": [{"id": "p1", "mode": "probe", "ac_ids": ["AC-01"]}]}
                ),
            )
            env = dict(os.environ)
            env["AUI_E2E_AGENT_BUILD_CMD"] = str(agent_bin)
            env["AUI_E2E_PROBE_CMD"] = str(probe_bin)

            proc = subprocess.run([str(E2E_PROJECT_SH), str(task_dir)], cwd=REPO_ROOT, env=env, capture_output=True, text=True)
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(agent_counter.read_text().strip(), "1")
            results = json.loads((task_dir / "evidence" / "e2e-results.json").read_text(encoding="utf-8"))
            self.assertEqual(results["results"][0]["status"], "FAIL")
            self.assertIn("=== E2E PASSED", results["results"][0]["summary"])

    def test_agent_build_preflight_failure_blocks_probe_and_desktop_cleanly(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_root = Path(tmp)
            task_dir = tmp_root / "0008-agent-fail"
            bin_dir = tmp_root / "bin"
            agent_counter = tmp_root / "agent-fail-count.txt"
            _create_task_docs(task_dir, [("AC-01", "REQ-01", "探针失败拦截", "e2e", "-")])
            agent_bin = _make_counter_bin(
                bin_dir / "fake-agent-fail.py", agent_counter, "broken jvmti_loader.c", exit_code=2
            )
            _write(
                task_dir / "e2e-plan.json",
                json.dumps(
                    {"version": 1, "steps": [{"id": "p1", "mode": "probe", "ac_ids": ["AC-01"]}]}
                ),
            )
            env = dict(os.environ)
            env["AUI_E2E_AGENT_BUILD_CMD"] = str(agent_bin)

            proc = subprocess.run([str(E2E_PROJECT_SH), str(task_dir)], cwd=REPO_ROOT, env=env, capture_output=True, text=True)
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(agent_counter.read_text().strip(), "1")
            results = json.loads((task_dir / "evidence" / "e2e-results.json").read_text(encoding="utf-8"))
            self.assertEqual(results["results"][0]["status"], "FAIL")
            self.assertIn("探针增量构建失败", results["results"][0]["summary"])

    def test_partial_failure_continues_all_steps_and_generates_fail_report(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_root = Path(tmp)
            task_dir = tmp_root / "0004-partial-fail"
            _create_task_docs(
                task_dir,
                [
                    ("AC-01", "REQ-01", "第一步失败", "e2e", "-"),
                    ("AC-02", "REQ-02", "第二步通过", "e2e", "-"),
                ],
            )
            _write(
                task_dir / "e2e-plan.json",
                json.dumps(
                    {
                        "version": 1,
                        "steps": [
                            {
                                "id": "s1",
                                "mode": "command",
                                "ac_ids": ["AC-01"],
                                "argv": [sys.executable, "-c", "import sys; print('boom'); sys.exit(1)"],
                                "pass_pattern": "OK",
                            },
                            {
                                "id": "s2",
                                "mode": "command",
                                "ac_ids": ["AC-02"],
                                "argv": [sys.executable, "-c", "print('STEP2_PASS')"],
                                "pass_pattern": "STEP2_PASS",
                            },
                        ],
                    }
                ),
            )
            proc = subprocess.run([str(E2E_SH), str(task_dir)], cwd=REPO_ROOT, capture_output=True, text=True)
            self.assertNotEqual(proc.returncode, 0)
            results = json.loads((task_dir / "evidence" / "e2e-results.json").read_text(encoding="utf-8"))
            status_map = {r["ac_id"]: r["status"] for r in results["results"]}
            self.assertEqual(status_map, {"AC-01": "FAIL", "AC-02": "PASS"})
            report_text = (task_dir / "05-e2e-report.md").read_text(encoding="utf-8")
            self.assertIn("Overall: **FAIL**", report_text)
            self.assertIn("Passed: 1 | Failed: 1", report_text)

    def test_command_rejects_zero_test_log_before_appending_footer(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_root = Path(tmp)
            task_dir = tmp_root / "0005-zero-test"
            _create_task_docs(task_dir, [("AC-01", "REQ-01", "防空跑", "e2e", "-")])
            _write(
                task_dir / "e2e-plan.json",
                json.dumps(
                    {
                        "version": 1,
                        "steps": [
                            {
                                "id": "z1",
                                "mode": "command",
                                "ac_ids": ["AC-01"],
                                "argv": [sys.executable, "-c", "print('running 0 tests\\ntest result: ok.')"],
                                "pass_pattern": r"test result: ok\.",
                            }
                        ],
                    }
                ),
            )
            proc = subprocess.run([str(E2E_PROJECT_SH), str(task_dir)], cwd=REPO_ROOT, capture_output=True, text=True)
            self.assertNotEqual(proc.returncode, 0)
            results = json.loads((task_dir / "evidence" / "e2e-results.json").read_text(encoding="utf-8"))
            self.assertEqual(results["results"][0]["status"], "FAIL")
            self.assertIn("0 用例空跑特征", results["results"][0]["summary"])
            # Detection ran BEFORE writing footer, so [e2e-project] failure line records the zero-test failure
            log_text = (task_dir / "evidence" / "AC-01.log").read_text(encoding="utf-8")
            self.assertIn("[e2e-project] failure=证据日志命中 0 用例空跑特征", log_text)

    def test_plan_validation_rejects_missing_duplicate_manual_flags_multi_ac_and_traversal(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0006-invalid-plan"
            _create_task_docs(
                task_dir,
                [
                    ("AC-01", "REQ-01", "自动 1", "e2e", "-"),
                    ("AC-02", "REQ-01", "自动 2", "e2e", "-"),
                    ("AC-03", "REQ-02", "人工项", "manual", "真机核验"),
                ],
            )
            bad_plans = [
                (
                    "missing_ac",
                    {"version": 1, "steps": [{"id": "s1", "mode": "probe", "ac_ids": ["AC-01"]}]},
                    "遗漏",
                ),
                (
                    "manual_ac",
                    {"version": 1, "steps": [{"id": "s1", "mode": "probe", "ac_ids": ["AC-01", "AC-02", "AC-03"]}]},
                    "verify=manual",
                ),
                (
                    "dup_ac",
                    {
                        "version": 1,
                        "steps": [
                            {"id": "s1", "mode": "probe", "ac_ids": ["AC-01", "AC-02"]},
                            {"id": "s2", "mode": "probe", "ac_ids": ["AC-02"]},
                        ],
                    },
                    "重复覆盖",
                ),
                (
                    "forbidden_desktop_pass_with_no_tests",
                    {
                        "version": 1,
                        "steps": [
                            {
                                "id": "s1",
                                "mode": "desktop",
                                "ac_ids": ["AC-01", "AC-02"],
                                "pass_patterns": {"AC-01": "a", "AC-02": "b"},
                                "args": ["--pass-with-no-tests"],
                            }
                        ],
                    },
                    "--pass-with-no-tests",
                ),
                (
                    "forbidden_desktop_short_o",
                    {
                        "version": 1,
                        "steps": [
                            {
                                "id": "s1",
                                "mode": "desktop",
                                "ac_ids": ["AC-01", "AC-02"],
                                "pass_patterns": {"AC-01": "a", "AC-02": "b"},
                                "args": ["-o", ".e2e-custom"],
                            }
                        ],
                    },
                    "-o",
                ),
                (
                    "forbidden_desktop_grep",
                    {
                        "version": 1,
                        "steps": [
                            {
                                "id": "s1",
                                "mode": "desktop",
                                "ac_ids": ["AC-01", "AC-02"],
                                "pass_patterns": {"AC-01": "a", "AC-02": "b"},
                                "args": ["--grep=only-one"],
                            }
                        ],
                    },
                    "--grep=only-one",
                ),
                (
                    "forbidden_desktop_only",
                    {
                        "version": 1,
                        "steps": [
                            {
                                "id": "s1",
                                "mode": "desktop",
                                "ac_ids": ["AC-01", "AC-02"],
                                "pass_patterns": {"AC-01": "a", "AC-02": "b"},
                                "args": ["--only"],
                            }
                        ],
                    },
                    "--only",
                ),
                (
                    "multi_ac_desktop_missing_pass_patterns",
                    {
                        "version": 1,
                        "steps": [
                            {
                                "id": "s1",
                                "mode": "desktop",
                                "ac_ids": ["AC-01", "AC-02"],
                                "pass_pattern": "shared-only",
                            }
                        ],
                    },
                    "pass_patterns",
                ),
                (
                    "multi_ac_desktop_partial_pass_patterns",
                    {
                        "version": 1,
                        "steps": [
                            {
                                "id": "s1",
                                "mode": "desktop",
                                "ac_ids": ["AC-01", "AC-02"],
                                "pass_patterns": {"AC-01": "only-one"},
                            }
                        ],
                    },
                    "AC-02",
                ),
                (
                    "command_without_pattern",
                    {
                        "version": 1,
                        "steps": [
                            {"id": "s1", "mode": "command", "ac_ids": ["AC-01", "AC-02"], "argv": ["true"]}
                        ],
                    },
                    "pass_pattern",
                ),
                (
                    "log_traversal",
                    {
                        "version": 1,
                        "steps": [
                            {
                                "id": "s1",
                                "mode": "probe",
                                "ac_ids": ["AC-01", "AC-02"],
                                "log": "evidence/../escape.log",
                            }
                        ],
                    },
                    "..",
                ),
                (
                    "reserved_log",
                    {
                        "version": 1,
                        "steps": [
                            {
                                "id": "s1",
                                "mode": "probe",
                                "ac_ids": ["AC-01", "AC-02"],
                                "log": "evidence/e2e-results.json",
                            }
                        ],
                    },
                    "保留文件名",
                ),
            ]
            for label, plan_obj, expected_substr in bad_plans:
                with self.subTest(label=label):
                    _write(task_dir / "e2e-plan.json", json.dumps(plan_obj))
                    _, errors = e2e_project_runner.load_e2e_plan(
                        task_dir, REPO_ROOT, ["AC-01", "AC-02"], ["AC-01", "AC-02", "AC-03"]
                    )
                    self.assertTrue(errors, f"expected validation error for {label}")
                    self.assertTrue(
                        any(expected_substr in err for err in errors),
                        f"{label}: expected '{expected_substr}' in {errors}",
                    )

    def test_release_workflow_and_publish_script_hardening_contracts(self) -> None:
        ci_text = (REPO_ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        rel_text = (REPO_ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
        pub_text = (REPO_ROOT / "scripts" / "publish-release.sh").read_text(encoding="utf-8")

        checkout_versions = set(re.findall(r"actions/checkout@v\d+", ci_text + "\n" + rel_text))
        self.assertEqual(len(checkout_versions), 1, f"unaligned actions/checkout versions: {checkout_versions}")

        self.assertIn('if [[ "${TAG}" != "v${VERSION}" ]]; then', rel_text)
        self.assertIn("shasum -a 256 -c SHA256SUMS", rel_text)
        self.assertIn("lipo -archs", rel_text)

        idx_auth = pub_text.find("gh auth status")
        idx_check = pub_text.find("./scripts/check.sh")
        idx_build = pub_text.find("./scripts/build-release-dmg.sh")
        idx_lipo = pub_text.find("lipo -archs")
        idx_sha = pub_text.find("shasum -a 256 -c SHA256SUMS")
        idx_tag = pub_text.find('git tag -a "$TAG"')
        idx_push = pub_text.find('git push origin "$TAG"')
        self.assertTrue(
            0 < idx_auth < idx_build < idx_lipo < idx_sha < idx_tag < idx_push,
            "publish-release.sh must verify gh auth, build, lipo -archs, and SHA256SUMS before tagging/pushing",
        )
        self.assertTrue(
            0 < idx_check < idx_build,
            "publish-release.sh must run ./scripts/check.sh before building or tagging",
        )


if __name__ == "__main__":
    unittest.main()
