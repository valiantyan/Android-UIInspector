- Task-ID: 0005-wp04-unit-test-coverage-leap
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0005-wp04-unit-test-coverage-leap` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | 编译运行 Host-JVM `AgentPureSelfTest` 全量通过（无警告），覆盖 `FrameIo` 1KB/`>64MB`/二进制帧互操作、`ViewInspector` 纯函数、`NodeRegistry` 弱引用 GC 回收、`PropertyMutator` 只读守卫与完整基线还原、`NetworkCaptureManager` 容量与字节淘汰及 `UrlConnectionHook` 回环全链路，并生成快照、网络与二进制帧 3 份契约夹具 | e2e | - |
| AC-02 | REQ-02 | 运行 `cargo test --workspace`（注入 Java→Rust 3 份契约夹具），离线验证 `inspector-protocol`、`inspector-adb`、`inspector-source`、`inspector-app` 全部新增高危单元测试与 Java→Rust 二进制帧反向解码 100% 通过 | e2e | - |
| AC-03 | REQ-03 | 使用 `clang -fsanitize=address,undefined -fno-omit-frame-pointer` 编译并运行 `agent-native/test_jvmti_loader_host.c` 零错误通过，同时 `./scripts/build-agent.sh` 重建的三架构 `.so` 与 `aui_agent.dex` 校验通过且 `.so` 维持 16KB 页对齐与零业务 `@plt` | e2e | - |
| AC-04 | REQ-01, REQ-02, REQ-03 | 运行全量项目门禁 `./scripts/check-project.sh` 一次通过（依次验证版本同步、LOC 基线、Host C ASan+UBSan、Host-JVM 自测、`rustfmt`、`clippy -D warnings` 与全工作区单测），且三端关键变异反证 100% 红灯拦截 | e2e | - |
