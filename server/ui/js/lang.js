// ── 界面语言：中文是原文；英文时按 /i18n-en.js 的对照翻译页面上的文字和提示 ──
// 未设过语言就跟随系统；设置存服务端 ui_lang，本地再缓存一份，免得每次打开先闪一下中文
const CJK = /[\u3400-\u9fff]/;
const LANG = (() => { let l; try { l = localStorage.getItem('ui_lang'); } catch {}
  return l === 'zh' || l === 'en' ? l : (navigator.language || '').toLowerCase().startsWith('zh') ? 'zh' : 'en'; })();
const EN = { ...window.EN,
  '制作顺序':'Edit order', '帧率':'Frame rate','恢复原顺序':'Restore original order','导出 EDL':'Export EDL',
  '点镜头核对原片。调整顺序自动存到本机，原分镜表不变。':'Select a shot to check the source. Order is saved locally. The original storyboard stays intact.',
  '导出视频轨 EDL。选择与素材一致的整数帧率，在剪辑软件中重新链接原片。':'Video track EDL. Match the integer source frame rate, then relink the source in your editor.',
  '通用':'General', '开发者':'Developer',
  '让外部 AI 读取资料（MCP）':'Let other AI read your data (MCP)', 'Bot 本机运行环境（Pi）':'Bot runtime on this computer (Pi)'
}, EN_RE = window.EN_RE || [];
const EN_KEYS = Object.keys(EN).sort((a, b) => b.length - a.length);
const PUNCT = [['，', ', '], ['。', '. '], ['：', ': '], ['；', '; '], ['、', ', '], ['？', '? '], ['！', '! '],
               ['「', '“'], ['」', '”'], ['（', ' ('], ['）', ') '], ['——', '—']];
