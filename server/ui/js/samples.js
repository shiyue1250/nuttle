// ── 引导（driver.js）：上手清单 / 页面导览 / 新功能提示 / 出问题时的定点提示 ──
// 已读进度存服务端 settings.guide，重装应用不会重复弹
let drvCur = null, drvTour = false;
const drvOn = () => !!drvCur?.isActive?.();
function drv(opts = {}) {
  drvCur?.destroy?.();
  drvTour = !!opts.steps;
  drvCur = window.driver.js.driver({
    popoverClass: 'db-pop', showProgress: true, progressText: '{{current}} / {{total}}',
    nextBtnText: L(['下一步', 'Next']), prevBtnText: L(['上一步', 'Back']), doneBtnText: L(['完成', 'Done']),
    overlayOpacity: .45, stagePadding: 6, stageRadius: 14, smoothScroll: true,
    onDestroyed: () => { drvCur = null; poll(); }, ...opts });
  return drvCur;
}
const openDialog = () => !!document.querySelector('dialog[open]');
// 只认当前可见的元素：其它页面的元素处于隐藏状态，高亮它会框出一块空白
// 设置页一次只显示一组：指向别组里的东西，先切到那一组
const vis = sel => { const e = document.querySelector(sel), g = e?.closest('.sc-grp'); if (g) scGo(g.id,false,ndsRowDetail(e)); return e && e.offsetParent !== null ? e : null; };
function spot(el, title, description) {
  const e = typeof el === 'string' ? vis(el) : el;
  drFold(e);
  drv({ showProgress: false, showButtons: ['close'] }).highlight({ element: e || undefined, popover: { title, description } });
}
async function guideSet(patch) {
  state.guide = { ...(state.guide || {}), ...patch };
  await post('/api/settings', { guide: state.guide });
  renderGuide();
}

