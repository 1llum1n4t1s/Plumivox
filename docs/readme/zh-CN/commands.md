# 命令行选项

`plumivox.exe`（macOS 上为 `plumivox`）的选项。不带选项时，在终端中启动 Setup 安装版会显示入门指南；否则运行 stdio MCP 服务器。

| 选项 | 用途 |
| --- | --- |
| `--stdio` | 运行 stdio MCP 服务器（供 Claude Code 和 Codex 使用） |
| `--setup [options]` | 以交互方式注册 X 账号（设置名称、默认账号、X 用户名） |
| `--login [--account NAME]` | 用该账号的专用配置文件打开 Chrome，以便你手动登录 X（等待到你关闭窗口；在 macOS 上为按 Cmd+Q 退出 Chrome） |
| `--post-guard status` 或 `clear [--account NAME \| --user NAME]` | 查看并解除发帖暂停 |
| `--rejection-log on [--days N] \| off \| status \| show \| clear` | 限时的本地日志，记录经过脱敏的 X 拒绝文本（默认关闭） |
| `--update-apply` | 在没有其他 Plumivox 进程运行时应用已下载的更新（登录时运行） |
| `--uninstall-setup [--apply]` | 移除 Setup 安装版的注册（先查看计划，再加上 `--apply`） |
| `--version` | 显示版本 |
| `--help` | 以你的语言显示用法 |

`--setup` 的选项：

| 选项 | 用途 |
| --- | --- |
| `--check` | 在本地检查设置、配置文件夹和 Chrome 的位置。不启动 Chrome，也不访问网络 |
| `--login` / `--no-login` | 在添加账号后立即登录，或只显示方法（默认：询问） |
| `--settings-path <path>` | 使用此设置文件（不含链接的绝对路径；Setup 安装文件夹会被拒绝） |
| `--account <name>` | 要添加的设置名称（默认 `main`） |
| `--default-account <name>` | 添加时记录的默认账号 |
| `--set-default-account <name>` | 仅更改默认账号 |

退出码：`--login` 返回 0（已以配置的用户登录）、1（失败或未登录）、2（参数无效）、3（登录的是其他账号，或无法验证）。`--post-guard clear` 需要一个交互式终端，你要在其中输入显示的名称（或 `all`）：0 表示成功，1 表示存储错误或有帖子正在发送，2 表示参数无效、不是终端或输入不一致。名称中包含 X 用户名的设置会保存为 `<user>`，必须用 `--user` 解除。`plumivox --post-guard`、`--rejection-log` 和 MCP 服务器必须共用同一个 `PLUMIVOX_STATE_DIR`。显示语言依次遵循 `PLUMIVOX_LANGUAGE` 和你的操作系统（九种语言；MCP 工具文本保持英文）。

Plumivox 不再有托管代理选项（`--proxy-daemon`、`--relay-log`、`--prepare-key`、`--private-key-path`、`--api-key`）；它们会被当作未知参数而拒绝。
