- Task-ID: 0006-wp05-gates-release-and-sample-app-e2e
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0006-wp05-gates-release-and-sample-app-e2e` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | `./scripts/build-agent.sh --if-needed` 在资产与源码 SHA-256 一致时跳过重建、源码或资产变更时自动重建且不污染工作区；`crates/inspector-adb/build.rs` 监控探针源码变动并在源码新于嵌入资产时输出 `cargo:warning` | e2e | - |
| AC-02 | REQ-02 | `./scripts/check-project.sh` 机械校验全量 `docs/tasks/*/e2e-plan.json`（兼容历史 `0001`～`0005`）、三架构 `.so` ELF（`p_align == 0x4000` / `Agent_OnAttach` / 零业务 `@plt`）、`tests/*.e2e.ts` 反作弊与 `tsc --noEmit` 零类型错误、CI `--locked` 参数、`UrlConnectionHook.java` 只降不增基线与修复后的 `production_loc` 逻辑，且 workflow 统一 `actions/checkout` 主版本 | e2e | - |
| AC-03 | REQ-03 | `python3 -m unittest scripts/tests/test_e2e_project.py` 全绿覆盖多 AC `desktop` `pass_patterns`、禁 `-o`/`--grep`/`--only`、`skip.cause == "only"` / focus 拦截、先检 0 用例再写尾与探针增量构建；`release.yml` 与 `publish-release.sh` 通过发布前门禁、Tag 一致性与产物完整性校验 | e2e | - |
| AC-04 | REQ-04 | 内置 `sample-app`（debug 与 release 双 APK）确定性编译安装至在线模拟器；`examples/e2e.rs` 在 `com.example.inspectordemo` 上通过默认模式、`--tap-id` 命中模式与 `--perf-slo` 模式，且 `--tap-id` 未命中返回非零失败 | e2e | - |
| AC-05 | REQ-04 | 无需设置私有 `AUI_E2E_PKG`，`tests/desktop-inspector.e2e.ts` 与 `tests/network-curl-window.e2e.ts` 仅依赖内置 `sample-app` 在在线模拟器全绿，包含精确设备/进程匹配、真实状态/数值断言、失败即抛错的 `readPssKb()` + 宿主 RSS 采样、动态 `wm size` 与网络导出 JSON/TXT/Excel 真实落盘校验 | e2e | - |
| AC-06 | REQ-04 | 拆分后的 ADB 命令中心套件（含流式执行中止）与覆盖空白套件（`SetupGuide` 环境体检、Release 只读降级）仅依赖内置 `sample-app`（debug + release）在在线模拟器全绿，且全量 `./scripts/check.sh` 退出码 0 | e2e | - |
