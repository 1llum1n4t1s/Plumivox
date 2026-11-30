# 开发与验证

开发、构建和测试都不需要 Node.js。仅使用 Rust/Cargo，通过 `cargo xtask build`、`cargo xtask check` 和 `cargo xtask test-e2e`。浏览器流程使用伪造的 Chrome 进行验证，因此没有任何测试会接触 x.com 或你真实的 Chrome 配置文件。请把任何指定了旧版 Node 启动器的注册，改为[安装](installation.md)中所述的原生启动方式。

在 Windows 上，`cargo xtask build` 会在使用 Sigilune（Certum SimplySign 云签名）完成签名和签名验证后更新 `dist/plumivox.exe`。分发 CI 在存储之前，也会用 Sigilune 对 Windows 产物签名。签名所需的开发机设置和 CI Secrets，请参阅[分发产物](../../distribution.md)。Windows Setup 用 `cargo xtask velopack-pack` 打包，并用 `cargo xtask test-setup-velopack-e2e` 在隔离环境中验证，不会触及真实安装。分发只由 `distribution.yml` 的 Setup 分发作业执行，该作业在 `main` 的某个提交上推送轻量 `v<version>` 标签时启动。

请参阅[面向开发者的构建与验证流程](../../verification.md)、[工作约定](../../../AGENTS.md)和[系统设计](../../../DESIGN.md)。
