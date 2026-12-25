# 骨架快照与手写 FastJsonWriter 线协议

在真实大型应用（500–600+ 节点）上使用 `android.util.JsonWriter` 序列化全量属性会在目标 App 主线程引发 `CharsetEncoderICU` / `NativeConverter.encode` JNI 风暴。因此我们将采集拆分为**骨架快照（Skeleton Snapshot）**加按需 `GetNodeProperties`，并通过 `FastJsonWriter` 直接将 UTF-8 字节写入 `WindowCollector.ExposedBaos`，大帧可选 Zlib 压缩（`FRAME_JSON_ZLIB`）。

## 备选方案（Considered Options）
- 基于 `OutputStreamWriter` 的 `android.util.JsonWriter`（已弃用：大型视图树主线程 JNI 开销过重）。
- Protobuf 或 FlatBuffers（已否决：需要 schema 代码生成，并会给零依赖 Android 探针 DEX 引入第三方运行时）。

## 影响与约束（Consequences）
- `FastJsonWriter` 必须正确处理 JSON 转义、UTF-8 代理对、孤立代理替换（`U+FFFD`）、`Long.MIN_VALUE` 以及非有限浮点数归零；由宿主机 `AgentPureSelfTest` 与 Rust `inspector-protocol` 跨端反序列化单测共同锁定契约。
