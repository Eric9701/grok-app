# 任务账本

AtlasBuddy 里的任务账本按项目保存任务，并把任务分给智能体执行。账本在应用数据目录的 `issue-board/issue-board.sqlite`。它不写 `settings.json`，不写 `~/.atlas`，也不写 Fleet 的任务文件。

任务占用功能码的位 5（32），和机群、知识库同一套 atlas-server 控制码。这一位为 0、接口失败或还没取到时，侧栏不出现任务，设置里也不出现任务配置。`#/issues` 回到工作台，`#/settings/issues` 回到常规设置。会话不注入 `atlas-issues`，认领循环不取新运行。界面命令和回环 `/v1/issue-board` 返回 `forbidden`。

侧栏项目仍是受信任的文件夹。任务项目只保存名称、说明和一个本机绝对路径。界面可以从当前侧栏项目把路径抄进来。路径还不是受信任的本地项目时，分配可以记下执行人，但开跑会失败，原因是 `cwd_untrusted`。

## 状态

`backlog`，`todo`，`in_progress`，`in_review`，`blocked`，`done`，`cancelled`。

- `backlog` 上分配只改执行人。
- `todo` 以及其后的非终态分配给智能体时，会排队一次运行。请求可以带 `start: false`，只改归属。
- 人（`human`）不会开跑。
- 任务可以改到另一个项目，或改成不关联项目。编号不变，这次改动不会新开一次运行。目标项目里已有同名未关闭任务时，改动被拒绝。
- 认领后任务变为 `in_progress`。
- 进程正常退出只把这次运行标为 `completed`。任务状态不变。交付时要由执行人改成 `in_review`。若这次运行里执行人没有自己写评论，宿主把助手正文写成一条评论，执行人就是评论作者。
- 评论作者是 `external`、`agent` 或智能体 id 时，明细显示智能体名称。名称取这条评论发生时正在跑的执行人；对不上运行时，用任务当前的执行人。对不上任何人时才显示「外部智能体」。`user` 显示为当前用户，`human` 显示为人，`system` 显示为系统。
- Cursor 配置的模型对不上本次会话列出的 modelId，或 `session/set_model` 拒绝该 id 时，这次运行不因此失败，继续用该 CLI 的默认模型并把审核正文写回。
- 运行进入完成、失败或取消后，界面弹出一条提示，写明编号和标题。点它会打开这条任务。窗口不在前台时，同时发一条桌面通知。这次提示不改变任务状态。
- 进程失败时，运行失败，任务改为 `blocked`，并写一条失败评论。
- 每个智能体同时只占用自己的并发上限（默认 1）。
- 应用重启后，进行中的运行失败，原因是 `host_restarted`。

同一项目里，未关闭任务的标题在忽略大小写和多余空格后相同，则创建返回已有任务，除非 `allow_duplicate`。相同的 `client_token` 也返回已有任务，且不会再排队一次运行。分类不参与这次查重。

## 分类

分类是账本级的组织字段，全账本一份，不按项目复制。换项目或没有项目时，分类仍留在任务上。预置 id 固定为 `requirement`、`design`、`development`、`bugfix`、`other`。显示名为空时界面用各语言自己的文案；改名后各种语言都显示存下来的名字。

可以改名、新增、删除和排序。`other` 不能删除。删除其他分类时，它名下的任务在同一次写入里改到 `other`。旧账本打开后，已有任务都归入 `other`。新建时不指定分类，也是 `other`。

任务页可在看板和列表间切换，保留搜索和筛选条件。两种视图都只显示有结果的状态组，组内按编号从新到旧排列。看板按状态分列，列表按状态纵向排列。详情中的评论和运行记录可以切换，切换时保留未发送的评论。分类出现在卡片标签和工作区顶栏。顶栏还可以按关键词、状态、优先级、项目和执行人检索，和分类一起用。关键词匹配标题、编号（`T-24` 与 `24`）和说明，忽略大小写，约 200 毫秒后刷新。清空条件回到全部任务。没有命中时显示空状态。账本没有分页。

