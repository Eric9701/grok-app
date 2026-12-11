# Settings IA（设置页信息架构）

Agent / 贡献者维护设置 UI 时**必读**。目标：层次清晰、可搜可跳、加设置不腐烂。

## 架构

| 层 | 位置 | 职责 |
|----|------|------|
| Registry | `src/lib/settingsCatalog.ts` | 一级导航、页内 tab、可搜条目、hash 解析 |
| Shell | `src/components/SettingsPage.tsx` | 左栏 + 搜索命中列表 + 分 section 内容 |
| 路由 | `App.tsx` hash | `#/settings/{section}[/{tab}]` |

## 一级导航（14 项，禁止双登记）

个人：`general` · `appearance` · `account` · `archived` · `pet`（展示名「宠物」。侧栏入口和斜杠 `/pet` 已注释，目录注册仍保留，深链 `#/settings/pet` 仍可打开）  
系统：`extensions` · `runtime` · `atlas` · `wiki`（展示名「知识库配置」）· `issues`（展示名「任务配置」）· `agent_cli`（展示名「智能体 CLI」）· `remote_im`（展示名「远程控制」）· `shortcuts` · `about`

机群、个人知识库、远程控制、智能体 CLI、数据库、任务是否出现，由 atlas-server `GET /atlas/v1/feature-mask` 的十进制控制码决定。从右往左：位 0（1）机群，位 1（2）个人知识库，位 2（4）远程控制，位 3（8）智能体 CLI，位 4（16）数据库，位 5（32）任务。为 1 才显示侧栏入口、对应页面和设置节；搜索命中同样滤掉。机群这一位为 0 时，会话树里的「机群会话」也不出现，Atlas 设置里的监听卡和 `fleet.listen` 搜索命中一并隐藏。直接打开被关掉的 `#/fleet`、`#/wiki`、`#/database`、`#/issues` 或 `#/settings/remote_im`、`#/settings/wiki`、`#/settings/agent_cli`、`#/settings/database`、`#/settings/issues` 时回到工作台或常规设置。接口失败、未登录或结果还没回来都按 0。不写入设置。目录注册表仍保留这些节。`--show-remote` 不再决定远程控制是否可见。远程控制这一位为 0 时，原先已保存的 IM 渠道也不连接、不随应用拉起；已保存的启用配置保留，这一位重新变为 1 后才按原配置启动。数据库这一位为 0 时，不向会话注入 Tabularis MCP。任务这一位为 0 时，不显示任务页和设置里的任务配置，不向会话注入 `atlas-issues`，不认领运行，界面命令和回环 `/v1/issue-board` 都拒绝。

**不要**再往 `SETTINGS_NAV` 塞重复 `runtime`。

## 页内 Tab

| Section | Tabs |
|---------|------|
| general | `composer` · `permissions` · `agent`（含 experimental memory、memory browser、**memory embedding 0.2.117**） · `app` |
| appearance | `theme`（主题：浅深色 / 皮肤 / 背景 / 文字色与阴影）· `interface`（界面：聊天展示，含默认浏览器 / 打开链接前确认） |
| account | `official`（界面只显示官方账户。`providers` / `extras` 仍在目录里，深链和上次路由都落到 `official`） |
| extensions | `plugins`（含 Discover **+** 本地路径安装 `settings-anchor-ext-plugins-install`）· `mcp` · `skills`（含 **探测 Claude/Cursor 技能** 开关，`#/settings/extensions/skills` → `settings-anchor-ext-skills-discover`）· `rules`（Cursor 式规则编辑，写 CLI 真实文件）· `commands`（斜杠命令 markdown）· `agents` · `hooks`（**无** `market` / `apps`；`#/settings/extensions/market` → `plugins` 可安装目录锚点） |
| runtime | `cli` · `connection` · `ssh` · `network` · `pool` · `tools` · `privacy` |
| atlas | 无 tab（每条 Relay 选 CLI 与模型、云端站点） |
| wiki | 无 tab（知识库目录、Agent 默认、会话来源、定时导入、提取提示词、编译模型、编译轮次、编译超时、编译记录、只读 MCP） |
| issues | 无 tab（任务智能体、本机 MCP） |
| agent_cli | 无 tab（多 CLI 运行时、新建会话默认） |
| remote_im（远程控制） | `im`（IM 通信）· `mirror`（手机镜像） |
| pet | `look`（外观设置：顶栏开关+尺寸，左侧预览，右侧形体/表情/颜色/眼睛）· `bubbles`（气泡设置：提示框、进度条、自动关闭、形状/背景） |
| 其余 | 无 tab（单页） |