// 0) 黄金路径：按目标带着人亲手做成一件事（跨页面、每一步等用户真的做完才往下走）。
// 一步 = { el: 高亮哪个元素, t / d: 气泡标题与一句话, done: 做完没有（自动往下）, skip: 可跳过, fill: 可一键填进输入框的原话, go: 走丢了怎么回来 }
// 没有 done 的步骤由用户点「下一步」。进度记在 settings.guide.gp，切页、重开应用都接着走
// 示例空间（界面层，不进库）：演示期间包一层取数——读到的全是一个虚构项目的数据，库里一行不写，真实数据一行不露，退出就恢复。
// 数据「边做边长」（规划第三版，Gemini）：一开始是空的，用户在界面上每做一步（建项目、接目录、绑群、关联知识、发消息），对应的那一块才出现。
// 这些操作被这一层接住，只改内存里的 smp.st，看起来和真的一样生效
const SMP_PID = 990618, SMP_SID = 'sample-g1', SMP_CONN = 'sample-g1-dir', SMP_PC = 990618;
let smp = null;
function smpBuild(d) {
  const now = Math.floor(Date.now() / 1000), day = 86400;
  const at = (off, hm) => { const t = new Date(); t.setDate(t.getDate() + off); const [h, m] = (hm || '10:00').split(':'); t.setHours(+h, +m, 0, 0); return Math.floor(t / 1000); };
  const chat = d.chats[0], msgAt = Object.fromEntries(chat.messages.map(m => [m.id, at(m.day_offset, m.time)]));
  let eid = 990618900;
  const items = d.board_items.map((it, i) => { const id = 990618001 + i, due = new Date(); due.setDate(due.getDate() + (it.due_offset_days || 0));
    return { id, kind: it.kind, cat: it.cat || null, title: it.title, status: it.status, owner: it.owner, asker: it.asker, by: 'ai', chat_id: chat.chat_id, platform: chat.platform, project_id: SMP_PID,
      created: msgAt[it.source_msg_id] || now - 3 * day, updated: msgAt[it.source_msg_id] || now, due: due.toISOString().slice(0, 10), late: 0, dismissed: 0, amount: null, spent: null, rank: null, via: null,
      events: (it.events || []).map(e => ({ id: ++eid, item_id: id, kind: 'message', applied: e.applied, by: e.by || 'ai', created: msgAt[e.ref_id] || now, msg_ts: msgAt[e.ref_id] || now, from_status: e.from_status, to_status: e.to_status, platform: chat.platform, quote: e.quote, ref_id: e.ref_id })) }; });
  const topics = d.knowledge_topics.map((t, i) => ({ id: 990618101 + i, name: t.name, need: t.need, keywords: t.keywords, summary: t.summary, summary_at: now - day, updated: now - day, items: (t.solutions || []).length, fresh: 0, current: (t.solutions || []).length, short_rule: t.short_rule || '' }));
  const pc = d.deliverable.piece;
  return { d, now, chat, items, topics, pc, dir: '示例\\青禾618礼盒上新', files: d.workspace_files, turns: d.ai_session.turns, title: d.ai_session.title,
    st: { project: false, name: d.project.name, dir: false, chat: false, topics: [], evs: [], turn: 0, busy: false, piece: false }, agBase: null };
}
// 当前这一步长到哪了，各页面读到的就是什么
function smpView() {
  const m = smp, t = m.st, n = k => t.chat ? m.items.filter(i => i.status === k).length : 0;
  const W = { id: SMP_PID, name: t.name, goal: m.d.project.goal, status: 'active', created: m.now - 60, updated: m.now, done_at: null, sample: true,
    progress: { need: t.chat ? m.items.length : 0, raised: n('raised'), doing: n('doing'), delivered: n('delivered'), accepted: n('accepted'), blocked: 0, mine: 0 },
    convos: t.chat ? [{ chat_id: m.chat.chat_id, platform: m.chat.platform }] : [], topics: [...t.topics] };
  const ses = { id: SMP_SID, agent: 'pi', asks: 0, effort: null, last: '', model: null, project: SMP_CONN, resumable: false, st: t.busy ? 'running' : 'idle', term: false, title: m.title, updated: m.now };
  const P = { ...W, blocks: [], groups: t.chat ? [m.chat.name] : [], due_today: 0, pieces: t.piece ? 1 : 0, dirs: t.dir ? [{ id: SMP_CONN, dir: m.dir, agents: ['Pi'], mode: 'all' }] : [],
    recent: t.turn ? [{ agent: 'pi', agent_name: 'Pi', asks: 0, id: SMP_SID, item_id: null, project: SMP_CONN, project_id: SMP_PID, st: ses.st, title: m.title, updated: m.now }] : [],
    sessions: { last: t.turn ? m.title : null, live: t.busy ? 1 : 0, n: t.turn ? 1 : 0, wait: 0 } };
  const base = { id: SMP_PC, kind: m.pc.kind, status: m.pc.status, title: m.pc.title, created: m.now, updated: m.now, media: [], project_id: SMP_PID, published_at: null, source: null, url: null, work: null };
  return { W, P, ses, base,
    board: { project: W, convos: t.chat ? [{ chat_id: m.chat.chat_id, name: m.chat.name, platform: m.chat.platform }] : [], items: t.chat ? m.items : [],
      topics: m.topics.filter(x => t.topics.includes(x.id)).map(x => ({ id: x.id, name: x.name, current: x.current })),
      outputs: t.piece ? [{ id: 990618201, kind: 'weekly', status: 'draft', title: m.pc.title, summary: m.d.deliverable.work_output.summary, created: m.now, since: m.now - 5 * day(), until: m.now, delivered_at: null, delivered_via: null }] : [] } };
  function day() { return 86400; }
}
const smpFetch0 = window.fetch.bind(window);
// 示例空间里没单独准备的读取：版本、开关、来源、组件这些照常取；其余结构照旧、内容清空，自己的会话、成品、审批不会露出来
const SMP_REAL = new Set(['state', 'new', 'update', 'settings', 'carry', 'account', 'enterprise', 'components', 'sync', 'partners', 'phone', 'push', 'shotq', 'plugins', 'plugins/store', 'platforms', 'market', 'wechat-local', 'mcp/tools', 'bot/engine', 'industry', 'industry/home'].map(x => '/api/' + x));
const smpBlank = (v, top = true) => Array.isArray(v) || !top && v?.id != null ? (Array.isArray(v) ? [] : null) : v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, smpBlank(x, false)])) : typeof v === 'string' ? '' : typeof v === 'number' ? 0 : v;
async function smpRest(u, opt) {
  const r = await smpFetch0(u, opt);
  if (!r.ok || SMP_REAL.has(new URL(u, location.origin).pathname)) return r;
  const v = await r.clone().json().catch(() => r);
  return v === r ? r : new Response(JSON.stringify(smpBlank(v)), { status: 200, headers: { 'content-type': 'application/json' } });
}
window.fetch = async (u, opt) => {
  if (!smp || typeof u !== 'string') return smpFetch0(u, opt);
  if (fcMQ.matches && u === '/api/window' && opt?.method === 'POST') {
    const win = JSON.parse(opt.body || '{}');
    if (win.focus === false && win.top === false) return smpFetch0(u, opt);
  }
  if (smp.g === 'g2') return smp2Fetch(u, opt);
  if (smp.g === 'g3') return smp3Fetch(u, opt);
  if (smp.g === 'g4') return smp4Fetch(u, opt);
  if (smp.g === 'p1') return smpP1Fetch(u, opt);
  if (smp.g === 'p5') return smpP5Fetch(u, opt);
  if (smp.g === 'p3') return smpP3Fetch(u, opt);
  const url = new URL(u, location.origin), path = url.pathname, id = url.searchParams.get('id'), m = smp, t = m.st;
  const J = v => new Response(JSON.stringify(v), { status: 200, headers: { 'content-type': 'application/json' } });
  const NO = () => J({ error: L(['示例空间不支持此操作，点击上方「开始建我的项目」使用自己的数据', 'Not available in the sample space']) });
  if (opt?.method && opt.method !== 'GET') {
    let b = {}; try { b = JSON.parse(opt.body || '{}'); } catch { }
    if (path === '/api/settings') return smpFetch0(u, opt);   // 引导进度照常存
    if (path === '/api/work/projects') {
      if (!b.id) { t.project = true; t.name = (b.name || '').trim() || t.name; return J({ id: SMP_PID }); }
      if (b.add_convo) { if (b.add_convo.chat_id !== m.chat.chat_id) return J({ error: L([`勾选「${m.chat.name}」`, `Select “${m.chat.name}”`]) }); t.chat = true; return J({ ok: true }); }
      if (b.add_topic) { if (!t.topics.includes(b.add_topic)) t.topics.push(b.add_topic); return J({ ok: true }); }
      if (b.remove_topic) { t.topics = t.topics.filter(x => x !== b.remove_topic); return J({ ok: true }); }
      return NO();
    }
    if (path === '/api/work/convo' || path === '/api/work/convo/update') return J({ ok: true });
    if (path === '/api/work/item') {
      const it = m.items.find(x => x.id === b.id); if (!it) return NO();
      const e = b.confirm && it.events.find(x => x.id === b.confirm && x.applied === 0); if (b.confirm && !e) return J({ error: '该判断已处理过' });
      if (e) { e.applied = 1; it.status = e.to_status; }
      for (const x of it.events) if (x.by === 'ai' && x.applied === 0) x.applied = 2;
      if (b.status) it.status = b.status;
      it.by = 'human'; it.updated = Math.floor(Date.now() / 1000);
      return J({ ok: true });
    }
    if (path === '/api/agent/open' || path === '/api/agent/say') { if (t.busy || t.turn >= 2) return J({ error: L(['示例对话已结束', 'The sample conversation ends here']) }); smpTurn(b.text || ''); return J({ session: SMP_SID }); }
    return NO();
  }
  if (path === '/api/projects') return J({ projects: t.project ? [smpView().P] : [], sessions: [] });
  if (path === '/api/work/projects') return J({ projects: t.project ? [smpView().W] : [], loose: [], mine: [], convos: [], tracked: [] });
  if (path === '/api/work/project') return J(smpView().board);
  if (path === '/api/projects/found') return J({ found: [] });
  if (path === '/api/work/today') return J({ at: 0, items: t.chat ? m.items : [], projects: t.project ? [smpView().W] : [] });
  if (path === '/api/share-links') return J({ items: [] });
  if (path === '/api/wechat-local/chats') return J({ chats: m.d.chats.map((c, i) => ({ username: c.chat_id, name: c.name, is_group: c.is_group ? 1 : 0, last_time: m.now - i * 3600 })) });
  if (path === '/api/agent/session') return J({ ctx: null, today: null, more: false, session: smpView().ses, events: t.evs });
  if (path === '/api/pieces/one') return J({ ...smpView().base, body: m.pc.body, refs: m.pc.refs, versions: [{ by: '示例', chars: m.pc.body.length, created: m.now, title: m.pc.title, version: 1 }] });
  if (path === '/api/pieces/export') return J({ text: `<div class="bc-a smp-doc">${bcMd(m.pc.body.replace(/^> /gm, ''))}</div>` });
  if (path === '/api/agent') {   // 示例始终可展示引擎切换，避免读取用户实际会话和项目配置
    const choices = ['pi', 'claude', 'codex'];
    const conn = { id: SMP_CONN, dir: m.dir, name: t.name, project_id: SMP_PID, agents: choices, enabled_agents: choices, mode: 'all' };
    return J({ agents: choices.map(id => ({ id, name: AG_NAME[id] })), asks: [], sessions: t.turn ? [smpView().ses] : [], projects: t.dir ? [conn] : [] });
  }
  if (path === '/api/pieces' || path === '/api/kb') {
    const r = await smpFetch0(u, opt); if (!r.ok) return r; const v = await r.json();
    if (path === '/api/pieces') v.items = t.piece ? [{ ...smpView().base, chars: m.pc.body.length, excerpt: m.pc.summary || '', refs: m.pc.refs.length }] : []; else v.topics = [...m.topics];
    return J(v);
  }
  return smpRest(u, opt);
};
// 发出一句话之后：AI 先一条条读（群聊、知识、目录里的文件），再一段段把回复写出来，和真的会话一样
async function smpTurn(text) {
  const m = smp, t = m.st, k = t.turn, a = m.turns[k * 2 + 1], wait = ms => new Promise(r => setTimeout(r, ms));
  let n = t.evs.length; const ev = (kind, x) => { const e = { id: ++n, at: Math.floor(Date.now() / 1000), cid: null, kind, text: null, tool: null, ...x }; t.evs.push(e); return e; };
  const show = () => { if (smp === m && view === 'as') asLoad(); };
  t.turn = k + 1; t.busy = true;
  ev('me', { text: text || m.turns[k * 2].content }); ev('got', {});
  await wait(500);
  for (const u of a.tools_used || []) { ev('tool', { tool: { name: 'read', ok: true, sum: u } }); show(); await wait(500); }
  for (const f of a.produced_files || []) { ev('tool', { tool: { name: 'write', ok: true, sum: f } }); show(); await wait(500); }
  const out = ev('text', { text: '' });
  for (let i = 0; i < a.content.length && smp === m; i += 36) { out.text = a.content.slice(0, i + 36); show(); await wait(65); }
  out.text = a.content; ev('done', {});
  if (a.produced_piece_key) t.piece = true;
  t.busy = false; pj = null; show();
}
// 选工作目录：演示里不弹系统的文件夹选择框，改成展示这个示例目录里已经有什么，点一下接上
function smpDirDlg(pid) {
  const fs = smp.files.filter(f => !/^outputs\//.test(f.path));
  pjTriDlg(L(['接入示例工作目录', 'Attach the sample folder']), L(['实际使用时将打开系统文件夹选择框。以下为示例目录中的既有文件', 'In real use the system folder picker opens here']),
    `<div class="ai-list">${fs.map(f => pjTriRow(f.path, f.summary || '', '')).join('')}</div><div class="ai-ft"><span class="sub" translate="no">${esc(smp.dir)}</span><span class="grow"></span><button class="mini pri" data-tour="smp-dir-ok" onclick="smpDirOk()">${L(['接入此目录', 'Attach this folder'])}</button></div>`);
}
async function smpDirOk() { smp.st.dir = true; dlgPjCv.close(); pj = null; wkPjs = null; await loadPj(); if (view === 'wk') loadWk(); }
// 演示与真实输入框共用渲染器。切换时拆开附件引用、任务筛选与会话缓存，按身份还原。
function smpChatEnter(m) {
  m.drafts = new Map();
  m.saved = { generation: teamPageGeneration, session: { ...ses }, agData, imageKey: asRender.imageKey, bcAtt, btTab, btTkF, btTkQ, btSkId, btSkSrc, btSched, sk, older: bcOlder };
  clearTimeout(ses.t); clearTimeout(bcRemoteT); clearTimeout(tkTimer);
  agData = null;
  Object.assign(ses, { pid:null, sid:null, ag:null, hist:null, imgs:[], conn:'', agent:'pi', mode:'chat', xt:null, item:null, titem:null, model:null, effort:null, sending:0 });
  asRender.imageKey = asRender.dk = null;
  put($('asMain'), '');
  bcAtt = []; bcRemote = false; bcPend = null; bcBusy = false;
  if (!GP[m.g].allowedPages.includes('bot')) return;
  btTab = 'chat'; btTkQ = btSkId = ''; btTkF = 'all'; btSkSrc = btSched = sk = null;
  ++skSeq; bots = tk = mb = null; renderBots.asked = 0;
  put($('botPane'), ''); put($('btPane'), '');
}
function smpChatLeave(m) {
  const saved = m.saved, same = saved.generation === teamPageGeneration;
  clearTimeout(ses.t);
  ses.ag = agData = null; ses.sending = 0; ses.imgs = []; ses.conn = ''; ses.agent = '';
  asRender.imageKey = asRender.dk = null;
  put($('asMain'), ''); ses.previous = null;
  if (same) {
    Object.assign(ses, saved.session);
    asRender.imageKey = saved.imageKey; agData = saved.agData; bcAtt = saved.bcAtt;
  }
  if (!GP[m.g].allowedPages.includes('bot')) return;
  ++skSeq; clearTimeout(tkTimer); clearTimeout(bcRemoteT);
  btTab = same ? saved.btTab : 'chat'; btTkF = same ? saved.btTkF : 'all'; btTkQ = same ? saved.btTkQ : '';
  btSkId = same ? saved.btSkId : ''; btSkSrc = same ? saved.btSkSrc : null;
  btSched = same ? saved.btSched : null; sk = same ? saved.sk : null; renderBots.asked = 0;
  bcOlder = same && saved.older; bcBusy = bcRemote = false; bcPend = null;
  put($('botPane'), ''); put($('btPane'), ''); put($('btTk'), '');
  mediaLoad('bc');
}
function smpOn(id) {
  if (smp) return;
  mkReadReset();
  inReadReset(true);
  smp = id === 'g2' ? smp2Build(JSON.parse($('smpG2').textContent)) : id === 'g3' ? smp3Build(JSON.parse($('smpG3').textContent)) : id === 'g4' ? smp4Build(JSON.parse($('smpG4').textContent)) : id === 'p1' ? smpP1Build(JSON.parse($('smpP1').textContent)) : id === 'p5' ? smpP5Build(JSON.parse($('smpP5').textContent)) : id === 'p3' ? smpP3Build(JSON.parse($('smpP3').textContent)) : smpBuild(JSON.parse($('smpG1').textContent)); smp.g = id || 'g1'; document.body.classList.add('smp-on');
  smpChatEnter(smp);
  for (const p of GP[smp.g].allowedPages) if (!['wx', 'wk', 'as', 'rd'].includes(p)) $('nav' + NAV[p])?.classList.add('smp-allow');   // 侧栏只亮这条演示走得到的页
  if (smp.g === 'g4' || smp.g === 'p3') {
    smp.knTab = kn.tab; kn.tab = 'ab'; kn.recs = kn.recsBusy = null;
    put($('knView'), '');
  }
  if (smp.g === 'g3') smp3On();
  if (smp.g === 'g4') smp4On();
  if (smp.g === 'p1') smpP1On();
  if (smp.g === 'p5') smpP5On();
  if (smp.g === 'p3') smpP3On();
  if (smp.g === 'g2') { nw.sub = ''; tdTab = 'act'; smpRefresh(); }
  for (const k of ['smpDock', 'smpShield', 'smpCursor']) $(k).hidden = false;
  pj = null; wkPjs = null; wkKbT = null; wkCur = null; ses.pid = null; ses.crew = null; ses.sid = null; ses.hist = null;
}
// G2「群聊跟进与周报」的示例空间（规格 G2-群聊跟进与周报演示规格.md，Gemini）。和 G1 同一个虚构世界（青禾生活），
// 只在界面层：首页「关注」「今天」、微信聊天页与右侧跟进栏、项目页、我的周报读到的都是这份数据；写入只改内存
function smp2Build(d) {
  const now = Math.floor(Date.now() / 1000), day = 86400, ymd = off => { const t = new Date(); t.setDate(t.getDate() + off); return t.toLocaleDateString('sv'); };
  const at = (off, hm) => { const t = new Date(); t.setDate(t.getDate() + off); const [h, m] = (hm || '10:00').split(':'); t.setHours(+h, +m, 0, 0); return Math.floor(t / 1000); };
  const chat = Object.fromEntries(d.chats.map(c => [c.sample_key, c])), pid = Object.fromEntries(d.projects.map(p => [p.sample_key, p.id]));
  const msgAt = {}; for (const c of d.chats) for (const m of c.messages || []) msgAt[m.id] = at(m.day_offset, m.time);
  let eid = 990619900;
  const items = d.work_items.map(it => { const c = chat[it.chat_key];
    return { id: it.id, kind: it.kind, cat: it.cat || null, title: it.title, status: it.status, owner: it.owner, asker: it.asker, by: 'ai', chat_id: c.chat_id, platform: c.platform, project_id: pid[it.project_key],
      created: msgAt[it.source_msg_id] || now - 2 * day, updated: msgAt[it.source_msg_id] || now, due: it.due_offset_days == null ? null : ymd(it.due_offset_days), late: 0, dismissed: 0, amount: null, spent: null, rank: null, via: null, sample_key: it.sample_key,
      events: (it.events || []).map(e => ({ id: ++eid, item_id: it.id, kind: 'message', applied: e.applied, by: e.by || 'ai', created: msgAt[e.ref_id] || now, msg_ts: msgAt[e.ref_id] || now, from_status: e.from_status, to_status: e.to_status, platform: c.platform, quote: e.quote, ref_id: e.ref_id })) }; });
  return { d, now, items, chat, msgAt, st: { followed: [], seen: [], confirmed: [], weekly: null } };
}
function smp2View() {
  const m = smp, st = m.st, n = (l, k) => l.filter(i => i.status === k).length;
  const W = m.d.projects.map(p => { const l = m.items.filter(i => i.project_id === p.id && i.kind === 'need'), cs = p.bound_chat_keys.map(k => m.chat[k]);
    return { id: p.id, name: p.name, goal: p.goal, status: 'active', created: m.now - 6 * 86400, updated: m.now, done_at: null, sample: true, topics: [],
      progress: { need: l.length, raised: n(l, 'raised'), doing: n(l, 'doing'), delivered: n(l, 'delivered'), accepted: n(l, 'accepted'), blocked: 0, mine: m.items.filter(i => i.project_id === p.id && i.kind === 'todo' && wkMe(i.owner) && !FU_DONE.includes(i.status)).length },
      convos: cs.map(c => ({ chat_id: c.chat_id, platform: c.platform })), _groups: cs.map(c => c.name) }; });
  const P = W.map(w => ({ ...w, blocks: [], groups: w._groups, due_today: 0, pieces: 0, dirs: [], recent: [], sessions: { last: null, live: 0, n: 0, wait: 0 } }));
  return { W, P };
}
// 我的周报：按当前这份事项现算（同后端 /api/work/mine 的分组）
function smp2Mine(since, until) {
  const m = smp, pj = Object.fromEntries(m.d.projects.map(p => [p.id, p.name])), today = new Date().toLocaleDateString('sv');
  const v = i => ({ id: i.id, pid: i.project_id, title: i.title, project: pj[i.project_id] || '', due: i.due, owner: i.owner, t: i.updated, late: !!(i.due && i.due < today) });
  const need = k => m.items.filter(i => i.kind === 'need' && i.status === k).map(v);
  const todo = m.items.filter(i => i.kind === 'todo' && !FU_DONE.includes(i.status));
  return { since, until, at: Math.floor(Date.now() / 1000), new_in: 0, blocked: [], waiting: m.items.filter(i => i.kind === 'need' && wkWait(i)).map(v), doing: need('doing'), raised: need('raised'), accepted: need('accepted'), delivered: need('delivered'), done: [],
    todo: todo.filter(i => wkMe(i.owner)).map(v), others: todo.filter(i => !wkMe(i.owner)).map(v),
    projects: m.d.projects.map(p => ({ name: p.name, changed: m.items.filter(i => i.project_id === p.id && ['accepted', 'delivered'].includes(i.status)).length, open: m.items.filter(i => i.project_id === p.id && !FU_DONE.includes(i.status) && !['accepted', 'delivered'].includes(i.status)).length })) };
}
async function smp2Fetch(u, opt) {
  const m = smp, st = m.st, url = new URL(u, location.origin), path = url.pathname, q = k => url.searchParams.get(k);
  const J = v => new Response(JSON.stringify(v), { status: 200, headers: { 'content-type': 'application/json' } });
  const fol = () => m.d.chats.filter(c => st.followed.includes(c.chat_id));
  if (opt?.method && opt.method !== 'GET') {
    let b = {}; try { b = JSON.parse(opt.body || '{}'); } catch { }
    if (path === '/api/settings') return smpFetch0(u, opt);
    if (path === '/api/follows') { if (b.wechat) st.followed = [...b.wechat]; return J({ ok: true }); }
    if (path === '/api/follows/seen') { if (b.id && !st.seen.includes(b.id)) st.seen.push(b.id); return J({ ok: true }); }
    if (path === '/api/work/item') {
      const it = m.items.find(x => x.id === b.id); if (!it) return J({ error: L(['示例空间不支持此操作', 'Not available in the sample space']) });
      const e = b.confirm && it.events.find(x => x.id === b.confirm && x.applied === 0); if (b.confirm && !e) return J({ error: '该判断已处理过' });
      if (e) { e.applied = 1; it.status = e.to_status; if (!st.confirmed.includes(it.sample_key)) st.confirmed.push(it.sample_key); }
      for (const x of it.events) if (x.by === 'ai' && x.applied === 0) x.applied = 2;
      if (b.status) it.status = b.status;
      it.by = 'human'; it.updated = Math.floor(Date.now() / 1000);
      return J({ ok: true });
    }
    if (path === '/api/work/output') { if (b.kind === 'mine') { st.weekly = { since: b.since, until: b.until, created: Math.floor(Date.now() / 1000), snap: smp2Mine(b.since, b.until) }; return J({ id: m.d.weekly_report.output_id }); } return J({ ok: true }); }
    if (path === '/api/work/output/deliver' || path === '/api/work/convo/update') return J({ ok: true });
    return J({ error: L(['示例空间不支持此操作，点击「退出演示」返回自己的数据', 'Not available in the sample space']) });
  }
  const { W, P } = smp2View();
  if (path === '/api/follows') return J({ wechat_enabled: true, wechat: [...st.followed], keywords: [], authors: [], interval: 5, refreshed_at: m.now, suggest: {},
    items: fol().map((c, i) => ({ source: 'wechat', id: c.chat_id, name: c.name, is_group: !!c.is_group, summary: c.summary || '', last_time: m.now - i * 900, unread: st.seen.includes(c.chat_id) ? 0 : c.unread || 0, hits: [] })) });
  if (path === '/api/follows/remote') return J({ devices: [], items: {} });
  if (path === '/api/wechat-local') return J({ chats: true, enabled: true, favorites: false, key_saved: { dbs: 1 }, fda_missing: false, last_error: null, platform: 'windows', stored: { chats: m.d.chats.length, messages: 32 } });
  if (path === '/api/wechat-local/chats') return J({ chats: m.d.chats.map((c, i) => ({ username: c.chat_id, name: c.name, is_group: c.is_group, last_time: m.now - i * 900, summary: c.summary || '', unread: c.unread || 0 })) });
  if (path === '/api/wechat-local/chat') { const c = m.d.chats.find(x => x.chat_id === q('username')); const ms = (c?.messages || []).map(x => ({ id: x.id, ts: m.msgAt[x.id], time: m.msgAt[x.id], from: x.self ? '' : x.sender, self: !!x.self, text: x.content, system: false, type: '文本' }));
    return J({ messages: ms, count: ms.length, name: c?.name || '', username: q('username'), updating: false }); }
  if (path === '/api/work/convo') { const c = m.d.chats.find(x => x.chat_id === q('chat_id')), w = W.find(x => x.convos.some(v => v.chat_id === c?.chat_id)), its = m.items.filter(i => i.chat_id === c?.chat_id);
    return J({ convo: { chat_id: c?.chat_id, name: c?.name, platform: 'wechat-local', enabled: true, created: m.now - 6 * 86400, since: m.now - 30 * 86400, cursor: m.now, last_run_at: m.now - 300, last_error: null, last_stats: { msgs: (c?.messages || []).length, new: 0, changed: 0, dropped: 0 }, roles: c?.roles || {}, updated: m.now },
      relation: w ? 'participate' : 'watch', projects: w ? [w] : [], items: its, members: [], due: false, running: false, pending: its.filter(i => !FU_DONE.includes(i.status)).length, model_ready: true }); }
  if (path === '/api/work/today') { const on = st.followed.length > 0;
    return J({ at: on ? m.d.at_mentions.filter(a => st.followed.includes(m.chat[a.chat_key].chat_id)).map(a => { const c = m.chat[a.chat_key]; return { chat_id: c.chat_id, name: c.name, list: [{ who: a.who, ts: m.msgAt[a.msg_id], text: a.text, re: !!a.re }] }; }) : [],
      items: on ? m.items : [], projects: on ? W : [] }); }
  if (path === '/api/projects') return J({ projects: P, sessions: [] });
  if (path === '/api/work/projects') return J({ projects: W, loose: [], convos: [], tracked: [...st.followed],
    mine: st.weekly ? [{ id: m.d.weekly_report.output_id, kind: 'mine', status: 'draft', since: st.weekly.since, until: st.weekly.until, created: st.weekly.created, delivered_at: null }] : [] });
  if (path === '/api/work/project') { const w = W.find(x => x.id === +q('id')); return J(w ? { project: w, convos: w.convos.map((c, i) => ({ ...c, name: w._groups[i] })), items: m.items.filter(i => i.project_id === w.id), topics: [], outputs: [] } : { error: 'not found' }); }
  if (path === '/api/work/mine') return J(smp2Mine(+q('since') || 0, +q('until') || 0));
  if (path === '/api/work/output') { const w = st.weekly, r = m.d.weekly_report; return J(w ? { id: r.output_id, kind: 'mine', status: 'draft', project_id: 0, since: w.since, until: w.until, created: w.created, delivered_at: null, delivered_via: null, summary: r.summary, body: r.body, meta: { mine: w.snap } } : { error: 'not found' }); }
  if (path === '/api/mailbot') return J({ awaiting: [], briefs: [], config: {}, on: false });
  if (path === '/api/push') return J({ targets: [], log: [] });
  if (path === '/api/me') return J({ can: false, portrait: null, time: { days: [], hours: [], who: [], topics: [], moments: [] } });
  if (path === '/api/projects/found') return J({ found: [] });
  if (path === '/api/share-links') return J({ items: [] });
  return smpRest(u, opt);
}
// G2 收尾：新用户去关注第一个群（微信没开就先去开）；老用户回首页「今天」或打开自己的周报
async function gpFollowFirst() {
  gpEnd(true); smpOff(false); tab('ov');
  await new Promise(r => setTimeout(r, 600));
  nwSubGo('');
  if (follows?.wechat_enabled) flPick(); else pfGo('weixin');
}
async function gpG2Back(toWeekly) {
  gpEnd(true); smpOff(false);
  if (toWeekly) return wkGo(-1);
  nwSubGo('today');
}
// G3「跨境选品数据桥」的示例空间（规格 G3-跨境选品数据桥演示规格.md，Gemini）：平台页、数据页、Bot、成品页读到的都是这份虚构数据；
// 连接平台、收藏只改内存，导出不写文件，Bot 不调模型
function smp3Build(d) {
  return { d, now: Math.floor(Date.now() / 1000), st: { connected: d.platforms.filter(p => p.installed_initial).map(p => p.id), exported: false, botAsked: false, busy: false, sdkRun: null, botItems: [], piece: false, pieceAt: 0 } };
}
// 已连接的卖家精灵、Keepa 补的是同一批商品的字段（月销估算、价格轨迹），条数按商品表算
const SMP3_DAYS = [0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 3, 0, 4, 3];
function smp3Plats() {
  const m = smp, n = m.d.dataset.items.length;
  return m.d.platforms.map(p => { const on = m.st.connected.includes(p.id);
    return { id: p.id, letter: p.letter, name: p.name, desc: p.desc, host: p.host, installed: on, enabled: true, updates: [], group: 'main', days: on ? SMP3_DAYS : [], counts: { entities: on ? n : 0, resources: 0 },
      parts: p.modules.map(x => ({ id: x.id, name: x.name, desc: x.desc, installed: on, enabled: on, packs: p.packs, plugins: [] })) }; });
}
const smp3Sources = () => { const s = smp.d.dataset; return [{ name: s.source, label: s.source_label, platform: s.platform, entity: s.entity, kind: s.kind, n: s.items.length }]; };
const smp3Num = v => typeof v === 'number' ? v : parseFloat(String(v ?? '').replace(/[$,]/g, ''));
// 同后端的筛选：eq / like / gte / lte；skip = 取某列可选值时不算这一列自己的条件
function smp3Rows(fs, kw, skip, ds = smp.d.dataset, items = ds.items) {
  const w = (kw || '').toLowerCase(), has = (r, c, v) => String(r[c] ?? '').toLowerCase().includes(String(v).toLowerCase());
  return items.filter(r => (!w || ds.columns.some(c => has(r, c, w))) && fs.every(f => f.field === skip
    || (f.op === 'eq' ? String(r[f.field]) === String(f.value) : f.op === 'like' ? has(r, f.field, f.value) : f.op === 'gte' ? smp3Num(r[f.field]) >= +f.value : f.op === 'lte' ? smp3Num(r[f.field]) <= +f.value : true)));
}
const smp3Pi = () => ({ namespace: 'sample', epoch: 1, revision: 0, config: { nativeModel: { provider: 'demo', id: L(['示例模型', 'Sample model']) } }, list: smp.st.sdkRun ? [smp.st.sdkRun] : [], approvals: smp.st.approvals || [] });
function smp3On() {
  market = null; plugins = null; pluginStore = null; CATALOG = [];
  smp.prSrc = prWant ?? ($('src').value || '*');
  pfCur = 'amazon'; PLATS = null; prFilters = []; prSort = null; prFav = false; prWant = smp.d.dataset.source; pagePr = 1; prSel.clear(); $('prKw').value = ''; $('thPop')?.remove();
  bc = null; bcBusy = false; bcOlder = false;
  renderSideSrc(smp3Sources());
  loadPlatforms().then(() => view === 'mk' && renderMarket());
}
function smp3Off(was) {
  plugins = null; pluginStore = null; CATALOG = [];
  pfCur = null; market = null; PLATS = null; prFilters = []; prSort = null; prWant = was.prSrc; pagePr = 1; prSel.clear(); $('prKw').value = ''; $('thPop')?.remove(); put($('src'), '');
  bc = null; bcBusy = false; sdkData = null; bots = null; tk = null; mb = null; bcLlm = null; bcMore = null; bcExt = null;
  sideAt = 0; fetch('/api/products?size=1').then(r => r.json()).then(r => r.sources && renderSideSrc(r.sources)).catch(() => {});
  loadPlatforms().then(() => view === 'mk' && renderMarket());
}
async function smp3Fetch(u, opt) {
  const m = smp, st = m.st, ds = m.d.dataset, pcD = m.d.piece, url = new URL(u, location.origin), path = url.pathname, q = k => url.searchParams.get(k), method = opt?.method || 'GET';
  const J = v => new Response(JSON.stringify(v), { status: 200, headers: { 'content-type': 'application/json' } });
  if (method !== 'GET') {
    let b = {}; try { b = JSON.parse(opt.body || '{}'); } catch { }
    if (path === '/api/settings') return smpFetch0(u, opt);
    if (path === '/api/platforms/install') { if (!st.connected.includes(b.id)) st.connected.push(b.id); return J({ ok: true, id: b.id }); }
    if (['/api/platforms/part', '/api/platforms/toggle', '/api/platforms/uninstall', '/api/open-url', '/api/open'].includes(path)) return J({ ok: true });
    if (path === '/api/export') { st.exported = true; return J({ file: 'sample-amazon-selection.csv', rows: ds.items.length }); }   // 同真实导出：导整个来源，不受筛选影响
    if (path === '/api/entity/tag') { const r = ds.items.find(x => x.__id === b.id); if (r) r.__tags = method === 'DELETE' ? r.__tags.filter(t => t.tag !== b.tag) : [...r.__tags, { tag: b.tag }]; return J({ ok: true }); }
    if (path === '/api/bot/chat') { await smpBotTurn(m); return J({ ok: true }); }
    if (path === '/api/bot/cancel') { st.busy = false; return J({ ok: true }); }
    return J({ error: L(['示例空间不支持此操作，点击「退出演示」返回自己的数据', 'Not available in the sample space']) });
  }
  if (path === '/api/platforms') return J({ platforms: smp3Plats() });
  if (path === '/api/market') return J({ installed: [], available: [] });
  if (path === '/api/plugins') return J({ installed: [], bundled: [] });
  if (path === '/api/plugins/store') return J({ items: [] });
  if (path === '/api/wechat-local') return J({ enabled: false, installed: false });
  if (path === '/api/products') {
    const sort = q('sort'), desc = q('desc') === '1', size = +q('size') || PAGE, page = +q('page') || 1, tag = q('tag');
    let list = smp3Rows(JSON.parse(q('filters') || '[]'), q('keyword'));
    if (tag) list = list.filter(r => r.__tags.some(t => t.tag === tag));
    if (sort) list = [...list].sort((a, b) => { const x = smp3Num(a[sort]), y = smp3Num(b[sort]), c = Number.isFinite(x) && Number.isFinite(y) ? x - y : String(a[sort] ?? '').localeCompare(String(b[sort] ?? ''), 'zh'); return desc ? -c : c; });
    return J({ list: list.slice((page - 1) * size, page * size), total: list.length, kind: ds.kind, source: ds.source, sources: smp3Sources(), columns: ds.columns, labels: ds.labels, types: ds.types, thread: ds.thread, downloadable: ds.downloadable });
  }
  if (path === '/api/products/values') {
    const f = q('field'), w = (q('q') || '').toLowerCase(), n = new Map();
    for (const r of smp3Rows(JSON.parse(q('filters') || '[]'), '', f)) if (r[f] != null && r[f] !== '') n.set(r[f], (n.get(r[f]) || 0) + 1);
    return J({ values: [...n].filter(([v]) => String(v).toLowerCase().includes(w)).map(([value, k]) => ({ value, n: k })).sort((a, b) => b.n - a.n) });
  }
  return smpBotPc(u, opt) || smpRest(u, opt);
}
// Bot 页与成品页（G3、G4 共用）：只呈现这一轮示例对话和它生成的那篇成品；返回 null = 不归这里管
function smpBotPc(u, opt) {
  const m = smp, st = m.st, pcD = m.d.piece, path = new URL(u, location.origin).pathname, J = v => new Response(JSON.stringify(v), { status: 200, headers: { 'content-type': 'application/json' } });
  if (path === '/api/bot/chat') return J({ busy: !!st.busy, since: 0, since_at: 0, items: st.botItems });
  if (path === '/api/bot/pi') return J(smp3Pi());
  if (path === '/api/llm') return J({ configured: true, managed: L(['示例模型（演示）', 'Sample model (demo)']), provider: 'demo', model: 'demo', presets: [] });
  if (path === '/api/llm/more') return J({ bot: 'demo', items: [{ id: 'demo', model: L(['示例模型', 'Sample model']), available: true, reasoning_levels: [] }] });
  if (path === '/api/insights') return J({ jobs: [] });
  if (path === '/api/mailbot') return J({ awaiting: [], briefs: [], config: {}, on: false });
  if (path === '/api/tasks') return J({ items: [], total: 0 });
  if (path === '/api/tasks/modes') return J({ modes: [], slots: [] });
  if (path === '/api/subs' || path === '/api/bot/skills') return J({ items: [] });
  if (path === '/api/mcp-servers') return J({ items: [] });
  const base = { id: pcD.id, kind: pcD.kind, status: pcD.status, title: pcD.title, created: st.pieceAt, updated: st.pieceAt, media: [], project_id: null, published_at: null, source: null, url: null, work: null };
  if (path === '/api/pieces') return smpFetch0(u, opt).then(async r => { if (!r.ok) return r; const v = await r.json(); v.items = st.piece ? [{ ...base, chars: pcD.body.length, excerpt: pcD.summary, refs: pcD.refs.length }] : []; return J(v); });
  if (path === '/api/pieces/one') return J({ ...base, body: pcD.body, refs: pcD.refs.map(r => ({ ref: 'sample:amazon/listing/' + r.label.split(' ')[0], ...r })), versions: [{ by: 'Bot', chars: pcD.body.length, created: st.pieceAt, title: pcD.title, version: 1 }] });
  if (path === '/api/pieces/export') return J({ text: `<div class="bc-a smp-doc">${bcMd(pcD.body.replace(/^> /gm, ''))}</div>` });
  if (path === '/api/share-links') return J({ items: [] });
  return null;
}
// Bot 这一轮（G3、G4 共用）：先一条条查本机数据（同真实的工具进度行），再一段段写出回复，最后挂上成品卡
async function smpBotTurn(m) {
  const st = m.st, c = m.d.bot_conversation, alive = () => smp === m, at = () => Math.floor(Date.now() / 1000);
  if (st.botAsked) return;
  st.botAsked = true; st.busy = true;
  const run = st.sdkRun = { run_id: 'smp-' + m.g, active: true, task_id: 0, events: [] };
  const sync = () => { if (!alive()) return; sdkData = smp3Pi(); bcLiveSync(); };
  sync();
  for (const s of c.tool_steps) {
    run.events.push({ type: 'tool_start', name: s.name, args: s.args }); sync();
    await gpW(s.duration_ms); if (!alive()) return;
    run.events.push({ type: 'tool', name: s.name, args: s.args, ok: true }); sync();
  }
  const a = { id: c.produced_piece.id + 101, role: 'assistant', at: at(), msg: { role: 'assistant', content: '', tool_calls: c.tool_calls } };
  st.botItems = [{ id: c.produced_piece.id + 100, role: 'user', at: a.at, msg: { role: 'user', content: c.user_prompt } }, a];
  for (let i = 0; i < c.assistant_reply.length; i += 42) {
    if (!alive()) return;
    a.msg.content = c.assistant_reply.slice(0, i + 42); bc = { ...(bc || {}), items: st.botItems };
    if (view === 'bot') renderBots();
    await gpW(55);
  }
  a.msg.content = c.assistant_reply; a.msg.pieces = [c.produced_piece];
  st.piece = true; st.pieceAt = at(); st.sdkRun = null; sync(); st.busy = false;
}
// 收尾去连平台（G3、G4 共用）：采集工具没就绪先去装；有没连的就打开第一个并指向「连接」，都连了就回列表
async function gpPfConnect(capOk, prefs, tx) {
  gpEnd(true); smpOff(false);
  if (!capOk) { tab('sc'); scGo('scCap',false,'downloads'); await gpW(350); return spot('#btnInstall', L(tx.cap[0]), L(tx.cap[1])); }
  await loadPlatforms();
  const ps = PLATS?.platforms || [], target = prefs.map(id => ps.find(p => p.id === id && !p.installed)).find(Boolean) || ps.find(p => !p.installed);
  if (!target) { srcOpen(); await gpW(350); return spot('#mkBody', L(tx.all[0]), L(tx.all[1])); }
  pfGo(target.id); await gpW(400);
  if (gpG3Btn()) spot('#mkDetR button[onclick^="pfInstall"]', L(tx.one[0]), L(tx.one[1]));
  else spot('#mkBody', L(tx.card[0]), L(tx.card[1]));
}
const gpExtOk = () => { const ago = state?.ext?.config_ago; return ago !== null && ago !== undefined && ago < EXT_ALIVE; };
// G3：新用户去连自己的选品平台（扩展没在线先去装扩展）；老用户回数据页或 Bot
const gpG3Connect = () => gpPfConnect(gpExtOk(), ['amazon', 'sellersprite', 'keepa'], {
  cap: [['先安装浏览器扩展', 'Install the browser extension first'], ['安装后浏览亚马逊、卖家精灵等网页即可自动采集商品数据。', 'Then browsing Amazon, SellerSprite and similar sites collects product data automatically.']],
  all: [['选品平台已连接', 'Selection platforms connected'], ['现在打开对应网站浏览商品列表，数据将自动出现在「刚记下」。', 'Browse product lists on those sites and the data appears in Captured.']],
  one: [['连接选品平台', 'Connect a selection platform'], ['点击「连接」，浏览器访问对应网站时即可自动采集商品数据。', 'Click Connect; visiting the site in your browser then collects product data.']],
  card: [['确认平台采集状态', 'Check the platform'], ['启用对应采集模块后，浏览网页即可自动记录商品数据。', 'Turn on its modules and browsing records product data.']] });
function gpG3Back(toBot) { gpEnd(true); smpOff(false); if (toBot) btTab = 'chat'; tab(toBot ? 'bot' : 'pr'); }
// G4「看直播与存内容 → 出成品」的示例空间（规格 G4-看直播与存内容沉淀知识出成品演示规格.md，Gemini）：数据页的直播与文章、详情弹窗、
// 知识首页 / 主题 / 方案原话 / 知识问答、Bot、成品页读到的都是这份虚构数据；知识提问与 Bot 不调模型
function smp4Build(d) {
  return { d, now: Math.floor(Date.now() / 1000), st: { knAsked: false, botAsked: false, busy: false, sdkRun: null, botItems: [], piece: false, pieceAt: 0 } };
}
function smp4On() {
  smp.prSrc = prWant ?? ($('src').value || '*'); smp.prView = prView; prView = 'list';   // 只改这一次，不写进偏好；退出放回
  prFilters = []; prSort = null; prFav = false; prWant = smp.d.dataset.default_source; pagePr = 1; prSel.clear(); $('prKw').value = ''; $('thPop')?.remove();
  kb = null; kbPg = null; kbSel = null; kbSumOpen = false; kbF = 'current'; kbQ = ''; kn.d = null; kn.ans = null; kn.q = ''; kn.v = 'home'; rdCl.clear(); thKbOn = null; tpData = null;
  bc = null; bcBusy = false; bcOlder = false; lvFiles = { id: '', at: 0, v: null }; lvSum = { id: '', text: null, busy: false };
  renderSideSrc(smp.d.sources);
}
function smp4Off(was) {
  prView = was.prView;
  prFilters = []; prSort = null; prWant = was.prSrc; pagePr = 1; prSel.clear(); $('prKw').value = ''; $('thPop')?.remove(); put($('src'), '');
  kb = null; kbPg = null; kbSel = null; kbSumOpen = false; kn.d = null; kn.ans = null; kn.q = ''; kn.v = 'home'; rdCl.clear(); rdStack = []; th = null; thKbOn = null; tpData = null;
  lvFiles = { id: '', at: 0, v: null }; lvSum = { id: '', text: null, busy: false };
  bc = null; bcBusy = false; sdkData = null; bots = null; tk = null; mb = null; bcLlm = null; bcMore = null; bcExt = null;
  sideAt = 0; fetch('/api/products?size=1').then(r => r.json()).then(r => r.sources && renderSideSrc(r.sources)).catch(() => {});
}
async function smp4Fetch(u, opt) {
  const m = smp, st = m.st, d = m.d, ds = d.dataset, tps = d.knowledge.topics, url = new URL(u, location.origin), path = url.pathname, q = k => url.searchParams.get(k), method = opt?.method || 'GET';
  const J = v => new Response(JSON.stringify(v), { status: 200, headers: { 'content-type': 'application/json' } }), day = 86400, at = off => m.now + (off || 0) * day;
  const rows = () => ds.items.map(r => ({ ...r, publish_time: at(r.day_offset) }));
  const claim = c => ({ ...c, valid_from: m.now - 3 * day, last_support_at: m.now - day, updated: m.now - 3600, evidence: c.evidence.map(e => ({ ...e, time: m.now - day })) });
  if (method !== 'GET') {
    let b = {}; try { b = JSON.parse(opt.body || '{}'); } catch { }
    if (path === '/api/settings') return smpFetch0(u, opt);
    if (path === '/api/know/ask') { st.knAsked = true; return J(d.knowledge_ask.response); }
    if (path === '/api/entity/tag') { const r = ds.items.find(x => x.__id === b.id); if (r) r.__tags = method === 'DELETE' ? r.__tags.filter(t => t.tag !== b.tag) : [...r.__tags, { tag: b.tag }]; return J({ ok: true }); }
    if (['/api/kb/link', '/api/follows/author', '/api/kb/compile', '/api/kb/verdict', '/api/kb/topics', '/api/kb/export', '/api/open', '/api/open-url'].includes(path)) return J({ ok: true });
    if (path === '/api/bot/chat') { await smpBotTurn(m); return J({ ok: true }); }
    if (path === '/api/bot/cancel') { st.busy = false; return J({ ok: true }); }
    return J({ error: L(['示例空间不支持此操作，点击「退出演示」返回自己的数据', 'Not available in the sample space']) });
  }
  if (path === '/api/products') {
    const src = q('source') || ds.default_source, sort = q('sort'), desc = q('desc') === '1', size = +q('size') || PAGE, page = +q('page') || 1, tag = q('tag');
    let list = smp3Rows(JSON.parse(q('filters') || '[]'), q('keyword'), null, ds, rows().filter(r => r.source === src));
    if (tag) list = list.filter(r => r.__tags.some(t => t.tag === tag));
    if (sort) list = [...list].sort((a, b) => { const x = smp3Num(a[sort]), y = smp3Num(b[sort]), c = Number.isFinite(x) && Number.isFinite(y) ? x - y : String(a[sort] ?? '').localeCompare(String(b[sort] ?? ''), 'zh'); return desc ? -c : c; });
    return J({ list: list.slice((page - 1) * size, page * size), total: list.length, kind: 'record', source: src, sources: d.sources, columns: ds.columns, labels: ds.labels, types: ds.types, thread: true, downloadable: false });
  }
  if (path === '/api/products/values') {
    const f = q('field'), w = (q('q') || '').toLowerCase(), n = new Map(), src = q('source') || ds.default_source;
    for (const r of smp3Rows(JSON.parse(q('filters') || '[]'), '', f, ds, rows().filter(r => r.source === src))) if (r[f] != null && r[f] !== '') n.set(r[f], (n.get(r[f]) || 0) + 1);
    return J({ values: [...n].filter(([v]) => String(v).toLowerCase().includes(w)).map(([value, k]) => ({ value, n: k })).sort((a, b) => b.n - a.n) });
  }
  const key = `${q('platform')}/${q('kind')}/${q('id')}`;
  if (path === '/api/thread') { const t = d.threads[key], r = ds.items.find(x => `${x.__platform}/${x.__kind}/${x.__id}` === key);
    if (!t) return J({ error: L(['示例中无该记录', 'Not in the sample']) });
    const { summary, ...x } = JSON.parse(JSON.stringify(t)); x.item.publish_time = at(r?.day_offset); x.tags = r?.__tags || x.tags;
    for (const ch of x.children) ch.orphans ||= [];   // 同后端：每组子内容都带 orphans
    return J(x); }
  if (path === '/api/live/files') return J({ audio: 0, video: [], recording: false, processing: false });
  if (path === '/api/live/summary') return J({ text: d.threads[`weixin/live/${q('id')}`]?.summary || '' });
  if (path === '/api/parts') return J({ recipes: [], items: [], shots: [] });
  if (path === '/api/kb/links') return J(tps.filter(t => t.items.some(i => `${i.platform}/${i.kind}/${i.id}` === key)).map(t => ({ id: t.id, name: t.name })));
  if (path === '/api/know') return J({ abilities: d.knowledge.abilities, topics: tps.map(t => ({ id: t.id, name: t.name, n: t.n, last: m.now - day })), assess_open: 0, cases: 0, dups: [], assessing: null, update: { running: false, stale: false, last_ok: m.now - 3600 } });
  if (path === '/api/know/records') return J([]);
  if (path === '/api/kb') return J({ running: false, run: { status: 'done', stage: 'compile', created: m.now - 3600, finished: m.now - 3600, linked: new Set(tps.flatMap(t => t.items.map(i => i.id))).size, claims_new: tps.reduce((k, t) => k + t.claims.length, 0), claims_changed: 1, dropped: 0 }, topics: tps.map(t => ({ id: t.id, name: t.name, current: t.current, fresh: t.fresh })) });
  if (path === '/api/kb/topic') { const t = tps.find(x => x.id === +q('id')); if (!t) return J({ error: 'not found' });
    return J({ topic: { id: t.id, name: t.name, need: t.need, summary: t.summary, summary_at: m.now - 3600 }, claims: t.claims.map(claim), items: t.items.map(i => ({ ...i, time: at(i.day_offset) })), items_total: t.items.length }); }
  if (path === '/api/kb/claims') { const ids = (q('ids') || '').split(',').map(Number); return J({ claims: tps.flatMap(t => t.claims).filter(c => ids.includes(c.id)).map(claim) }); }
  if (path === '/api/objects') return J({ related: [] });
  if (path === '/api/shares') return J({ items: [], groups: [] });
  if (path === '/api/qa') return J({ items: [], running: false });
  if (path === '/api/things') return J([]);
  return smpBotPc(u, opt) || smpRest(u, opt);
}
// P1「Bot 数据提问与就地批准」（规格 P1-Bot数据提问与就地批准演示规格.md v1.2，Gemini）：只在 Bot 页。同真实默认（AI 权限「Bot 执行工具」= 直接执行）：
// search、get_thread、schedule 直接跑；技能脚本 run_skill_script 不看这项设置、始终停下，输入框上方出批准卡（pi_script）；批准后跑完、回复写出来。读写全在内存
function smpP1Build(d) {
  const now = Math.floor(Date.now() / 1000), at = o => o == null ? null : now + o;
  const tasks = d.tasks.initial.map(t => ({ ...t, created: at(t.created_offset_sec), started: at(t.started_offset_sec), ended: at(t.ended_offset_sec) }));
  return { d, now, st: { busy: false, asked: false, approved: false, approvals: [], sdkRun: null, botItems: [], tasks, sub: null, resolve: null } };
}
const smpP1Sg = () => { Object.assign(sg, { list: [], picked: null }); };
function smpP1On() {
  document.body.classList.add('smp-p1');
  bc = null; bcBusy = false; bcOlder = false; bots = null; tk = null; mb = null; sk = null; skCur = ''; skCat = ''; skSrc = null; btCur = null; btBad = false; sdkData = smp3Pi();
  smpP1Sg(); bcEngineRefresh();
}
function smpP1Off(was) {
  document.body.classList.remove('smp-p1');
  was.st.resolve?.(false);
  bc = null; bcBusy = false; bcOlder = false; bots = null; tk = null; mb = null; sk = null; skCur = ''; skCat = ''; skSrc = null; btCur = null; btBad = false;
  sdkData = null; bcLlm = null; bcMore = null; bcExt = null;
  smpP1Sg(); bcEngineRefresh(); sdkPoll();
}
// 进度行的参数文字：同 Pi 适配层 brief（src-tauri/pi-runtime/adapter.mjs）：第一个非空字符串，没有就整段 JSON，截 120 字
const smpBrief = v => (v == null ? '' : typeof v === 'string' ? v : (typeof v === 'object' && Object.values(v).find(x => typeof x === 'string' && x.trim())) || JSON.stringify(v)).slice(0, 120);
console.assert(smpBrief({ q: '冷泡茶' }) === '冷泡茶' && smpBrief({ ids: [1] }) === '{"ids":[1]}', 'smpBrief');
async function smpP1Turn(m) {
  const st = m.st, c = m.d.bot_conversation, ap = c.approval_step, alive = () => smp === m, at = () => Math.floor(Date.now() / 1000);
  if (st.asked) return;
  st.asked = true; st.busy = true;
  const run = st.sdkRun = { run_id: 'smp-p1', active: true, task_id: 0, events: [] };
  const sync = () => { if (!alive()) return; sdkData = smp3Pi(); bcLiveSync(); };
  sync();
  for (const t of c.tool_steps_before_approval) {
    const a = smpBrief(t.args);
    run.events.push({ type: 'tool_start', name: t.name, args: a }); sync();
    await gpW(t.duration_ms); if (!alive()) return;
    run.events.push({ type: 'tool', name: t.name, args: a, ok: true });
    if (t.name === 'nuttle__schedule') st.sub = { ...m.d.sub_on_schedule, source: { type: 'clock' }, last_run: null, last: null, created: at() };   // 同真实：进定时任务
    sync();
  }
  const a = smpBrief(ap.args);
  run.events.push({ type: 'tool_start', name: ap.name, args: a });
  st.approvals = [{ id: ap.approval_id, action: ap.action, state: 'pending', payload: { namespace: 'sample', epoch: 1, task_id: 0, run_id: run.run_id, skill: ap.skill, script: ap.script, inputs: [], args: ap.script_args, expires: at() + ap.expires_in_sec, call_id: ap.call_id } }];   // 载荷同 execution.rs 的 pi_script
  st.busy = false; sync();   // 停下等你批准：演示台可以接着往下走
  const ok = await new Promise(r => { st.resolve = r; }); st.resolve = null;
  if (!alive()) return;
  st.busy = true; await gpW(ap.after_approve_delay_ms || 450); if (!alive()) return;
  run.events.push({ type: 'tool', name: ap.name, args: a, ok, sum: ok ? '' : L(['用户拒绝执行', 'Rejected by you']) });
  if (ok) st.approved = true;
  sync();
  const reply = ok ? c.assistant_reply : c.rejected_reply;
  const x = { id: ap.approval_id + 2, role: 'assistant', at: at(), msg: { role: 'assistant', content: '', tool_calls: c.tool_calls }, ...(ok ? { sugg: c.assistant_sugg } : {}) };
  st.botItems = [{ id: ap.approval_id + 1, role: 'user', at: x.at, msg: { role: 'user', content: c.user_prompt } }, x];
  for (let i = 0; i < reply.length; i += 42) {
    if (!alive()) return;
    x.msg.content = reply.slice(0, i + 42); bc = { ...(bc || {}), items: st.botItems };
    if (view === 'bot') renderBots();
    await gpW(55);
  }
  x.msg.content = reply; st.sdkRun = null; sync(); st.busy = false;
}
async function smpP1Fetch(u, opt) {
  const m = smp, st = m.st, d = m.d, url = new URL(u, location.origin), path = url.pathname, q = k => url.searchParams.get(k), method = opt?.method || 'GET';
  const J = v => new Response(JSON.stringify(v), { status: 200, headers: { 'content-type': 'application/json' } }), at = o => o == null ? undefined : m.now + o;
  if (method !== 'GET') {
    let b = {}; try { b = JSON.parse(opt.body || '{}'); } catch { }
    if (path === '/api/settings') return smpFetch0(u, opt);
    if (path === '/api/bot/chat') { await smpP1Turn(m); return J({ ok: true }); }
    if (path === '/api/approvals/decide') { const a = st.approvals.find(x => x.id === b.id); st.approvals = []; st.resolve?.(!!b.approve); return J({ ok: true, approval: { id: b.id, action: a?.action || 'pi_script', state: b.approve ? 'approved' : 'rejected', note: '' } }); }
    if (path === '/api/approvals/policy') return J({ ok: true });   // 「全部放行」：示例里不改你真实的 AI 权限
    if (path === '/api/bot/cancel') { st.resolve?.(false); st.busy = false; return J({ ok: true }); }
    return J({ error: L(['示例空间不支持此操作，点击「退出演示」返回自己的数据', 'Not available in the sample space']) });
  }
  if (path === '/api/bot/chat') return J({ busy: !!st.sdkRun, since: 0, since_at: m.now - 60, items: st.botItems });
  if (path === '/api/bot/pi') return J(smp3Pi());
  if (path === '/api/bot/engine') return J({ installed: true, engine: 'pi', installation: { state: 'ready' }, components: [] });
  if (path === '/api/llm') return J(d.model_mock.llm);
  if (path === '/api/llm/more') return J(d.model_mock.llm_more);
  if (path === '/api/insights') return J({ jobs: [] });
  if (path === '/api/mailbot') return J({ awaiting: [], briefs: [], config: {}, on: false });
  if (path === '/api/mcp-servers') return J({ items: [] });
  if (path === '/api/tasks/modes') return J({ modes: [], slots: [] });
  if (path === '/api/tasks') { const o = +q('offset') || 0, n = +q('limit') || 200; return J({ items: st.tasks.slice(o, o + n), total: st.tasks.length }); }
  if (path === '/api/subs') return J({ items: st.sub ? [st.sub] : [] });   // schedule 同真实：进定时任务（任务抽屉「怎么跑」），到点才出任务记录
  if (path === '/api/bot/skills') return J({ items: d.skills.map(({ upd_offset_sec, used, src, ...x }) => ({ ...x, upd: at(upd_offset_sec), used: used && { n: used.n, at: at(used.at_offset_sec) }, src: src && { ...src, pushed: at(src.pushed_offset_sec) } })) });
  if (path === '/api/bot/skills/source') { const k = d.skills.find(x => x.id === q('id')) || {}; return J({ id: k.id, name: k.name, path: 'SKILL.md', files: ['SKILL.md'], text: k.text || '' }); }
  if (path === '/api/thread') {
    const t = d.threads[`${q('platform')}/${q('kind')}/${q('id')}`]; if (!t) return J({ error: L(['示例中无该记录', 'Not in the sample']) });
    const { day_offset, ...x } = JSON.parse(JSON.stringify(t)), ct = c => { c.create_time = at(c.time_offset_sec); delete c.time_offset_sec; (c.replies || []).forEach(ct); };
    x.item.publish_time = m.now + (day_offset || 0) * 86400;
    for (const ch of x.children) { ch.orphans ||= []; ch.items.forEach(ct); }
    return J(x);
  }
  if (path === '/api/kb/links') return J([]);
  if (path === '/api/parts') return J({ recipes: [], items: [], shots: [] });
  if (path === '/api/objects') return J({ related: [] });
  return smpRest(u, opt);
}
// P1 收尾：接模型 / 去真实 Bot 提问 / 回到我的 Bot / 新对话
async function gpP1Go(k) {
  gpEnd(true); smpOff(false); btTab = 'chat'; tab('bot');
  if (k === 'llm') return setTimeout(llmOpen, 200);
  if (k === 'new') { await gpW(300); await bcNew(); }
  if (k === 'ask' || k === 'new') { for (let i = 0; i < 20 && !$('bcIn'); i++) await gpW(100); $('bcIn')?.focus(); }
}
const gpP1LastReply = () => [...document.querySelectorAll('#bcFeed .bt-bm .bc-a:not(#bcLive)')].pop() || null;
const gpP1ReplyTop = () => gpP1LastReply()?.closest('.bt-bm') || null;
const gpBcSteps = () => [...document.querySelectorAll('#bcFeed [data-pane^=steps]')].pop() || null;
const gpP1ApproveOnce = () => document.querySelector('#bcAp .bc-apr .bc-apb button[onclick*=",true,this)"]');
const gpP1FirstCite = () => document.querySelector('#bcFeed .bc-a a[onclick*="openThread"]');   // 回复里的 nuttle: 链接渲染成 onclick=openThread，没有 href
const gpP1SkillRow = () => document.querySelector('#btPane [data-skill-id="custom:coldbrew-pricing"]');
const gpP1TaskList = () => btTab === 'tasks' && !!document.querySelector('#btRuns .lk-ln');
// P5「设置页：双向接通外部 MCP 与本机 Claude Code / Codex」（规格 P5-设置页双向MCP演示规格.md v1.1，Gemini）：只在设置页 AI 分组。
// 加外部服务、写进 Claude Code、AI 读取记录、AI 权限全在内存：不写库、不写系统凭据、不起 claude 进程、不动剪贴板。AI 以外的分组演示期间不显示
function smpP5Build(d) {
  return { d, now: Math.floor(Date.now() / 1000), st: { busy: false, extItems: [], claudeAdded: false, mcpCalls: [] } };
}
function smpP5On() {
  const m = smp;
  m.grp = document.querySelector('.sc-main>.sc-grp.cur')?.id || 'scAcct'; m.plat = plat; m.market = market;
  document.body.classList.add('smp-p5');
  ext = null; extCur = ''; polOk = null; market = null; rl = null; llmCfg = null; imgCfg = null; genCfg = null;
  if (state) state = { ...state, mcp_calls: [] };
  drDirtySet.delete('drExt'); setPlat('claude-code'); scGo('scLook'); renderAgent();
}
function smpP5Off(was) {
  document.body.classList.remove('smp-p5');
  drDirtySet.delete('drExt'); extForm(false); ['extName', 'extUrl', 'extTok'].forEach(k => $(k).value = '');
  document.querySelectorAll('#drMcp details.dr-fold').forEach(x => x.open = false);
  setPlat(was.plat || 'claude-code'); scGo(was.grp || 'scAi');
  ext = null; extCur = ''; polOk = null; market = was.market; rl = null; llmCfg = null; imgCfg = null; genCfg = null;
  poll(); extLoad(); loadPolicy(); loadLlm(); rlLoad(); imgLoad(); genLoad();
}
async function smpP5Fetch(u, opt) {
  const m = smp, st = m.st, d = m.d, ai = d.ai_settings_mock, url = new URL(u, location.origin), path = url.pathname, method = opt?.method || 'GET';
  const J = v => new Response(JSON.stringify(v), { status: 200, headers: { 'content-type': 'application/json' } }), now = () => Math.floor(Date.now() / 1000);
  if (method !== 'GET') {
    let b = {}; try { b = JSON.parse(opt.body || '{}'); } catch { }
    if (path === '/api/settings' || path === '/api/usage') return path === '/api/usage' ? J({ ok: true }) : smpFetch0(u, opt);
    if (path === '/api/mcp-servers') {
      if (b.remove) { st.extItems = st.extItems.filter(x => x.id !== b.id); return J({ ok: true }); }
      if (!/^https:\/\/|^http:\/\/(127\.0\.0\.1|localhost)[:/]/.test(b.url || '')) return new Response(JSON.stringify({ error: '地址要以 https:// 开头' }), { status: 400, headers: { 'content-type': 'application/json' } });   // 同 mcp_client.rs
      await gpW(400); if (smp !== m) return J({ ok: true });
      const x = { ...JSON.parse(JSON.stringify(d.external_service_connected)), name: b.name || d.external_service_connected.name, url: b.url, has_token: !!(b.token || '').trim(), last: { at: now(), ok: true } };
      st.extItems = [x]; return J({ id: x.id, tools: x.tools.length, error: null, need_auth: false });
    }
    if (path === '/api/mcp-servers/refresh') { for (const x of st.extItems) x.last = { at: now(), ok: true }; return J({ tools: st.extItems[0]?.tools.length || 0 }); }
    if (path === '/api/mcp-servers/collect') { const x = st.extItems.find(i => i.id === b.id); if (x) { x.collect ||= {}; if (b.every) x.collect[b.tool] = { every: b.every }; else delete x.collect[b.tool]; } return J({ items: st.extItems }); }
    if (path === '/api/mcp/claude-code') {
      await gpW(350); if (smp !== m) return J({ ok: true });
      st.claudeAdded = true;   // 演示里接上之后 AI 读本机的记录（真实的来自 mcp_calls 表）
      st.mcpCalls = d.mcp_calls_after_connect.map(({ ts_offset_sec, ...c }) => ({ ...c, ts: now() + ts_offset_sec }));
      if (state) state = { ...state, mcp_calls: st.mcpCalls }; renderAgent();
      return J({ ok: true, already: false });
    }
    if (path === '/api/open-url') return J({ ok: true });
    return J({ error: L(['示例空间不支持此操作，点击「退出演示」返回自己的设置', 'Not available in the sample space']) });
  }
  if (path === '/api/state') { const r = await smpFetch0(u, opt); if (!r.ok) return r; const v = await r.json(); return J({ ...v, mcp_calls: st.mcpCalls }); }
  if (path === '/api/mcp-servers') return J({ items: st.extItems });
  if (path === '/api/approvals/policy') return J(ai.policy);
  if (path === '/api/llm') { const { managed, ...x } = ai.llm; return J(x); }   // 不带 managed：带了设置行会写成「企业配置」
  if (path === '/api/llm/more') return J(ai.llm_more);
  if (path === '/api/ai-usage') return J(ai.ai_usage);
  if (path === '/api/relay') return J(ai.relay);
  if (path === '/api/market') return J({ installed: [], available: [], skills: [] });
  if (path === '/api/imggen/config' || path === '/api/gen/config') return J({});
  return smpRest(u, opt);
}
// P5 收尾：配置囤囤鼠 MCP / 添加外部服务 / 回到 AI 设置
async function gpP5Go(k) {
  gpEnd(true); smpOff(false); tab('sc'); scGo('scAi');
  if (k === 'mcp') setTimeout(() => drOpen('drMcp'), 250);
  if (k === 'ext') setTimeout(extOpen, 250);
}
const gpP5FillExt = () => { const f = smp?.d?.external_service_form; if (!f || $('extForm').hidden) return; gpType('extName', f.name); gpType('extUrl', f.url); gpType('extTok', f.token); };
const gpP5LogFold = () => document.querySelector('#drMcp details.dr-fold:last-of-type');
// P3「客户需求评估与转项目」（规格 P3-知识页需求评估与转项目演示规格.md，Gemini）：知识页左半边 → 贴客户需求 → 评估详情 → 转成项目 → 看板。
// 真实评估要调你配的模型、在后台跑 1–2 分钟（know.rs ask）；演示里不调模型，评估结果、转出的项目、需求、待办、案例都只在内存
function smpP3Build(d) {
  return { d, now: Math.floor(Date.now() / 1000), st: { busy: false, assessing: null, assessed: false, assessedAt: 0, converted: false, convertedAt: 0, pid: d.converted_project_id, cid: d.converted_case_id, name: '', items: [] } };
}
function smpP3On() {
  kn.v = 'home'; kn.d = null; kn.ans = null; kn.q = ''; kn.sub = null; clearTimeout(kn.t);
  kb = null; kbSel = null; kbPg = null; kbKeep = ''; wkKbT = null; wkCur = null; pj = null; wkPjs = null; tm = null;
}
function smpP3Off(was) {
  clearTimeout(kn.t); drDirtySet.delete('dlgKnCv');
  kn.v = 'home'; kn.d = null; kn.ans = null; kn.q = ''; kn.sub = null;
  kb = null; kbSel = null; kbPg = null; kbKeep = ''; wkKbT = null; wkCur = null; pj = null; wkPjs = null; tm = null;
  knView('home');
}
// 新项目看板：按勾的功能点建「未开始」需求，要问客户的合成一条待办（同 know.rs convert）
function smpP3Board() {
  const m = smp, st = m.st, a = m.d.new_assessment.a, t = st.convertedAt, n = k => st.items.filter(i => i.kind === 'need' && i.status === k).length;
  const W = { id: st.pid, name: st.name, goal: a.conclusion, status: 'active', created: t, updated: t, done_at: null, sample: true,
    progress: { need: st.items.filter(i => i.kind === 'need').length, raised: n('raised'), doing: 0, delivered: 0, accepted: 0, blocked: 0, mine: st.items.filter(i => i.kind === 'todo').length }, convos: [], topics: [] };
  return { W, P: { ...W, blocks: [], groups: [], due_today: 0, pieces: 1, dirs: [], recent: [], sessions: { last: null, live: 0, n: 0, wait: 0 } } };
}
async function smpP3Fetch(u, opt) {
  const m = smp, st = m.st, d = m.d, url = new URL(u, location.origin), path = url.pathname, q = k => url.searchParams.get(k), method = opt?.method || 'GET';
  const J = v => new Response(JSON.stringify(v), { status: 200, headers: { 'content-type': 'application/json' } }), day = 86400, kh = d.knowledge_home;
  if (method !== 'GET') {
    let b = {}; try { b = JSON.parse(opt.body || '{}'); } catch { }
    if (path === '/api/settings') return smpFetch0(u, opt);
    if (path === '/api/usage') return J({ ok: true });
    if (path === '/api/know/ask') { st.assessing = { at: m.now, text: (b.text || '').slice(0, 200) }; return J({ type: 'need', model: d.model_mock.model_name }); }
    if (path === '/api/know/assess/convert') {
      const a = d.new_assessment.a, t = st.convertedAt = Math.floor(Date.now() / 1000);
      st.name = (b.name || '').trim().slice(0, 40) || d.new_assessment.piece.title.replace(/^需求评估：/, '');
      const it = (id, kind, title, quote) => ({ id, kind, cat: null, title, status: kind === 'need' ? 'raised' : 'open', owner: '我', asker: '', by: 'human', chat_id: '', platform: 'wechat-local', project_id: st.pid,
        created: t, updated: t, due: null, late: 0, dismissed: 0, amount: null, spent: null, rank: null, via: '其他',
        events: [{ id: id + 500, item_id: id, kind: 'note', applied: 1, by: 'human', created: t, msg_ts: t, from_status: null, to_status: kind === 'need' ? 'raised' : 'open', platform: 'wechat-local', quote, ref_id: null }] });
      st.items = (b.points || []).filter(i => a.points[i]).map((i, k) => it(993401 + k, 'need', a.points[i].point, W(`评估里估 ${a.points[i].effort || ''}`, `Estimate in the assessment: ${a.points[i].effort || ''}`)));
      if (a.questions.length) st.items.push(it(993499, 'todo', W(`向客户确认评估中的 ${a.questions.length} 个问题`, `Confirm ${a.questions.length} open questions with the client`), W('从评估转来', 'From the assessment') + '\n' + a.questions.map((x, k) => `${k + 1}. ${x}`).join('\n')));
      st.converted = true;
      return J({ project_id: st.pid, case_id: st.cid });
    }
    return J({ error: L(['示例空间不支持此操作，点击「退出演示」返回自己的数据', 'Not available in the sample space']) });
  }
  const recs = () => {
    const na = d.new_assessment, cases = d.historical_cases.map(c => ({ id: c.id, kind: 'case', title: c.title, created: m.now + c.created_offset_days * day, project_id: c.project_id, assess_id: c.assess_id, est: c.est, spent: c.spent, progress: c.progress }));
    const old = d.historical_open_assessment.piece, l = [...cases, { id: old.id, kind: 'assess', title: old.title, created: m.now + old.created_offset_days * day, project_id: null, est: [d.historical_open_assessment.a.lo, d.historical_open_assessment.a.hi], progress: null }];
    if (st.converted) l.unshift({ id: st.cid, kind: 'case', title: L(['案例：', 'Case: ']) + st.name, created: st.convertedAt, project_id: st.pid, assess_id: na.piece.id, est: [na.a.lo, na.a.hi], spent: null, progress: smpP3Board().W.progress });
    else if (st.assessed) l.unshift({ id: na.piece.id, kind: 'assess', title: na.piece.title, created: st.assessedAt, project_id: null, est: [na.a.lo, na.a.hi], progress: null });
    return l;
  };
  if (path === '/api/know') return J({ abilities: kh.abilities, dups: [], topics: kh.topics.map(t => ({ id: t.id, name: t.name, n: t.n, last: m.now + t.last_offset_days * day })),
    assess_open: (st.assessed && !st.converted ? 1 : 0) + 1, cases: d.historical_cases.length + (st.converted ? 1 : 0),
    update: { running: false, stale: false, last_ok: m.now + kh.update_last_ok_offset_sec }, assessing: st.assessing });
  if (path === '/api/know/records') return J(recs());
  if (path === '/api/know/assess') {
    const id = +q('id'), x = id === d.new_assessment.piece.id ? d.new_assessment : id === d.historical_open_assessment.piece.id ? d.historical_open_assessment : null;
    if (!x) return J({ error: L(['示例中没有该评估', 'Not in the sample']) });
    const isNew = x === d.new_assessment;
    return J({ piece: { ...x.piece, created: isNew ? st.assessedAt : m.now + (x.piece.created_offset_days || 0) * day, project_id: isNew && st.converted ? st.pid : x.piece.project_id }, a: x.a, tips: x.tips || [] });
  }
  if (path === '/api/pieces/one') {
    const id = +q('id'), c = d.historical_cases.find(x => x.id === id);
    if (c) return J({ id: c.id, kind: 'case', title: c.title, body: c.body, project_id: c.project_id, created: m.now + c.created_offset_days * day, refs: c.refs || [] });
    if (st.converted && id === st.cid) return J({ id, kind: 'case', title: L(['案例：', 'Case: ']) + st.name, body: '', project_id: st.pid, created: st.convertedAt, refs: [] });
    return J({ error: L(['示例里没有这篇', 'Not in the sample']) });
  }
  if (path === '/api/work/project') {
    const id = +q('id'), c = d.historical_cases.find(x => x.project_id === id);
    if (c) return J({ project: { id, name: c.title, status: 'done', progress: c.progress }, convos: [], items: [], topics: [], outputs: [] });   // 历史案例只用到进展四个数
    if (st.converted && id === st.pid) return J({ project: smpP3Board().W, convos: [], items: st.items, topics: [], outputs: [] });
    return J({ error: L(['示例中无该项目', 'This project is unavailable in the sample.']) });
  }
  if (path === '/api/work/projects') return J({ projects: st.converted ? [smpP3Board().W] : [], loose: [], mine: [], convos: [], tracked: [] });
  if (path === '/api/projects') return J({ projects: st.converted ? [smpP3Board().P] : [], sessions: [] });
  if (path === '/api/kb') return J({ running: false, run: null, topics: kh.topics.map(t => ({ id: t.id, name: t.name, current: t.n, fresh: 0 })) });
  if (path === '/api/kb/claims') { const ids = (q('ids') || '').split(',').map(Number); return J({ claims: d.claims.filter(c => ids.includes(c.id)) }); }
  if (path === '/api/teams') return J({ teams: [], shares: {} });
  if (path === '/api/agent/ai') return J({ items: [] });
  if (path === '/api/work/today') return J({ at: 0, items: st.items, projects: st.converted ? [smpP3Board().W] : [] });
  if (path === '/api/work/notes' || path === '/api/share-links') return J({ items: [] });
  if (path === '/api/pieces') return J({ items: [], total: 0 });
  if (path === '/api/agent') return J({ asks: [], sessions: [], projects: [] });
  if (path === '/api/agent/session') return J({ ctx: null, today: null, more: false, session: null, events: [] });
  if (window.smpP3Miss) window.smpP3Miss.add(path);   // 测试时记下漏到真实接口的
  return smpRest(u, opt);
}
// P3 收尾：接模型 / 去知识页贴需求 / 回到我的知识 / 看评估和案例
async function gpP3Go(k) {
  gpEnd(true); smpOff(false); tab('kb'); if (k === 'ask') kn.tab = 'as'; knView('home');
  if (k === 'llm') return setTimeout(llmOpen, 200);
  if (k === 'records') return setTimeout(knRecords, 300);
  if (k === 'ask') { for (let i = 0; i < 30 && !document.querySelector('#knView form.kn-ask textarea'); i++) await gpW(100); document.querySelector('#knView form.kn-ask textarea')?.focus(); }
}
const gpP3FillReq = () => { const t = document.querySelector('#knView form.kn-ask textarea[name="q"]'), v = smp?.d?.client_request || ''; if (t && t.value !== v) { t.value = v; t.dispatchEvent(new Event('input', { bubbles: true })); } };
// 评估做好：演示里由「下一步」推进（真实是后台跑完、知识页 5 秒一问发现做好了）
const gpP3FinishAssess = () => { if (!smp || smp.g !== 'p3' || smp.st.assessed) return; smp.st.assessing = null; smp.st.assessed = true; smp.st.assessedAt = Math.floor(Date.now() / 1000); knLoad(); };
// G4 收尾：新用户去连内容平台（扩展、证书都没装先去装）；老用户回知识页或成品页
const gpG4Connect = () => gpPfConnect(!!state?.proxy?.cert_installed || gpExtOk(), ['weixin', 'xiaohongshu', 'bilibili'], {
  cap: [['先安装采集工具', 'Install a capture tool first'], ['安装浏览器扩展或采集证书后，即可自动记录直播与文章内容。', 'With the browser extension or the capture certificate, lives and articles are recorded automatically.']],
  all: [['内容平台已就绪', 'Content platforms ready'], ['观看直播或阅读文章时，内容将自动出现在「刚记下」。', 'Watch lives or read articles and the content appears in Captured.']],
  one: [['连接内容平台', 'Connect a content platform'], ['点击「连接」，后续浏览文章或观看直播时将自动留存原文。', 'Click Connect; articles you read and lives you watch are then kept.']],
  card: [['确认平台采集状态', 'Check the platform'], ['启用对应采集模块后，浏览文章或观看直播即可自动留存原文。', 'Turn on its modules and what you read or watch is kept.']] });
function gpG4Back(toPc) { gpEnd(true); smpOff(false); tab(toPc ? 'pc' : 'kb'); }
const gp4FillAsk = () => { const t = document.querySelector('#knView form.kn-ask textarea[name="q"]'), v = smp?.d?.knowledge_ask?.question || ''; if (t && t.value !== v) { t.value = v; t.dispatchEvent(new Event('input', { bubbles: true })); } };
const gp4Topic = () => [...document.querySelectorAll('#kbList .list-nav-btn')].find(r => r.innerText.includes('冷泡茶饮私域复购打法'));
const gpKnSeg = i => () => $('kbSeg').querySelectorAll('button')[i];