// 整句命中（词条、句式、报错）才算；没命中回 undefined
function trWhole(s) {
  if (EN[s] !== undefined) return EN[s];
  for (const [re, to] of EN_RE) if (re.test(s)) return s.replace(re, to);
  const e = errTr(s);
  if (e !== undefined && (e === errEN[s] || !CJK.test(e))) return e;
}
function trLine(t) {
  const s = t.trim();
  if (!CJK.test(s)) return t;
  let out = trWhole(s);
  if (out === undefined && s.includes(' · ')) {   // 「3 分钟前 · 报错」这类一行几段的：每段都整句命中才用
    const p = s.split(' · ').map(x => CJK.test(x) ? trWhole(x) : x);
    if (p.every(x => x !== undefined && !CJK.test(x))) out = p.join(' · ');
  }
  if (out === undefined) {   // 拼接出来的文案：按片段从长到短替换
    out = s;
    for (const k of EN_KEYS) if (out.includes(k)) out = out.split(k).join(' ' + EN[k] + ' ');
    for (const [a, b] of PUNCT) out = out.split(a).join(b);
    out = out.replace(/ {2,}/g, ' ').replace(/ ([,.:;!?)”])/g, '$1').replace(/([(“]) /g, '$1').trim();
    if (CJK.test(out)) return t;   // 还剩中文 = 混着用户数据（标题、备注等），整行保持原样，不出半中半英
  }
  return t.replace(s, () => out);
}
const tr = s => LANG === 'en' ? String(s).split('\n').map(trLine).join('\n') : s;
// 后端的报错只写中文：英文界面按 /i18n-en-err.json 的句式翻（键里的 {…} 是变量，变量里的中文再翻一次）。
// 按开头的字分组、长句式先试，一句话只比对几条。改了 Rust 里的报错后跑 en-audit.mjs，缺的会列出来
let errEN = {}; const errRe = {};
if (LANG === 'en') fetch('/i18n-en-err.json').then(r => r.json()).then(j => {
  const hole = /\{[^{},]*\}/, lit = s => s.split(hole).join('').length;
  for (const zh of Object.keys(j).filter(k => hole.test(k)).sort((a, b) => lit(b) - lit(a)))
    (errRe[zh[0]] ??= []).push([new RegExp('^' + zh.split(hole).map(x => x.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('([^]*?)') + '$'), j[zh], zh.split(hole).map(x => x.endsWith('「'))]);
  errEN = j;
}).catch(e => console.warn('i18n-en-err', e));
function errTr(s) {
  if (Object.hasOwn(errEN, s)) return errEN[s];
  for (const [re, to, name] of [...(errRe[s[0]] || []), ...(errRe['{'] || [])]) {
    const m = re.exec(s); if (m) return to.replace(/\$(\d+)/g, (_, i) => name[i - 1] ? m[i] : errTr(m[i]) ?? tr(m[i]));   // 「」里是用户起的名字，不翻
  }
}
const TR_ATTRS = ['title', 'placeholder', 'aria-label'];
// 仅页面初次渲染时整句匹配，避免把用户的文件名、原话或项目名当成按钮文案。
const SHELL_EN = {
  "来源": "Sources", "存为成品": "Save as piece", "继续问": "Ask about it", "示例": "Example", "自动播放": "Autoplay", "打开目录": "Open folder", "清空已结束": "Clear finished",
  "已发现接口": "Detected endpoints", "站点": "Site", "路径": "Path", "搜索标题、作者…": "Search titles or authors\u2026",
  "在该来源中搜索": "Search this source", "批量拆镜头": "Split into shots", "加入项目": "Add to project",
  "移除引用": "Remove references", "批量导出": "Export selected",
  "搜索文件、来源": "Search files or sources\u2026",
  "搜索发言人、原话…": "Search speakers or quotes\u2026", "组件": "Components",
  "小囤皮肤": "Mascot",
  "体验示例": "Try an example",
  "Bot 建议开关": "Bot suggestions", "云端 AI 中继": "Cloud AI relay",
  "外部服务与技能": "Services and skills", "AI 权限策略": "AI permissions", "下载与播放": "Downloads and playback",
  "HEVC 视频扩展": "HEVC Video Extensions",
  "推送出口": "Notification channels", "界面语言": "Language",
  "上手清单与演示": "Getting started",
  "发给 Bot": "Send to Bot",
  "拉取更早的邮件": "Get earlier mail", "创建项目": "Create project",
  "合并后保留较成熟的一项": "Keep the more advanced stage when merging",
  "项目配置": "Project setup",
  "确认": "Confirm", "平台博主": "Creators", "飞书": "Feishu", "工作流程 / Workflow": "Workflow", "事项": "Task",
  "普通语音 · 回放、录音、视频": "Audio for replays, recordings and videos", "实时转写": "Live transcription",
  "实时转写模型": "Live transcription model", "跟随普通语音（默认）": "Use the regular audio model (default)",
  "用于直播；未单独设置时跟随普通语音": "Live streams use the regular audio model unless you choose another one.",
  "用量": "Usage", "技能": "Skills", "Pi 插件交互": "Pi extension", "文件": "Files", "长期记忆": "Long-term memory",
  "群和会话": "Groups and chats", "点名字看聊天记录": "Select a name to see the conversation",
  "企业服务": "Enterprise service",
  "连接企业服务": "Connect to enterprise service", "服务地址": "Service address",
  "已向管理员核对实例与公钥": "I verified the instance and public key with the administrator", "登录方式": "Sign-in method",
  "邮箱与密码": "Email and password", "企业统一登录": "Single sign-on", "工作邮箱验证码": "Code sent to work email",
  "工作邮箱": "Work email", "邮箱验证码": "Email verification code", "取消本次登录": "Cancel sign-in",
  "连接后仅切换团队服务。个人项目、原始采集和语音模型设置保留在本机。": "Only the team service changes. Personal projects, original captures and speech model settings stay on this computer.",
  "共享范围": "Sharing scope", "项目归属确认": "Confirm project ownership", "企业管理": "Admin",
  "企业空间": "Enterprise space", "管理菜单": "Admin menu", "项目访问申请": "Project access requests",
  "成员权限与交接": "Member access and handoff", "共享资料": "Shared resources",
  "Bot 本机运行环境（Pi）": "Bot runtime on this computer (Pi)", "下一期": "Next issue", "下载队列": "Download queue", "全部会话": "All conversations", "全部站点": "All sites",
  "团队与共享": "Team and sharing", "图片与视频模型": "Image and video models", "在微信设置中选择允许读取的内容": "Choose what may be read in the WeChat settings",
  "外发与导出": "Delivery and export", "定时与自动": "Schedules", "定期简报": "Scheduled briefs", "对话模型与思考方式": "Chat model and reasoning",
  "恢复原顺序": "Restore original order", "新会话": "New chat", "无法读取微信设置": "Could not read the WeChat settings", "正文字号": "Text size", "登录": "Sign in",
  "登录后可在多台设备间同步": "Sign in to sync between your devices", "目录与 WebDAV": "Folders & WebDAV", "等你决定": "Your calls", "等你拍板": "Needs you",
  "能力中心": "Capabilities", "让外部 AI 读取资料（MCP）": "Let other AI read your data (MCP)", "记录": "Recording", "读入所选": "Import selected",
  "调整镜头": "Adjust shots", "身份与空间": "Identity & space", "近一天": "Last day", "近一小时": "Last hour", "近七天": "Last 7 days",
  "采集诊断": "Capture diagnostics", "高级接口": "Advanced interfaces", "帧率": "Frame rate", "引导与示例": "Guide and demos", "最近请求时间": "Last request",
  "粘贴视频或小红书专辑链接": "Paste a video link or a RedNote board link",
  "所属项目": "Project", "添加模型": "Add model", "测试连接": "Test", "执行记录": "Runs", "问题反馈": "Feedback",
};
function trShell(s) {
  const key = s.trim();
  return Object.hasOwn(SHELL_EN, key) ? s.replace(key, SHELL_EN[key]) : tr(s);
}
// 用户起的名字恰好是界面词时不能翻（项目叫「测试」不能变成 Test）：显示名字的元素写 translate="no"；
// 脚本填进去的下拉项都自带双语，只翻页面自带的那些；悬停提示里写着的就是里面那段名字时也不翻
const trNamed = (n, v) => [...n.querySelectorAll('[translate=no]')].some(e => { const t = e.textContent.trim(); return t && v.includes(t); });
function trNode(n, convert = tr) {
  if (n.nodeType === 3) {
    if (CJK.test(n.data) && !n.parentElement?.closest(convert === trShell ? 'script,style,[translate=no]' : 'script,style,option,[translate=no]')) {
      const t = convert(n.data); if (t !== n.data) n.data = t;
    }
    return;
  }
  if (n.nodeType !== 1 || n.matches('script,style,[translate=no]')) return;
  for (const a of TR_ATTRS) {
    const v = n.getAttribute(a);
    if (v && CJK.test(v)) { const t = convert(v); if (t !== v && !trNamed(n, v)) n.setAttribute(a, t); }
  }
  n.childNodes.forEach(child => trNode(child, convert));
}
if (LANG === 'en') {
  // 「下载」作为页面名是 Downloads，作为按钮是 Download：页面名单独设
  document.querySelector('#navDl span').textContent = 'Downloads';
  // 「平台」在发现页是 Site（网站），作为页面名是 Platforms：页面名单独设
  document.getElementById('mkTitle').textContent = 'Sources';
  document.documentElement.lang = 'en';
  document.title = 'Nuttle';
  trNode(document.body, trShell);
  new MutationObserver(ms => ms.forEach(m => m.type === 'childList' ? m.addedNodes.forEach(n => trNode(n)) : trNode(m.target)))
    .observe(document.body, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: TR_ATTRS });
}
async function setLang(l) {
  if (l === LANG) return;
  const r = await post('/api/settings', { ui_lang: l });
  if (r.error) return toast('✗ ' + r.error);
  try { localStorage.setItem('ui_lang', l); const grp=document.querySelector('.sc-main>.sc-grp.cur');sessionStorage.setItem('scGrp',grp?.id||'');sessionStorage.setItem('scDetail',grp?.dataset.pref||''); } catch {}
  location.reload();
}
// 别处（比如浏览器里打开的控制台）改过语言：跟上。本地存不进去就不刷新，免得来回刷
function syncLang(l) {
  if ((l !== 'zh' && l !== 'en') || l === LANG) return;
  try { localStorage.setItem('ui_lang', l); if (localStorage.getItem('ui_lang') === l) location.reload(); } catch {}
}
// 配方标题：英文界面优先用索引里的英文版标题
const recipeTitle = r => (LANG === 'en' && (r?.locales?.en?.title || window.EN?.[r?.title])) || r?.title || '';
