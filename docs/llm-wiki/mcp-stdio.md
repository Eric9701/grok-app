# Windows 本地 stdio MCP

桌面端沿用会话类型、功能开关、项目和权限检查。只有实际注入的内置条目才会附带工具清单。可用的服务包括 `atlas-browser`、`atlas-terminal`、`atlas-issues`、`atlas-wiki`、`pr-monitor` 和 `tabularis`。用户自定义的同名条目不会自动获得清单。

## 启动与排查

- Windows 桌面端通过 ACP 的 `mcpServers[]._meta["atlas/toolCatalog"]` 传递 `tools/list` 返回的工具数组。清单只包含工具定义，启动参数和会话环境变量继续随原条目传递。
- 支持该字段的 CLI 在注册工具、生成描述文件和展示状态时可以直接使用清单。第一次调用工具或显式请求需要连接的资源时才启动进程并握手。同一客户端的并发调用共用初始化过程。连接成功后再次发现工具会查询实际服务。
- 缺少清单、清单为空、反序列化失败或工具名重复时，CLI 沿用启动时发现工具的流程。旧 CLI 仍可能立即启动全部服务。动态工具集应沿用实时发现。
- 在诊断事件中，`McpHealthCheck.client_state = deferred` 表示清单可用，尚未建立连接。检查 `McpServerStarting`、`McpServerConnected` 和 `McpServerFailed` 可以确认实际启动时间和失败原因。
- 新 CLI 在 Windows 上对所有 stdio MCP 的 stdout 和 stderr 使用异步命名管道，避免空闲读取占用 Tokio 共享阻塞线程。该改动独立于桌面端的清单。

## 查看运行状态

在「扩展 → MCP 服务器 → MCP 诊断」打开完整报告。上方通过 ACP 的 `x.ai/mcp/runtime` 查询当前前台会话，只读取内存，不探测服务、不唤醒休眠会话。面板可见时每 15 秒刷新一次，右上角刷新按钮可单独更新会话。旧 CLI 不支持此接口时，配置文件检查仍可用。

调用次数以当前 MCP 客户端实例为单位，计入已发起的调用，包括失败的调用。重建客户端后重新计数。PID 仅对当前已连接的本地子进程显示。最近调用时间按本地时区显示，启动耗时包含 stdio 进程创建和握手。面板只显示故障类型，不传递启动参数、环境变量、工具输入输出和原始错误文本。

下方保留独立的配置文件诊断。点击底部「重新运行」会再次执行配置文件检查，可能启动配置文件中的服务进行探测。单台服务器的定向诊断仍然只检查所选配置。

## 更新工具定义

修改内置 MCP 的工具名、描述或参数后，在桌面端仓库根目录执行以下命令。将更新的 `src-tauri/src/mcp-tool-catalog.json` 与服务代码一起提交。

```sh
node scripts/mcp-tool-catalog.mjs --write
node scripts/mcp-tool-catalog.mjs --check
```

默认命令运行五个 Node 服务并保留已有的 Tabularis 定义。升级 Tabularis 时，在两条命令末尾都追加目标可执行文件路径。脚本使用临时数据目录执行 `tabularis --mcp`，只读取工具定义。自定义 Tabularis 版本的工具定义可能与打包清单不同。
