# 直连 ADB Smart Socket、常驻 `DeviceRegistry` 与最小 CLI 回退

每次健康检查、设备/进程发现、快照、推送、命令中心执行或建隧道都派生 `adb` 子进程会引入 10–30 ms 的 fork/exec 延迟，还需要管理 `adb forward` 端口映射并在 `$TMPDIR` 遗留暂存文件。因此 `inspector-adb` 全面优先直连本地 ADB daemon Smart Socket（`127.0.0.1:5037`）：

1. **健康检查 Smart Socket 首查（`check_adb_health` / `check_adb_health_at`）**：优先直连 `host:version`（~0.15 ms）并用 `stat()`/`PATH` 检查可执行 `adb` 二进制，仅在 `ConnectionRefused` 或直连失败时回退 CLI 执行 `adb version` / `adb start-server` / `adb devices`。
2. **常驻 `DeviceRegistry`**：订阅 `host:track-devices-l` 直接解析并维护完整在线设备内存表（不再丢弃 payload 后重复轮询），首次见到在线设备时缓存静态只读 `getprop`（`ro.product.model` / `ro.product.cpu.abi` / `ro.build.version.sdk`，后续热读 0 IPC），为每台在线设备维护常驻 `track-jdwp` 增量进程流并在离线或停止时立即关流回收线程，经 `WakeCallback` 直推桌面 UI 实现 `< 0.2 ms` 热读。
3. **后台单 `sync:` 预推与单 `shell:` 冷部署**：设备上线时在后台经单条 `sync:` 会话（`STAT` 大小比对跳重 + `SEND`）将带内容哈希的 `.so`/`.dex` 预推至 `/data/local/tmp/` 并长期保留（移除冷部署后的 `rm -f` 以实现跨 App 复用）；冷附着将进程 ABI 探测、`code_cache` 原子只读部署（`.so` `chmod 555`、`.dex` `chmod 444`）与 `attach-agent` 合并为 **1 条 `shell:`**（未命中预推时按需回退单 `sync:` 推送），配合 `[5, 5, 10, 15, 20, ...]` ms 紧凑轮询等待 `localabstract:aui_<pid>` 就绪。
4. **ADB 命令中心高频命令直连 Smart Socket**：`command_runner` 将高频无宿主机文件参数的只读/流式命令（`shell` 优先 `shell,v2,raw:` 分离 stdout/stderr 与退出码并回退 `shell:`、`exec-out` 文本与二进制落盘、`logcat` 安全单引号参数、`devices`/`devices -l`）优先直连 Smart Socket，取消中止时直接 `shutdown(Shutdown::Both)` 毫秒级中断流。

同时刻意为带宿主机文件交互或守护进程控制语义的命令（`install`、`push`、`pull`、`start-server`、`kill-server`、`connect`、`pair`、`bugreport`、交互式终端等）以及 `ConnectionRefused` 时的自动拉起保留最小 CLI 回退，支持用户自定义 `adb` 路径与环境引导诊断。

## 备选方案（Considered Options）
- 纯 CLI 封装 `adb` + `adb forward` + 宿主机 `$TMPDIR` 暂存（已弃用：延迟高，易残留孤立端口映射与临时文件）。
- `host:track-devices` 丢弃 payload 后重复拉取全量设备/属性/进程，且冷部署用完即删 `/data/local/tmp/`（已弃用：每次发现耗时 24–40 ms，跨 App 冷部署重复支付 3 次 shell + 2 次 sync 税）。
- 完全移除 CLI 调用（已否决：无法在 ADB daemon 未启动时自动拉起服务，也无法覆盖 `install`/`push`/`pull`/无线配对及缺失二进制引导）。
