#!/usr/bin/env python3
"""AgentScaffold 任务门禁、报告防伪与 PR Gate 单元测试。"""

from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

REPO_ROOT = Path(__file__).resolve().parents[2]
SCRIPTS_DIR = REPO_ROOT / "scripts"
VERIFY_SCRIPT = SCRIPTS_DIR / "verify-tasks.py"
GENERATE_SCRIPT = SCRIPTS_DIR / "generate-e2e-report.py"
NEW_TASK_SCRIPT = SCRIPTS_DIR / "new-task.sh"


def _write(path: Path, content: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


def _run_py(script: Path, *args: str, cwd: Path = REPO_ROOT) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [sys.executable, str(script), *args],
        cwd=cwd,
        capture_output=True,
        text=True,
    )


def _create_valid_task(task_dir: Path, include_manual: bool = False) -> None:
    _write(
        task_dir / "01-clarification.md",
        "\n".join(
            [
                f"- Task-ID: {task_dir.name}",
                "- Status: Confirmed",
                "- Confirmed-By: @alice",
                "- Confirmed-At: 2026-12-29",
                "",
                "# 01 需求澄清",
                "",
                "## 目标定义",
                "- 支持用户登录。",
                "",
            ]
        ),
    )

    ac_rows = [
        "| AC-01 | REQ-01 | 正确凭证登录成功 | e2e | - |",
    ]
    req_rows = [
        "| REQ-01 | 用户名密码登录 | P0 |",
    ]
    task_rows = [
        "| TASK-01 | REQ-01 | 实现登录接口 | src/auth.py |",
    ]
    if include_manual:
        req_rows.append("| REQ-02 | 视觉间距符合设计稿 | P1 |")
        task_rows.append("| TASK-02 | REQ-02 | 调整登录卡片样式 | src/ui.css |")
        ac_rows.append("| AC-02 | REQ-02 | 真机大屏视觉对齐 | manual | 需真机人工核验字体渲染 |")

    _write(
        task_dir / "02-requirements.md",
        "\n".join(
            [
                f"- Task-ID: {task_dir.name}",
                "- Status: Approved",
                "- Approved-By: @alice",
                "- Approved-At: 2026-12-29",
                "",
                "# 02 需求文档",
                "",
                "## 需求清单",
                "",
                "| REQ-ID | 需求描述 | 优先级 |",
                "| --- | --- | --- |",
                *req_rows,
                "",
                "## 验收标准",
                "",
                "| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |",
                "| --- | --- | --- | --- | --- |",
                *ac_rows,
                "",
            ]
        ),
    )

    _write(
        task_dir / "03-execution-plan.md",
        "\n".join(
            [
                f"- Task-ID: {task_dir.name}",
                "",
                "# 03 执行计划",
                "",
                "## 执行步骤",
                "",
                "| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |",
                "| --- | --- | --- | --- |",
                *task_rows,
                "",
            ]
        ),
    )

    _write(
        task_dir / "04-acceptance.md",
        "\n".join(
            [
                f"- Task-ID: {task_dir.name}",
                "- Status: Frozen",
                "",
                "# 04 验收文档",
                "",
                "## 验收清单",
                "",
                "| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |",
                "| --- | --- | --- | --- | --- |",
                *ac_rows,
                "",
            ]
        ),
    )

    _write(task_dir / "evidence" / "AC-01.log", "PASS: login returned 200 OK\n")
    _write(
        task_dir / "evidence" / "e2e-results.json",
        json.dumps(
            {
                "runner": "shell",
                "command": "./scripts/e2e-project.sh " + str(task_dir),
                "executed_at": "2026-12-29T12:00:00Z",
                "results": [
                    {
                        "ac_id": "AC-01",
                        "status": "PASS",
                        "log": "evidence/AC-01.log",
                        "summary": "登录成功",
                    }
                ],
            },
            ensure_ascii=False,
            indent=2,
        ),
    )

    if include_manual:
        _write(task_dir / "evidence" / "AC-02-manual.md", "已核验真机截图，字体与间距一致。\n")
        _write(
            task_dir / "evidence" / "manual-signoff.json",
            json.dumps(
                {
                    "results": [
                        {
                            "ac_id": "AC-02",
                            "status": "PASS",
                            "verified_by": "@bob",
                            "verified_at": "2026-12-29",
                            "evidence": "evidence/AC-02-manual.md",
                            "summary": "视觉确认通过",
                        }
                    ]
                },
                ensure_ascii=False,
                indent=2,
            ),
        )

    proc = _run_py(GENERATE_SCRIPT, str(task_dir))
    assert proc.returncode == 0, f"报告生成失败: {proc.stdout}\n{proc.stderr}"