默认 tab 见 `SETTINGS_NAV[].defaultTab`。

## 深链

```
#/settings/general                  → general/composer
#/settings/extensions/mcp           → 扩展 · MCP
#/settings/runtime/ssh              → CLI · SSH
#/settings/runtime/tools            → CLI · 诊断
#/settings/runtime/tools?pr=42      → 诊断 · PR hub（可选高亮 PR #42；ship 成功「在 PR 中心打开」）
#/settings/runtime/privacy          → CLI · 隐私中心
#/settings/atlas                     → Atlas（Relay + 云端站点）
#/settings/wiki                      → 知识库配置（目录、Agent 默认、会话来源、提取提示词、编译模型、编译轮次、编译超时、编译记录、只读 MCP）
#/settings/issues                    → 任务配置（智能体、本机 MCP）
#/settings/agent_cli                 → 智能体 CLI（独立 `agent-runtimes.json`）
#/settings/account/providers        → 官方账户（自定义提供商已从界面隐藏）
#/settings/account/extras           → 官方账户（拓展已从界面隐藏）
#/settings/remote_im                → 远程控制 · IM 通信
#/settings/remote_im/mirror         → 远程控制 · 手机镜像
#/settings/appearance               → appearance/theme
#/settings/appearance/interface     → 外观 · 界面（聊天展示）
#/settings/pet                      → pet/look
#/settings/pet/look                 → 宠物 · 外观设置
#/settings/pet/bubbles              → 宠物 · 气泡设置
```

- 仅 section 的旧链**永远有效**（落到 default tab）。
- 未知 tab → default tab，不白屏。
- 构建：`buildSettingsHash`；解析：`parseSettingsHash`。

## 搜索与跳转

1. 用户输入 → `searchSettingsEntries` 匹配 label/desc/keywords（中英）。
2. 左栏筛 section + 展示命中列表（路径：`扩展 · MCP`）。
3. 点击命中 → `section + tab` + `scrollIntoView(anchorId)` + 短暂 `is-search-hit`。

## 管理面 vs 诊断面

| 面 | 放哪 | 说明 |
|----|------|------|
| 管理 Skills/MCP/Plugins/Hooks/Agents + 插件页内目录 | **扩展** | 可写开关、安装、移除；无独立市场 Tab |
| 只读 project inspect 摘要 | **运行时 · 诊断** | 保留；文案链到扩展 |
| CLI 路径 / **Atlas CLI 安装基址** (`runtime.atlasCliMirror`) / **CLI 端点** (`runtime.atlasEndpoints`，只读 `~/.atlas/config.toml` 的 `[endpoints]`) / ACP / 进程池 / Doctor / Managed setup / Privacy center | **运行时** | 不进扩展 |
| Atlas Relay（每条选 CLI 与模型）+ 云端站点 URL | **Atlas** | `atlas.relayAgent` / `atlas.relayAgentHealth` / `atlas.cloudSite`；CLI 安装基址仍在运行时 |
| 多 CLI 运行时（二进制 / 家目录 / 新建会话默认） | **智能体 CLI** | `agent-runtimes.json`，不进 App 设置 |
| 本机会话列表 + 按 id 续跑（#626 第一刀） | **运行时 · 连接** | `runtime.sessionApi`；见 [session-api.md](./session-api.md) |

## 新增设置 — 强制清单

每次加用户可见设置项：

1. **UI** 落在正确 section/tab，控件带稳定 `id={anchorId}`。  
2. **`SETTINGS_ENTRIES` 登记**：`id` · `section` · `tab?` · `anchorId` · `labelKey` · `descKeys?` · `keywords?`。  
3. **i18n**：`messages.ts` en + zh，以及 `zh-tw.ts` 同步。  
4. **禁止**只改 UI 不登记（搜索会漏）。  
5. **慎加一级菜单**：跨产品域才加；否则优先页内 tab。  
6. **不改坏读写**：只动展示/导航时勿改 `settings_get/set` 字段语义与扩展 API 行为。  
7. 跑 `settingsCatalog.test.ts`（invariants + 搜索样例）。

## 相关

- 计划：`docs/plans/2026-07-26-settings-ia-reorg.md`
- i18n：`docs/llm-wiki/i18n.md`
- 账户分栏：`docs/llm-wiki/account.md`
- 插件市场：`docs/llm-wiki/plugins-marketplace.md`
