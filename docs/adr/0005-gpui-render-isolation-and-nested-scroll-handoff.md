# GPUI 渲染隔离与嵌套滚动边缘交接

高频事件（画布悬停、logcat 爆发、新网络请求）若直接绑定 `InspectorApp` 会触发整窗重绘；同时 GPUI 浮层与嵌套滚动区曾出现点击竞态和滚轮卡死。因此我们将高频 UI 隔离到独立 GPUI 实体（`CanvasHoverOverlay`、`NetworkSignal`），后台事件泵改用有界 `async-channel` 实现零空转唤醒，工具栏弹窗统一采用 `deferred + anchored + occlude` 搭配 `on_mouse_down` 避免竞态，响应正文嵌套滚动区禁用 `.occlude()` 并改为在滚动边缘把滚轮增量交接给外层列表。

## 备选方案（Considered Options）
- 定时轮询后台事件队列（已弃用：浪费 CPU 并增加唤醒延迟）。
- 在可滚动 JSON/纯文本响应区外层加 `.occlude()`（已弃用：内层滚到顶部或底部后会吞掉滚轮，无法继续滚动外层请求列表）。
