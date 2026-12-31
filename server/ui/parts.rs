// 控制台是一个页面：下面这些文件按顺序首尾相接，中间不加任何东西，没有打包工具。
// 新文件要写进来才会生效。编译时由 src/api/mod.rs 拼好内嵌；NUTTLE_UI_FILE 指向这个目录时从磁盘现拼，改完刷新就能看到。
// 报错里的行号是拼好那一页的：node server/ui-page.cjs <行号> 换成哪个文件的第几行。
ui_page! {
    // 页头
    "html/head.html"                            // 标题、主题、外部脚本

    // 旧样式：都在 @layer base 里，层外的新样式一律压过它。只删不加，改界面写到 css/look/
    "css/base/_open.css"
    "css/base/controls.css"                     // 颜色与字号、设置行、平台、按钮、弹窗、登录
    "css/base/chats-guide-records.css"          // 微信聊天、群问答、演示台、数据表格
    "css/base/projects-bot.css"                 // 项目表、周报、会话、Bot 任务、技能
    "css/base/knowledge-work.css"               // 知识、在做、团队管理、拆解
    "css/base/pieces-storyboard.css"            // 成品、演示条、分镜
    "css/base/answers-team-briefs.css"          // 回答排版、团队、分析、下载
    "css/base/thread.css"                       // 原文详情、文档、聊天气泡
    "css/base/small-window-team.css"            // 命令面板、小窗、团队表格
    "css/base/frame.css"                        // 整体骨架、基础组件、首页、列表页
    "css/base/pages.css"                        // 各页
    "css/base/reading-desk.css"                 // 成品阅读、委托
    "css/base/shell-settings.css"               // 外壳、设置
    "css/base/records-downloads-projects.css"   // 数据、下载、项目
    "css/base/session-abilities.css"            // 会话、工作流、能力
    "css/base/sources-reading.css"              // 来源、简报、知识阅读
    "css/base/shots.css"                        // 分镜、剪辑
    "css/base/find-drawers.css"                 // 搜索、引导、接着做
    "css/base/chat-tools.css"                   // 会话里的工具、Bot 面板
    "css/base/workflow-week.css"                // 工作流版本、项目周报、视频成品
    "css/base/conversation.css"                 // 会话正文、小组
    "css/base/abilities-briefs.css"             // 能力中心、简报、案例
    "css/base/team-publish.css"                 // 团队资料、发布、交付
    "css/base/replay-meetings-services.css"     // 直播回放、会议、服务
    "css/base/endpoints-wechat.css"             // 接口页、微信列表
    "css/base/_close.css"

    // 新版外观：一页一份
    "css/look/shell.css"                        // 外壳：底色、左栏、白面板
    "css/look/pages.css"                        // 标题栏、各页共同的边距
    "css/look/chat.css"                         // 对话：项目会话、小组、Bot
    "css/look/blocks.css"                       // 各页共用的块：行、勾、封面格子、筛选
    "css/look/home.css"                         // 此刻
    "css/look/pieces.css"                       // 成品
    "css/look/records.css"                      // 刚记下
    "css/look/two-columns.css"                  // 左列加右边一块：群聊、设置
    "css/look/projects.css"                     // 项目、看板
    "css/look/knowledge.css"                    // 经验、事物、评估、简报
    "css/look/settings.css"                     // 设置
    "css/look/home-pages.css"                   // 等你处理、关于我、邮件简报
    "css/look/special-pages.css"                // 直播复盘、合并转发、图文物料
    "css/look/abilities.css"                    // 能力中心
    "css/look/bot.css"                          // Bot 的定时、记忆
    "css/look/drawers.css"                      // 抽屉、弹窗
    "css/look/small-window.css"                 // 小窗
    "css/look/thread.css"                       // 原文
    "css/look/team.css"                         // 团队
    "css/look/piece-read.css"                   // 成品阅读、编辑
    "css/look/reading.css"                      // 周报、交付报告、稿件
    "css/look/small-parts.css"                  // 没单独写过样子的小件
    "css/look/industry.css"                     // 行业工作台
    "css/look/storyboard.css"                   // 分镜

    // 页面骨架
    "html/body.html"                            // 演示台、帮助菜单
    "html/samples.html"                         // 七套示例的内容（一行一套，很长）
    "html/shell.html"                           // 左栏、顶栏
    "html/pages.html"                           // 各页的骨架
    "html/dialogs.html"                         // 小窗、弹窗、抽屉
    "html/_script.html"

    // 脚本 · 公共：都是全局函数，从上往下执行，用到的常量要先列
    "js/lang.js"                                // 界面语言
    "js/core.js"                                // 取元素、时间、字节、链接、发请求
    "js/fetch-scope.js"                         // 请求归哪个空间，切换空间时作废在途的
    "js/account.js"                             // 登录
    "js/enterprise-login.js"                    // 企业登录
    "js/account-devices.js"                     // 我的设备、退出、注销
    "js/dialogs.js"                             // 确认框、输入框、提示条、菜单
    "js/just-saved.js"                          // 「刚记下」提示条
    "js/mcp-connect.js"                         // 把囤囤鼠 MCP 接到各家 AI
    "js/poll.js"                                // 轮询、取数据

    // 脚本 · 数据与原文
    "js/capture-sites.js"                       // 在哪些网站上采集
    "js/records.js"                             // 数据页
    "js/market.js"                              // 来源：装、停、卸、反馈
    "js/thread.js"                              // 原文详情：视频、评论
    "js/bubbles.js"                             // 聊天气泡
    "js/pictures.js"                            // 轮播图、看大图
    "js/live.js"                                // 直播记录
    "js/article.js"                             // 文章、文档排版
    "js/records-batch.js"                       // 勾选、批量下载、新建分析
    "js/render.js"                              // 只重画变了的部分、动效

    // 脚本 · 委托与小组
    "js/chat-kinds.js"                          // Bot 与项目会话不同的地方
    "js/desk.js"                                // 委托：名单、详情、用量
    "js/desk-sources.js"                        // 委托的引用与交付
    "js/desk-actions.js"                        // 委托的动作、点名
    "js/assistant.js"                           // 回答下面的操作、小卡片
    "js/group-room.js"                          // 小组会话
    "js/desk-tasks.js"                          // 委托的核对、摘要

    // 脚本 · 工作流与能力
    "js/workflows.js"                           // 工作流：版本、试跑、示例
    "js/workflow-draft.js"                      // 拆步骤、改草案
    "js/workflow-run.js"                        // 运行、回执
    "js/abilities.js"                           // 能力
    "js/chat.js"                                // 输入框、粘贴、对话区重画

    // 脚本 · 下载、微信、直播回放
    "js/downloads.js"                           // 下载
    "js/updates.js"                             // 组件、更新、版本说明
    "js/wechat.js"                              // 微信本地库、会话列表
    "js/replay.js"                              // 直播回放
    "js/forwarded.js"                           // 合并转发
    "js/wechat-chat.js"                         // 打开的那个会话、今天的整理
    "js/work.js"                                // 会话旁的事项、交付物
    "js/reading.js"                             // 阅读页

    // 脚本 · Bot
    "js/bot.js"                                 // Bot 页的数据
    "js/usage.js"                               // 用量
    "js/bot-tasks.js"                           // 任务的状态与来源
    "js/report.js"                              // 定时任务的报告
    "js/project-notes.js"                       // 项目笔记
    "js/bot-panes.js"                           // 任务、定时与自动
    "js/bot-chat.js"                            // Bot 对话
    "js/chat-media.js"                          // 对话里的图片和视频
    "js/bot-engine.js"                          // 执行引擎
    "js/bot-memory.js"                          // 记忆、项目规则
    "js/skills.js"                              // 技能
    "js/mail-brief.js"                          // 邮件简报

    // 脚本 · 事项、首页、看板
    "js/work-items.js"                          // 事项列表、未归属
    "js/weekly.js"                              // 我的周报
    "js/follow-up.js"                           // 群聊跟进
    "js/register.js"                            // 从原话登记
    "js/home.js"                                // 此刻
    "js/decisions.js"                           // 等你拍板
    "js/home-list.js"                           // 此刻的列表
    "js/waiting.js"                             // 等你处理
    "js/me.js"                                  // 关于我
    "js/board.js"                               // 项目看板
    "js/deliveries.js"                          // 验收
    "js/board-card.js"                          // 事项详情、汇报
    "js/wechat-view.js"                         // 跳到某条消息、群聊页
    "js/certificate-recipes.js"                 // 侧栏提醒、证书、配方
    "js/platform-names.js"                      // 平台名、颜色、图标

    // 脚本 · 简报与知识
    "js/briefs.js"                              // 简报、分析
    "js/push.js"                                // 推送
    "js/data-policy.js"                         // 完整导出、数据保留、简报设置
    "js/things.js"                              // 事物
    "js/group-shares.js"                        // 群分享、群问答
    "js/knowledge.js"                           // 经验、评估、案例
    "js/topics.js"                              // 主题
    "js/breakdown.js"                           // 拆解
    "js/source-setup.js"                        // 飞书、伙伴网页
    "js/phone-agents.js"                        // 手机、各家 AI 的名字

    // 脚本 · 项目与会话
    "js/side.js"                                // 左栏的会话
    "js/projects.js"                            // 项目
    "js/crew.js"                                // 项目小组
    "js/project-setup.js"                       // 接目录、新建项目、接入 AI
    "js/session.js"                             // 项目会话
    "js/chat-files.js"                          // 会话里的图片与文件一栏、停到某条消息
    "js/phone-pair.js"                          // 手机配对
    "js/external-services.js"                   // 外部服务
    "js/connectors.js"                          // 接口来源、本机文件夹、邮箱
    "js/followed.js"                            // 关注
    "js/models.js"                              // 模型
    "js/todo.js"                                // 待处理、批准
    "js/small-window.js"                        // 小窗
    "js/find.js"                                // 搜索、引用
    "js/ai-reads.js"                            // AI 最近读取

    // 脚本 · 团队
    "js/team-share.js"                          // 项目来源共享
    "js/team.js"                                // 团队的数据、移交
    "js/team-admin.js"                          // 企业管理
    "js/team-library.js"                        // 团队资料
    "js/team-members.js"                        // 成员、团队页
    "js/team-projects.js"                       // 团队项目、邀请、看板
    "js/navigate.js"                            // 切换页面

    // 脚本 · 成品
    "js/pieces.js"                              // 成品
    "js/publish.js"                             // 发布
    "js/piece-page.js"                          // 成品页
    "js/works.js"                               // 作品档案、生成
    "js/after-publish.js"                       // 发布之后
    "js/cases.js"                               // 案例
    "js/gallery.js"                             // 成品列表、引用
    "js/sync-backup-relay.js"                   // 多设备同步、主库备份、云端中继
    "js/drawers.js"                             // 抽屉
    "js/report-desk.js"                         // 交付报告
    "js/settings-nav.js"                        // 去设置里的某一处、主题
    "js/lists.js"                               // 分页、排序、长文
    "js/raw-view.js"                            // 原始数据

    // 脚本 · 引导与示例
    "js/samples.js"                             // 七套示例的数据
    "js/sample-tour.js"                         // 示例的步骤、演示台
    "js/guide.js"                               // 上手清单、页面导览
    "js/media.js"                               // 媒体、导出、清理
    "js/capture-status.js"                      // 采集开关与状态
    "js/industry.js"                            // 行业工作台
    "js/storyboard.js"                          // 分镜
    "js/shot-queue.js"                          // 拆镜头的队列
    "js/demo-mode.js"                           // 演示模式

    // 脚本 · 外壳与二级页
    "js/shell.js"                               // 图标、返回、标题栏动作、启动准备
    "js/settings.js"                            // 设置的目录
    "js/record-list.js"                         // 刚记下
    "js/project-week.js"                        // 项目周报
    "js/page-setup.js"                          // 会话开头、工作流概览、团队资料预览
    "js/shots-panel.js"                         // 镜头清单
    "js/welcome.js"                             // 第一次用
    "js/tool-pages.js"                          // 当作页面打开的工具
    "js/service-tools.js"                       // 身份与空间、企业服务、诊断
    "js/meetings.js"                            // 会议记录
    "js/small-chat.js"                          // 小窗里的会议草稿
    "js/ability-center.js"                      // 能力中心
    "js/start.js"                               // 启动
    "html/end.html"                             // 行业切换的动画、结束标签
}
