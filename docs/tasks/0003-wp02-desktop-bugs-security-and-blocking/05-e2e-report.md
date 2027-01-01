# 05 E2E 验收报告（0003-wp02-desktop-bugs-security-and-blocking）

> 本文件由 `scripts/generate-e2e-report.py` 根据 `04-acceptance.md` 与 `evidence/` 自动生成，**严禁手工编辑**。

## 执行摘要

- Overall: **PASS**
- Total: 5 | Passed: 5 | Failed: 0 | Missing: 0
- Runner: `command+desktop`
- Command: `./scripts/e2e-project.sh docs/tasks/0003-wp02-desktop-bugs-security-and-blocking`
- Executed-At: `2026-12-30T13:12:19Z`
- Acceptance-SHA256: `2b67c3d253942eea9534746c7498850a9e5833f8343a5f571e92b827ea45db57`

## 验收项与 E2E 结果对照表

| AC-ID | 关联 REQ | 验收标准描述 | 验证方式 | 状态 | 证据文件 | 摘要 |
| --- | --- | --- | --- | --- | --- | --- |
| AC-01 | REQ-01 | Rust 单元测试验证 Wire cURL 过滤大小写 `Content-Length`/`Transfer-Encoding`、`Accept-Encoding` 含 `gzip`/`deflate`/`br` 追加 `--compressed`、多行 XML/非 JSON/尾换行 `format_curl()` 保留原始字节不插续行空格，以及恶意 `method` 安全转义防注入全部通过 | e2e | PASS | `evidence/AC-01.log` | Wire cURL 单元测试全绿（过滤 Content-Length/Transfer-Encoding、gzip/deflate/br 追加 --compressed、多行原始体无续行空格与恶意 method 防注入） |
| AC-02 | REQ-02 | 桌面端单元测试验证 `edit_diffs` 连续修改与未选中节点 `visibility` 兜底记录逻辑，并在在线模拟器公开包 `com.google.samples.apps.nowinandroid.demo.debug` 跑通桌面 E2E 验证 Diff 抽屉单项还原后条目彻底消失且目标 App 保持存活 | e2e | PASS | `evidence/desktop-wp02-e2e.log` | 在线模拟器公开包 NowInAndroid 桌面 E2E 验证 Diff 抽屉原生单项还原条目彻底消失且目标 App 存活 |
| AC-03 | REQ-03 | 单元测试验证 `NetworkWindowStore::sync` 在断连及新 `network_session_epoch` 且有记录时不白屏、`NetworkRingBuffer::upsert` 历史回放按 `request_id` 降序归位且 `Pending` 不覆盖 `Completed`/`Failed`；在线模拟器公开包跑通桌面 E2E 验证目标 App 强杀断连后网络窗保持已抓列表不白屏且导出菜单与导出仍可用 | e2e | PASS | `evidence/desktop-wp02-e2e.log` | 在线模拟器公开包 NowInAndroid 桌面 E2E 验证强杀目标 App 断连后网络窗保持列表不白屏、复制 cURL 与导出菜单均可用 |
| AC-04 | REQ-04 | 单元测试验证 `AdbWindowView` `run_gen` 拦截旧取消回调不误杀新命令、`adb_history` 保留 `binary_save_dir`、`specs` 命令拼装（`logcat -T 200` 与 `--one-device <serial> start-server`）及 `command_runner` 拒绝含换行/控制字符的 `serial` 与 Windows 无单引号命令；在线模拟器跑通桌面 E2E 验证关闭 ADB 窗口后主窗口刷新设备不锁死 | e2e | PASS | `evidence/desktop-wp02-e2e.log` | 在线模拟器桌面 E2E 验证关闭 ADB 子窗口期间触发刷新设备不锁死主窗口扫描状态 |
| AC-05 | REQ-05 | 单元测试验证 `parse_rgba_u32("颜色ab")` 不 panic、`ide.rs` 大量 stderr 输出零死锁、`SourceConfig::save_to` 20 线程并发写零 `ENOENT`/损坏、`events` 300 条日志突发批量排空与续发唤醒零滞留、`session.rs` 完整包名校验/转义与 `Disconnected` vs `TimedOut` 区分、`adb_client` `>0xFFFF` 拒绝与断连/超时区分，以及状态栏私有化与全量 `./scripts/check.sh` 绿灯通过 | e2e | PASS | `evidence/AC-05.log` | 全量安全/死锁/并发/状态栏单元测试、LOC 基线、rustfmt、clippy 与 Host-JVM 自测全部通过 |

## 证据文件清单（SHA-256）

| AC-ID | 文件路径 | 字节数 | SHA-256 |
| --- | --- | --- | --- |
| AC-01 | `evidence/AC-01.log` | 1568 | `c9bd4f62b6bf742eb77bb242fb65e7a71e37d48351e7ab1f279742febc5d395e` |
| AC-02 | `evidence/desktop-wp02-e2e.log` | 1513 | `3eb5bd7947625baddcac3458b460a8b59d52b9000dbbe1fe588104a5c68d743b` |
| AC-03 | `evidence/desktop-wp02-e2e.log` | 1513 | `3eb5bd7947625baddcac3458b460a8b59d52b9000dbbe1fe588104a5c68d743b` |
| AC-04 | `evidence/desktop-wp02-e2e.log` | 1513 | `3eb5bd7947625baddcac3458b460a8b59d52b9000dbbe1fe588104a5c68d743b` |
| AC-05 | `evidence/AC-05.log` | 11180 | `2b29ea6d9334a339d257e312f598a818b4cdbd6fdc1a3059b2945157f1688173` |
