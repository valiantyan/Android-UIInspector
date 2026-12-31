- Task-ID: 0015-wp15-shell-uid-app-process-helper
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0015-wp15-shell-uid-app-process-helper` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01, REQ-02, REQ-05 | `./scripts/build-agent.sh` 成功将 `agent-android/src/dev/aui/shell/` 编译打包进单一 `aui_agent.dex`（无新增 DEX 文件，`javac --release 11 -Xlint:unchecked -Werror` 通过），且 Host-JVM `AgentPureSelfTest` 全绿覆盖 ShellHelper 协议、多窗口树映射、节点 `recycle()`、全黑帧检测、`SecurityException`/`force_display_denied` 降级与生命周期退出守卫 | e2e | - |
| AC-02 | REQ-02, REQ-03, REQ-05 | `crates/inspector-adb` 离线单元测试全绿：`ShellHelperClient` 回环往返（含多窗口树、JPEG、只读属性与防抖 `PageChanged`）、模拟 `VirtualDisplay` 权限拒绝自动回退 `screencap`、模拟 Helper 崩溃自动回退既有 `uiautomator` 兜底路径、`screencap \| gzip -1` RGBA 转 PNG 编码与断连清理 | e2e | - |
| AC-03 | REQ-01, REQ-02, REQ-03, REQ-06 | Android 物理真机 `PFGM00` 连接公开 Release 包 `com.example.inspectordemo.release` 执行纯 ADB 只读降级实测：连续采集 >= 5 帧命中 `shell-helper` 与 `VirtualDisplay`，热帧 p50 `< 100 ms`，返回有效多窗口树与有效 JPEG 截屏，且会话断开后设备端无残留僵尸 `ShellHelperEntry` `app_process` 进程 | e2e | - |
| AC-04 | REQ-02, REQ-03, REQ-06 | Android 物理真机 `PFGM00` 连接 `com.example.inspectordemo.release` 触发确定性 `VirtualDisplay` 权限拒绝故障注入（`force_display_denied`）：断言无感降级成功返回有效 `UiAutomation` 树与有效截屏像素且 0 报错，会话断开后设备端无残留僵尸 `ShellHelperEntry` 进程 | e2e | - |
| AC-05 | REQ-03, REQ-06 | Android 物理真机 `PFGM00` 桌面 E2E 回归（`tests/coverage-gaps.e2e.ts` 覆盖 Release 只读降级 + `tests/desktop-inspector.e2e.ts` 覆盖 Debug 探针，仅使用公开 `sample-app`）全绿通过 | e2e | - |
| AC-06 | REQ-04, REQ-06 | 新增 `docs/adr/0009-shell-uid-app-process-readonly-fallback.md` 并同步更新 `docs/architecture.md` 与 `docs/invariants.md`；`CI=true ./scripts/check-project.sh`（`--locked`）全绿：版本号保持 `3.4.1`、`Cargo.lock` 零新增外部 crate、全仓所有生产文件 `< 1,000` 行（0 新增豁免） | e2e | - |