任务卡右上角，以及任务详情里，可以把任务复制成一条纯文本提示词。简体中文默认是「拉取Atlas issue 【T-编号】」。模板是 `issueBoard.copyPrompt.template`，占位符还有 `{title}`、`{description}`、`{number}`。复制失败只改按钮提示，不打开任务。

改分类不排队、不改状态、不写评论。执行提示词多一行分类显示名，认领和运行结束不读这个字段。

界面和回环可以维护分类目录。MCP 只读目录（`issue_categories`），并可以用 `issue_category` 改某一条任务的分类。目录的增删改不进 MCP。

## 接口

界面命令和回环 `GET/POST/PATCH /v1/issue-board/...` 调用同一套函数。回环沿用会话接口的地址和令牌（`session-api.json`）。应用或托盘活着时这些接口才可用。

stdio MCP 脚本写在 `{app_data}/mcp/issue-board/issue-board-mcp.mjs`。工具名：`issue_projects`，`issue_agents`，`issue_list`，`issue_get`，`issue_categories`，`issue_create`，`issue_comment`，`issue_assign`，`issue_project`，`issue_category`，`issue_status`。前五个标了 `annotations.readOnlyHint: true`。当前 Cursor 的 Ask 模式把权限策略设成只读工作区，未在允许列表里的 MCP 一律拒绝，不看这个标记。要在 Ask 模式里读任务，把 `user-atlas-issues-cursor:issue_get`、`issue_list`、`issue_projects`、`issue_agents`、`issue_categories` 加进 Cursor 的 MCP 允许列表。写入类工具不要加入，否则 Ask 模式也能改任务。令牌不出现在进程参数里。本机会话会注入名为 `atlas-issues` 的 MCP。智能体和 MCP 配置在设置的「任务配置」（`#/settings/issues`），不在任务页上。复制出去的服务名按客户端分开：Cursor 是 `atlas-issues-cursor`，Codex 是 `atlas-issue-codex`，Claude Code 是 `atlas-issue-claude`。Cursor 不能用 `atlas-issues`：应用启动智能体时会关闭 Cursor MCP 扫描，CLI 仍会按 `~/.cursor/mcp.json` 里的名字丢掉同名的 ACP 服务，AtlasBuddy 里就看不到这些工具，Cursor 自己却能调用。

任务配置里显示这个服务能不能启动，并可以重新连接。重新连接会把包含 `atlas-issues` 的服务列表交给当前会话。这一轮还在跑时，等它结束后再连接。已经失败的那一次调用不会自动重试。

知识库功能位打开并且指定了 Agent 默认库时，执行提示词会要求动手前用 `atlas-wiki` 检索，评论里引用命中的页面路径，并且不要直接改 `wiki/`。任务运行会把这个只读 MCP 和 `atlas-issues` 一起交给执行进程；Claude 的临时 MCP 文件里也有这两项。没有默认库时提示词不提知识库，运行照常开始。任务详情可以把这条任务沉淀成默认库的 `raw/issues/{编号}.md`，这一步不编译。

执行仍走现有运行时。空的运行时表示当前 Atlas。智能体可以指定模型；留空则沿用运行时自己的模型。指定之后，这次运行会把该模型传给 CLI，并在会话里设置。Claude 额外读取一份本次运行的 MCP 文件，因为这条链路不从 `session/new` 接收 MCP。

任务详情的评论框输入 `@` 会列出已配置的智能体。选中后写入 `@名字`。添加这条评论时，把任务分给文中最后一次完整提到的那一位；是否开跑仍看「可以开跑时开始一次运行」。人不会出现在这个列表里。只写了一半的 `@` 不会分配。

每次运行都留一份执行日志，Cursor、Claude Code 和 Atlas 同一条链路。日志只收折好的思考、回复、工具调用，加上进程的错误输出和一行运行时名字。不存原始帧。文件在 `{app_data}/issue-board/logs/{runId}.jsonl`，最多 200 行。任务详情里可以打开，运行过程中会刷新。界面命令 `issue_board_run_log` 和回环 `GET /v1/issue-board/runs/{id}/log` 读的是同一份。
