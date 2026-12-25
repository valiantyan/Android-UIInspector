# 目标 APK 插桩（Target APK Instrumentation）

本项目不提供 Gradle 插件，不做字节码插桩，也不重打包或重签名目标 Android APK。

## 为什么不在范围内

零侵入是本项目的核心不变量：开发者应当能够直接调试任意正在运行的可调试构建，而无需改动 `build.gradle`、集成 SDK 或重新编译。运行时挂载的 JVMTI **Probe** 已可在不触碰 APK 内容的前提下完成 UI 检视、内存属性热改与 HTTP 抓包。

## 历史请求

- 基线设计边界（暂无已驳回的增强需求 Issue）。
