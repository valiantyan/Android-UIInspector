# 05 E2E 验收报告（0006-wp05-gates-release-and-sample-app-e2e）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 6 | Passed: 6 | Failed: 0 | Missing: 0
- Runner: `command+desktop`
- Command: `./scripts/e2e-project.sh docs/tasks/0006-wp05-gates-release-and-sample-app-e2e`
- Executed-At: `2026-12-30T14:16:03Z`
- Acceptance-SHA256: `66555a058e2f43a1c4263c6806de45c86c05430aca5b5e391c3b6fb07fc55c32`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | `./scripts/build-agent.sh --if-needed` 在资产与源码 SHA-256 一致时跳过重建、源码或资产变更时自动重建且不污染工作区；`crates/inspector-adb/build.rs` 监控探针源码变动并在源码新于嵌入资产时输出 `cargo:warning` | e2e | PASS | `evidence/AC-01.log` | build-agent.sh --if-needed 哈希增量重建与命中跳过、build.rs 过期探针 cargo:warning 及零未追踪文件污染全部验证通过 |
| AC-02 | REQ-02 | `./scripts/check-project.sh` 机械校验全量 `docs/tasks/*/e2e-plan.json`（兼容历史 `0001`～`0005`）、三架构 `.so` ELF（`p_align == 0x4000` / `Agent_OnAttach` / 零业务 `@plt`）、`tests/*.e2e.ts` 反作弊与 `tsc --noEmit` 零类型错误、CI `--locked` 参数、`UrlConnectionHook.java` 只降不增基线与修复后的 `production_loc` 逻辑，且 workflow 统一 `actions/checkout` 主版本 | e2e | PASS | `evidence/AC-02.log` | CI=true ./scripts/check-project.sh 全绿通过（6 个冻结任务 e2e-plan.json、三架构 ELF 16KB/零 PLT、TS 反作弊与 tsc --noEmit、cargo --locked、UrlConnectionHook 只降不增基线与修复后 production_loc） |
| AC-03 | REQ-03 | `python3 -m unittest scripts/tests/test_e2e_project.py` 全绿覆盖多 AC `desktop` `pass_patterns`、禁 `-o`/`--grep`/`--only`、`skip.cause == "only"` / focus 拦截、先检 0 用例再写尾与探针增量构建；`release.yml` 与 `publish-release.sh` 通过发布前门禁、Tag 一致性与产物完整性校验 | e2e | PASS | `evidence/AC-03.log` | test_e2e_project.py 全部 9 项单测通过（覆盖多 AC pass_patterns、禁 -o/--grep/--only、skip.cause==only/focus 拦截、先检 0 用例再写尾、探针预检与 release.yml/publish-release.sh 发布加固契约） |
| AC-04 | REQ-04 | 内置 `sample-app`（debug 与 release 双 APK）确定性编译安装至在线模拟器；`examples/e2e.rs` 在 `com.example.inspectordemo` 上通过默认模式、`--tap-id` 命中模式与 `--perf-slo` 模式，且 `--tap-id` 未命中返回非零失败 | e2e | PASS | `evidence/AC-04.log` | 内置 sample-app debug/release 双 APK 编译安装成功，examples/e2e.rs 通过 --tap-id btn_open_dialog 与 --perf-slo 全项实机验证且未命中 --tap-id 严格返回非零失败 |
| AC-05 | REQ-04 | 无需设置私有 `AUI_E2E_PKG`，`tests/desktop-inspector.e2e.ts` 与 `tests/network-curl-window.e2e.ts` 仅依赖内置 `sample-app` 在在线模拟器全绿，包含精确设备/进程匹配、真实状态/数值断言、失败即抛错的 `readPssKb()` + 宿主 RSS 采样、动态 `wm size` 与网络导出 JSON/TXT/Excel 真实落盘校验 | e2e | PASS | `evidence/AC-05.log` | 不设私有 AUI_E2E_PKG，desktop-inspector.e2e.ts（12 用例）与 network-curl-window.e2e.ts（3 用例）仅依赖内置 sample-app 在线模拟器全部通过（含真实值断言、严格 PSS/宿主 RSS 与 JSON/TXT/Excel 落盘校验） |
| AC-06 | REQ-04 | 拆分后的 ADB 命令中心套件（含流式执行中止）与覆盖空白套件（`SetupGuide` 环境体检、Release 只读降级）仅依赖内置 `sample-app`（debug + release）在在线模拟器全绿，且全量 `./scripts/check.sh` 退出码 0 | e2e | PASS | `evidence/AC-06.log` | 拆分后的 adb-command-center.e2e.ts（4 用例，含流式执行中止）与 coverage-gaps.e2e.ts（2 用例，SetupGuide 环境体检与 Release sample-app 只读降级）仅依赖内置 sample-app 全部通过 |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 3325 | `83cc4f37f4b86793c4bd4e67efca638f1355f90dd5e6da97371afcb91b0a2f25` |
| AC-02 | `evidence/AC-02.log` | 16512 | `965af960d9738fa8d306abeb7a19db149537cd52b82d7db004363e0836f819ad` |
| AC-03 | `evidence/AC-03.log` | 2133 | `fde5da069be762afc84082b48bc9e9a10e3db1f2c00032c791effc155dee20c4` |
| AC-04 | `evidence/AC-04.log` | 4192 | `24ecb17f197da8472d0113bac89b56a700cc891b7618d87bf9536c045b706173` |
| AC-05 | `evidence/AC-05.log` | 4578 | `1444d2720eeb8dad8ffd2e4bd64654b3d9067b738c7352c7c85b8355067f7857` |
| AC-06 | `evidence/AC-06.log` | 2139 | `ec3a2de23844109247287256e1dc7cc1f12abfa11c33e39ac292b7e5d1ab28f4` |
