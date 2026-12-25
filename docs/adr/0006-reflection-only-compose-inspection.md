# 纯反射 Jetpack Compose 检视

探针需要运行在任意覆盖 Compose 1.0–1.8+ 的可调试 APK 进程内，不能引入编译期 Compose 依赖。因此 `ComposeInspector` 完全通过带缓存的反射采集布局节点、语义信息与源码提示，借助 `interopViewFactoryHolder` 对内嵌 `AndroidView` 去重，并严格将实时热改能力限制在挂载了可变 `GraphicsLayer` 的节点上。

## 备选方案（Considered Options）
- 依赖固定版本的 Compose 编译库（已否决：在宿主 App 类加载器与版本差异下会引发 `NoSuchMethodError`）。
- 直接反射修改 Compose 私有状态字段（已否决：跨重组与不同编译器插件版本行为不可靠）。

## 影响与约束（Consequences）
- 未挂载独立 `GraphicsLayer` 的 Compose 节点明确标记为只读并展示原因说明。
