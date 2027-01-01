- Task-ID: 0003-wp02-desktop-bugs-security-and-blocking
- Status: Frozen

# 04 验收文档

> 冻结时将 `Status` 改为 `Frozen`。下方 `## 验收清单` 必须与 `02-requirements.md` 的 `## 验收标准` **100% 严格一致**（编号、关联 REQ、描述、验证方式与人工豁免理由缺一不可）。
> 执行结果请运行 `./scripts/e2e.sh docs/tasks/0003-wp02-desktop-bugs-security-and-blocking` 自动生成到 `05-e2e-report.md`，严禁手工在本文件或报告中伪造通过状态。

## 验收清单

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 人工豁免理由 |
| --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | Rust 单元测试验证 Wire cURL 过滤大小写 `Content-Length`/`Transfer-Encoding`、`Accept-Encoding` 含 `gzip`/`deflate`/`br` 追加 `--compressed`、多行 XML/非 JSON/尾换行 `format_curl()` 保留原始字节不插续行空格，以及恶意 `method` 安全转义防注入全部通过 | e2e | - |
| AC-02 | REQ-02 | 桌面端单元测试验证 `edit_diffs` 连续修改与未选中节点 `visibility` 兜底记录逻辑，并在在线模拟器公开包 `com.google.samples.apps.nowinandroid.demo.debug` 跑通桌面 E2E 验证 Diff 抽屉单项还原后条目彻底消失且目标 App 保持存活 | e2e | - |
| AC-03 | REQ-03 | 单元测试验证 `NetworkWindowStore::sync` 在断连及新 `network_session_epoch` 且有记录时不白屏、`NetworkRingBuffer::upsert` 历史回放按 `request_id` 降序归位且 `Pending` 不覆盖 `Completed`/`Failed`；在线模拟器公开包跑通桌面 E2E 验证目标 App 强杀断连后网络窗保持已抓列表不白屏且导出菜单与导出仍可用 | e2e | - |
| AC-04 | REQ-04 | 单元测试验证 `AdbWindowView` `run_gen` 拦截旧取消回调不误杀新命令、`adb_history` 保留 `binary_save_dir`、`specs` 命令拼装（`logcat -T 200` 与 `--one-device <serial> start-server`）及 `command_runner` 拒绝含换行/控制字符的 `serial` 与 Windows 无单引号命令；在线模拟器跑通桌面 E2E 验证关闭 ADB 窗口后主窗口刷新设备不锁死 | e2e | - |
| AC-05 | REQ-05 | 单元测试验证 `parse_rgba_u32("颜色ab")` 不 panic、`ide.rs` 大量 stderr 输出零死锁、`SourceConfig::save_to` 20 线程并发写零 `ENOENT`/损坏、`events` 300 条日志突发批量排空与续发唤醒零滞留、`session.rs` 完整包名校验/转义与 `Disconnected` vs `TimedOut` 区分、`adb_client` `>0xFFFF` 拒绝与断连/超时区分，以及状态栏私有化与全量 `./scripts/check.sh` 绿灯通过 | e2e | - |
