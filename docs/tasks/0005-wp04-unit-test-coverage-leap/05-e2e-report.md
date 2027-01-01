# 05 E2E 验收报告（0005-wp04-unit-test-coverage-leap）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 4 | Passed: 4 | Failed: 0 | Missing: 0
- Runner: `command`
- Command: `./scripts/e2e-project.sh docs/tasks/0005-wp04-unit-test-coverage-leap`
- Executed-At: `2026-12-30T13:53:00Z`
- Acceptance-SHA256: `b79adab993ed4e4e150533ec0f0962c0c5178d96f123a327da53dbd1aabd8aa4`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | 编译运行 Host-JVM `AgentPureSelfTest` 全量通过（无警告），覆盖 `FrameIo` 1KB/`>64MB`/二进制帧互操作、`ViewInspector` 纯函数、`NodeRegistry` 弱引用 GC 回收、`PropertyMutator` 只读守卫与完整基线还原、`NetworkCaptureManager` 容量与字节淘汰及 `UrlConnectionHook` 回环全链路，并生成快照、网络与二进制帧 3 份契约夹具 | e2e | PASS | `evidence/AC-01.log` | Java Host-JVM AgentPureSelfTest 407 条断言全通过，产出快照/网络/二进制 FrameIo 3 份契约夹具 |
| AC-02 | REQ-02 | 运行 `cargo test --workspace`（注入 Java→Rust 3 份契约夹具），离线验证 `inspector-protocol`、`inspector-adb`、`inspector-source`、`inspector-app` 全部新增高危单元测试与 Java→Rust 二进制帧反向解码 100% 通过 | e2e | PASS | `evidence/AC-02.log` | Rust 全工作区离线单测（118 条测试含 Java→Rust 二进制帧互操作反向解码与全部 WP-04 高危模块）100% 通过 |
| AC-03 | REQ-03 | 使用 `clang -fsanitize=address,undefined -fno-omit-frame-pointer` 编译并运行 `agent-native/test_jvmti_loader_host.c` 零错误通过，同时 `./scripts/build-agent.sh` 重建的三架构 `.so` 与 `aui_agent.dex` 校验通过且 `.so` 维持 16KB 页对齐与零业务 `@plt` | e2e | PASS | `evidence/AC-03.log` | Host C test_jvmti_loader_host.c 在 ASan+UBSan 严格编译与 UBSan+GuardMalloc 运行零错误通过，三架构 .so 均保持 16KB 页对齐与零业务 @plt |
| AC-04 | REQ-01, REQ-02, REQ-03 | 运行全量项目门禁 `./scripts/check-project.sh` 一次通过（依次验证版本同步、LOC 基线、Host C ASan+UBSan、Host-JVM 自测、`rustfmt`、`clippy -D warnings` 与全工作区单测），且三端关键变异反证 100% 红灯拦截 | e2e | PASS | `evidence/AC-04.log` | 全量项目质量门禁 ./scripts/check-project.sh（Host C 消毒器、Host-JVM、Rust 全工作区单测、LOC 基线、版本同步、rustfmt、clippy）一次全绿通过 |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 1541 | `4a5b37e81dac4cb62525bd981f5d50c66ff309b7de65ac9e2b53804752379263` |
| AC-02 | `evidence/AC-02.log` | 14047 | `f046a92801826b0065f003a4d4762ce96245fda6281e55c17c80cb3de1a0c019` |
| AC-03 | `evidence/AC-03.log` | 3285 | `badd40b1df602a919056aacd8510f9ffda8c90fe443c8bf3afc1fd7394ef0c45` |
| AC-04 | `evidence/AC-04.log` | 15339 | `082bbf4abd23d0700ff9cbdbb306cb215486e8580fb9d41e3adb610abdbe6f44` |
