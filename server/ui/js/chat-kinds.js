// 对话组件的输入区（附件条 + 输入框），Bot 与项目会话是同一套对话框：结构、拖入 / 粘贴 / 选文件（收的文件类型 CHAT_ACCEPT）、
// 「/」技能菜单、拖进技能文件夹去装、技能按钮、回车发送、草稿、拉高、回到底部、发送 / 停止都只写在这里，两边一起有。
// 有意不同（用户定的）：@ 成员只在 Bot（2026-12-20 协作成员挪进项目会话的「工作流程」）
// ⚠ 输入框加新功能就加在这一层（chatIn / chatKey / chatInput / chatDrop），不要挂进 CHAT.bc 或 CHAT.as：
//   2026-12-20 用户：「/」菜单、文件附件原来只挂在 Bot 一边，项目会话每次都要提出来才补。
// CHAT 里只登记两边确实不同的：发到哪、附件怎么收（Bot 把视频拆帧 / 文档读成文字，项目会话存成文件给本机 AI 路径）、草稿键，和 Bot 的推荐问题
const CHAT_ACCEPT = 'image/*,video/*,.csv,.tsv,.json,.xlsx,.txt,.md,.pdf,.docx,.pptx';
const CHAT = {
  bc: { add: fs => bcAddFiles(fs), send: () => bcAsk(), dk: () => resumeKey('bcDraft'),
    input: el => { if (!el.value) sg.picked = null; } },
  as: { add: fs => asAddFiles(fs), send: () => asSend(), dk: () => resumeKey('asDraft:' + (ses.crew ? 'crew' + ses.crew : ses.sid || ses.conn || '')), input: el => { if (ses.crew) crewAtTyped(el); } },
};
let abilityCtx=null,ndsManaged=null;
const abilityBusy=new Set();
function abilityRead(key,fallback=null) {
  try{return JSON.parse(localStorage[key]||'null')??fallback;}catch{return fallback;}
}
