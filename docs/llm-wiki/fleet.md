# Atlas Fleet

AtlasBuddy 作为 leader：本机排队、查看任务；远程机器执行已有命令 `atlas agent --always-approve headless --grok-ws-url …`。本机任务由 fleet 自己拉起 `atlas agent --always-approve stdio`，不拨 WebSocket。

## 监听

- 默认绑定 `127.0.0.1:24720`，路径 `/ws`。
- 查询参数是身份：`agent_id` 与 `token`。回环和非回环都要 token。非回环没有 token 不能开监听。
- 一帧一行 ACP。空白和文本 `ping` 丢掉。二进制帧按 UTF-8 文本读。升级时要带上对端地址；没带上时握手会直接 500，CLI 会显示连不上。健康检查仍发 WebSocket Ping（15 秒），但空闲等待任务不会因为没有业务消息就断开；写出失败、对端关闭或读失败才标离线。`initialize` 没在 30 秒内完成时连接保持，并继续握手。
- 同一 `agent_id` 的新连接替换旧连接，不续半截 ACP。最多 32 条连接。`local` 保留给本机，不能当远程机器名。
- 状态里只出现 token 末四位。复制用的 worker 命令只在 `fleet_listen_apply` 成功的那一次响应里给出。
- 「已保存」和「正在监听」是两件事。绑定失败是错误，名册保持空。

设置字段：`fleetListenEnabled`、`fleetBind`、`fleetToken`。保存走 `fleet_listen_apply`，不进 `settings_set` 的分支。

## 任务文件

只写应用数据目录（`paths::app_data_root()`）下的 `fleet/tasks/`：

- `{id}.json`：机器、远端绝对 `cwd`、提示词、模型 id、状态、失败原因、时间、RPC id、`sessionId`、`retryOf`、不可达标记。模型留空表示用 CLI 自己的默认。临时文件换名。列表摘要约 240 字。
- `{id}.steps.jsonl`：只追加折好的 `thought` / `message` / `tool`，最多 200 步、单步 4000 字。不存原始帧。读的时候丢掉坏掉的最后一行。

状态：`queued` → `claimed` → `running` → `completed` / `failed` / `cancelled`。每台机器同时只有一条仍在进行且可达的任务。leader 不在本机检查远端 `cwd` 是否存在，但相对路径会被拒绝。

断线：`claimed` / `running` 标不可达，15 分钟后失败，原因 `runtime_offline`。宽限内重连不接半截会话。单次任务的 `runtime_offline` 只自动重试一次，新任务带 `retryOf`。对话回合不自动重试。已结束的单次任务保留最近 200 条。排队和未结束的不删。重启只读盘：排队保持排队，进行中的标不可达。对话回合结束后从任务列表移出，记录留在 `fleet/conversations/`。

找不到本机 CLI 时任务失败，原因 `runtime_missing_executable`。`session/new` 准备失败的原因是 `environment_prepare_failed`。模型被拒绝的原因是 `model_rejected`。

## 模型

派发前先问本机 Atlas CLI。短 ACP 握手：`initialize`；结果里没有 `models.availableModels` 时再 `session/new`，读完立刻 `session/cancel` 并结束进程。不走 worker 那条已经连上的套接字，不读 `models_cache.json`，不改 `config.toml`。

界面是下拉和刷新。刷新再问一次。还没手动改过时，选中 CLI 报出的当前模型；也可以改回「CLI 默认」。选中的 id 写进任务。执行时在 `session/new` 之后发 `session/set_model`，然后再 `session/prompt`。自动重试沿用原来的模型。远程机器没有这个 id 时，这条任务失败，不改用别的模型。

## 和现有通道的分界

- 桌面会话仍走现有 CLI / ACP 服务器地址。fleet 不调用 `session_connect`。
- Atlas Relay 仍是本应用向外连接云端。fleet 不引用 `atlas_relay_agent` 的 hub。
- `agent serve` 仍是 `127.0.0.1:2419`。
- SSH 与看板的 `relay:` 卡片不读 fleet 任务。
- 不写 `~/.atlas`，不把任务写进 `settings.json`。worker 自己的 CLI 会话留在那台机器的 `~/.atlas/sessions/`。

## 对话

对话跑在远程 worker 上。本机只保存记录，不调用 `session_connect`，不写入桌面会话索引。文件在应用数据目录的 `fleet/conversations/`：`{id}.json` 是机器、绝对工作目录、模型、远程 `sessionId`、是否失效；`{id}.jsonl` 是用户原文和折好的步骤。不进 `settings.json`，不写 `~/.atlas`。

第一条消息，以及远程会话失效之后的下一条，走 `session/new`、可选 `session/set_model`、然后 `session/prompt`。会话仍有效时只发 `session/prompt`。同一条对话里改了模型，会先 `session/set_model`。远程拒绝该 id 时这一轮失败，原因 `model_rejected`，下次发送重新 `session/new`。

模型下拉优先用这条 worker 连接上 `initialize` 报出的目录。worker 没报模型时，回退本机 Atlas CLI 的目录。

断线不续半截 ACP。进行中的回合仍标不可达，15 分钟后 `runtime_offline`，且不为对话回合自动重试。对话记录留下，远程 `sessionId` 标失效。下一条消息在同一工作目录新开远程会话。当前 worker 命令仍带 `--always-approve`，对话里会写明工具自动批准。

同一工作目录可以有多条对话。左侧边栏「机群会话」和「机群」入口用同一位功能码。这一位为 0、接口失败或还没取到时，这段会话不出现，也不读取会话列表。允许时按机器列出：在线机器可以新建会话，也可以点开已有会话继续聊；离线机器只列出已有会话，对话区只读，不能新建也不能发送。还没有会话时先要绝对路径。相对路径拒绝。本机不检查远程目录是否存在。新建总是新开一条记录。worker 不在线时，新建和发送都返回 `machine_offline`。

单次派发每次仍自己 `session/new`，不取消对话已经打开的远程会话。

界面是 `#/fleet`。对话从左侧边栏进入，打开后占满主区域：消息在和普通会话相同的滚动区里，输入框贴在底部。侧栏、名册和对话顶栏显示这台 worker 最近一次连上来的 IP；断线后仍保留这个地址。名册和侧栏里的远程机器可以删除：从这台电脑的名册去掉，并删除保存在这里的任务和对话；在线时断开当前连接，对方再次连上后会重新出现。本机那一行不能删。名册里点机器（含远程和本机）填进单次派发表单。工作目录是目标机器上的绝对路径，相对路径会直接说明原因。派发表单和对话里都有模型下拉和刷新。失败行显示掉线、准备失败、找不到本机 Atlas、模型被拒绝或执行失败。排队行标明在等这台机器；带 `retryOf` 的行标明重试的是哪一条。设置卡在 Atlas 分区，登记 id 为 `fleet.listen`。
