# 直连 ADB Smart Socket 并保留最小 CLI 回退

每次快照、推送或建隧道都派生 `adb` 子进程会引入 fork/exec 延迟，还需要管理 `adb forward` 端口映射并在 `$TMPDIR` 遗留暂存文件。因此 `inspector-adb` 直连本地 ADB daemon Smart Socket（`127.0.0.1:5037`），完成 `sync:SEND` 文件上传与 `localabstract:aui_<pid>` 探针通信。

同时刻意在 `check_adb_health`、`list_devices` 与 `connect_server`（遇到 `ConnectionRefused` 时执行 `adb start-server`）保留 CLI 回退，用于自动拉起未启动的 ADB 服务，并支持用户自定义 `adb` 可执行文件路径。

## 备选方案（Considered Options）
- 纯 CLI 封装 `adb` + `adb forward` + 宿主机 `$TMPDIR` 暂存（已弃用：延迟更高，容易残留孤立端口映射与临时文件）。
- 完全移除 CLI 调用（已否决：无法在 ADB daemon 未启动时自动拉起服务，也无法在引导页诊断缺失的 `adb` 二进制）。
