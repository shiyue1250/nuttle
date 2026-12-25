# 桌面端代码结构

囤囤鼠（Nuttle）桌面端是一个 Tauri 2 程序：一个进程里同时跑本机 HTTP 服务（`127.0.0.1:8787`）、系统代理采集、MCP 出口和控制台窗口。数据全部存在用户电脑上的一个 SQLite 库里。

## 仓库顶层

| 路径 | 是什么 |
| --- | --- |
| `src-tauri/` | 桌面端主体（Rust）。本文讲的就是它 |
| `server/ui/` | 控制台界面：一个页面拆成的一组文件，按 `parts.rs` 的顺序首尾相接，没有打包工具，函数都是全局的。编译时拼好内嵌进程序，由本机服务在 `/` 提供；开发时设 `NUTTLE_UI_FILE` 指向这个目录可以改完刷新即生效。新文件要写进 `parts.rs`；新样式写到 `css/look/`，`css/base/` 是旧样式，只删不加。报错里的行号用 `node server/ui-page.cjs <行号>` 换成文件与行；2026-12 以前的改动记录用 `git blame -C -C <文件>` 能一直查到拆分前的 `server/ui.html` |
| `extension/` | 浏览器扩展：在页面里记录接口响应，发给本机 `POST /ingest` |
| `plugins/` | 随程序内置的采集插件（各平台的补充解析与下载） |
| `registry/` | 平台包与映射卡：描述某个平台有哪些接口、每个接口怎么提取成结构化记录。独立仓库，以 submodule 引入 |
| `src-tauri/insights/` | 交给模型的任务书（Markdown），编译时内嵌 |
| `src-tauri/bot-skills/` | 内置的 Bot 技能 |
| `src-tauri/pi-runtime/` | Bot 运行时的适配脚本 |
| `src-tauri/vendor/` | 改过的第三方代码（代理库、SILK 解码等） |

## 数据怎么流动

```
浏览器扩展 ─┐
系统代理   ─┼─► POST /ingest ─► raw（原始响应）─► 映射卡提取 ─► entities / resources / products
本机数据   ─┘                                              │
（微信库、邮箱、文件夹、飞书）                              ▼
                                         整理（知识、事物、问答、简报）
                                                           │
                                                           ▼
                                         产出（在做、任务、成品、分享链接）
                                                           │
                              ┌────────────────────────────┼───────────────────────┐
                              ▼                            ▼                       ▼
                        控制台（/api/*）              MCP 出口（/mcp）        推送 / 手机 / 团队
```

- **进**：三条路进同一个入口。扩展和代理拿到的是平台接口的原始响应，原样存进 `raw`；本机数据源（微信本地库、IMAP 邮箱、本机文件夹、飞书）各自读取后也写成同样的记录。
- **提取**：映射卡（`mappings` 表，来自 `registry/` 或用户自己注册）按接口路径匹配原始响应，提取成 `entities`（帖子、评论、消息、商品等）。映射卡改了可以对旧数据重跑。
- **出**：控制台走本机 HTTP 接口；外部 AI 走 MCP；另有 Webhook 推送、手机 App、团队共享几个出口。

## `src-tauri/src/` 的目录

每个目录是一组能力，目录里的 `mod.rs` 只做模块声明。`lib.rs` 把各组里的模块重新导出到 crate 根，所以代码里写的是 `crate::store`、`crate::proxy` 这样的短路径。

| 目录 | 管什么 | 主要模块 |
| --- | --- | --- |
| `base/` | 底座，各处都用 | `store`（本地库）、`files`、`logfile`、`events`（SSE 事件）、`service`（连哪台服务器）、`updater`、`tray`、`win`、`usage`、`quota`、`export` |
| `capture/` | 收进来 | `proxy`（本机 MITM 代理）、`plugins` / `plugin_store`（插件运行时与商店）、`registry` / `platforms`（平台包）、`connector`（声明式 HTTP 连接器）、`downloads` / `ytdlp`（资源下载）、`xhs_album`（小红书专辑下载，一次一个专辑、一篇一篇来）、`asr_local`（本机语音转写）、`live` / `douyin_live` / `wecom_live` / `replay`（直播与回放）、`mail`、`feishu`、`webdav`、`sync`、`browser`（让 AI 操作用户自己的浏览器） |
| `capture/wechat/` | 微信本机数据 | `wechat_local`（读解密后的本地库）、`wechat_chat`（聊天记录导入）、`wx_watch`（盯库文件变化）、`wxgf` / `silk`（图片与语音解码） |
| `organize/` | 理清楚 | `kb` / `know`（知识）、`insights`（分析任务）、`digest`（简报）、`things`（事物）、`qa` / `shares` / `group_today`（群聊整理）、`parts` / `shotq`（内容拆解） |
| `workbench/` | 真干起来 | `work`（在做）、`projects`、`tasks`（Bot 任务调度）、`pieces`（成品）、`share_links`（分享链接）、`gen` / `works`（视频生成与作品档案）、`industry`（行业包）、`demo`（演示模式） |
| `ai/` | 谁来干活 | `llm`（模型调用）、`bot_chat` / `bot_pi`（Bot 对话与运行时）、`bot_skills`、`bot_memory`、`agent`（项目会话）、`term`（内嵌终端）、`mcp`（MCP 出口）、`mcp_client` / `mcp_oauth`（接入外部 MCP 服务） |
| `devices/` | 多端 | `account`（账号与授权）、`carry`（设置跟着账号走）、`devlink`（设备互访）、`relay`（云端 AI 中继）、`phone*`（手机 App 的电脑这头）、`push`（Webhook 推送）、`subs`（定时任务） |
| `collab/` | 团队 | `team`、`team_sources`（项目来源共享）、`enterprise`（企业版） |
| `api/` | 本机 HTTP 接口 | `mod.rs` 是路由表和共用小函数；处理函数按上面的分组放在 `api/<分组>.rs` |