class TaskGatesTest(unittest.TestCase):
    def test_happy_path_e2e_only(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "docs" / "tasks" / "0001-user-login"
            _create_valid_task(task_dir, include_manual=False)
            res = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertEqual(res.returncode, 0, res.stderr)

    def test_happy_path_with_approved_manual(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "docs" / "tasks" / "0002-login-ui"
            _create_valid_task(task_dir, include_manual=True)
            res = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertEqual(res.returncode, 0, res.stderr)

    def test_fails_when_clarification_or_requirements_draft(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0001-draft"
            _create_valid_task(task_dir)
            p1 = task_dir / "01-clarification.md"
            p1.write_text(p1.read_text(encoding="utf-8").replace("Confirmed", "Draft"), encoding="utf-8")
            p2 = task_dir / "02-requirements.md"
            p2.write_text(p2.read_text(encoding="utf-8").replace("Approved", "Draft"), encoding="utf-8")
            res = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("01-clarification.md", res.stderr)
            self.assertIn("02-requirements.md", res.stderr)

    def test_fails_when_req_missing_in_execution_plan(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0001-missing-task"
            _create_valid_task(task_dir, include_manual=True)
            p3 = task_dir / "03-execution-plan.md"
            lines = [ln for ln in p3.read_text(encoding="utf-8").splitlines() if "TASK-02" not in ln]
            p3.write_text("\n".join(lines) + "\n", encoding="utf-8")
            res = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("REQ-02", res.stderr)

    def test_fails_when_acceptance_diverges_from_requirements(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0001-drift"
            _create_valid_task(task_dir)
            p4 = task_dir / "04-acceptance.md"
            p4.write_text(
                p4.read_text(encoding="utf-8").replace("正确凭证登录成功", "随便改写的描述"),
                encoding="utf-8",
            )
            res = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("不一致", res.stderr)

    def test_fails_when_manual_reason_is_placeholder(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0001-bad-manual"
            _create_valid_task(task_dir, include_manual=True)
            for name in ("02-requirements.md", "04-acceptance.md"):
                p = task_dir / name
                p.write_text(
                    p.read_text(encoding="utf-8").replace("需真机人工核验字体渲染", "-"),
                    encoding="utf-8",
                )
            res = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("manual", res.stderr)

    def test_fails_when_report_hand_edited(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0001-tampered"
            _create_valid_task(task_dir)
            report = task_dir / "05-e2e-report.md"
            report.write_text(report.read_text(encoding="utf-8") + "\n手动追加\n", encoding="utf-8")
            res = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("05-e2e-report.md", res.stderr)

    def test_fails_on_path_traversal_and_empty_log(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            outside = Path(tmp) / "secret.log"
            outside.write_text("not allowed\n", encoding="utf-8")
            task_dir = Path(tmp) / "0001-traversal"
            _create_valid_task(task_dir)

            results_path = task_dir / "evidence" / "e2e-results.json"
            data = json.loads(results_path.read_text(encoding="utf-8"))
            data["results"][0]["log"] = "../secret.log"
            results_path.write_text(json.dumps(data), encoding="utf-8")

            res = _run_py(GENERATE_SCRIPT, str(task_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("上级目录", res.stderr)

            data["results"][0]["log"] = "evidence/AC-01.log"
            results_path.write_text(json.dumps(data), encoding="utf-8")
            (task_dir / "evidence" / "AC-01.log").write_text("", encoding="utf-8")
            res_empty = _run_py(GENERATE_SCRIPT, str(task_dir))
            self.assertNotEqual(res_empty.returncode, 0)
            self.assertIn("为空", res_empty.stderr)

    def test_fails_when_ac_status_is_fail(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0001-fail"
            _create_valid_task(task_dir)
            results_path = task_dir / "evidence" / "e2e-results.json"
            data = json.loads(results_path.read_text(encoding="utf-8"))
            data["results"][0]["status"] = "FAIL"
            results_path.write_text(json.dumps(data), encoding="utf-8")

            gen = _run_py(GENERATE_SCRIPT, str(task_dir))
            self.assertNotEqual(gen.returncode, 0)
            verify = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertNotEqual(verify.returncode, 0)
            self.assertIn("FAIL", verify.stderr)

    def test_pr_gate_modes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            self._git(repo, "init", "-b", "main")
            self._git(repo, "config", "user.email", "test@example.com")
            self._git(repo, "config", "user.name", "Tester")

            _write(repo / "README.md", "# init\n")
            _write(repo / "src" / "app.py", "x = 1\n")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "chore: init")

            # 1) 纯文档 PR 放行
            self._git(repo, "checkout", "-b", "docs-only")
            _write(repo / "README.md", "# updated\n")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "docs: update readme")
            res = _run_py(
                VERIFY_SCRIPT, "--pr-gate", "--base", "main", "--head", "HEAD", "--repo-root", str(repo)
            )
            self.assertEqual(res.returncode, 0, res.stderr)

            # 2) 改代码不带任务目录应失败
            self._git(repo, "checkout", "-b", "code-no-task", "main")
            _write(repo / "src" / "app.py", "x = 2\n")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "fix: bump x")
            res_fail = _run_py(
                VERIFY_SCRIPT, "--pr-gate", "--base", "main", "--head", "HEAD", "--repo-root", str(repo)
            )
            self.assertNotEqual(res_fail.returncode, 0)

            # 3) 带 skip-task-docs 标签放行
            res_label = _run_py(
                VERIFY_SCRIPT,
                "--pr-gate",
                "--base",
                "main",
                "--head",
                "HEAD",
                "--labels",
                "skip-task-docs",
                "--repo-root",
                str(repo),
            )
            self.assertEqual(res_label.returncode, 0, res_label.stderr)

            # 4) 带完整合法任务目录放行
            _create_valid_task(repo / "docs" / "tasks" / "0001-bump-x")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "feat: add task docs")
            res_ok = _run_py(
                VERIFY_SCRIPT, "--pr-gate", "--base", "main", "--head", "HEAD", "--repo-root", str(repo)
            )
            self.assertEqual(res_ok.returncode, 0, res_ok.stderr)

    def test_new_task_script_creates_templates(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            fake_repo = Path(tmp) / "repo"
            shutil.copytree(REPO_ROOT / "docs" / "tasks" / ".templates", fake_repo / "docs" / "tasks" / ".templates")
            (fake_repo / "scripts").mkdir(parents=True)
            shutil.copy2(NEW_TASK_SCRIPT, fake_repo / "scripts" / "new-task.sh")

            proc = subprocess.run(
                ["bash", str(fake_repo / "scripts" / "new-task.sh"), "0007", "demo-task"],
                capture_output=True,
                text=True,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            created = fake_repo / "docs" / "tasks" / "0007-demo-task"
            self.assertTrue((created / "evidence").is_dir())
            for name in ("01-clarification.md", "02-requirements.md", "03-execution-plan.md", "04-acceptance.md"):
                content = (created / name).read_text(encoding="utf-8")
                self.assertIn("0007-demo-task", content)
                self.assertNotIn("{{TASK_ID}}", content)

    def test_e2e_sh_updates_report_even_when_runner_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            fake_repo = Path(tmp) / "repo"
            (fake_repo / "scripts").mkdir(parents=True)
            for name in ("e2e.sh", "generate-e2e-report.py", "task_contract.py"):
                shutil.copy2(SCRIPTS_DIR / name, fake_repo / "scripts" / name)
            task_dir = fake_repo / "docs" / "tasks" / "0001-e2e-runner"
            _create_valid_task(task_dir)

            runner = fake_repo / "scripts" / "e2e-project.sh"
            _write(
                runner,
                """#!/usr/bin/env bash
set -euo pipefail
TASK_DIR="$1"
MODE="${MOCK_E2E_MODE:-pass}"
echo "mock run: $MODE" > "$TASK_DIR/evidence/AC-01.log"
STATUS="PASS"
RC=0
if [ "$MODE" = "fail" ]; then
  STATUS="FAIL"
  RC=1
fi
cat > "$TASK_DIR/evidence/e2e-results.json" <<JSON
{
  "runner": "mock",
  "command": "./scripts/e2e-project.sh $TASK_DIR",
  "executed_at": "2026-12-29T12:00:00Z",
  "results": [
    {"ac_id": "AC-01", "status": "$STATUS", "log": "evidence/AC-01.log", "summary": "$MODE"}
  ]
}
JSON
exit "$RC"
""",
            )
            runner.chmod(0o755)

            pass_env = os.environ.copy()
            pass_env["MOCK_E2E_MODE"] = "pass"
            pass_proc = subprocess.run(
                ["bash", str(fake_repo / "scripts" / "e2e.sh"), str(task_dir)],
                capture_output=True,
                text=True,
                env=pass_env,
            )
            self.assertEqual(pass_proc.returncode, 0, pass_proc.stderr)
            self.assertIn("Overall: **PASS**", (task_dir / "05-e2e-report.md").read_text(encoding="utf-8"))

            fail_env = os.environ.copy()
            fail_env["MOCK_E2E_MODE"] = "fail"
            fail_proc = subprocess.run(
                ["bash", str(fake_repo / "scripts" / "e2e.sh"), str(task_dir)],
                capture_output=True,
                text=True,
                env=fail_env,
            )
            self.assertNotEqual(fail_proc.returncode, 0)
            self.assertIn("Overall: **FAIL**", (task_dir / "05-e2e-report.md").read_text(encoding="utf-8"))

    def test_rejects_evidence_outside_subdir_or_reserved_json(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0001-bad-evidence"
            _create_valid_task(task_dir)
            results_path = task_dir / "evidence" / "e2e-results.json"

            for bad_path in ("04-acceptance.md", "evidence/e2e-results.json"):
                data = json.loads(results_path.read_text(encoding="utf-8"))
                data["results"][0]["log"] = bad_path
                results_path.write_text(json.dumps(data), encoding="utf-8")
                res = _run_py(GENERATE_SCRIPT, str(task_dir))
                self.assertNotEqual(res.returncode, 0, f"应拒绝路径: {bad_path}")

    def test_escaped_pipe_in_acceptance_description(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0001-pipe"
            _create_valid_task(task_dir)
            for name in ("02-requirements.md", "04-acceptance.md"):
                p = task_dir / name
                p.write_text(
                    p.read_text(encoding="utf-8").replace("正确凭证登录成功", r"支持 A \| B 格式"),
                    encoding="utf-8",
                )
            gen = _run_py(GENERATE_SCRIPT, str(task_dir))
            self.assertEqual(gen.returncode, 0, gen.stderr)
            verify = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertEqual(verify.returncode, 0, verify.stderr)

    def test_rejects_invalid_dir_name_task_id_and_calendar_date(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            bad_dir = Path(tmp) / "login-fix"
            _create_valid_task(bad_dir)
            res_dir = _run_py(VERIFY_SCRIPT, "--task", str(bad_dir))
            self.assertNotEqual(res_dir.returncode, 0)
            self.assertIn("不符合 <id>-<slug> 规范", res_dir.stderr)

            good_dir = Path(tmp) / "0001-meta-check"
            _create_valid_task(good_dir)
            p1 = good_dir / "01-clarification.md"
            p1.write_text(
                p1.read_text(encoding="utf-8")
                .replace("- Task-ID: 0001-meta-check", "- Task-ID: 9999-wrong")
                .replace("2026-12-29", "2026-99-99"),
                encoding="utf-8",
            )
            res_meta = _run_py(VERIFY_SCRIPT, "--task", str(good_dir))
            self.assertNotEqual(res_meta.returncode, 0)
            self.assertIn("Task-ID", res_meta.stderr)
            self.assertIn("2026-99-99", res_meta.stderr)

    def test_generate_report_from_relative_dot_cwd(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "docs" / "tasks" / "0003-rel-dot"
            _create_valid_task(task_dir)
            gen = _run_py(GENERATE_SCRIPT, ".", cwd=task_dir)
            self.assertEqual(gen.returncode, 0, gen.stderr)
            report = (task_dir / "05-e2e-report.md").read_text(encoding="utf-8")
            self.assertIn("# 05 E2E 验收报告（0003-rel-dot）", report)
            verify = _run_py(VERIFY_SCRIPT, "--all", "--repo-root", tmp)
            self.assertEqual(verify.returncode, 0, verify.stderr)

    def test_pr_gate_dot_paths_unicode_renames_and_hyphen_label(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            self._git(repo, "init", "-b", "main")
            self._git(repo, "config", "user.email", "test@example.com")
            self._git(repo, "config", "user.name", "Tester")

            _write(repo / "src" / "app.py", "x = 1\n")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "chore: init")

            # 点号豁免路径 + 中文路径应全部放行
            self._git(repo, "checkout", "-b", "exempt-dot-and-cn")
            _write(repo / ".out-of-scope" / "foo.md", "# non-goal\n")
            _write(repo / ".gitignore", "*.log\n")
            _write(repo / ".github" / "PULL_REQUEST_TEMPLATE.md", "# pr\n")
            _write(repo / "docs" / "adr" / "0001-架构选型.md", "# adr\n")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "docs: dot and unicode exempt paths")
            res_exempt = _run_py(
                VERIFY_SCRIPT, "--pr-gate", "--base", "main", "--head", "HEAD", "--repo-root", str(repo)
            )
            self.assertEqual(res_exempt.returncode, 0, res_exempt.stderr)

            # .docs/tasks/... 不得误判为合法任务目录
            self._git(repo, "checkout", "-b", "fake-dot-docs", "main")
            _write(repo / ".docs" / "tasks" / "0001-fake" / "x.md", "fake\n")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "chore: fake dot docs")
            res_fake = _run_py(
                VERIFY_SCRIPT, "--pr-gate", "--base", "main", "--head", "HEAD", "--repo-root", str(repo)
            )
            self.assertNotEqual(res_fake.returncode, 0)

            # git mv 源码至豁免目录不得绕过门禁
            self._git(repo, "checkout", "-b", "rename-bypass", "main")
            (repo / "docs" / "adr").mkdir(parents=True, exist_ok=True)
            self._git(repo, "mv", "src/app.py", "docs/adr/moved.md")
            self._git(repo, "commit", "-m", "refactor: move code")
            res_mv = _run_py(
                VERIFY_SCRIPT,
                "--pr-gate",
                "--base",
                "main",
                "--head",
                "HEAD",
                "--labels=-wip",
                "--repo-root",
                str(repo),
            )
            self.assertNotEqual(res_mv.returncode, 0)
            self.assertNotIn("unrecognized arguments", res_mv.stderr)
            self.assertIn("src/app.py", res_mv.stderr)

    def test_json_null_fields_and_crlf_handling(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0001-null-fields"
            _create_valid_task(task_dir, include_manual=True)

            e2e_json = task_dir / "evidence" / "e2e-results.json"
            e2e_data = json.loads(e2e_json.read_text(encoding="utf-8"))
            e2e_data["runner"] = None
            e2e_data["executed_at"] = None
            e2e_data["results"][0]["summary"] = None
            e2e_json.write_text(json.dumps(e2e_data), encoding="utf-8")

            manual_json = task_dir / "evidence" / "manual-signoff.json"
            manual_data = json.loads(manual_json.read_text(encoding="utf-8"))
            manual_data["results"][0]["verified_by"] = None
            manual_json.write_text(json.dumps(manual_data), encoding="utf-8")

            res = _run_py(GENERATE_SCRIPT, str(task_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("runner", res.stderr)
            self.assertIn("executed_at", res.stderr)
            self.assertIn("verified_by", res.stderr)
            report = (task_dir / "05-e2e-report.md").read_text(encoding="utf-8")
            self.assertNotIn("`None`", report)
            self.assertNotIn("签收: None", report)

            # CRLF 摘要与命令往返生成与校验应一致
            crlf_dir = Path(tmp) / "0002-crlf"
            _create_valid_task(crlf_dir)
            crlf_json = crlf_dir / "evidence" / "e2e-results.json"
            crlf_data = json.loads(crlf_json.read_text(encoding="utf-8"))
            crlf_data["command"] = "curl -i http://localhost\r\n--silent"
            crlf_data["results"][0]["summary"] = "line1\r\nline2\rline3"
            crlf_json.write_text(json.dumps(crlf_data), encoding="utf-8")
            gen = _run_py(GENERATE_SCRIPT, str(crlf_dir))
            self.assertEqual(gen.returncode, 0, gen.stderr)
            verify = _run_py(VERIFY_SCRIPT, "--task", str(crlf_dir))
            self.assertEqual(verify.returncode, 0, verify.stderr)

    def test_result_map_edge_cases(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0001-map-edges"
            _create_valid_task(task_dir)

            # 无 manual 项时出现多余 manual-signoff.json
            extra_manual = task_dir / "evidence" / "manual-signoff.json"
            _write(extra_manual, json.dumps({"results": []}))
            res_extra = _run_py(GENERATE_SCRIPT, str(task_dir))
            self.assertNotEqual(res_extra.returncode, 0)
            self.assertIn("多余的 evidence/manual-signoff.json", res_extra.stderr)
            extra_manual.unlink()

            # 重复 ac_id 与未登记 ac_id
            e2e_json = task_dir / "evidence" / "e2e-results.json"
            orig = json.loads(e2e_json.read_text(encoding="utf-8"))
            dup = json.loads(json.dumps(orig))
            dup["results"].append(dup["results"][0])
            dup["results"].append({"ac_id": "AC-99", "status": "PASS", "log": "evidence/AC-01.log"})
            e2e_json.write_text(json.dumps(dup), encoding="utf-8")
            res_dup = _run_py(GENERATE_SCRIPT, str(task_dir))
            self.assertNotEqual(res_dup.returncode, 0)
            self.assertIn("重复结果", res_dup.stderr)
            self.assertIn("未在 04-acceptance.md 登记", res_dup.stderr)

            # manual-signoff.json 中塞入 e2e 条目
            manual_dir = Path(tmp) / "0002-wrong-mode"
            _create_valid_task(manual_dir, include_manual=True)
            m_json = manual_dir / "evidence" / "manual-signoff.json"
            m_data = json.loads(m_json.read_text(encoding="utf-8"))
            m_data["results"].append({"ac_id": "AC-01", "status": "PASS"})
            m_json.write_text(json.dumps(m_data), encoding="utf-8")
            res_mode = _run_py(GENERATE_SCRIPT, str(manual_dir))
            self.assertNotEqual(res_mode.returncode, 0)
            self.assertIn("不应包含非 manual 条目", res_mode.stderr)

    def test_e2e_sh_clears_stale_results_and_checks_executable_hooks(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            fake_repo = Path(tmp) / "repo"
            (fake_repo / "scripts").mkdir(parents=True)
            for name in ("e2e.sh", "check.sh", "generate-e2e-report.py", "verify-tasks.py", "task_contract.py"):
                shutil.copy2(SCRIPTS_DIR / name, fake_repo / "scripts" / name)
            task_dir = fake_repo / "docs" / "tasks" / "0001-stale-check"
            _create_valid_task(task_dir)

            # 非可执行 e2e-project.sh 应快速失败
            e2e_runner = fake_repo / "scripts" / "e2e-project.sh"
            _write(e2e_runner, "#!/usr/bin/env bash\nexit 0\n")
            e2e_runner.chmod(0o644)
            non_exec_e2e = subprocess.run(
                ["bash", str(fake_repo / "scripts" / "e2e.sh"), str(task_dir)],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(non_exec_e2e.returncode, 0)
            self.assertIn("不可执行", non_exec_e2e.stderr)

            # 崩溃且未重写 JSON 时，必须清掉旧 PASS 证据并生成 FAIL 报告
            _write(e2e_runner, "#!/usr/bin/env bash\nexit 2\n")
            e2e_runner.chmod(0o755)
            crash_proc = subprocess.run(
                ["bash", str(fake_repo / "scripts" / "e2e.sh"), str(task_dir)],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(crash_proc.returncode, 0)
            self.assertFalse((task_dir / "evidence" / "e2e-results.json").exists())
            crash_report = (task_dir / "05-e2e-report.md").read_text(encoding="utf-8")
            self.assertIn("Overall: **FAIL**", crash_report)
            self.assertIn("- Runner: `MISSING`", crash_report)
            self.assertNotIn("仅人工验收", crash_report)
            self.assertNotIn("- Runner: `manual`", crash_report)

            # 非可执行 check-project.sh 应快速失败（独立干净仓，避免被上面崩溃任务的 FAIL 挡在 step 4）
            fake_check_repo = Path(tmp) / "check-repo"
            (fake_check_repo / "scripts" / "tests").mkdir(parents=True)
            _write(
                fake_check_repo / "scripts" / "tests" / "test_ok.py",
                "import unittest\nclass Ok(unittest.TestCase):\n    def test_ok(self): pass\n",
            )
            for name in ("check.sh", "verify-tasks.py", "task_contract.py"):
                shutil.copy2(SCRIPTS_DIR / name, fake_check_repo / "scripts" / name)
            check_hook = fake_check_repo / "scripts" / "check-project.sh"
            _write(check_hook, "#!/usr/bin/env bash\nexit 0\n")
            check_hook.chmod(0o644)
            non_exec_check = subprocess.run(
                ["bash", str(fake_check_repo / "scripts" / "check.sh")],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(non_exec_check.returncode, 0)
            self.assertIn("不可执行", non_exec_check.stderr)

    def test_new_task_rejects_multiline_slug(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            fake_repo = Path(tmp) / "repo"
            shutil.copytree(REPO_ROOT / "docs" / "tasks" / ".templates", fake_repo / "docs" / "tasks" / ".templates")
            (fake_repo / "scripts").mkdir(parents=True)
            shutil.copy2(NEW_TASK_SCRIPT, fake_repo / "scripts" / "new-task.sh")

            proc = subprocess.run(
                ["bash", str(fake_repo / "scripts" / "new-task.sh"), "0008", "demo\n/../../escape"],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(proc.returncode, 0)
            self.assertFalse((fake_repo / "escape").exists())

    def test_rejects_symlink_task_dir_and_symlink_evidence_dir(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "repo"
            repo.mkdir()
            self._git(repo, "init", "-b", "main")
            self._git(repo, "config", "user.email", "test@example.com")
            self._git(repo, "config", "user.name", "Tester")

            old_task = repo / "docs" / "tasks" / "0001-old"
            _create_valid_task(old_task)
            _write(repo / "src" / "app.py", "x = 1\n")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "feat: add old task")

            # 符号链接任务目录必须被 --task / --all / --pr-gate 全部拦截
            self._git(repo, "checkout", "-b", "symlink-bypass")
            link_task = repo / "docs" / "tasks" / "0002-new"
            link_task.symlink_to("0001-old")
            _write(repo / "src" / "app.py", "x = 2\n")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "feat: symlink bypass")

            res_single = _run_py(VERIFY_SCRIPT, "--task", str(link_task))
            self.assertNotEqual(res_single.returncode, 0)
            self.assertIn("符号链接", res_single.stderr)

            res_all = _run_py(VERIFY_SCRIPT, "--all", "--repo-root", str(repo))
            self.assertNotEqual(res_all.returncode, 0)
            self.assertIn("符号链接", res_all.stderr)

            res_pr = _run_py(
                VERIFY_SCRIPT, "--pr-gate", "--base", "main", "--head", "HEAD", "--repo-root", str(repo)
            )
            self.assertNotEqual(res_pr.returncode, 0)
            self.assertIn("符号链接", res_pr.stderr)

            # 符号链接 evidence/ -> . 不得绕过边界检查引用 04-acceptance.md
            ev_task = Path(tmp) / "0003-ev-symlink"
            _create_valid_task(ev_task)
            shutil.rmtree(ev_task / "evidence")
            (ev_task / "evidence").symlink_to(".")
            _write(
                ev_task / "e2e-results.json",
                json.dumps(
                    {
                        "runner": "shell",
                        "command": "echo fake",
                        "executed_at": "2026-12-29T12:00:00Z",
                        "results": [
                            {"ac_id": "AC-01", "status": "PASS", "log": "evidence/04-acceptance.md"}
                        ],
                    }
                ),
            )
            res_ev = _run_py(GENERATE_SCRIPT, str(ev_task))
            self.assertNotEqual(res_ev.returncode, 0)
            self.assertIn("evidence/ 目录内", res_ev.stderr)

    def test_pure_manual_task_skips_project_runner(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            fake_repo = Path(tmp) / "repo"
            (fake_repo / "scripts").mkdir(parents=True)
            for name in ("e2e.sh", "generate-e2e-report.py", "verify-tasks.py", "task_contract.py"):
                shutil.copy2(SCRIPTS_DIR / name, fake_repo / "scripts" / name)
            task_dir = fake_repo / "docs" / "tasks" / "0001-manual-only"
            _write(
                task_dir / "01-clarification.md",
                f"- Task-ID: {task_dir.name}\n- Status: Confirmed\n- Confirmed-By: @alice\n- Confirmed-At: 2026-12-29\n",
            )
            req_ac = "| AC-01 | REQ-01 | 人工核验大屏渲染 | manual | 仅真机可验证 |"
            _write(
                task_dir / "02-requirements.md",
                "\n".join(
                    [
                        f"- Task-ID: {task_dir.name}",
                        "- Status: Approved",
                        "- Approved-By: @alice",
                        "- Approved-At: 2026-12-29",
                        "",
                        "## 需求清单",
                        "| REQ-ID | 需求描述 | 优先级 |",
                        "| --- | --- | --- |",
                        "| REQ-01 | 视觉对齐 | P1 |",
                        "",
                        "## 验收标准",
                        "| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |",
                        "| --- | --- | --- | --- | --- |",
                        req_ac,
                    ]
                ),
            )
            _write(
                task_dir / "03-execution-plan.md",
                "\n".join(
                    [
                        f"- Task-ID: {task_dir.name}",
                        "",
                        "## 执行步骤",
                        "| TASK-ID | 关联 REQ | 执行内容 | 涉及文件 |",
                        "| --- | --- | --- | --- |",
                        "| TASK-01 | REQ-01 | 调整样式 | src/ui.css |",
                    ]
                ),
            )
            _write(
                task_dir / "04-acceptance.md",
                "\n".join(
                    [
                        f"- Task-ID: {task_dir.name}",
                        "- Status: Frozen",
                        "",
                        "## 验收清单",
                        "| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |",
                        "| --- | --- | --- | --- | --- |",
                        req_ac,
                    ]
                ),
            )
            _write(task_dir / "evidence" / "AC-01-manual.md", "已真机核验通过\n")
            _write(
                task_dir / "evidence" / "manual-signoff.json",
                json.dumps(
                    {
                        "results": [
                            {
                                "ac_id": "AC-01",
                                "status": "PASS",
                                "verified_by": "@bob",
                                "verified_at": "2026-12-29",
                                "evidence": "evidence/AC-01-manual.md",
                            }
                        ]
                    }
                ),
            )
            runner = fake_repo / "scripts" / "e2e-project.sh"
            _write(runner, "#!/usr/bin/env bash\necho '{}' > \"$1/evidence/e2e-results.json\"\nexit 1\n")
            runner.chmod(0o755)

            proc = subprocess.run(
                ["bash", str(fake_repo / "scripts" / "e2e.sh"), str(task_dir)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            self.assertFalse((task_dir / "evidence" / "e2e-results.json").exists())
            verify = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertEqual(verify.returncode, 0, verify.stderr)

    def test_requirements_req_to_ac_coverage_and_deduped_04_errors(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0001-req-ac"
            _create_valid_task(task_dir)
            p2 = task_dir / "02-requirements.md"
            p2_text = p2.read_text(encoding="utf-8")
            p2_text = p2_text.replace(
                "| REQ-01 | 用户名密码登录 | P0 |",
                "| REQ-01 | 用户名密码登录 | P0 |\n| REQ-02 | 登出清理会话 | P1 |",
            ).replace(
                "| AC-01 | REQ-01 | 正确凭证登录成功 | e2e | - |",
                "| AC-01 | REQ-01 | 正确凭证登录成功 | e2e | - |\n| AC-02 | REQ-99 | 悬空引用测试 | e2e | - |",
            )
            p2.write_text(p2_text, encoding="utf-8")

            res = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertNotEqual(res.returncode, 0)
            self.assertIn("未被任何 AC 覆盖: REQ-02", res.stderr)
            self.assertIn("引用了不存在的 REQ: REQ-99", res.stderr)

            # 04-acceptance.md 解析错误不得重复输出两遍
            bad_04 = Path(tmp) / "0002-dedup-04"
            _create_valid_task(bad_04, include_manual=True)
            p4 = bad_04 / "04-acceptance.md"
            p4.write_text(
                p4.read_text(encoding="utf-8").replace("需真机人工核验字体渲染", "-"),
                encoding="utf-8",
            )
            res_dedup = _run_py(VERIFY_SCRIPT, "--task", str(bad_04))
            self.assertNotEqual(res_dedup.returncode, 0)
            err_line = "04-acceptance.md AC-02: manual 条目必须填写非占位的人工豁免理由"
            self.assertEqual(res_dedup.stderr.count(err_line), 1, res_dedup.stderr)

    def test_command_with_pipe_not_escaped_in_summary_inline_code(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0001-pipe-cmd"
            _create_valid_task(task_dir)
            e2e_json = task_dir / "evidence" / "e2e-results.json"
            data = json.loads(e2e_json.read_text(encoding="utf-8"))
            data["command"] = "pytest tests/e2e | tee evidence/AC-01.log"
            e2e_json.write_text(json.dumps(data), encoding="utf-8")

            gen = _run_py(GENERATE_SCRIPT, str(task_dir))
            self.assertEqual(gen.returncode, 0, gen.stderr)
            report = (task_dir / "05-e2e-report.md").read_text(encoding="utf-8")
            self.assertIn("- Command: `pytest tests/e2e | tee evidence/AC-01.log`", report)
            self.assertNotIn(r"\| tee", report)
            verify = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertEqual(verify.returncode, 0, verify.stderr)

    def test_non_utf8_json_and_pr_merge_parent_diff(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            # 非 UTF-8 字节写入 e2e-results.json 不应抛出未捕获异常，应覆写 FAIL/MISSING 报告
            repo_root = Path(tmp) / "utf8-repo"
            task_dir = repo_root / "docs" / "tasks" / "0001-bad-utf8"
            _create_valid_task(task_dir)
            (task_dir / "evidence" / "e2e-results.json").write_bytes(b"\xff\xfe\x80")

            gen = _run_py(GENERATE_SCRIPT, str(task_dir))
            self.assertNotEqual(gen.returncode, 0)
            self.assertNotIn("Traceback", gen.stderr)
            report = (task_dir / "05-e2e-report.md").read_text(encoding="utf-8")
            self.assertIn("Overall: **FAIL**", report)
            self.assertIn("- Runner: `MISSING`", report)

            verify_all = _run_py(VERIFY_SCRIPT, "--all", "--repo-root", str(repo_root))
            self.assertNotEqual(verify_all.returncode, 0)
            self.assertNotIn("Traceback", verify_all.stderr)
            self.assertIn("[FAIL] docs/tasks/0001-bad-utf8", verify_all.stderr)

            # 模拟 PR 合并提交：main 已合入 0001-other，PR 分支仅改代码时不得借用 main 的任务目录
            repo = Path(tmp) / "merge-repo"
            repo.mkdir()
            self._git(repo, "init", "-b", "main")
            self._git(repo, "config", "user.email", "test@example.com")
            self._git(repo, "config", "user.name", "Tester")
            _write(repo / "src" / "app.py", "x = 1\n")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "chore: init")

            self._git(repo, "checkout", "-b", "pr-code-only")
            _write(repo / "src" / "app.py", "x = 2\n")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "fix: change code without task dir")

            self._git(repo, "checkout", "main")
            _create_valid_task(repo / "docs" / "tasks" / "0001-other")
            self._git(repo, "add", ".")
            self._git(repo, "commit", "-m", "feat: unrelated task on main")
            self._git(repo, "merge", "--no-ff", "pr-code-only", "-m", "Merge pr-code-only")

            res_merge = _run_py(
                VERIFY_SCRIPT, "--pr-gate", "--base", "HEAD^1", "--head", "HEAD^2", "--repo-root", str(repo)
            )
            self.assertNotEqual(res_merge.returncode, 0)
            self.assertIn("src/app.py", res_merge.stderr)

    def test_rejects_zero_test_false_positive_logs(self) -> None:
        zero_logs = [
            ("go", "testing: warning: no tests to run\nPASS\nok\tdemo/e2e\t0.1s [no tests to run]\n"),
            ("rust", "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored\n"),
            ("pytest", "collected 0 items\n\nno tests ran in 0.01s\n"),
            ("unittest", "----------------------------------------------------------------------\nRan 0 tests in 0.000s\n\nOK\n"),
            ("js", "No tests found\n"),
        ]
        for name, log_body in zero_logs:
            with self.subTest(runner=name), tempfile.TemporaryDirectory() as tmp:
                task_dir = Path(tmp) / f"0001-zero-{name}"
                _create_valid_task(task_dir)
                (task_dir / "evidence" / "AC-01.log").write_text(log_body, encoding="utf-8")

                gen = _run_py(GENERATE_SCRIPT, str(task_dir))
                self.assertNotEqual(gen.returncode, 0, f"{name} 应拦截 0 用例空跑")
                self.assertIn("0 用例空跑特征", gen.stderr)

                verify = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
                self.assertNotEqual(verify.returncode, 0, f"{name} verify 应拦截 0 用例空跑")
                self.assertIn("0 用例空跑特征", verify.stderr)

        # Rust 多 target 输出中若既有 0 tests 又有真实执行的 >=1 tests，不应误报
        with tempfile.TemporaryDirectory() as tmp:
            task_dir = Path(tmp) / "0002-rust-multi-target"
            _create_valid_task(task_dir)
            (task_dir / "evidence" / "AC-01.log").write_text(
                "running 0 tests\ntest result: ok. 0 passed\nrunning 1 test\ntest e2e_ok ... ok\n",
                encoding="utf-8",
            )
            gen = _run_py(GENERATE_SCRIPT, str(task_dir))
            self.assertEqual(gen.returncode, 0, gen.stderr)
            verify = _run_py(VERIFY_SCRIPT, "--task", str(task_dir))
            self.assertEqual(verify.returncode, 0, verify.stderr)

    @staticmethod
    def _git(cwd: Path, *args: str) -> None:
        proc = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True)
        assert proc.returncode == 0, f"git {' '.join(args)} 失败: {proc.stderr}"


if __name__ == "__main__":
    unittest.main()
