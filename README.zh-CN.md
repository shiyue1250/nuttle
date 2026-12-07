<p align="center"><img src="icon.png" width="96" alt="囤囤鼠 Nuttle"></p>

<h1 align="center">囤囤鼠 Nuttle</h1>

<p align="center"><b>看过聊过的，交给囤囤鼠出成品。</b><br>
自动攒起你跨平台的真实资料，派 Bot 在你自己的电脑上执行，交出每条结论都能点回原话的成品。</p>

<p align="center"><a href="https://tuntunshu.cn"><b>tuntunshu.cn</b></a> · <a href="https://nuttle.dev/en/">nuttle.dev</a> · <a href="README.md">English</a></p>

<p align="center"><img src="preview-zh.png" alt="囤囤鼠（示意图）" width="800"></p>

- ✓ 跑在你的电脑上，资料留在本机　✓ 桌面端功能不用登录　✓ 经 MCP 接任意 AI　✓ 开源（AGPL-3.0）

## 下载

| | |
| --- | --- |
| **电脑端** | [macOS（Apple 芯片）](https://tuntunshu.cn/download/macos?src=github) · [Windows（64 位）](https://tuntunshu.cn/download/windows?src=github) |
| **手机端** | [iPhone](https://tuntunshu.cn/download/ios?src=github) · [Android](https://tuntunshu.cn/download/android?src=github) |

手机 App 是电脑端的搭档：扫码配对后，在手机上派活、批准、看结果。海外用户请到 [nuttle.dev](https://nuttle.dev/en/) 下载。

## 能做什么

**边用边攒资料。** 你浏览、聊天、看视频时，囤囤鼠把帖子和完整评论、群聊、视频和转写稿、邮件、本机文件收进电脑上的同一个资料库，能搜。它不多发请求，也不替你翻页。

**派活，不只是聊天。** 跟内置的 Bot 说要什么，它拆成待办清单逐项做——读你的资料库、用你已登录的 Chrome 翻网页——做完进成品页。加上每天几个时刻就是定时任务；跑顺的流程能存成「我的方法」一句话复用。

**每条结论都能点回原话。** 成品带出处，指到具体那句话、那条帖子、那行聊天记录；对不上原话的自动剔除。

**直播、回放、邮箱替你盯。** 每场直播一份汇总（整场转写、评论、讲过的商品）；日报、周报、月报；邮箱 Bot 提醒等你回的邮件。语音转文字可以用本机模型，不上传。

**项目。** 每件事建一个项目，多个项目同时推进：绑目录、关联群聊和知识，在项目里起 Claude Code 或 Codex 会话，按实际发生的事自动汇总周报。

**成品能发出去。** 成品按草稿、待发、已发管理；可以生成加密的只读链接，对方用浏览器就能看，服务器看不到内容。标「已发」后每天记播放、点赞、评论，满 3 天给复盘建议。

**从一台电脑到团队。** 几台电脑之间加密同步，团队 3 人以内免费，离开电脑时用手机 App 接着指挥。

## 接 Claude Code 或任意 MCP 客户端

囤囤鼠开着的时候，本机有一个 MCP 服务（streamable HTTP，只监听本机）：

```bash
claude mcp add --transport http nuttle http://127.0.0.1:8787/mcp
```

也可以装 Claude Code 插件——同样的连接，另带一个把你浏览过的任意网站做成映射卡的技能：

```bash
claude plugin marketplace add shiyue1250/nuttle-registry
claude plugin install nuttle@nuttle
```

Claude Desktop 等只能启动本地命令的客户端，用 [`nuttle-mcp`](mcp/) 桥接，写进 `claude_desktop_config.json`：

```json
{ "mcpServers": { "nuttle": { "command": "npx", "args": ["-y", "nuttle-mcp"] } } }
```

其他客户端（Cursor、Codex 等）指向 `http://127.0.0.1:8787/mcp`；Codex 在 `~/.codex/config.toml` 里加 `[mcp_servers.nuttle]`，`url = "http://127.0.0.1:8787/mcp"`。

然后可以这样问：

- 「我今天看的这些帖子里，大家在抱怨什么？」
- 「等我把这个帖子往下翻完，再总结评论。」
- 「把这些评论归成需求清单，附原话。」
- 「这周几个项目群里还有哪些事没收尾？」

没装之前想先试：`https://nuttle.dev/mcp` 是一个只读的演示服务，数据是虚构的。

不开桌面端（服务器、容器里）：`nuttle mcp` 按数据目录用标准输入输出提供同一套工具，不开窗口、不采集。

```bash
docker build -t nuttle-mcp .
docker run -i --rm -v nuttle-data:/data nuttle-mcp
```

## 资料从哪来

小红书 · 抖音 · 快手 · B 站 · 豆瓣 · 公众号文章 · 视频号（视频与直播）· 微信与企业微信聊天 · 飞书 · 邮箱（IMAP）· 本机文件夹 · YouTube · X · Reddit · Instagram · TikTok · Amazon——没列出的网站打开「发现」也能记，手机上用系统分享也能传回电脑。

结果可以推到飞书、Webhook、Bark、ntfy。

## 你说了算

- Bot 默认直接执行工具；随时可以在「AI 权限」里改成每步先批准。不可撤回、对外的动作可以设成总是等你点头。
- 浏览器自动化用的是你自己的 Chrome 和已有的登录状态，不上传密码。
- 资料存在本机的数据库里，随时能用开放格式全部导出。
- 从另一台电脑读资料，全程端到端加密。

## 常见问题

**数据会上传吗？** 个人资料库只在你电脑上。AI 读到的内容会交给你选的模型，和别的工具结果一样。要经过我们服务器的功能——分享链接、配对手机、团队、几台电脑同步——需要登录，涉及内容的部分端到端加密。详见[隐私政策](https://tuntunshu.cn/privacy/)。

**收费吗？** 桌面端免费，功能不用登录。团队 3 人以内免费。

**会被平台封号吗？** 囤囤鼠不多发请求、不替你翻页，只留下你浏览时页面已经加载的内容。各平台的规则以平台为准。

**没列出的网站怎么办？** 对那个网站打开「发现」，或者写一张映射卡，见[开发者指南](https://tuntunshu.cn/developers/)。

**开源吗？** 开源。本仓库是桌面端的全部源码，许可证 [AGPL-3.0](LICENSE)；平台包和映射卡在 [shiyue1250/nuttle-registry](https://github.com/shiyue1250/nuttle-registry)。官网、账号与团队服务器、手机 App 不开源。名字和图标另有说明，见 [TRADEMARKS.md](TRADEMARKS.md)。

## 从源码编译

```bash
git clone --recursive https://github.com/shiyue1250/nuttle
cd nuttle/src-tauri
cargo test --lib
NUTTLE_DIR=/一个空目录 NUTTLE_UI_FILE=../server/ui.html cargo run
```

环境要求、测试和提交改动的方式见 [CONTRIBUTING.md](CONTRIBUTING.md)；代码结构见 [src-tauri/ARCHITECTURE.md](src-tauri/ARCHITECTURE.md)；第三方软件见 [THIRD-PARTY.md](THIRD-PARTY.md)。[`mcp/`](mcp/) 桥接程序仍是 MIT 许可证。
