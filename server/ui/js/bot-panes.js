// 「怎么跑」：定时任务和自动任务合成一张表，每类一行 名字 + 什么时候跑 + 关 / 先询问 / 自动；同时最多跑几个；新建定时任务。只列已开平台对应的类别
// 只列 TK_WHEN 里有的：真的会自己跑、这一档后端也认的。人点了才跑的（直播总结、零件拆解、生成预检、待处理、需求评估）和另有开关的历史摘要不列
const TK_WHEN = { group_today: ['跟进的群有新消息时', 'When followed chats get new messages'], qa: ['群里有新问答时', 'When a chat has new Q&A'], shares: ['群里有人分享链接时', 'When someone shares a link'],
  kb: ['每期简报之前', 'Before each brief'], digest: ['按简报设置的时间', 'On your brief schedule'], mail: ['每天定时', 'Daily'],
  work: ['跟进的群每小时 · 每周出周报草稿', 'Hourly for tracked chats · weekly report draft'], insight: ['设了定时的分析到点时', 'When a scheduled analysis is due'] };
const TK_PLAT = { group_today: 'wechat-local', qa: 'wechat-local', shares: 'wechat-local', work: 'wechat-local', mail: 'mail' };
const tkPlatOn = id => (PLATS?.platforms || []).some(p => p.id === (catOf(id)?.id || id) && p.installed && p.enabled);
let tkDigest=null;
const tkDigestCtl = () => `<span style="display:flex;align-items:center;gap:8px;flex-shrink:0"><span class="sub">${tkDigest?.enabled ? L([`已开启 · ${tkDigest.time || ''}`, `On · ${tkDigest.time || ''}`]) : L(['已关闭', 'Off'])}</span><button class="ghost-pill" onclick="tab('in');inPanel()">${L(['设置', 'Set up'])}</button></span>`;
const tkWhen = k => (k === 'mail' && mb?.config?.time ? L([`每天 ${mb.config.time}`, `Daily at ${mb.config.time}`]) : L(TK_WHEN[k])) + (k === 'kb' && tkDigest && !tkDigest.enabled ? L([' · 简报已关闭', ' · briefs are off']) : '');   // 知识更新跟着简报走，简报关着它不会跑
// 定时与自动只有 Bot 里这一页：别处要改「怎么跑」都到这里来
function tkHow() {
  if (view === 'bot' && btTab === 'tasks') return btAutoLoad();
  document.querySelectorAll('dialog[open]').forEach(d => d.id && drClose(d.id));
  tab('bot'); btTabSet('tasks');
}
// 定时任务的表单，新建和修改同一张：交给 Bot，或者到点由选定的 AI 开一个会话去做；归属哪个项目都写明（交给 AI 的必选，Bot 的可以不选）
let subD = null;
const SUB_WD = [['一', 'Mon'], ['二', 'Tue'], ['三', 'Wed'], ['四', 'Thu'], ['五', 'Fri'], ['六', 'Sat'], ['日', 'Sun']];
async function tkNewSub(id) {
  let why = '';
  const [ag, sb] = await Promise.all([agData || agSetFrom(), id && req('/api/subs')]).catch(e => { why = e.message; return []; }), x = sb?.items?.find(i => i.id === id), s = x?.source || {};
  if (!ag || id && !x) return toast(why || L(['该定时任务已不存在', 'This scheduled task is gone']));
  agData ||= ag;
  const at = view === 'wk' ? wkCur : view === 'as' ? ses.pid : sidePid, c = ag.projects.find(p => p.project_id === at);
  subD = { id, title: x?.title || '', brief: x?.brief || '', times: x?.times?.length ? [...x.times] : ['09:00'], days: [...x?.days || []], src: s.type === 'mcp' ? s : null, model: s.model || '',
    agent: s.agent || '', project: id ? s.project || '' : c?.id || '' };   // 改已有的照它原来写的来，不替它挑一个
  subDraw(); drOpen('dlgSub'); if (!id) $('subT').focus();
}
function subDraw() {
  const d = subD, lb = t => `<span class="fu-lb">${t}</span>`, all = agData.projects, pick = (k, mark, t) => `<button type="button" role="radio" aria-checked="${d.agent === k}" onclick="subD.agent=${jsq(k)};subD.model='';drDirty('dlgSub');subDraw()" translate="no">${mark}<span>${esc(t)}</span></button>`;
  $('subH').textContent = d.id ? L(['定时任务', 'Scheduled task']) : L(['新建定时任务', 'New scheduled task']);
  put($('subB'), `${lb(L(['名称', 'Name']))}<input id="subT" value="${esc(d.title)}" oninput="subD.title=this.value">${d.src ? lb(subSrc(d.src))
    : `${lb(L(['交给', 'Give to']))}<div class="nw-ai" role="radiogroup">${pick('', ndsIcon('bot'), 'Bot')}${all.length ? agData.agents.map(a => pick(a.id, agMark(a.id, 18), agShort(a.id))).join('') : ''}</div>`}
    ${all.length ? `${lb(L(['项目', 'Project']))}<nt-select aria-label="${L(['项目', 'Project'])}" onchange="subD.project=this.value;drDirty('dlgSub')">${d.agent && d.project ? '' : `<option value="">${d.agent ? L(['选择项目', 'Choose a project']) : L(['不属于项目', 'No project'])}</option>`}${all.map(p => `<option value="${esc(p.id)}"${p.id === d.project ? ' selected' : ''}>${esc(p.name)}</option>`).join('')}</nt-select>` : ''}
    ${lb(L(['时间', 'When']))}<div class="sub-wd" role="group" aria-label="${L(['星期', 'Days'])}">${SUB_WD.map((w, i) => `<button type="button" aria-pressed="${!d.days.length || d.days.includes(i + 1)}" aria-label="${L(['周' + w[0], w[1]])}" onclick="subDay(${i + 1})">${L(w)}</button>`).join('')}</div><div class="sub-tm">${d.times.map((t, i) => `<span><input type="time" value="${esc(t)}" aria-label="${L(['时刻', 'Time'])}" onchange="subD.times[${i}]=this.value">${d.times.length > 1 ? `<button type="button" class="nds-icon" title="${L(['去掉', 'Remove'])}" aria-label="${L(['去掉', 'Remove'])}" onclick="subD.times.splice(${i},1);drDirty('dlgSub');subDraw()">${ndsIcon('close')}</button>` : ''}</span>`).join('')}<button type="button" class="nds-icon" title="${L(['再加一个时刻', 'Add a time'])}" aria-label="${L(['再加一个时刻', 'Add a time'])}" onclick="subD.times.push('18:00');drDirty('dlgSub');subDraw()">${ndsIcon('add')}</button></div>
    ${lb(L(['要做什么', 'What to do']))}<textarea rows="7" oninput="subD.brief=this.value">${esc(d.brief)}</textarea>`);
  put($('subFt'), `${d.id ? `<button class="mini danger-t" onclick="subDel(this,${d.id})">${L(['删除', 'Delete'])}</button>` : ''}<span class="grow"></span><button class="mini" onclick="drClose('dlgSub')">${L(['取消', 'Cancel'])}</button><button class="mini pri" onclick="subSave(this)">${L(['保存', 'Save'])}</button>`);
}
// 七天都亮着 = 每天；至少留一天
function subDay(n) {
  const d = subD.days.length ? subD.days : [1, 2, 3, 4, 5, 6, 7], next = d.includes(n) ? d.filter(x => x !== n) : [...d, n].sort();
  if (!next.length) return;
  subD.days = next.length === 7 ? [] : next;
  drDirty('dlgSub'); subDraw();
}
async function subSave(btn) {
  const { src, agent, project, model, ...d } = subD;
  if (agent && !project) return toast(L(['尚未选择项目', 'Choose a project']));
  btn.disabled = true;
  try { await postJ('/api/subs', { ...d, project_id: project, ...(agent ? { agent, model } : {}) }); } catch (e) { return toast(e.message); } finally { btn.disabled = false; }
  drDirtySet.delete('dlgSub'); $('dlgSub').close(); tkHow();
}
// 每天 14:23 · Claude Code
const subDays = d => !d?.length ? L(['每天', 'Daily']) : d.join() === '1,2,3,4,5' ? L(['周一至周五', 'Mon–Fri']) : L(['周' + d.map(n => SUB_WD[n - 1][0]).join('、'), d.map(n => SUB_WD[n - 1][1]).join(', ')]);
const subAt = x => `${subDays(x.days)} ${(x.times || []).join(' ')}`;
// 下一次到点（秒）；关着的是 0
const subNext = (x, now = Date.now()) => { for (let i = 0; x.on && i < 8; i++) { const d = new Date(now); d.setDate(d.getDate() + i); if (x.days?.length && !x.days.includes(d.getDay() || 7)) continue; for (const t of [...x.times || []].sort()) if (d.setHours(...t.split(':').map(Number), 0, 0) > now) return d / 1000; } return 0; };
console.assert([[{ on: 1, times: ['21:00', '09:00'] }, '27 21:00'], [{ on: 1, times: ['09:00'] }, '28 09:00'], [{ on: 1, days: [2, 4, 6], times: ['11:00'] }, '29 11:00'], [{ on: 1, days: [7], times: ['08:00'] }, '3 08:00']]
  .every(([x, w]) => { const d = new Date(subNext(x, +new Date(2026, 11, 27, 20)) * 1000); return `${d.getDate()} ${d.toTimeString().slice(0, 5)}` === w; }) && !subNext({ times: ['09:00'] }), 'subNext');
