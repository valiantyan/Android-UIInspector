# MITM 系统代理抓包（MITM Proxy Capture）

本项目不配置系统 HTTP 代理，也不安装自签根 CA 证书来拦截目标 App 网络流量。

## 为什么不在范围内

系统代理加根证书方案需要修改设备网络环境，容易被证书固定（Certificate Pinning）或网络安全配置拦截，还会混入无关后台应用的流量。进程内 OkHttp 与 `URL.handlers` Hook（见 `docs/adr/0004-dual-layer-okhttp-and-urlhandler-network-capture.md`）可直接采集解密后的应用层与网络层数据，且作用域严格限定在目标 PID。

## 历史请求

- 基线设计边界（暂无已驳回的增强需求 Issue）。
