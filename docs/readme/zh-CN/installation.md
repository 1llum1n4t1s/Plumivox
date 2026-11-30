# 安装

## Windows：使用 Setup 安装（推荐）

1. 下载并运行 [PlumivoxApp-win-Setup.exe](https://plumivox-updates.kagayoi.com/velopack/PlumivoxApp-win-Setup.exe)。它按用户安装，不需要管理员权限。Setup 由作者进行了代码签名（`Open Source Developer Yuichiro Shinozaki`）。
2. 它会安装到 `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`，如果 PATH 中有 `claude` 和 `codex` CLI，它会自动向 Claude Code（按用户）和 Codex 注册 MCP 服务器 `plumivox`（参数 `--stdio`）。如果没有找到这些 CLI，请稍后再安装；注册会在你下次登录时，或从开始菜单启动 Plumivox 时进行。
3. 按照安装完成后立即显示的屏幕提示，在终端中运行 `"%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe" --setup` 来完成[初始设置](initial-setup.md)，其中包括在 Chrome 中登录 X。Claude Code 和 Codex 可从新的会话开始使用 Plumivox。

## 作为插件安装（macOS / 旧方式）

在 Setup 分发开始之前，macOS（Apple Silicon）请使用此方式；它在 Windows 上也仍然可用。

从 GitHub 仓库 `main` 的最新提交安装。它不会引用你的开发克隆，也不会固定到标签或提交 SHA。

```powershell
codex plugin marketplace add https://github.com/1llum1n4t1s/Plumivox.git --ref main
codex plugin add plumivox@plumivox-local
```

`plumivox-local` 是市场的标识符。由于插件随附了适用于 Windows x64 的 `dist/plumivox.exe` 和适用于 Apple Silicon Mac 的 `dist/plumivox`（ARM64），你无需安装依赖项，也无需手动添加 MCP 设置。开发用 CI 会把验证过的产物保存到 Cloudflare R2；[产物的存储与获取流程](../../distribution.md)面向开发者，插件用户无需任何 R2 设置。

要更新，请获取 `main` 的最新状态，然后重启 Codex 以加载它。请在列表的 `installed` 下确认版本；对已安装的插件不要再次运行 `add`。

```powershell
codex plugin marketplace upgrade plumivox-local
codex plugin list --marketplace plumivox-local --json
```

关于如何从 GitHub 注册和更新，请参阅 [Codex 插件文档](https://developers.openai.com/plugins/build/plugins#add-a-marketplace-from-the-cli)。

## 更新与卸载（Windows Setup）

更新是自动的。MCP 服务器运行期间，它会从 R2（`https://plumivox-updates.kagayoi.com/velopack/`）下载新版本，并在计算机登录时、且仅在 Plumivox 未运行时应用；如果正在运行，更新会等到下次登录，不会强制终止任何进程。应用之前会验证签名者。要禁用自动更新，请把 `%LOCALAPPDATA%\Kagayoi\Plumivox\app-update\app-update.json` 设为 `{"auto_update": false}`。活动记录在同一文件夹的 `app-update.log` 中。

要卸载，请在“设置”>“应用”下选择 Plumivox。这只会移除指向本次安装的 Claude Code 和 Codex 的 `plumivox` 注册，以及登录时更新的注册。设置和配置文件的数据文件夹（`%LOCALAPPDATA%\Kagayoi\Plumivox`，其中包含专用的 Chrome 配置文件）会保留，Toolport 中的 `plumivox` 服务器也会保留，需要你自己移除。如果只想事先移除这些注册，请用 `plumivox.exe --uninstall-setup` 查看计划，并用 `--uninstall-setup --apply` 执行。

## 从插件迁移到 Setup

Setup 会把指向旧插件 `dist` 之类位置的同名 `plumivox` 注册，替换为指向安装位置的注册。插件自身提供的 MCP 服务器（`plumivox@plumivox-local`）是单独的注册，因此为避免通过两条路径启动 Plumivox，请将其关闭或移除插件：在 Codex 中按下面所示添加 `enabled = false`（或移除插件）；在 Claude Code 中，从 `/plugin` 禁用或卸载它。Codex 会优先使用同名注册而不是插件的 MCP，但 Claude Code 可能会同时启动两者。

Setup 绝不会修改 Codex 或 Claude Code 的设置，也不会修改 Toolport 的注册；它只会发出警告（在启动 Plumivox 时显示的指南中、在 `app-update.log` 中，以及作为 `app-update\setup-registration.json` 中的 `legacyPlugins`）。

## 通过 Toolport 使用 Plumivox

你可以只把 MCP 服务器注册到 Toolport。Plumivox 不会修改 Toolport 的注册，因此请自行添加这个 stdio 服务器。不要使用开发克隆或带版本号的安装缓存。

- 名称：`plumivox`
- 命令：Setup 版为 `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`（展开后的路径；`current` 在更新后保持不变；不要把可执行文件复制到别处，因为副本不会被更新）。插件版为 `<获取的根目录>/dist/plumivox.exe`（Windows）或 `<获取的根目录>/dist/plumivox`（macOS），其中根目录由 `codex plugin marketplace list` 针对 `plumivox-local` 显示
- 参数：`--stdio`
- 工作目录：你的主目录
- 请求超时：300000 毫秒（浏览器读取可能需要一些时间）

在 Codex 使用的 Toolport 配置文件中启用它，用 `server="plumivox"` 的 `toolport_search_tools` 确认 9 个工具，调用 `list_accounts`，然后禁用直接连接。对于插件版，请保持插件启用以使用其设置技能，并把下面的内容添加到 Codex 的 `config.toml`，然后重启 Codex：

```toml
[plugins."plumivox@plumivox-local".mcp_servers.plumivox]
enabled = false
```

要更新插件版，请先在 Toolport 中禁用 `plumivox`，以免可执行文件被锁定，然后运行 `codex plugin marketplace upgrade plumivox-local`，再重新启用它。

### 跳过直接注册（Setup 版）

针对每个客户端（Claude Code 的 `~/.claude.json`、Codex 的 `~/.codex/config.toml`），只有在 Toolport 网关已注册且存在，并且 Toolport 注册表在该网关的配置文件中有一个已启用的服务器，其 `command` 的文件名（不区分大小写，不含 `.exe`）为 `plumivox` 且以 `--stdio` 启动时，Setup 才会跳过直接注册。无法判断时，Setup 会直接注册。Setup 绝不会重新添加你已移除的客户端，或你在 Toolport 中禁用的服务器，也绝不会移除直接注册：如果你是之后才加入 Toolport 的，请用 `codex mcp remove plumivox` 和 `claude mcp remove plumivox --scope user` 移除它们。

如果该 Toolport 服务器启动的可执行文件与本 Setup 的不同（旧插件的 `dist`、副本等），Setup 仍会跳过直接注册，但会在启动指南和 `app-update.log` 中发出警告。请把 command 指向 `%LOCALAPPDATA%\PlumivoxApp\current\plumivox.exe`；下次启动时警告就会消失。对于 Codex，抑制旧插件 MCP 的正是直接注册，所以如果 Setup 跳过了它而旧插件仍处于启用状态，Plumivox 可能会启动两次；请禁用或移除该插件。

请在数据文件夹的 `app-update\app-update.json` 中设置 `mcp_registration`：

| 值 | 行为 |
|---|---|
| `auto`（默认） | 当 Toolport 提供 Plumivox 时跳过。 |
| `direct` | 始终直接注册。 |
| `off` | 从不自动添加注册；卸载时仍会移除它们。 |
