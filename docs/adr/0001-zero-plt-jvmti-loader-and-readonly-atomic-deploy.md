# 零 PLT JVMTI 加载器与只读原子部署

目标 Android 进程跨越多种 ROM、Bionic/linker 版本以及 Android 14+ 更严格的动态代码加载（Safer DCL）限制。因此我们采用零 PLT、无 libc、16KB 页对齐的纯 C 加载器（`agent-native/jvmti_loader.c`），按 FNV-1a 内容哈希部署到目标进程 `code_cache`，并执行原子 `cp -> chmod -> mv`：`.so` 设为 `555`，`.dex` 设为 `444`。

这样可确保 `Agent_OnAttach` 不会因缺失 libc/liblog 符号而失败，避免就地覆盖已映射二进制导致 `SIGBUS`，并满足 Android 14+ 对只读 DCL 的强制要求。

## 备选方案（Considered Options）
- 链接标准 `libc` / `liblog` 或对 `.so` 与 `.dex` 统一执行 `chmod 755`（已否决：跨 API 级别存在 PLT/符号脆弱性，且 Android 14+ 会拒绝可写 DEX）。
- 固定文件名（如 `libaui_loader.so`）就地覆盖（已否决：对已挂载的目标进程有触发 `SIGBUS` 的风险）。

## 影响与约束（Consequences）
- Native 端变更必须使用 `-fPIC -fno-builtin -fno-stack-protector -Wl,-z,max-page-size=16384 -Werror` 编译，覆盖 `arm64-v8a`、`armeabi-v7a`、`x86_64`。
- 对已存在 `localabstract:aui_<pid>` 套接字的进程必须直接复用连接，禁止重复触发 `am attach-agent`。