const subWhen = (x, s = x.source || {}) => `${esc(subAt(x))} · ${s.type === 'mcp' ? subSrc(s) : s.type === 'agent' ? esc(agShort(s.agent)) : 'Bot'}`;
// 最近一次的结果：做完的写结论，点开是那次的报告（rep = 最近一份报告，这一次没有新内容时用它）；没做完的写状态，点开是那个会话 / 那张卡
function subLast(x, rep) {
  const r = x.run, w = x.wait?.id !== x.id && x.wait;
  if (w) return `<span class="sb-r"><span>${L([`等「${esc(w.title)}」结束`, `Waiting for “${esc(w.title)}” to finish`])}</span></span>`;
  if (!r) return '';
  const st = { running: ['ok', L(['执行中', 'Running'])], waiting: ['hot', L(['待确认', 'Needs you'])], failed: ['hot', L(['未完成', 'Failed'])], stopped: ['', L(['已停止', 'Stopped'])] }[r.st];
  const t = r.st === 'running' ? '' : r.st === 'failed' ? oneLang(r.text) : r.text, id = r.st === 'done' && (r.task || rep);
  const go = id ? `rpOpen(${id})` : r.session ? tkSes(r) : r.task ? `tkOpen().then(()=>tkDetail(${r.task}))` : '';
  const in_ = `${st ? `<span class="f-st ${st[0]}">${st[1]}</span>` : ''}${t ? `<span title="${esc(t)}" translate="no">${esc(tkPlain(t))}</span>` : ''}<time>${r.st === 'running' ? '' : fuRel(r.at, true)}</time>`;
  return go ? `<button type="button" class="sb-r" onclick="${go}">${in_}</button>` : `<span class="sb-r">${in_}</span>`;
}
const tkMail = async () => { if (!mb) await loadBots(); const b = (mb?.briefs || [])[0]; if (b) mbOpen(b.id); else tab('bot'); };
// 来源写服务名与能力名（生财有术「帖子查询」），不写 scys / searchTopic
function subSrc(src) {
  const sv = (bcExt?.items || []).find(x => x.id === src.server), tl = sv?.tools?.find(x => x.name === src.tool);
  const nm = `${sv?.name || src.server}「${tl ? extCap(tl) : src.tool}」`;
  return L([`盯${nm}，有新内容才报`, `Watching ${nm}; reports only new items`]);
}
async function subDel(btn, id) {
  if (await askPop(btn, { input: false, title: L(['删除该定时任务？', 'Delete this scheduled task?']), msg: L(['已有的执行记录保留', 'Past runs are kept']), ok: L(['删除', 'Delete']), danger: true }) === null) return;
  drDirtySet.delete('dlgSub'); $('dlgSub').close(); subSet({ id, remove: true });
}
async function subSet(b) {
  try { await postJ('/api/subs', b); } catch (e) { return toast(e.message); }
  tkHow();
}
async function tkMode(kind, mode) {
  try { await postJ('/api/tasks/modes', { kind, mode }); } catch (e) { toast(e.message); }
  tkHow();
}
async function tkSlots(n) {
  try { await postJ('/api/tasks/modes', { slots: n }); } catch (e) { toast(e.message); }
  tkHow();
}
async function tkCancel(id, btn) {
  btn.disabled = true;
  try { await postJ('/api/tasks/cancel', { id }); } catch (e) { toast(e.message); }
  if ($('drTask').open) tkDrawer();
  await tkRefresh();
}
async function tkAnswer(id, text, btn) {
  btn.disabled = true;
  try { await postJ('/api/tasks/answer', { id, text }); } catch (e) { toast(e.message); }
  if ($('drTask').open) tkDrawer();
  await tkRefresh();
}
// Bot 页：页头一行（标题 + 轮换建议 + 在跑 / ⋯），下面白色对话框把消息区和输入框框在一起
function renderBots() {
  if (!bots) return;
  const run = (tk?.items || []).some(c => ['queued', 'running'].includes(c.status)), own = resumeAllowed() && teamPageScope, at = ndsToolPage() ? 'caps' : btTab;
  const tb = (k, t) => `<button type="button" role="tab" aria-selected="${at === k}" class="${at === k ? 'act' : ''}" data-bt-tab="${k}" onclick="btTabSet('${k}')">${k === 'tasks' && run ? '<i class="sq run"></i>' : ''}${t}</button>`;
  put($('btTabs'), tb('chat', W('对话','Chat')) + tb('tasks', W('定时与自动','Schedules')) + tb('caps', W('能力中心','Capabilities')) + tb('mem', W('记忆','Memory')));
  const it = (js, t) => `<button class="ghost" onclick="${js}">${t}</button>`;
  put($('btR'), `<button class="bt" id="bcEngineNotice" onclick="bcEngine()" hidden></button>`
    + (at === 'tasks' ? `<button class="bt pri" onclick="tkNewSub()">${L(['＋ 新建定时任务', '+ New scheduled task'])}</button>`
      : at === 'chat' ? `<button type="button" onclick="bcNew()">${L(['新对话', 'New chat'])}</button><button type="button" id="btTkB" aria-expanded="${btTkOn()}" onclick="btTkToggle()">${L(['执行任务', 'Tasks'])}</button><button type="button" id="btCf" aria-expanded="${btSide?.k === 'cf'}" onclick="btSideSet(btSide?.k==='cf'?null:{k:'cf'})" title="${L(['图片与文件', 'Media and files'])}" aria-label="${L(['图片与文件', 'Media and files'])}">${ndsIcon('image')}</button>` : '')
    + agMore((at === 'chat' ? (dsContext('bc') ? it("dsOpen('bc','search')", L(['查找会话内容', 'Find in conversation'])) : '') + it('bmOpen()', L(['工作原则', 'Working rules'])) + ndsChatMore('bc')
        : own ? it("wfOpen('bc')", L(['工作流程', 'Workflows'])) : '')
      + (btTab === 'mem' ? it("nwSubGo('me')", L(['我的 AI 画像', 'My AI profile'])) : '')
      + it('pjAiOpen()', L(['组件', 'Components'])) + it("briefShowArchive();$('cardDigest').hidden&&inPanel()", L(['简报设置', 'Brief settings']))
      + `<hr class="wk-hr"><button class="ghost danger-t" onclick="bcClear()">${L(['删除全部记录', 'Delete all history'])}</button>`));
  $('btChat').hidden = btTab !== 'chat'; $('btPane').hidden = btTab === 'chat';
  if (btTab !== 'chat') btPaneRender();
  if (!btSched && !renderBots.asked) { renderBots.asked = 1; btAutoLoad(); }
  bcEngineNotice();
  if (!bcEngineSeq) void bcEngineRefresh();
  feedPut($('botPane'), bcHtml(), 'bcIn', 'bot');
  resumeRestore();
  sgRender();
  btTkRender();
  ndsBotFrame();
  if(btTab==='chat')dsRefresh('bc');
}
// 右边那一栏，默认收着：k = 'tasks' 执行任务；'steps' 一次回答走了哪几步（id = 回答的编号，'0' = 正在做的这一轮）。读不到就说读不到，不当成空闲
let tkErr = '', btCur = null, btBad = false, btTop = 0, btSide = null;   // btCur 栏里正在看的任务；btBad 只看未完成的；btTop 回列表时的滚动位置
const btTkOn = () => btSide?.k === 'tasks';
function btSideSet(v) { if (!v && !btSide) return; btSide = v; if (view === 'bot' && bots) renderBots(); }
function btTkToggle() { btSideSet(btTkOn() ? null : { k: 'tasks' }); }
function bcStepsGo(id) { btSideSet(btSide?.k === 'steps' && btSide.id === id ? null : { k: 'steps', id }); }
// 旁边那一栏的抬头：项目会话、Bot、成品同一个样子。收起放在最左边，不和窗口的关闭挨着
const paneHd = (t, n, act, close) => `<header><button type="button" class="nds-icon" onclick="${close}" title="${L(['收起', 'Close'])} (Esc)" aria-label="${L(['收起', 'Close'])}">${ndsIcon('paneIn')}</button><b translate="no" title="${esc(t)}">${esc(t)}</b>${n ? `<span class="num">${esc(n)}</span>` : ''}<span class="grow"></span>${act || ''}</header>`;
// 旁边那一栏盖在内容上时（窗口窄），点压暗的地方收起
const paneOut = (e, el, close) => { if (e.target === el && innerWidth < 1200) close(); };
function btTkRender() {
  const on = btTab === 'chat' && !!btSide, el = $('btTk'), close = 'btSideSet(null)';
  $('page-bot').classList.toggle('with-pane', on); el.hidden = !on;
  if (!on) return;
  if (btSide.k === 'steps') {
    const s = bcSteps(btSide.id), b = el.querySelector('.as-pb'), end = btSide.id === '0' && (!b || b.scrollHeight - b.scrollTop - b.clientHeight < 40);
    put(el, paneHd(L(['步骤', 'Steps']), s.length, '', close) + `<div class="as-pb">${stepRuns(s.map(x => `<div class="${x.st === 'fail' ? 'bad' : ''}" title="${esc(oneLang(x.err) || x.args || '')}"><i>${{ fail: '✗', run: '…' }[x.st] || '✓'}</i><b translate="no">${esc(bcStepName(x))}</b><span translate="no">${esc(oneLang(x.err) || x.args || '')}</span></div>`))}</div>`);
    if (end) el.querySelector('.as-pb').scrollTop = 1e6;
    return;
  }
  if (btSide.k === 'cf') {
    const v = cfPane('bc'), y = el.querySelector('.cf-list')?.parentNode.scrollTop || 0;
    put(el, paneHd(v.t, '', '', close) + `<div class="as-pb">${v.h}</div>`); el.querySelector('.as-pb').scrollTop = y;
    return cfAfter(el, 'bc');
  }
  queueMicrotask(() => dsMount('bc'));
  const items = tk?.items || [], cur = btCur && items.find(c => c.id === btCur);
  if (cur) return put(el, paneHd(L(['执行任务', 'Tasks']), '', `<button type="button" class="bt" onclick="btTkBack()">${L(['返回列表', 'Back to list'])}</button>`, close) + `<div class="as-pb tr-body bt-tkb bt-tkd">${tkDetailHtml(cur, '')}</div>`);
  btCur = null;
  const st = c => c.status === 'waiting' ? ['wait', L(['待确认', 'Needs you'])] : c.status === 'failed' ? ['bad', L(['未完成', 'Failed'])] : ['running', 'queued'].includes(c.status) ? ['run', L(['执行中', 'Running'])] : ['', c.kind === 'custom' && c.status !== 'done' ? L(['定时', 'Scheduled']) : fmtAgo(c.ended || c.created)];
  const row = c => `<button type="button" class="tr-row" title="${esc(c.title)}" onclick="btTkOpen(${c.id})"><i class="sq ${st(c)[0]}"></i><span class="cut" translate="no">${esc(c.title)}</span><small class="num">${c.n > 1 ? `×${c.n} · ` : ''}${st(c)[1]}</small></button>`;
  queueMicrotask(btJobsFill);
  const rows = tkFold(items.filter(c => !btBad || c.status === 'failed'));
  put(el, paneHd(L(['执行任务', 'Tasks']), rows.length, `<button type="button" class="bt" onclick="btTabSet('tasks')">${W('全部','All')}</button>`, close) + `<div class="as-pb tr-body bt-tkb">`
    + (tkErr ? errBar(L(['无法读取执行任务', 'Couldn’t load tasks']), tkErr, 'tkRefresh()') : rows.map(row).join('') || `<p class="sub">${L(['暂无执行任务', 'No tasks yet'])}</p>`)
    + '<div id="btJobs" class="bt-jobs" hidden></div></div>');
}
// 栏里的「最近委托」
function btJobsFill(){
  const box=$('btJobs'),ctx=dsContext('bc');
  if(!box||!ctx)return;
  resumeJobRecent(ctx).then(r=>{
    if(!box.isConnected||!dsValid(ctx))return;
    const jobs=(r?.jobs||[]).filter(j=>!j.probe).sort((a,b)=>(b.updated||0)-(a.updated||0)).slice(0,3);
    // 没有委托也留着入口（NDS 30 hub：最近委托 / 新委托常驻）
    box.hidden=false;
    put(box,`<div class="tr-hd"><b>${W('最近委托','Recent jobs')}</b><button type="button" class="nds-link" onclick="ndsBrief('bc')">＋ ${W('新委托','New job')}</button></div>`
      +(jobs.length?'':`<small class="tr-none">${W('暂无委托','No jobs yet')}</small>`)+jobs.map(j=>`<button type="button" class="tr-row" data-job="${esc(j.id)}"><span class="tr-row-t" translate="no">${esc((j.short?'C-'+j.short+' · ':'')+j.title)}</span>${dsBadge(j.state)}</button>`).join(''));
    box.querySelectorAll('[data-job]').forEach((b,i)=>b.onclick=()=>dsJobGo(jobs[i]));
  }).catch(()=>{});
}
// ── 页签：任务 / 能力 / 记忆（页内）──
let btTab = 'chat', btTkQ = '', btSched = null, btMemF = 'all', btMemQ = '';
const btMemSel = new Set();
let btSkId = '', btSkSrc = null;
async function btSkPick(id) {
  const sample = smp, generation = teamPageGeneration;
  btSkId = id; $('btPane')._h = null; btPaneRender();
  const r = await req(`/api/bot/skills/source?id=${encodeURIComponent(id)}`).catch(e => ({ error: e.message }));
  if (btSkId !== id || sample !== smp || generation !== teamPageGeneration) return;
  btSkSrc = r.error ? { id, text: '' } : { ...r, id };
  $('btPane')._h = null; btPaneRender();
}
function btSkHome() { const d = $('drSkill'), h = $('skHd'), b = $('skBody'); if (h && h.parentNode !== d) d.prepend(h); if (b && b.parentNode !== d) d.append(b); }
// 记忆列表和编辑抽屉使用不同的页码和请求序号。输入保存在当前身份的页面内。
let btMem = null;
function btMemReset() {
  clearTimeout(btMem?.timer);
  btMem = null; btMemQ = ''; btMemF = 'all'; btMemSel.clear();
  const pane = $('btPane');
  if (pane?.dataset.k === 'mem') { pane._h = null; put(pane, ''); delete pane.dataset.k; }
}
function btMemCurrent(s) {
  return !!s && s === btMem && s.sample === smp && s.generation === teamPageGeneration;
}
function btMemSession() {
  if (!btMemCurrent(btMem)) {
    btMemReset();
    btMem = { sample: smp, generation: teamPageGeneration, page: 1, draft: '', seq: 0, busy: false, loading: false };
  }
  return btMem;
}
function btMemPaint() {
  if (view === 'bot' && btTab === 'mem') btPaneRender();
}
async function btMemLoad(page = 1, keep = false) {
  const s = btMemSession(), seq = ++s.seq;
  clearTimeout(s.timer);
  s.loading = !keep; s.error = ''; btMemSel.clear();
  if (!keep) btMemPaint();
  const q = new URLSearchParams({
    page, size: 30, q: btMemQ.trim(), origin: btMemF === 'candidate' ? 'all' : btMemF,
    state: btMemF === 'candidate' ? 'candidate' : ''
  });
  if (btMemQ.trim()) q.set('captions', JSON.stringify(['user:', 'bot_chat:', 'pi_run:', 'default_rules', 'rule_file:', ''].map(bmSource)));
  try {
    const data = await req('/api/bot/memory?' + q);
    if (!btMemCurrent(s) || s.seq !== seq) return;
    if (s.data && (data.namespace !== s.data.namespace || data.epoch !== s.data.epoch)) {
      btMemReset(); teamReload(); return;
    }
    const last = Math.max(1, Math.ceil(data.total / data.size));
    if (page > last) return btMemLoad(last, keep);
    s.data = data; s.page = page;
  } catch (e) {
    if (!btMemCurrent(s) || s.seq !== seq) return;
    s.error = e.message || L(['读取失败', 'Could not load memories']);
  }
  s.loading = false;
  if (view === 'bot' && btTab === 'mem') {
    renderBots();
    if (!keep && $('btMemList')) $('btMemList').scrollTop = 0;
  }
}
function btMemFilter(key) {
  btMemF = key; btMemLoad();
}
function btMemRows(event) {
  const s = btMemSession();
  btMemQ = $('btMemQ').value;
  clearTimeout(s.timer); ++s.seq; btMemSel.clear();
  s.loading = true; btMemPaint();
  if (event?.isComposing) return;
  s.timer = setTimeout(() => { if (btMemCurrent(s)) btMemLoad(); }, 190);
}
function btMemTog(id) {
  const s = btMem;
  if (!btMemCurrent(s) || s.busy || s.loading || s.error) return;
  const key = String(id);
  if (!s.data?.list.some(v => String(v.id) === key)) return;
  btMemSel.has(key) ? btMemSel.delete(key) : btMemSel.add(key);
  btMemPaint();
  $('btMemList')?.querySelector('[data-mem-id="' + key + '"]')?.focus({ preventScroll: true });
}
const btMemDetail = i => bmDetail(i, btMem?.data), btMemDelete = i => btMemDelSel(null, i);
function btMemEditAt(i) {
  const s = btMem, v = s?.data?.list[i];
  if (!btMemCurrent(s) || s.busy || s.loading || s.error || !v || bmBusy) return;
  pjRule = null; ++bmSeq; bm = s.data; bmError = ''; bmKind = bmQ = bmProject = ''; bmPage = 1;
  bmInline = s; $('bmTitle').textContent = L(['长期记忆', 'Long-term memory']);
  drOpen('drBotMemory'); bmEditStart(v);
}
async function btMemAdd() {
  const s = btMem, input = $('btMemNew'), raw = input?.value || '', content = raw.trim();
  if (!btMemCurrent(s) || !s.data || s.busy || !content || ndsIMEBox===$('btMemNew')) return;
  const { namespace, epoch } = s.data;
  s.busy = true; s.draft = raw; btMemPaint();
  try {
    const saved = await postJ('/api/bot/memory', { content, scope: 'user', priority: 100, project_id: '', namespace, epoch, source: 'user:memory-editor' });
    if (!btMemCurrent(s)) return;
    if (s.draft === raw) {
      s.draft = '';
      if ($('btMemNew')?.value === raw) $('btMemNew').value = '';
    }
    toast(saved?.duplicate ? L(['记忆已存在', 'Memory already saved']) : L(['已添加记忆', 'Memory added']));
    if (!s.loading) await btMemLoad(s.page);
  } catch (e) { if (btMemCurrent(s)) toast(e.message); }
  finally { if (btMemCurrent(s)) { s.busy = false; btMemPaint(); } }
}
async function btMemDelSel(btn, index) {
  const s = btMem;
  if (!btMemCurrent(s) || !s.data || s.busy || s.loading || s.error) return;
  const { namespace, epoch, list } = s.data, seq = s.seq;
  const single = index !== undefined;
  const rows = single ? [list[index]] : list.filter(v => btMemSel.has(String(v.id)));
  const n = rows.length;
  if (!n || !rows[0]) return;
  const valid = () => btMemCurrent(s) && s.seq === seq;
  s.busy = true;
  try {
    const yes = single || await askPop(btn, {
      title: L([`删除这 ${n} 条记忆？`, `Delete these ${n} memories?`]),
      msg: L(['删除记忆不删原始聊天', 'Deleting a memory keeps the chat']),
      input: false, danger: true, ok: L(['删除', 'Delete'])
    });
    if (yes === null || !valid()) return;
    let bad = 0;
    for (const { id, revision } of rows) {
      if (!valid()) return;
      try { await postJ('/api/bot/memory/delete', { namespace, epoch, id, revision }); if (single) bmGone(rows[0], { namespace, epoch }); }
      catch (e) { bad++; if (single && valid()) toast(e.message); }
    }
    if (!valid()) return;
    if (!single && bad) toast(L([`${bad} 条删除失败`, `${bad} could not be deleted`]));
    await btMemLoad(s.page, single);
    if (single && rows[0].state === 'candidate') bmNext($('btMemList'), index);
  } finally { if (btMemCurrent(s)) { s.busy = false; btMemPaint(); } }
}
// 停用一条：保留原文和来源，之后不再带进对话；重新启用即恢复
const btMemState = i => btMemDo(i, (v, at) => postJ('/api/bot/memory', { id: v.id, revision: v.revision, set_state: v.state === 'off' ? 'active' : 'off', ...at })), btMemAdopt = i => btMemDo(i, bmTake).then(() => bmNext($('btMemList'), i));
async function btMemDo(i, run) {
  const s = btMemSession(), d = s.data, v = d?.list?.[i];
  if (!v || s.busy) return;
  s.busy = true;
  try { await run(v, { namespace: d.namespace, epoch: d.epoch }); if (btMemCurrent(s)) await btMemLoad(s.page, true); }
  catch (e) { toast(e.message); }
  finally { s.busy = false; if (btMemCurrent(s)) btMemPaint(); }
}
async function btMemPause(off) {
  const s = btMemSession(), d = s.data;
  if (!d || s.busy) return;
  s.busy = true;
  try { await postJ('/api/bot/memory', { paused: off, namespace: d.namespace, epoch: d.epoch }); if (btMemCurrent(s)) d.paused = off; toast(off ? L(['已停用记忆，之后的对话不再带上长期记忆', 'Memory off; new replies won\'t use long-term memory']) : L(['已重新启用记忆', 'Memory on'])); }
  catch (e) { toast(e.message); }
  finally { s.busy = false; if (btMemCurrent(s)) btMemPaint(); }
}
function btMemRender(el) {
  const s = btMemSession();
  if (!s.seq) queueMicrotask(() => { if (btMemCurrent(s) && !s.seq && view === 'bot' && btTab === 'mem') btMemLoad(); });
  if (el.dataset.k !== 'mem' || !$('btMemList')) {
    btSkHome(); el.dataset.k = 'mem'; el._h = null;
    put(el, `<div class="mem-pane">
      <div class="mem-top"><div id="btMemFilters" class="lk-flt"></div>
      <input id="btMemQ" type="search" value="${esc(btMemQ)}" placeholder="${L(['搜索记忆内容…', 'Search memories…'])}" aria-label="${L(['搜索记忆', 'Search memories'])}" oninput="btMemRows(event)"><label class="mem-on" id="btMemOn"></label></div>
      <div class="mem-add-bar"><input id="btMemNew" value="${esc(s.draft)}" placeholder="${L(['添加长期偏好或规则，例如：周报一律控制在 300 字以内…', 'Add a lasting preference or rule…'])}" aria-label="${L(['记忆内容', 'Memory content'])}" oninput="btMem.draft=this.value" onkeydown="if(event.key==='Enter'&&!event.isComposing&&event.keyCode!==229&&!event.repeat){event.preventDefault();btMemAdd()}"><button id="btMemAddBtn" class="btn-ok" onclick="btMemAdd()">${L(['＋ 添加记忆', '+ Add memory'])}</button></div>
      <div id="btMemBatch"></div>
      <div id="btMemList" class="pane-scroll" role="region" aria-label="${L(['长期记忆', 'Long-term memory'])}"></div>
      <div id="btMemFoot"></div></div>`);
    $('btMemQ').addEventListener('compositionend',btMemRows);
    $('btMemNew').addEventListener('compositionend',e=>{btMem.draft=e.target.value;});
  }
  const data = s.data, list = data?.list || [], n = btMemSel.size, total = data?.total || 0;
  const tabs = [['all',L(['全部','All'])],['candidate',L(['待确认','To confirm'])],['auto',L(['自动沉淀','Automatic'])],['manual',L(['手动添加','Manual'])]];
  // 记忆总开关：关掉后对话和任务都不带长期记忆，已存的保留
  const on = data && !data.paused;
  put($('btMemOn'), data ? `<span class="sub">${on ? L(['使用记忆', 'Memory on']) : L(['已停用记忆', 'Memory off'])}</span><span class="track${on ? ' on' : ''}" role="switch" aria-checked="${on}" tabindex="0" aria-label="${L(['使用长期记忆', 'Use long-term memory'])}" onclick="btMemPause(${on})" onkeydown="if(event.key===' '||event.key==='Enter'){event.preventDefault();this.click()}"><span class="knob"></span></span>` : '');
  put($('btMemFilters'), tabs.map(([k,t]) => `<button type="button" data-mem-filter="${k}" aria-pressed="${k === btMemF}" onclick="btMemFilter('${k}')">${t}${k === 'candidate' && data?.counts?.candidate ? ` <span class="num">${data.counts.candidate}</span>` : ''}</button>`).join(''));
  $('btMemAddBtn').disabled = !data || s.busy;
  put($('btMemBatch'), n ? `<div class="batch-bar"><div class="batch-bar-l"><b>${L([`已选 ${n} 条记忆`, `${n} selected`])}</b></div><div class="batch-bar-r"><button class="btn-no danger-t" onclick="btMemDelSel(this)">${L(['批量删除','Delete'])}</button><button class="sec-link" onclick="btMemSel.clear();btMemPaint()">${L(['取消','Cancel'])}</button></div></div>` : '');
  const item = (v, i) => { const sel = btMemSel.has(String(v.id)); return bmRow(v, i, 'btMem', `<button type="button" class="chk-btn${sel ? ' on' : ''}" data-mem-id="${esc(v.id)}" aria-pressed="${sel}" aria-label="${L(['选择记忆','Select memory'])} ${i+1}" onclick="btMemTog(${jsq(v.id)})">${sel ? '✓' : ''}</button>`, sel); };
  const loading = s.loading || !data;
  $('btMemList').setAttribute('aria-busy', String(s.loading));
  put($('btMemList'), s.error ? dsErr(s.error, 'btMemLoad(btMem.page)')
    : loading ? tmLoadingState()
    : list.length && `<ul class="rl-list">${list.map(item).join('')}</ul>` || (btMemQ || btMemF !== 'all' ? dsMiss(W('没有匹配的记忆','No matching memories'),"btMemQ=$('btMemQ').value='';btMemFilter('all')") :
      dsNone('book',W('暂无长期记忆','No long-term memories yet'),W('记下长期偏好或规则；AI 提议的经采用后生效','Save a lasting preference or rule; what AI suggests takes effect once adopted'),`<button type="button" class="btn-ok" onclick="$('btMemNew').focus()">${W('写一条偏好','Write a preference')}</button>`)));
  put($('btMemFoot'), loading || s.error ? '' : pagerHtml({ total, page: s.page, per: data?.size || 30, go: 'btMemLoad(__P__)' }));
}
function btTabSet(k) {
  if(ndsToolPage()&&(k==='caps'||ndsCloseTools()===false))return;
  if(k!=='chat'&&k!=='caps')dsRoomClose(false);
  if(k==='caps'&&view==='bot'&&!smp&&resumeAllowed()&&teamPageScope)return ndsChatAbility();
  if(k!=='caps')ndsCapTerm='';
  btTab = k; renderBots();
  if (k === 'tasks') btAutoLoad();
  if (k === 'caps') { skLoad().then(() => renderBots()); }
  if (k === 'mem') btMemLoad(btMemSession().page);
}
let btSchedErr = '';
async function btAutoLoad() {
  const sample = smp, generation = teamPageGeneration;
  let why = '';
  const [m, sb, dg, ext, mail] = await Promise.all([req('/api/tasks/modes'), req('/api/subs'), req('/api/digest'), bcExt || req('/api/mcp-servers'), mb || req('/api/mailbot'), agData || agLoad()].map(p => Promise.resolve(p).catch(e => { why = e.message; })));
  tkDigest = dg; bcExt = ext; mb = mail; btSchedErr = m ? '' : why;
  if (!m) return void (view === 'bot' && renderBots());
  if (!PLATS) await loadPlatforms().catch(() => {});
  if (sample !== smp || generation !== teamPageGeneration) return;
  const modes = m.modes.filter(x => TK_WHEN[x.kind] && (!TK_PLAT[x.kind] || tkPlatOn(TK_PLAT[x.kind]))), subs = sb?.items || [];
  btSched = { modes, subs, slots: m.slots, on: subs.filter(x => x.on).length + modes.filter(x => x.kind === 'digest' ? dg?.enabled : x.mode === 'auto').length };
  if (view === 'bot') renderBots();
  subTick();
}
// 有在跑的：停在这一页时隔几秒看一次，跑完就停，右边的执行记录跟着更新
let subT = 0;
function subTick() {
  clearTimeout(subT);
  const on = () => btSched?.subs.filter(x => x.run?.st === 'running').map(x => x.id).join(), was = on(), sample = smp, here = () => view === 'bot' && btTab === 'tasks' && smp === sample && btSched;
  if (!was || !here()) return;
  subT = setTimeout(async () => {
    const r = await req('/api/subs').catch(() => null);
    if (!here()) return;
    if (r) btSched.subs = r.items;
    if (on() !== was) await tkRefresh(); else renderBots();
    subTick();
  }, 5000);
}
function btPaneRender() {
  const el = $('btPane');
  if (btTab === 'caps') {
    // 能力：子页签条 + 技能左右两栏（左：分组列表带开关；右：选中那项的说明与正文，编辑在技能抽屉里）
    if (el.dataset.k !== 'caps') { btSkHome(); el.dataset.k = 'caps'; el._h = null; }
    const items = sk?.items || [], on = items.filter(x => x.on).length;
    if (items.length && !items.some(x => x.id === btSkId)) btSkPick((items.find(x=>x.on&&x.id!=='builtin:profile')||items[0]).id);
    const cur = items.find(x => x.id === btSkId), src = btSkSrc?.id === btSkId ? btSkSrc : null;
    const bar = `<div class="bt-caps-bar"><div class="plat-pills"><button class="p-pill act" style="height:30px;font-size:12.5px">${L(['技能', 'Skills'])}${items.length ? ` (${on}/${items.length})` : ''}</button><button class="p-pill" style="height:30px;font-size:12.5px" onclick="mmOpen()">${L(['我的方法','My methods'])}</button><button class="p-pill" style="height:30px;font-size:12.5px" onclick="extOpen()">${L(['外部服务', 'External services'])}${bcExt?.items ? ` (${bcExt.items.length})` : ''}</button><button class="p-pill" style="height:30px;font-size:12.5px" onclick="ppOpen()">${L(['插件', 'Plugins'])}</button><button class="p-pill" style="height:30px;font-size:12.5px" onclick="bcEngine()">${L(['本机运行环境（Pi）', 'Pi runtime'])}</button></div>`
      + `<div style="display:flex;align-items:center;gap:8px"><button class="ghost-pill" style="height:30px;font-size:12px" onclick="drOpen('drPolicy')">${L(['AI 权限', 'AI permissions'])}</button><button class="btn-ok" style="height:30px;padding:0 13px;font-size:12.5px" onclick="skAskBot()">${L(['让囤囤鼠装技能', 'Ask Bot to install a skill'])}</button></div></div>`;
    const row = x => `<div class="list-nav-row${x.id === btSkId ? ' act' : ''}" role="button" tabindex="0" data-skill-id="${esc(x.id)}" onclick="btSkPick(${jsq(x.id)})" onkeydown="keyAct(event,this)" style="opacity:${x.on ? 1 : .55}"><div style="min-width:0"><div style="font-weight:700;font-size:13.5px;color:${x.id === btSkId ? 'var(--brand)' : 'var(--ink)'};overflow:hidden;text-overflow:ellipsis;white-space:nowrap" translate="no">${esc(x.name)} <span class="mono" style="font-size:11.5px;color:var(--ink-m)">/${esc(x.cmd)}</span></div><div style="font-size:11.5px;color:var(--ink-3);margin-top:2px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap" translate="no">${x.used?.n ? L([`用过 ${x.used.n} 次`, `Used ${x.used.n}×`]) : esc(x.desc || '')}${x.edited || x.custom ? L([' · 已修改', ' · edited']) : ''}</div></div><button type="button" class="track" role="switch" aria-checked="${!!x.on}" aria-label="${esc(x.name)}" onclick="event.stopPropagation();skSet(${jsq(x.id)},${!x.on})"><span class="knob"></span></button></div>`;
    const grp = (t, list) => list.length ? `<div class="dd-grp-lbl">${t}</div>${list.map(row).join('')}` : '';
    const text = src?.text || '';
    put(el, bar + (!sk ? `<div class="pane-box full"><div style="margin:auto;color:var(--ink-3)">${skErr ? dsErr(skErr, 'skLoad().then(()=>btPaneRender())') : tmLoadingState()}</div></div>`
      : `<section class="pane-split even"><div class="pane-box nds-skill-controls">
        <input id="ndsSkillFilter" class="pj-search" type="search" aria-label="${W('搜索已安装技能','Search installed skills')}" placeholder="${W('搜索已安装技能','Search installed skills')}" oninput="ndsCapTerm=this.value;ndsCapabilityFilter(this)"><div data-nds-skills class="pane-scroll" style="padding:10px;gap:4px">${grp(L(['自带', 'Built-in']), items.filter(x => x.builtin))}${grp(L(['已安装', 'Installed']), items.filter(x => !x.builtin))}<p class="nds-no-skills" id="ndsNoSkills" hidden>${W('没有匹配的技能','No matching skills')}</p></div><div class="pane-foot"><span>${L([`${items.length} 项技能`, `${items.length} skills`])}</span><span>${L([`已启用 ${on}`, `${on} on`])}</span></div></div>`
        + `<div class="pane-box">${cur ? `<div class="l2-panel-hd"><div style="min-width:0"><b translate="no">${esc(cur.name)}</b> <span class="mono" style="font-size:12px;color:var(--ink-3);margin-left:6px" translate="no">/${esc(cur.cmd)}</span></div><div style="display:flex;gap:8px">${cur.id!=='builtin:profile'&&cur.on&&resumeAllowed()&&teamPageScope?`<button type="button" class="btn-ok" onclick="ndsChatAbility(${jsq(cur.id)})">${W('在会话中使用','Use in chat')}</button>`:''}<button class="ghost-pill" style="height:28px" onclick="skOpen().then(()=>skSource(${jsq(cur.id)})).then(()=>skEditOpen())">${L(['编辑', 'Edit'])}</button>${cur.builtin || cur.src?.kind === 'bundled' ? '' : `<button class="btn-no" style="height:28px" onclick="skRemove(${jsq(cur.id)})">${L(['卸载', 'Uninstall'])}</button>`}</div></div>`
          + `<div class="pane-scroll"><div style="font-size:12px;color:var(--ink-3)">${cur.builtin ? L(['自带', 'Built-in']) : L(['已安装', 'Installed'])}${cur.used?.n ? ' · ' + L([`用过 ${cur.used.n} 次`, `used ${cur.used.n}×`]) : ''} · <span class="num">${[...text].length} ${L(['字', 'chars'])}</span></div>${src ? (text ? `<div class="sk-md bt-sk-md" translate="no">${skMd(text)}</div>` : `<div style="color:var(--ink-3)">${L(['暂无内容，点击「编辑」填写', 'Nothing yet. Click Edit to write some'])}</div>`) : tmLoadingState()}</div>` : `<div style="margin:auto;color:var(--ink-3)">${L(['暂无技能', 'No skills'])}</div>`}</div></section>`));
    ndsCapabilitySync();
    return;
  }
  if (btTab === 'mem') return btMemRender(el);
  if (el.dataset.k !== 'tasks') { btSkHome(); el.dataset.k = 'tasks'; el._h = null; }
  // 左边改开关和时间，右边看跑出来的结果。两边都按项目收成一行一组，一次开一组；在跑的、等你的、最近一次没做完的露在外面
  const A = btSched, all = tkFold(tk?.items || []), q = btTkQ.trim().toLowerCase();
  const ST = { waiting: ['hot', L(['待确认', 'Needs you'])], failed: ['hot', L(['未完成', 'Failed'])], running: ['ok', L(['执行中', 'Running'])], queued: ['ok', L(['执行中', 'Running'])] };
  const DEF = { group_today: ['群的今天', 'Group today'], qa: ['群里的问答', 'Group Q&A'], shares: ['分享沉淀', 'Shared links'], kb: ['知识更新', 'Knowledge update'], digest: ['简报', 'Brief'], mail: ['邮件简报', 'Mail brief'], work: ['项目跟进', 'Project tracking'], insight: ['分析', 'Analysis'] };
  const hd = (t, end = '') => `<h3 class="lk-h">${t}${end}</h3>`, name = (t, s) => `<span class="lk-x"><b>${t}</b>${s ? `<small>${s}</small>` : ''}</span>`;
  // 组：项目名 → 不属于项目（''）→ 自动运行（null）
  const gName = k => k ? esc(k) : k === '' ? L(['不属于项目', 'No project']) : L(['自动运行', 'Automatic']), byName = m => [...m.keys()].sort((a, b) => (!a - !b) || ((a === null) - (b === null)));
  const reps = {};   // 每个定时任务最近的一份报告
  for (const c of tk?.items || []) if (tkRep(c)) reps[c.target.slice(4)] ??= c.id;
  if (!$('btAuto')) { el._h = null; put(el, '<div class="lk-pg"><div class="nw-two"><section id="btAuto"></section><section id="btRuns"></section></div></div>'); }
  const subs = new Map();
  for (const x of A?.subs || []) { const k = agPj(x.source?.project); subs.set(k, [...subs.get(k) || [], x]); }
  const row = x => `<div class="lk-ln sb-ln"><div class="sb-x"><button type="button" class="lk-x" title="${L(['修改', 'Edit'])}" onclick="tkNewSub(${x.id})"><b translate="no">${esc(x.title)}</b><small>${subWhen(x)}</small></button>${subLast(x, reps[x.id])}</div>${x.run?.st === 'running' ? '' : `<button type="button" class="lk-more lk-hv" onclick="subSet({id:${x.id},run:true})">${L(['运行', 'Run'])}</button>`}<button type="button" class="track" role="switch" translate="no" aria-checked="${!!x.on}" aria-label="${esc(x.title)}" onclick="subSet({id:${x.id},on:${!x.on}})"><span class="knob"></span></button></div>`;
  const next = l => { const t = Math.min(...l.map(x => subNext(x)).filter(Boolean)); return l.some(x => x.run?.st === 'running') ? `<small class="f-st ok">${ST.running[1]}</small>` : `<small>${isFinite(t) ? L([`下次 ${fuRel(t, true)}`, `Next: ${fuRel(t, true)}`]) : L(['已关闭', 'Off'])}</small>`; };
  const part = l => { const on = l.filter(Boolean).length; return on && on < l.length ? `${on}/${l.length}` : l.length; };   // 有开有关时写 开着的/全部
  const modes = !A ? '' : A.modes.map(({ kind: k, mode: v }) => { const t = esc(L(DEF[k] || [k, k])); return `<div class="lk-ln">${name(t, tkWhen(k))}${k === 'mail' && mb?.briefs?.length ? `<button type="button" class="lk-more lk-hv" onclick="tkMail()">${L(['上次简报', 'Last brief'])}</button>` : ''}${k === 'digest' ? tkDigestCtl() : `<nt-select class="lk-sel" aria-label="${t}" onchange="tkMode(${jsq(k)},this.value)">${[['off', L(['关', 'Off'])], ['ask', L(['先询问', 'Ask first'])], ['auto', L(['自动', 'Auto'])]].map(([x, l]) => `<option value="${x}"${v === x ? ' selected' : ''}>${l}</option>`).join('')}</nt-select>`}</div>`; }).join('')
    + `<div class="lk-ln">${name(L(['同时执行上限', 'Run at most']))}<nt-select class="lk-sel" aria-label="${L(['同时执行上限', 'Run at most'])}" onchange="tkSlots(+this.value)">${[...new Set([1, 2, 3, 4, 6, 8, 12, A.slots])].sort((a, b) => a - b).map(n => `<option value="${n}"${n === A.slots ? ' selected' : ''}>${L([`${n} 个`, `${n}`])}</option>`).join('')}</nt-select></div>`;
  put($('btAuto'), !A ? btSchedErr ? dsErr(btSchedErr, 'btAutoLoad()') : tmLoadingState() : hd(L(['任务', 'Tasks'])) + (byName(subs).map(k => lkFold('s:' + k, gName(k), subs.get(k).map(row).join(''), { n: part(subs.get(k).map(x => x.on)), end: next(subs.get(k)), by: 'btSubs' })).join('')
    + (A.modes.length ? lkFold('auto', gName(null), modes, { n: part(A.modes.map(x => x.kind === 'digest' ? tkDigest?.enabled : x.mode !== 'off')), by: 'btSubs' }) : '') || `<p class="lk-none">${L(['暂无任务', 'No tasks yet'])}</p>`));
  const isSub = c => /^sub:/.test(c.target || ''), own = c => isSub(c) ? agPj(A?.subs.find(x => 'sub:' + x.id === c.target)?.source?.project) || agData?.projects?.find(p => p.project_id === c.result_ref?.project_id)?.name || '' : c.origin === 'auto' ? null : '';
  const run = c => `<div class="lk-ln"><button type="button" class="lk-x" title="${esc([c.title, tkRes(c)].join('\n'))}" onclick="${tkGo(c)}"><b translate="no">${esc(c.title)}${c.n > 1 ? `<span class="num"> ×${c.n}</span>` : ''}</b>${['running', 'queued'].includes(c.status) ? '' : `<small translate="no">${esc(tkRes(c))}</small>`}</button>${ST[c.status] ? `<span class="f-st ${ST[c.status][0]}">${ST[c.status][1]}</span>` : ''}<time>${fuRel(c.ended || c.started || c.created, true)}</time></div>`;
  // 同一件事后来又跑过，前面那次没做完就不用再露出来
  const seen = new Set(), top = all.filter(c => { const k = isSub(c) || c.origin === 'auto' ? c.kind + c.target : '', first = !k || !seen.has(k); seen.add(k); return ['running', 'queued'].includes(c.status) || first && (c.status === 'waiting' || !!k && c.status === 'failed'); });
  const runs = new Map();
  for (const c of all) if (!top.includes(c)) { const k = own(c); runs.set(k, [...runs.get(k) || [], c]); }
  const flat = q || runs.size < 2, rows = flat ? all.filter(c => !q || [c.title, tkRes(c), ST[c.status]?.[1], own(c)].join(' ').toLowerCase().includes(q)) : top;
  putKeep($('btRuns'), hd(L(['执行记录', 'Runs']), all.length > 8 ? `<input type="search" id="btTkIn" value="${esc(btTkQ)}" placeholder="${L(['搜索执行记录…', 'Search runs…'])}" aria-label="${L(['搜索执行记录', 'Search runs'])}" oninput="btTkQ=this.value;btPaneRender()">` : '')
    + (!A && !btSchedErr ? tmLoadingState() : rows.map(run).join('') + (flat ? '' : byName(runs).map(k => { const l = runs.get(k); return lkFold('r:' + k, gName(k), l.slice(0, 20).map(run).join(''), { end: `<time>${fuRel(l[0].ended || l[0].started || l[0].created, true)}</time>`, by: 'btRuns' }); }).join(''))
      + (all.length && !q && (tk?.more || [...runs.values()].some(l => l.length > 20)) ? `<button type="button" class="lk-rest" onclick="tkOpen()">${L(['全部执行记录', 'All runs'])}</button>` : '')
      || (tkErr ? dsErr(tkErr, 'tkRefresh()') : q ? `<p class="lk-none">${L(['未找到', 'Nothing found'])}</p>` : dsNone('timer', W('暂无执行记录', 'No runs yet'), W('每次执行的结果显示在此', 'Each run’s result appears here'), `<button type="button" class="btn-ok" onclick="tkNewSub()">${W('新建定时任务', 'Schedule a task')}</button>`))), 'btTkIn');
}
// 栏里点一条：宽窗就在这一栏里换成详情（和抽屉同一份详情、同一套按钮），‹ 回列表回到原来的位置；窄窗进原来的任务抽屉（R2-REV-03）
async function btTkOpen(id) {
  if (!btTkOn()) { await tkOpen(); return tkDetail(id); }
  btTop = $('btTk').querySelector('.bt-tkb')?.scrollTop || 0; btCur = id; btTkRender();
  $('btTk').querySelector('.bt')?.focus();
}
function btTkBack() {
  const id = btCur; btCur = null; btTkRender();
  const b = $('btTk').querySelector('.bt-tkb'); if (b) b.scrollTop = btTop;
  $('btTk').querySelector(`.tr-row[onclick="btTkOpen(${id})"]`)?.focus();
}
// 空对话里的三句建议：只放问题本身；点了只把问题填进输入框，你自己发。
// 问题由程序按你最近的事生成（首页「今天」、看板、等你回的邮件、最近存的），不调模型；没有可依据的事时用通用问法。
// 有没有用要能验证：本机记 来源 · 展示 · 点了 · 发出 · 发前改了多少字（设置「Bot 建议」一行）；一类展示 20 次以上一次没点，排到后面
const SG_KEY = 'botSug';
const sg = { list: [], picked: null };
const SG_SRC = { recent: ['刚采集', 'Just captured'], today: ['等你拍板', 'Needs you'], board: ['看板', 'Boards'], mail: ['邮件', 'Mail'], saved: ['最近存的', 'Recent saves'], general: ['通用问法', 'General'] };
const sgLev = (a, b) => { a = [...a]; b = [...b]; let p = b.map((_, j) => j).concat(b.length); for (let i = 1; i <= a.length; i++) { const c = [i]; for (let j = 1; j <= b.length; j++) c[j] = Math.min(p[j] + 1, c[j - 1] + 1, p[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1)); p = c; } return p[b.length]; };
console.assert(sgLev('帮我起个回复', '帮我起回复吧') === 2 && sgLev('', 'ab') === 2, 'sgLev');
function sgEvents() { const key=ndsSuggestKey();if (!key) return []; try { return JSON.parse(localStorage.getItem(key) || '[]').filter(x => x.t > Date.now() / 1000 - 30 * 86400); } catch { return []; } }
function sgLog(s, e, d) {
  const key=ndsSuggestKey();if(!key||!ndsSuggestOn())return;   // 演示里点的、发的不记进真实统计
  const a = sgEvents();
  a.push({ t: Math.floor(Date.now() / 1000), s, e, ...(d != null ? { d } : {}) });
  try { localStorage.setItem(key, JSON.stringify(a.slice(-3000))); } catch { }
}
function sgStats() {
  const by=Object.create(null);
  for (const x of sgEvents()) {
    if(!Object.hasOwn(SG_SRC,x.s)||!['show','click','send'].includes(x.e))continue;
    const b = by[x.s] ||= { show: 0, click: 0, send: 0, d: 0 }; b[x.e]++; if (x.e === 'send') b.d += x.d || 0; }
  return by;
}
function sgRow() {
  const btn=$('ndsPromptToggle'),live=!!ndsSuggestKey(),enabled=ndsSuggestOn();
  $('rowSug').hidden=!live;
  btn.setAttribute('aria-checked',String(enabled));
  btn.disabled=!live;
  if(!live||!enabled)return put($('sugSum'),live?W('已关闭。对话不再展示建议问题。','Off. Question suggestions are hidden in chat.'):'');
  const st = sgStats(), sum = k => Object.values(st).reduce((n, b) => n + b[k], 0), top = Object.entries(st).filter(([, b]) => b.click).sort((a, b) => b[1].click - a[1].click)[0];
  put($('sugSum'), sum('show') ? L([`最近 30 天：展示 ${sum('show')} 句，点了 ${sum('click')} 句，发出 ${sum('send')} 句${top ? `；${L(SG_SRC[top[0]] || [top[0], top[0]])}来的点得最多` : ''}`,
    `Last 30 days: shown ${sum('show')}, clicked ${sum('click')}, sent ${sum('send')}${top ? `; most clicked: ${L(SG_SRC[top[0]] || [top[0], top[0]])}` : ''}`]) : `<span class="sub">${L(['最近 30 天未展示建议', 'Not shown in the last 30 days'])}</span>`);
}
function sgBuild() {
  const [H, F, W, M] = smp ? [] : [home, fuData, follows, mb];   // 演示里不读真实的首页、今天、关注、邮件
  const out = [], cut = s => [...s].length > 18 ? [...s].slice(0, 18).join('') + '…' : s;
  // 刚采到的内容排最前
  const re = (H?.recent_entities || []).find(x => x.title);
  if (re) out.push(['recent', L([`刚采集的「${cut(re.title)}」讲了什么？附原文出处`, `What is “${cut(re.title)}” about? Include the source link`])]);
  const g = fuGroups(F?.items || []);
  for (const i of g.off.slice(0, 1)) out.push(['today', L([`群里说「${cut(i.title)}」还有问题，帮我理一下是哪一步出的问题`, `The chat says “${cut(i.title)}” still has issues — which step broke?`])]);
  // 已过期的不进建议（过期事项问「还差什么」没有意义，到期处理在首页「处理 ›」）
  const fresh = g.due.filter(i => i.due >= fuYmd(new Date()));
  for (const i of fresh.slice(0, 1)) out.push(['today', L([`「${cut(i.title)}」${fuDue(i.due)[0]}，还差什么`, `“${cut(i.title)}”: ${fuDue(i.due)[0]} — what's left?`])]);
  const at = (F?.at || []).flatMap(c => c.list.filter(m => !m.re).map(m => ({ ...m, name: c.name })))[0];
  if (at) out.push(['today', L([`${at.who} 在「${cut(at.name)}」@我说的事，帮我起个回复`, `Draft a reply to ${at.who}'s @mention in “${cut(at.name)}”`])]);
  if (g.chk.length) out.push(['board', L([`待核对的 ${g.chk.length} 条 AI 判断，帮我对一下原话`, `Check the quotes behind ${g.chk.length} AI calls`])]);
  if (g.stale.length) out.push(['board', L([`在做里三周没动静的 ${g.stale.length} 条，哪些可以先放下`, `Which of the ${g.stale.length} stalled items can I drop?`])]);
  const w = (M?.awaiting || []).length;
  if (w) out.push(['mail', L([`那 ${w} 封等你回的邮件，帮我起个回复`, `Draft replies to the ${w} emails awaiting me`])]);
  // 没跟进任何微信群：兜底换成采集内容类的问法，不出现与新用户无关的群聊问法
  if (!(F?.items?.length) && !(W?.wechat?.length)) out.push(['saved', L(['本周采集的内容中，最值得看的 3 篇是什么', 'Which 3 items I captured this week are most worth reading?'])],
    ['general', L(['把今天浏览采集的内容按主题整理要点', 'Summarize today’s captured content by topic'])], ['general', L(['最近采集的资料中有哪些值得展开的观点', 'What key points from my recent captures stand out?'])]);
  else out.push(['saved', L(['这周存的内容里，最值得看的 3 篇是哪些', 'Which 3 things I saved this week are most worth reading?'])],
    ['general', L(['客户在群中催促的事项中，哪些尚未交付', 'What have clients chased in chats that I haven’t delivered?'])], ['general', L(['按是否需要回复分类今日群消息', 'Sort today’s chat messages by whether I need to reply'])]);
  const st = sgStats(), cold = s => !smp && (st[s]?.show || 0) >= 20 && !st[s]?.click;
  return out.sort((a, b) => cold(a[0]) - cold(b[0])).slice(0, 5);
}
async function sgRender() {
  if (!ndsSuggestOn()||!inCanRun(bcLlm))return ndsSuggestReset();
  const box = document.querySelector('#bcFeed .nds-prompts'); if (!box) return;
  const key=ndsSuggestKey(),gen=teamPageGeneration,sample=smp;
  const seq=sg.seq=(sg.seq||0)+1;
  if (!fuData&&!smp) await fuLoad();
  if (sg.seq!==seq||sample!==smp||key!==ndsSuggestKey()||teamPageGeneration!==gen||!ndsSuggestOn()||view!=='bot')return;
  const list = sgBuild().slice(0, 3);
  if (list.map(x => x[1]).join() === sg.list.map(x => x[1]).join()) return;
  sg.list = list; list.forEach(([src]) => sgLog(src, 'show'));
  if (box.isConnected) put(box, sgHtml());
}
const sgAll = () => sg.list.length ? sg.list : ndsChatPresets('bc').map(q => ['', q]);
const sgHtml = () => sgAll().map(([, q], i) => `<button type="button" onclick="sgPick(${i})"><span translate="no">${esc(q)}</span>${ndsIcon('arrow')}</button>`).join('');
function sgPick(n) {
  const [src, q] = sgAll()[n] || [], i = $('bcIn');
  if(!q||!i||i.disabled||bcBusy||!ndsSuggestOn()||view!=='bot'||btTab!=='chat')return;
  if(i.value.split('\n').includes(q)){i.focus();return;}
  ndsPrompt(q);
  if (src) { sg.picked = { src, q }; sgLog(src, 'click'); }
}
// 发出时（bcAsk）：点过建议就记一次发出和改了多少字；输入框清空了算放弃
function sgSent(text) {
  if (!sg.picked) return;
  sgLog(sg.picked.src, 'send', sgLev(sg.picked.q, text));
  sg.picked = null;
}