`lib.rs` 负责启动：单实例锁、打开本地库、起本机服务与各个后台任务、建窗口与托盘。`main.rs` 只分发命令行（`--check`、`card`、`plugin` 等）。

## 本地库（`base/store.rs`）

一个 SQLite 文件，在数据目录下。`store::open` 建表并做迁移，返回的 `Shared`（`Arc<App>`）传给所有处理函数。各模块自己的表在各自的 `init` 里建，`store` 统一调用。

| 一组表 | 存什么 |
| --- | --- |
| `raw` | 采到的原始响应，按接口路径归类。一切的来源，可以随时重新提取 |
| `mappings`、`platforms`、`iface_*` | 映射卡、平台包、接口备注 |
| `entities`、`entity_versions`、`entity_tags`、`resources`、`products`、`downloads` | 提取出的记录、它们的历史版本、媒体资源与下载状态 |
| `things`、`thing_aliases`、`obj_links` | 跨平台的「事物」与对象之间的关联 |
| `kb_*`、`insight_*`、`qas`、`shares`、`parts` | 知识、分析、问答、分享沉淀、拆解结果 |
| `work_*`、`project_notes`、`pieces`、`piece_*`、`gen_jobs` | 在做、项目、成品及版本、生成任务 |
| `bot_*`、`agent_*`、`llm_usage`、`mcp_calls` | Bot 对话与记忆、项目会话、模型与 MCP 用量 |
| `push_*`、`phone_pairs`、`team_*`、`enterprise_*` | 推送、手机配对、团队与企业版的本地缓存 |
| `settings` | 键值配置 |

密钥（模型 Key、账号凭证等）不进库，存在系统凭据管理器里（Windows 凭据管理器 / macOS 钥匙串）。

## 编译开关

`Cargo.toml` 的 `[features]`：`gui`（窗口、托盘、应用内更新、系统通知，即 Tauri）、`team`（团队与项目来源共享）、`enterprise`（企业版的可选服务）、`phone`（手机 App 的电脑这头），默认全开，官方安装包也是全开。

关掉 `gui` 只剩命令行入口（`nuttle mcp`、`--check`、`card`、`plugin`），Linux 上不再链接 GTK / WebKit：仓库根目录的 `Dockerfile` 就这样编。窗口相关的函数在 `base/win.rs` 里各有一个不带窗口时的版本（叫窗口、屏幕标签什么都不做，通知不弹），`base/mod.rs` 里有不带更新的 `updater` 替身。

关掉某一项时，编进去的是一个入口相同、什么都不做的替身模块（`devices/phone_off.rs`、`collab/team_off.rs`、`collab/enterprise/off.rs`），所以调用它们的地方不需要写 `cfg`。本机服务的 `/api/state` 会报告 `features`，控制台据此隐藏对应入口。

```
cargo check --no-default-features                 # 全关（也不带窗口）
cargo check --no-default-features --features team # 只开团队
cargo check --no-default-features --features team,enterprise,phone  # Docker 里的编法：只关窗口
```

`enterprise` 里的身份核心（`identity`、`namespace`、`session`、`transport`、`lifecycle`）不在开关范围内：Bot、模型调用、账号都靠它判断当前是哪个身份，所以始终编译。

## 测试

`cargo test --lib`。少数测试要用 Node 起一个真实的服务端，脚本不在本仓库；`build.rs` 发现脚本目录不存在时，这些测试标为 ignored，并写明原因。
