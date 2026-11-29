# 知识库引擎

AtlasBuddy 里的独立引擎：把项目目录中的原文编成 `wiki/*.md`。它不打开桌面会话，不写 `~/.atlas`，也不监听 LLM Wiki 的 `19828`。

## 接口

- `wiki_open` / `wiki_read` / `wiki_write_pages` / `wiki_list` / `wiki_lint` / `wiki_search`
- `wiki_session_config_get` / `wiki_session_config_set` / `wiki_prompts_get` / `wiki_prompts_set` / `wiki_sessions_scan` / `wiki_sessions_sync`
- `wiki_fingerprint` 与 `{知识库}/.atlas-wiki/ingest-cache.json`：原文哈希没变就先确认；确认后会忽略这条记录再编译一次，并允许覆盖已有页面
- `wiki_complete`：另起一次 Atlas headless 补全，在后台线程等待，不卡住窗口。一次编译调用两次：先分析原文，再按 `FILE` 块生成 `wiki/*.md`。编译所用的模型在设置 → 知识库配置里选择；没选时用应用当前模型，再退到目录里的默认模型。子进程的工作目录是当前知识库目录。`GROK_HOME` 用能列出所选模型的家目录：独立模式下企业模型在共享的 `~/.atlas`，不在应用的 `agent-home`。单次时限在设置 → 知识库配置里调整，范围 1 到 60 分钟，默认 15；等待时持续读走输出，避免长回复把管道写满后停住。生成页面的轮次在设置 → 知识库配置里调整，范围 1 到 20，默认 6，并禁止读文件和改文件，避免轮次耗在工具调用上。提示写在临时文件里，用 `--prompt-file` 传入，避免 Windows 命令行放不下长原文。不进入正在打开的桌面会话，不改 `config.toml`，也不传 `--always-approve`。命令行进程启动后，页面提示「已经开始编译」

写入只接受项目内 `wiki/*.md`。一批页面有一条路径不合法，整批不落盘。默认不覆盖。`src/wiki/engine.ts` 负责两次提示和 `FILE` 块解析，模型通过 `complete` 注入。每次编译会在智能体看板的「工作中」放一张知识库卡片，排在当前会话前面。卡片和知识库页面都会显示当前阶段和已用时间；命令行进程每两秒回报一次，超过约 8 秒没有回报会提示进程没有继续回报。点击卡片可以看到读取、分析、生成、写入的进度。生成回复如果没有 `FILE` 块，会再要一次；仍然没有时，把正文存成 `wiki/sources/<原文名>.md`。模型不写 `wiki/index.md`、`wiki/overview.md`、`wiki/log.md`。页面落盘后，程序把新页面追加到目录和概览的「最近更新」，并在日志末尾追加一条 `ingest` 记录。后一页以新的 `---FILE:` 开头时，即使中间漏了 `---END FILE---` 也会切开。这次写出了正式页面后，删掉同一篇原文上次留下的 `wiki/sources/` 占位页。

新建知识库时可以选择类型（通用、研究、阅读、个人成长、商务），并在所选父目录下创建 `raw/` 与 `wiki/` 的对应文件夹和 `purpose.md`、`schema.md`、`index.md`。`schema.md` 与 `purpose.md` 同时写在知识库根目录和 `wiki/` 下，这样 llm-wiki 能打开同一目录。根上已有的这两份文件不覆盖。打开已有知识库时，若根上缺少而 `wiki/` 里有，会补上一份。编译先读根上的，没有再读 `wiki/` 里的。知识库配置里每一行有「初始化」。选定类型后必须再确认一次；确认会清空该目录里的全部页面和原文，再按所选类型重建，并重写根上的 `schema.md` 与 `purpose.md`。`.llm-wiki` 不删除、也不写入。个人知识库页用「知识库」按类型列出页面，用「文件」列出目录。图谱只读：边来自正文链接和 `related`；支持多种布局切换（力导向聚类、核心辐射、分类星簇、层级结构、环形布局）、按标题/路径/正文快速检索并聚焦定位、任意两节点之间的最短/备选关系路径与共同关联查找、点击节点展开 1/2 跳邻域与双向/出入链/同源检查器、分类图例与孤立节点筛选，以及双击节点或在检查器中打开现有页面预览。「原始资料」是单独一页，可以导入文件、文件夹或网址，并对每一份执行提取。编译所用的模型在设置 → 知识库配置里选择。

检索目前是关键词，不含向量库。侧栏只有一个入口「个人知识库」（`#/wiki`），页面只展示设置里配置的目录。提取从原始资料列表进行，不手填路径。设置 → 知识库配置可以添加目录，并指定哪一个是 Agent 默认；新会话会带上这个目录，不写 `config.toml`。每次编译如果模型返回了 token 用量，会记在该目录的 `.atlas-wiki/usage.json`，并在设置 → 知识库配置的编译记录里查看。文字稿 PDF 在导入时转成 Markdown 再写入 `raw/sources/`；扫描件不落盘，并返回明确错误。Office 解析仍不在这一期。

会话收集只读本机记录，不拉起 Claude、Cursor 或 Codex，也不写 `~/.atlas`。配置在该知识库的 `.atlas-wiki/session-ingest.json` 和 `.atlas-wiki/prompts.json`，不能用 `wiki_read` 打开。四家来源是 Atlas（当前 `GROK_HOME` 的 `sessions/`）、Claude Code（`~/.claude/projects`）、Cursor（`~/.cursor/projects/*/agent-transcripts`）、Codex（`~/.codex/sessions`）。家目录可以改；路径里的 `..` 和逃出家目录的文件会被拒绝。Atlas 的子会话和没有标题也没有 `updates.jsonl` 的空壳不列出。默认不自动入库，勾选后才写入。`#/wiki` 的「会话」里扫描和勾选；「同步并提取」把勾选的会话收成 `raw/sessions/<来源>/<id>.md`，再按工作目录合成 `raw/sessions/projects/*.md`，只编译这些项目篇。单篇会话不出现在「原始资料」列表里。摘要、分析、生成三段提示词可改，留空用内置说明。生成段后面固定追加 `FILE` 块格式，用户不能删掉。编译缓存的值是 `原文指纹:提示词版本`，只改提示词也会重编。
