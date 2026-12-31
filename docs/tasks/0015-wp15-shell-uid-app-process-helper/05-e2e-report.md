# 05 E2E 验收报告（0015-wp15-shell-uid-app-process-helper）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 6 | Passed: 6 | Failed: 0 | Missing: 0
- Runner: `command+desktop`
- Command: `./scripts/e2e-project.sh docs/tasks/0015-wp15-shell-uid-app-process-helper`
- Executed-At: `2026-12-31T09:08:54Z`
- Acceptance-SHA256: `2f5f2d5b23e11a3b5ee5f4d43abaef219bc346f7b8dceebd28fd56567b6ccd33`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-05 | `./scripts/build-agent.sh` 成功将 `agent-android/src/dev/aui/shell/` 编译打包进单一 `aui_agent.dex`（无新增 DEX 文件，`javac --release 11 -Xlint:unchecked -Werror` 通过），且 Host-JVM `AgentPureSelfTest` 全绿覆盖 ShellHelper 协议、多窗口树映射、节点 `recycle()`、全黑帧检测、`SecurityException`/`force_display_denied` 降级与生命周期退出守卫 | e2e | PASS | `evidence/AC-01.log` | 单一 aui_agent.dex 增量打包 dev/aui/shell/（无新增 DEX）且 Host-JVM AgentPureSelfTest 全绿覆盖 ShellHelper 协议、树映射、recycle()、黑帧检测、拒权降级与生命周期守卫 |
| AC-02 | REQ-02, REQ-03, REQ-05 | `crates/inspector-adb` 离线单元测试全绿：`ShellHelperClient` 回环往返（含多窗口树、JPEG、只读属性与防抖 `PageChanged`）、模拟 `VirtualDisplay` 权限拒绝自动回退 `screencap`、模拟 Helper 崩溃自动回退既有 `uiautomator` 兜底路径、`screencap \| gzip -1` RGBA 转 PNG 编码与断连清理 | e2e | PASS | `evidence/AC-02.log` | inspector-protocol 与 inspector-adb 离线单测全绿：ShellHelperClient 回环往返、VirtualDisplay 拒权回退 screencap、Helper 崩溃兜底 uiautomator、screencap \| gzip -1 RGBA 转 PNG 与 Shutdown 清理 |
| AC-03 | REQ-01, REQ-02, REQ-03, REQ-06 | Android 物理真机 `PFGM00` 连接公开 Release 包 `com.example.inspectordemo.release` 执行纯 ADB 只读降级实测：连续采集 >= 5 帧命中 `shell-helper` 与 `VirtualDisplay`，热帧 p50 `< 100 ms`，返回有效多窗口树与有效 JPEG 截屏，且会话断开后设备端无残留僵尸 `ShellHelperEntry` `app_process` 进程 | e2e | PASS | `evidence/AC-03.log` | Android 物理真机 PFGM00 连接公开 com.example.inspectordemo.release 连续 6 帧命中 shell-helper + VirtualDisplay，热帧 p50 < 100 ms，断连后 0 僵尸 ShellHelperEntry 进程 |
| AC-04 | REQ-02, REQ-03, REQ-06 | Android 物理真机 `PFGM00` 连接 `com.example.inspectordemo.release` 触发确定性 `VirtualDisplay` 权限拒绝故障注入（`force_display_denied`）：断言无感降级成功返回有效 `UiAutomation` 树与有效截屏像素且 0 报错，会话断开后设备端无残留僵尸 `ShellHelperEntry` 进程 | e2e | PASS | `evidence/AC-04.log` | Android 物理真机 PFGM00 对 com.example.inspectordemo.release 触发 force_display_denied 故障注入，无感降级 screencap 返回有效 UiAutomation 树 + 有效 PNG 且 0 报错、0 僵尸进程 |
| AC-05 | REQ-03, REQ-06 | Android 物理真机 `PFGM00` 桌面 E2E 回归（`tests/coverage-gaps.e2e.ts` 覆盖 Release 只读降级 + `tests/desktop-inspector.e2e.ts` 覆盖 Debug 探针，仅使用公开 `sample-app`）全绿通过 | e2e | PASS | `evidence/AC-05.log` | Android 物理真机 PFGM00 桌面 E2E 回归（tests/coverage-gaps.e2e.ts Release 只读降级 + tests/desktop-inspector.e2e.ts Debug 探针，仅使用公开 sample-app）全绿通过 |
| AC-06 | REQ-04, REQ-06 | 新增 `docs/adr/0009-shell-uid-app-process-readonly-fallback.md` 并同步更新 `docs/architecture.md` 与 `docs/invariants.md`；`CI=true ./scripts/check-project.sh`（`--locked`）全绿：版本号保持 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓所有生产文件 `< 1,000` 行（0 新增豁免） | e2e | PASS | `evidence/AC-06.log` | ADR-0009 与 architecture.md / invariants.md 同步更新、Cargo.lock 零新增外部 crate、版本号 3.4.1、全仓生产文件 < 1,000 行且 CI=true ./scripts/check-project.sh (--locked) 全绿 |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 2545 | `357210d1ea0e229c04ccb472e2ffaed86f5a1bfb36f8f4b77d05d59923b84f15` |
| AC-02 | `evidence/AC-02.log` | 9646 | `5a86bea3a836d31d25bab8d4f2ff3b66e1ff6f4ff43b7e3ec0b1570daf640227` |
| AC-03 | `evidence/AC-03.log` | 2207 | `d5fe19ab90ec0622e4bac9a26ff825a69dd8e4785e39be5025c265af40b4535e` |
| AC-04 | `evidence/AC-04.log` | 1127 | `b9d45fb6dc7cbf9395b10a5d310484297c6a8151c57035ec90a8b74bf1e38a60` |
| AC-05 | `evidence/AC-05.log` | 4036 | `6251a115b8a1ada63d9db81fa245110ed6ca677240e49dab883a3ef51daef867` |
| AC-06 | `evidence/AC-06.log` | 25080 | `4b97bf9709515719f88b678cacce9cec6dcff46392d4862eeef70f295d969acf` |
