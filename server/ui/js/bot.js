// ── 囤囤鼠 Bot：只剩一个对话，不再按平台分 Bot。原各 Bot 的产出分去处：
// 群聊整理 → 首页与群聊页；下载 → 下载页；分析 → 对话里一行；邮件简报 → 对话里一行（等你回的同时进首页「今天」）；
// 自动做完的事每天一行居中小灰字，点开才列。顶上一行轮换建议（程序按你最近的事现想，不调模型），点了只填进输入框 ──
let bots = null, botsP = null;
async function loadBots() {
  ndsBotFrame();   // 布局只看页签和窗口宽度，不等数据：等数据到了再定，整页会挪一下
  const sample = smp, generation = teamPageGeneration;
  let why = '';
  const [ins, m, t] = await Promise.all([req('/api/insights'), req('/api/mailbot'), tkReq('/api/tasks?limit=200')].map(p => p.catch(e => { why = e.message; })));
  if (sample !== smp || generation !== teamPageGeneration) return;
  mb = m || mb; tk = t || tk; tkErr = t || tk ? '' : why;
  bots = { jobs: ins?.jobs || bots?.jobs || [] };
  clearTimeout(tkTimer);
  if ((tk?.items || []).some(c => ['queued', 'running'].includes(c.status))) tkTimer = setTimeout(tkTick, 4000);   // 有在排 / 在跑的：Bot 页开着时每 4 秒看一次任务表，跑完就停
  await bcLoad();
  if (sample === smp && generation === teamPageGeneration) renderBots();
}
// ── Bot 调度（→）：任务表与详情。对话派的由 Bot 回详情；行里不放按钮 ──
let tk = null, tkTimer = 0;
const TK_GO = { group_today: "tab('wx')", qa: "tab('wx')", shares: "tab('wx')", live: "tab('wx')", kb: "tab('kb')", digest: "tab('in')", insight: "tab('in')",
  parts: "tab('pc')", gen: "tab('pc')", todo: "tab('ov')", mail: "tkMail()" };
function tkResultGo(c, leave) {
  if (c.kind === 'work') return `tkWorkResult(${jsq(String(c.target || ''))},${c.id},${!!leave})`;
  if (tkRep(c)) return `${leave}rpOpen(${c.id})`;
  return TK_GO[c.kind] ? leave + TK_GO[c.kind] : '';
}
let tkResultSeq = 0;
async function tkWorkResult(target, id, drawer) {
  const seq = ++tkResultSeq, generation = teamPageGeneration, from = view;
  const here = () => seq === tkResultSeq && generation === teamPageGeneration && from === view
    && (drawer ? $('drTask').open && tkCur === id : btCur === id && btTkOn());
  // Tracking targets identify the source conversation, never a project or the last open board.
  const prefix = WK_P + ':', chat = target.startsWith(prefix) ? target.slice(prefix.length) : '';
  if (!chat.trim()) return toast(L(['这项任务没有可打开的来源会话', 'This task has no available source chat']));
  try {
    const r = await req(`/api/work/convo?platform=${WK_P}&chat_id=${encodeURIComponent(chat)}`);
    if (!here()) return;
    if (!r.convo) return toast(L(['这项任务的来源会话已不可用', 'The source chat for this task is no longer available']));
    if (drawer) await drClose('drTask');
    if (drawer && $('drTask').open) return;
    if (seq !== tkResultSeq || generation !== teamPageGeneration || from !== view) return;
    wkTab = 'todo';
    wxGoto(chat);
    $('wxView').classList.add('wk-open');
  } catch (e) { if (here()) toast(L(['无法打开任务结果：', 'Could not open task result: ']) + e.message); }
}
// 只取任务表；有哪一项开始或跑完了才整页重取（邮件简报、插件清单、模型配置不会自己变，原来每 4 秒跟着取一遍）
async function tkTick() {
  if (view !== 'bot') return;
  const sample = smp, generation = teamPageGeneration, on = () => (tk?.items || []).filter(c => ['queued', 'running'].includes(c.status)).map(c => c.id + c.status).join();
  const was = on(), t = await tkReq('/api/tasks?limit=200').catch(() => null);
  if (sample !== smp || generation !== teamPageGeneration || view !== 'bot') return;
  if (t) tk = t;
  if (on() !== was) return tkRefresh();
  tkTimer = setTimeout(tkTick, 4000);
  renderBots();
}
async function tkRefresh() {
  if (!$('page-bot')?.classList.contains('act')) return;
  const box = $('bcIn'), keep = box?.value, focus = document.activeElement?.id === 'bcIn';
  const sample = smp, generation = teamPageGeneration;
  await loadBots();
  if (smp !== sample || generation !== teamPageGeneration) return;
  if (keep != null && $('bcIn') && $('bcIn') !== box) { $('bcIn').value = keep; if (focus) $('bcIn').focus(); }   // 输入框没被换掉就不碰它（等的这会儿可能又打了字）
}
