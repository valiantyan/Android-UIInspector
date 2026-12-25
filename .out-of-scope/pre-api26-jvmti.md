# Android 8.0 以下 JVMTI 兼容（Pre-API 26 JVMTI）

本项目不支持在 Android 7.x 及更早版本（API < 26）上挂载 JVMTI **Probe**。

## 为什么不在范围内

Android 从 Android 8.0（API 26）起才引入 `am attach-agent` 与 ART JVMTI 支持。兼容更低系统版本需要引入高侵入性的 root 或 JDWP 字节码注入路径，与零侵入及目标进程安全原则冲突。API < 26 的设备统一走 **Read-Only Fallback**（`screencap` + `uiautomator`）。

## 历史请求

- 基线设计边界（暂无已驳回的增强需求 Issue）。
