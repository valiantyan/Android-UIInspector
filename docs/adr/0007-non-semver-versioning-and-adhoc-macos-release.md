# 非 SemVer 三位版本号与 macOS ad-hoc 发版策略

本工具面向终端用户且无下游库依赖，因此 `vX.Y.Z` 直接表达面向用户的改动影响级别：`perf` 与架构重构升主版本（`X+1.0.0`），`feat` 升次版本（`X.Y+1.0`），`fix` 升修订号（`X.Y.Z+1`），纯 `docs`/`chore`/`ci` 保持版本号不变。macOS 构建采用 ad-hoc 签名（不做 Apple notarization），并在 GitHub `macos-latest` runner 排队超时或抢占失败时使用 `./scripts/publish-release.sh` 在 Apple Silicon 本机兜底打包发版。

## 影响与约束（Consequences）
- `Cargo.toml`、`assets/Info.plist` 与 `CHANGELOG.md` 顶部首个 `## vX.Y.Z` 章节必须严格同步，由 `scripts/check.sh` 自动校验拦截。
