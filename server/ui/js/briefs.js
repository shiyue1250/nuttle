// ── 简报与分析：往期简报（程序拼的）与分析（你的 AI 或你的模型处理），每条原话都能点回原文 ──
let ins = null, inCur = null, inJob = null;
const platName = p => { if (p === 'products') return L(['商品表', 'Product table']); if (p === 'link') return L(['粘贴链接', 'Pasted link']); if (p === 'xhs-album') return L(['小红书专辑', 'RedNote album']); const c = catOf(p); return c ? L(c.name) : p; };
// 报错带服务端原文（400 是纯文本）
async function req(u, opt) {
  const r = await fetch(u, opt), t = await r.text();
  // 接口报错是 {"error": "…"}：只取那句话（取消登录后 401 的提示不再显示成一串 JSON）
  if (!r.ok) { let m = t, nl = false; try { const o = JSON.parse(t); m = o.error || t; nl = !!o.need_login; } catch { } const e = new Error(oneLang(m) || r.status); e.raw = m; e.status = r.status; e.needLogin = nl; throw e; }
  return t ? JSON.parse(t) : {};
}
const postJ = (u, b) => req(u, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(b || {}) });
// 列表、所选简报和窄窗详情各自更新。关闭详情或切换身份后，旧回复不得重开窗口或替换当前内容。
let inListSeq = 0, inSelectSeq = 0, inDialogSeq = 0, inPoll = null;
function inDropDialog() {
  ++inDialogSeq;
  if (dlgIn.open) dlgIn.close();
  inCur = inJob = null;
  $('inDialogTitle').textContent = '';
  put($('inStt'), ''); put($('inBody'), '');
}
function inReadReset(keepChoice = false) {
  briefReset();
  ++inListSeq; ++inSelectSeq; inPoll = null;
  inDropDialog();
  ins = inSelJ = inLlm = inOrd = null;
  if (!keepChoice) { inSel = null; inF = { lv: '', plat: '' }; }
  inFltOpen = false;
  put($('inRes'), ''); put($('inJsw'), '');
  $('inRes').removeAttribute('aria-busy');
}
function inReadFailed(list, why) {
  inSelJ = inLlm = inOrd = null;
  if (list) {
    ins = null; ++inSelectSeq; inPoll = null;
    put($('inJsw'), '');
  }
  $('inRes').removeAttribute('aria-busy');
  put($('inRes'), `<div data-in-retry>${dsErr(why || (list ? L(['无法读取简报列表', 'Could not load the list of briefs']) : L(['无法读取这份简报', 'Could not load this brief'])), list ? 'loadInsights()' : 'inLoadSel(true)')}</div>`);
}
async function loadInsights() {
  const seq = ++inListSeq, generation = teamPageGeneration;
  inPoll = null;
  let why = '';
  const next = await req('/api/insights').catch(e => { why = e.message; });
  if (seq !== inListSeq || generation !== teamPageGeneration) return;
  if (!Array.isArray(next?.jobs) || next.jobs.some(j => !Number.isSafeInteger(j?.id) || typeof j.title !== 'string')) return inReadFailed(true, why);
  ins = next;
  renderInJobs();
}
// 等待中分三步：Agent 还没来读 → 读取中 N/总数 → 读完、正在整理结论（进度只存内存，重启后回到第一步）
// 应用内处理：跑着时盖过 Agent 的状态；失败时并排显示
const inRunStt = r => r.error ? `<span class="stt bad" title="${esc(oneLang(r.error))}">${L(['模型处理未完成', 'Model run stopped'])}</span>`
  : r.stage === 'merge' ? `<span class="stt on busy">${L(['正在合并结论', 'Merging findings'])}</span>`
  : `<span class="stt on busy">${L([`模型处理中 ${r.done}/${r.total || '…'} 批`, `Model working ${r.done}/${r.total || '…'} batches`])}</span>`;
const inStt = j => j.run && !j.run.error ? inRunStt(j.run) : inSttBase(j) + (j.run ? ' ' + inRunStt(j.run) : '');
const inSttBase = j => j.status === 'done' ? `<span class="stt on">${L(['已完成', 'Done'])}</span>`
  : !j.progress ? `<span class="stt warn">${L(['待处理', 'Not started'])}</span>`
  : j.progress.read < j.progress.total ? `<span class="stt on busy">${L([`AI 读取中 ${j.progress.read}/${j.progress.total}`, `AI reading ${j.progress.read}/${j.progress.total}`])}</span>`
  : `<span class="stt on busy">${L(['AI 整理结论中', 'AI writing up'])}</span>`;
// 处理中（一条细线看不出在干什么）：四步走到哪一步、这一步的进度、用了多久
const inRunT = {};
function inSteps(steps, cur, pct, foot) {
  return `<div class="in-run"><ol class="in-steps">${steps.map(([t, sub], i) => `<li class="${i < cur ? 'done' : i === cur ? 'on' : ''}">
      <span class="dot">${i < cur ? '✓' : i + 1}</span><b>${t}</b><small>${sub || ''}</small></li>`).join('')}</ol>
    <div class="bar${pct == null ? ' busy' : ''}"><i style="transform:scaleX(${(pct ?? 1).toFixed(3)})"></i></div>
    <div class="acts">${foot}</div></div>`;
}
const inProg = j => {
  const scope = L([`${j.contents} 条内容 · ${j.comments} 条评论`, `${j.contents} posts · ${j.comments} comments`]);
  if (j.run?.error) return `<div class="in-err"><b>${L(['模型处理未完成', 'The model run stopped'])}</b><span translate="no">${esc(oneLang(j.run.error))}</span>
      <button class="mini pri" onclick="inUseModel(false,${j.id})">${L(['重试', 'Retry'])}</button></div>`;
  if (j.run) {
    const t0 = inRunT[j.id] ??= Date.now(), sec = Math.round((Date.now() - t0) / 1000);
    const merge = j.run.stage === 'merge', d = j.run.done, n = j.run.total;
    return inSteps([[L(['读取数据', 'Read data']), scope], [L(['提炼要点', 'Extract points']), n ? `${d} / ${n} ${L(['批', 'batches'])}` : ''],
        [L(['合并结论', 'Merge findings']), ''], [L(['核对原话', 'Verify quotes']), '']], merge ? 2 : 1, merge || !n || !d ? null : d / n,
      `<span class="sub" translate="no">${esc(j.run.model)} · ${L(['已用', 'elapsed'])} ${Math.floor(sec / 60)}:${String(sec % 60).padStart(2, '0')}</span><span class="grow"></span>
      <button class="ghost mini" onclick="postJ('/api/insights/stop', { id: ${j.id} }).then(() => toast(L(['本批结束后停止', 'Stopping after the current batch']))).catch(e => toast(e.message))">${L(['停止', 'Stop'])}</button>`);
  }
  if (j.progress) {
    const all = j.progress.read >= j.progress.total;
    return inSteps([[L(['AI 读取', 'AI reads']), `${j.progress.read} / ${j.progress.total}`], [L(['整理结论', 'Write findings']), ''], [L(['核对原话', 'Verify quotes']), '']],
      all ? 1 : 0, all ? null : j.progress.read / Math.max(1, j.progress.total), `<span class="sub">${L(['上次读取', 'last read'])} ${fmtAgo(j.progress.at)}</span>`);
  }
  return '';
};
// 洞察页：顶上一行切换分析（带结论数），选中那次的结论平铺成卡；默认最近一次完成的
let inSel = null, inSelJ = null, inLlm = null, inF = { lv: '', plat: '' }, inFltOpen = false;
// 这次的排序：按强弱、名次；判不对的收到最下面、原地收起不跳位置，换分析、改筛选、重新处理后才重排
let inOrd = null, inCols = 0;
const inColsNow = () => Math.max(1, Math.floor((($('inRes').clientWidth || innerWidth - 300) + 16) / (340 + 16)));
addEventListener('resize', () => { if (view === 'in' && inSelJ && inColsNow() !== inCols) renderInRes(); });
// 筛选弹层点外面收起
document.addEventListener('click', e => { if (inFltOpen && !e.target.closest('.flt')) { inFltOpen = false; document.querySelector('.flt')?.removeAttribute('open'); } });
// 「需求发现 · 小红书 · 日期」这类是自动起的名字，英文界面跟着翻；自己起的照原样
const inTitle = j => /^(需求发现|痛点归类|评论总结|常见问题|定期整理|每[日周月]整理)/.test(j.title) ? tr(j.title) : j.title;
function renderInJobs() {
  if (!ins.jobs.some(j => j.id === inSel)) inSel = (ins.jobs.find(j => j.status === 'done') || ins.jobs[0])?.id ?? null;
  put($('inJsw'), ins.jobs.length ? `<nt-select class="compact" aria-label="${L(['往期简报', 'Past briefs'])}" onchange="inSwitch(+this.value)">${ins.jobs.map(j => `<option value="${j.id}"${j.id === inSel ? ' selected' : ''}>#${j.id} ${esc(inTitle(j))}${j.status !== 'done' ? L(['（待处理）', ' (pending)']) : /[（(]\d+[)）]$/.test(j.title) ? '' : W(`（${j.items}）`, ` (${j.items})`)}</option>`).join('')}</nt-select>` : '');
  inJswFade();
  inLoadSel();
}
function inSwitch(id) { inSel = id; inF = { lv: '', plat: '' }; renderInJobs(); fadeIn($('inRes')); }
function inJswFade() { const w = $('inJsw'); w.classList.toggle('more', w.scrollWidth > w.clientWidth + w.scrollLeft + 2); }
$('inJsw').addEventListener('scroll', inJswFade, { passive: true });
// 选中的分析取一次全文（结论、原话、你的决策；没完成的要做法说明）和模型配置（能不能「用我的模型」）；完成时间没变就沿用，轮询不重取
function inReadWait() {
  inSelJ = inLlm = inOrd = null;
  $('inRes').setAttribute('aria-busy', 'true');
  put($('inRes'), `<div class="empty" role="status">${L(['正在读取简报…', 'Loading brief…'])}</div>`);
}
async function inLoadSel(force) {
  inPoll = null;
  const seq = ++inSelectSeq, generation = teamPageGeneration, list = ins;
  if (!list) return;
  const j = list.jobs.find(x => x.id === inSel);
  const body = $('inRes');
  body.removeAttribute('aria-busy');
  if (!j) { inSelJ = inLlm = inOrd = null; return renderInRes(); }
  if (force || inSelJ?.id !== j.id || inSelJ.updated !== j.updated) {
    if (inSelJ?.id !== j.id) {
      inReadWait();
    }
    let why = '';
    const [got, llm] = await Promise.all([req('/api/insights/job?id=' + j.id).catch(e => { why = e.message; }), req('/api/llm').catch(() => null)]);
    if (seq !== inSelectSeq || generation !== teamPageGeneration || list !== ins || j.id !== inSel) return;
    body.removeAttribute('aria-busy');
    if (got?.id !== j.id || (j.status === 'done' && !Array.isArray(got.entries))) return inReadFailed(false, why);
    inSelJ = got; inLlm = llm;
  }
  renderInRes();
}
// 老结果没有 level：提到次数最多的那条（并列都算）当重点，其余值得关注
const inCnt = e => e.count ?? e.evidence.length;
function inLevels(j) {
  const max = Math.max(0, ...j.entries.map(inCnt)), min = Math.min(...j.entries.map(inCnt));
  return j.entries.map(e => ({ ...e, lv: e.level || (j.entries.some(x => x.level) ? 'mid' : (inCnt(e) === max && (max > min || e.rank === 0) ? 'high' : 'mid')) }));
}
function renderInRes() {
  const j = ins.jobs.find(x => x.id === inSel);
  if (!j) return put($('inRes'), `<div class="card nds-brief-start">${digest && !digest.enabled
    ? dsNone('timer', L(['简报未开启', 'Briefs are off']), L(['按时汇总关注与知识的变化', 'A scheduled roundup of your follows and knowledge']), `<button class="btn-ok" onclick="if($('cardDigest').hidden)inPanel();$('dgTime').focus()">${L(['设置简报', 'Set up briefs'])}</button>`)
    : dsNone('timer', W('暂无简报','No briefs yet'), '', `<button type="button" class="ghost-pill" onclick="if($('cardDigest').hidden)inPanel();$('dgTime').focus()">${W('查看生成时间','View schedule')}</button>`)}</div>`);
  const scope = `<span>${L([`${j.contents} 条内容 · ${j.comments} 条评论`, `${j.contents} posts · ${j.comments} comments`])}</span>`;
  // 次要操作收进 ⋯：删除（有完整报告的再加「完整报告」）
  const delB = `<button class="ghost danger-t" onclick="inDel(${j.id})">${L(['删除', 'Delete'])}</button>`, del = wkMore(delB);
  // 还没完成（不再开弹窗）：状态、进度（Agent 读到哪 / 模型跑到哪）；没开始的给两个办法——交给 Agent、用我的模型
  if (j.status !== 'done') {
    const d = inSelJ?.id === j.id ? { ...inSelJ, ...j } : null;
    return put($('inRes'), `<div class="card"><div class="body in-wait">
      <div class="tt" translate="no">#${j.id} ${esc(inTitle(j))}</div><div class="mt">${inStt(j)}${scope}</div>
      ${d ? inProg(d) || (d.run && !d.run.error ? '' : inChoose(d, inLlm)) : ''}
      <div class="acts"><span class="grow"></span>${del}</div></div></div>`);
  }
  if (inSelJ?.id !== j.id) return;
  if (inSelJ.scenario === 'brief') return renderBrief(del);
  const es = inLevels(inSelJ), n = k => es.filter(e => e.lv === k).length, no = e => e.verdict?.verdict === 'reject';
  const head = inSelJ.headline || (inSelJ.report || '').replace(/[#>*`]/g, '').trim().split(/(?<=[。！？.!?])\s*/)[0] || inSelJ.title;
  // 按显示名合并：视频号、公众号、收藏、群聊都叫「微信」，筛选里只出现一次
  const plats = [...new Set(es.flatMap(e => e.evidence.map(q => platName(q.platform))))];
  const match = e => (!inF.lv || e.lv === inF.lv) && (!inF.plat || e.evidence.some(q => platName(q.platform) === inF.plat));
  const key = [j.id, inSelJ.updated, inF.lv, inF.plat].join('|');
  if (inOrd?.key !== key) {
    const lvi = e => ['high', 'mid', 'low'].indexOf(e.lv);
    const fresh = es.filter(match).sort((a, b) => no(a) - no(b) || lvi(a) - lvi(b) || a.rank - b.rank);
    inOrd = { key, ranks: fresh.map(e => e.rank), split: fresh.findIndex(no) };
  }
  const byRank = new Map(es.map(e => [e.rank, e])), shown = inOrd.ranks.map(r => byRank.get(r)).filter(Boolean);
  const wrong = es.filter(no).length;
  const seg = (k, opts) => `<span class="seg">${opts.map(([v, t]) => `<button class="${inF[k] === v ? 'act' : ''}" onclick="inF.${k}=${jsq(v)};renderInRes()">${t}</button>`).join('')}</span>`;
  // 筛选收进一个按钮：点开才是三组；用了几项写在按钮上
  const act = [inF.lv, inF.plat].filter(Boolean).length;
  // 判不对的收成一行：级别、标题、「你说不对」、撤销；点开是完整卡片
  const card = e => no(e)
    ? `<details class="card ai-card in-dec"><summary>${hfLv(e)}<b translate="no">${esc(e.title)}</b><span class="grow"></span><span class="stt">${L(['已标记有误', 'Marked wrong'])}</span><a class="olink" href="#" onclick="event.preventDefault();event.stopPropagation();inPgVerdict(${e.rank},null)">${L(['撤销', 'Undo'])}</a></summary>
        <div class="body">${fdCard(e, 'inPgVerdict', true)}</div></details>`
    : `<article class="card ai-card"><div class="body">${fdCard(e, 'inPgVerdict', true)}</div></article>`;
  // 列数按结果区宽度（每列至少 340px）；排序时定好每张卡在哪一列，之后判过的收起也不换列
  const cols = inCols = inColsNow();
  const lay = list => `<div class="in-cards" style="--cols:${cols}">${Array.from({ length: cols }, (_, c) => `<div class="in-col">${list.filter((_, i) => i % cols === c).map(card).join('')}</div>`).join('')}</div>`;
  const split = inOrd.split < 0 ? shown.length : inOrd.split;
  const cards = !shown.length ? '' : (split ? lay(shown.slice(0, split)) : '') + (split < shown.length ? (split ? `<h3 class="in-sec">${L(['已标记有误', 'Marked wrong'])}</h3>` : '') + lay(shown.slice(split)) : '');
  const one = list => list.map(card).join('');
  const body = !shown.length ? (es.length ? dsMiss(W('没有匹配的结论', 'No matching findings'), "inF={ lv: '', plat: '' };renderInRes()") : dsNone('layers', W('暂无结论', 'No findings')))
    : (split ? one(shown.slice(0, split)) : '') + (split < shown.length ? (split ? `<h3 class="in-sec">${L(['已标记有误', 'Marked wrong'])}</h3>` : '') + one(shown.slice(split)) : '');
  const tot = es.length || 1, pc = k => Math.round(n(k) / tot * 100), SIG = [['high', 'var(--brand)'], ['mid', 'var(--acorn-mid)'], ['low', 'var(--ink-m)']];
  const tags = Object.entries(es.reduce((m, e) => (e.tag && (m[e.tag] = (m[e.tag] || 0) + inCnt(e)), m), {})).sort((x, y) => y[1] - x[1]).slice(0, 8), tmax = Math.max(1, ...tags.map(t => t[1]));
  const quotes = es.reduce((m, e) => m + e.evidence.length, 0);
  put($('inRes'), `<section class="pane-split ins-split"><div class="pane-box"><div class="l2-panel-hd"><b>${L(['分析结论', 'Findings'])}</b><span style="font-size:12px;color:var(--ink-3);display:flex;align-items:center;gap:8px">${L([`${j.contents} 条内容 · ${j.comments} 条评论`, `${j.contents} posts · ${j.comments} comments`])} · ${fmtDay(inSelJ.updated)}${act ? `<a class="sec-link" style="font-size:12px" onclick="inF={ lv: '', plat: '' };renderInRes()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['清除筛选', 'Clear filter'])}</a>` : ''}${wkMore(delB)}</span></div>`
    + `<div class="pane-scroll in-list">${body}${inSelJ.report ? `<details class="in-full in-full-p" id="inFullP"><summary>${L(['完整报告', 'Full report'])}</summary><div class="in-md" translate="no">${mdLite(inSelJ.report)}</div></details>` : ''}${inBy(inSelJ, inLlm, inSelJ.run && !inSelJ.run.error)}</div>`
    + `<div class="pane-foot"><span>${L([`${es.length} 条结论 · ✓ ${quotes} 条原话`, `${es.length} findings · ${quotes} quotes`])}${act ? ' · ' + L([`显示 ${shown.length} 条`, `showing ${shown.length}`]) : ''}</span>${wrong ? `<span>${L([`已标记有误 ${wrong}`, `${wrong} marked wrong`])}</span>` : ''}</div></div>`
    + `<div class="pane-col-scroll"><article class="v-card forest-card" style="cursor:default"><div class="vc-pad" style="padding:18px 20px;gap:10px"><div class="vc-top"><span class="vc-tag">${L(['核心发现', 'Key finding'])}</span><span style="font-size:12px;color:var(--cream)">${L([`${n('high')} 条强信号`, `${n('high')} strong`])}</span></div><div style="font-size:15.5px;font-weight:700;color:var(--on-forest);line-height:1.55" translate="no">${inMark(head)}</div></div></article>`
    + `<div class="l2-panel"><div class="l2-panel-hd"><b>${L(['信号分布', 'Signals'])}</b><span class="num" style="font-size:12px;color:var(--ink-3)">${L([`共 ${es.length} 条`, `${es.length} total`])}</span></div><div class="l2-panel-bd"><div class="sig-stack">${SIG.map(([k, c]) => n(k) ? `<span style="width:${pc(k)}%;background:${c}"></span>` : '').join('')}</div><div class="sig-legend">${SIG.map(([k, c]) => `<div class="sig-leg-row${inF.lv === k ? ' act' : ''}" role="button" tabindex="0" title="${L(['只看这一档', 'Show only this level'])}" onclick="inF.lv=inF.lv==='${k}'?'':'${k}';renderInRes()" onkeydown="keyAct(event,this)"><span class="sig-leg-l"><i class="sig-dot" style="background:${c}"></i>${L(LEVEL[k])}</span><b class="num">${L([`${n(k)} 条 · ${pc(k)}%`, `${n(k)} · ${pc(k)}%`])}</b></div>`).join('')}</div></div></div>`
    + (tags.length ? `<div class="l2-panel" style="flex:1 0 auto"><div class="l2-panel-hd"><b>${L(['高频主题', 'Top topics'])}</b><span style="font-size:12px;color:var(--ink-3)">${L(['提及次数', 'Mentions'])}</span></div><div class="l2-panel-bd" style="gap:10px">${tags.map(([t, c]) => `<div><div style="display:flex;justify-content:space-between;font-size:12.5px;margin-bottom:4px"><span translate="no">${esc(t)}</span><b class="num">${c}</b></div><div style="height:6px;background:var(--fill);overflow:hidden"><i style="display:block;height:100%;width:${Math.round(c / tmax * 100)}%;background:var(--brand-bright);border-radius:99px"></i></div></div>`).join('')}</div></div>` : '')
    + (plats.length > 1 ? `<div class="l2-panel"><div class="l2-panel-hd"><b>${L(['平台', 'Platforms'])}</b></div><div class="l2-panel-bd" style="flex-direction:row;flex-wrap:wrap;gap:6px">${[['', L(['全部', 'All'])], ...plats.map(p => [p, esc(p)])].map(([v, t]) => `<button class="p-pill sm${inF.plat === v ? ' act' : ''}" translate="no" onclick="inF.plat=${jsq(v)};renderInRes()">${t}</button>`).join('')}</div></div>` : '')
    + `</div></section>`);
}
// 简报：按组排——各主题、在做、其他值得看的、反复出现的；组名写在组标题上（卡上不再挂），组内判不对的收成一行放最后；没有强弱筛选
function renderBrief(del) {
  const es = inSelJ.entries, no = e => e.verdict?.verdict === 'reject', wrong = es.filter(no).length, groups = [];
  es.forEach(e => (groups.find(g => g[0] === e.tag) || groups[groups.push([e.tag, []]) - 1])[1].push(e));
  const card = e => no(e)
    ? `<details class="card ai-card in-dec"><summary><b translate="no">${esc(e.title)}</b><span class="grow"></span><span class="stt">${L(['已标记有误', 'Marked wrong'])}</span><a class="olink" href="#" onclick="event.preventDefault();event.stopPropagation();inPgVerdict(${e.rank},null)">${L(['撤销', 'Undo'])}</a></summary>
        <div class="body">${fdCard({ ...e, tag: '' }, 'inPgVerdict', true)}</div></details>`
    : `<article class="card ai-card"><div class="body">${fdCard({ ...e, tag: '' }, 'inPgVerdict', true)}</div></article>`;
  const cols = inCols = inColsNow();
  const lay = list => `<div class="in-cards" style="--cols:${cols}">${Array.from({ length: cols }, (_, c) => `<div class="in-col">${list.filter((_, i) => i % cols === c).map(card).join('')}</div>`).join('')}</div>`;
  const one = list => list.map(card).join(''), gmax = Math.max(1, ...groups.map(g => g[1].length));
  put($('inRes'), `<section class="pane-split ins-split"><div class="pane-box"><div class="l2-panel-hd"><b>${L([`简报条目 (${es.length})`, `Brief items (${es.length})`])}</b><span style="font-size:12px;color:var(--ink-3);display:flex;align-items:center;gap:8px">${fmtDay(inSelJ.updated)}${del}</span></div>`
    + `<div class="pane-scroll in-list">${groups.map(([g, list]) => { const sx = list[0].src || {}, of = sx.of > list.length ? sx.of : 0;
      // 一个主题只列前几条（后端按印证排）：写「5 / 15」，后面去主题看全部
      return `<h3 class="in-sec bf-g" translate="no">${esc(g)}<span>${list.length}${of ? ' / ' + of : ''}</span>${of ? `<a class="olink" href="#" onclick="event.preventDefault();wkKbGo(${sx.topic})">${L(['查看全部', 'See all'])}</a>` : ''}</h3>${one([...list.filter(e => !no(e)), ...list.filter(no)])}`; }).join('')}${inBy(inSelJ, inLlm, false)}</div>`
    + `<div class="pane-foot"><span>${L([`共 ${es.length} 条 · ${groups.length} 组`, `${es.length} items · ${groups.length} groups`])}</span>${wrong ? `<span>${L([`已标记有误 ${wrong}`, `${wrong} marked wrong`])}</span>` : ''}</div></div>`
    + `<div class="pane-col-scroll"><article class="v-card forest-card" style="cursor:default"><div class="vc-pad" style="padding:18px 20px;gap:10px"><div class="vc-top"><span class="vc-tag">${L(['本期要点', 'This issue'])}</span></div><div style="font-size:15.5px;font-weight:700;color:var(--on-forest);line-height:1.55" translate="no">${inMark(inSelJ.headline || inSelJ.title)}</div></div></article>`
    + `<div class="l2-panel" style="flex:1 0 auto"><div class="l2-panel-hd"><b>${L(['各组条数', 'By group'])}</b></div><div class="l2-panel-bd" style="gap:10px">${groups.map(([g, list]) => `<div><div style="display:flex;justify-content:space-between;font-size:12.5px;margin-bottom:4px"><span translate="no">${esc(g)}</span><b class="num">${list.length}</b></div><div style="height:6px;background:var(--fill);overflow:hidden"><i style="display:block;height:100%;width:${Math.round(list.length / gmax * 100)}%;background:var(--brand-bright);border-radius:99px"></i></div></div>`).join('')}</div></div></div></section>`);
}
// 简报条目「归入主题」「交给在做」：贴边弹层里选一个；做过的写「已记进 / 已交给」
async function briefAct(rank, to, el) {
  let opts;
  try {
    opts = to === 'topic' ? (await req('/api/kb')).topics.map(t => [t.id, t.name])
      : (await req('/api/work/projects')).projects.filter(p => p.status === 'active').map(p => [p.id, p.name]);
  } catch (e) { return toast(e.message); }
  if (!opts.length) return toast(to === 'topic' ? L(['暂无主题', 'No topics yet']) : L(['暂无项目', 'No projects yet']), { label: L(['去新建', 'Create one']), run: () => tab(to === 'topic' ? 'kb' : 'wk') });
  const id = await askPop(el, { title: to === 'topic' ? L(['归入主题', 'File under which topic']) : L(['交给项目', 'Hand to which project']),
    msg: to === 'topic' ? L(['下次更新时编入其方案', 'Feeds its solutions on the next update']) : L(['新建一条待办，附原话', 'Adds a to-do with this quote']),
    options: opts, pick: true });
  if (id === null) return;
  try { await postJ('/api/brief/act', { job_id: inSelJ.id, rank, to, id: +id }); } catch (e) { return toast(e.message); }
  inLoadSel(true);
}
async function inPgVerdict(rank, v) {
  const e = inSelJ?.entries.find(x => x.rank === rank);
  if (e && await verdictSet(inSelJ.id, e.title, v)) inLoadSel(true);
}
// 结论复制给 AI：结论、说明、原话出处，粘过去就能接着做（每条都能复制）
async function fdCopy(rank, btn) {
  const e = inSelJ?.entries.find(x => x.rank === rank);
  if (!e) return;
  const t = [L([`结论：${e.title}`, `Finding: ${e.title}`]), e.detail || '', ...e.evidence.slice(0, 5).map(q => `- ${W('「', '“')}${q.quote}${W('」', '”')}— ${platName(q.platform)}`),
    L([`（来自囤囤鼠 #${inSelJ.id} ${inSelJ.title}）`, `(from Nuttle #${inSelJ.id} ${inSelJ.title})`])].filter(Boolean).join('\n');
  try { await navigator.clipboard.writeText(t); okMark(btn, L(['已复制', 'Copied'])); } catch (err) { toast(err.message); }
}
// 群聊摘录与原来的知识汇总、推送计划分别使用本人工作区和旧简报的 API。
let briefDesk=null,briefHistoryRoute=false;
function briefReset(){
  briefDesk=null;
  const el=$('briefDesk');
  if(el){el.hidden=true;el.replaceChildren();}
  $('page-in')?.classList.remove('brief-personal');
}
function briefLive(b){
  return b&&b===briefDesk&&view==='in'&&b.g===teamPageGeneration&&resumeAllowed()&&
    b.scope.namespace===teamPageScope?.namespace&&b.scope.epoch===teamPageScope?.epoch;
}
function briefRequest(b,action,values={}){
  if(!briefLive(b))throw Error(W('工作区已变化','Workspace changed'));
  return postJ('/api/bot/desk',{...values,action:'brief.'+action,...b.scope});
}
function briefShowArchive(){
  briefHistoryRoute=true;
  tab('in');
}
function briefArchive(){
  briefReset();
  briefSeg('arch');
  loadInsights();loadDigest();
}
// 定期简报｜汇总与分析：没有本人工作区时只有后一页，不摆页签
function briefSeg(k){
  put($('inTabs'),smp?'':pcTabs('in'));
  put($('inSeg'),resumeAllowed()&&teamPageScope?`<div class="seg-pill">${[['desk',W('定期简报','Scheduled'),'briefEnter()'],['arch',W('汇总与分析','Analyses'),'briefArchive()']].map(([v,t,go])=>
    `<button type="button" aria-pressed="${v===k}" onclick="${go}">${t}</button>`).join('')}</div>`:'');
}
// 成品｜经验｜简报｜发布跟踪 共用一条栏，少用的几页收在 ⋯ 里
const pcTabs = k => `<div class="seg-pill">${[['pc', W('成品', 'Pieces'), "tab('pc')"], ['kb', W('经验', 'Experience'), smp ? "kbPg=kbPg||{};tab('kb')" : "ndsInsightGo('topics')"], ...(smp ? [] : [['in', W('简报', 'Briefs'), "ndsInsightGo('in')"], ...(resumeAllowed() ? [['pub', W('发布跟踪', 'Publishing'), "pubOpen('performance')"]] : [])])].map(([v, t, go]) => `<button type="button" aria-pressed="${v === k}" onclick="${go}">${t}</button>`).join('')}</div>`;
const pcMore = (own = '') => smp ? '' : agMore(own + [["ndsInsightGo('things')", W('事物', 'Things')], ["ndsInsightGo('assess')", W('需求评估', 'Assessment')], ['caseOpen()', W('实操案例', 'Practice cases')]].map(([go, t]) => `<button type="button" class="ghost" onclick="${go}">${t}</button>`).join(''));
// 事物、需求评估是从「成品」或「经验」的 ⋯ 点进来的，返回就回那一页
function knBack(){
  if(view==='kb'&&['records','case','answer','shares','qa'].includes(kn.v)){knView('home');return knLoad();}
  kn.from==='kb'?ndsInsightGo('topics'):tab('pc');
}
function ndsInsightGo(k){
  if(view==='pc'||view==='kb'&&kn.v==='topics')kn.from=view;
  if(k==='in')return view==='in'?briefEnter():tab('in');
  if(view!=='kb')tab('kb');
  if(k==='assess'||k==='home'){
    if(k==='assess')return knStartReview(true);
    kn.tab='ab';kn.recs=null;kbViewSet('home');knLoad();return;
  }
  if(k==='topics')kbCheck.list=false;
  kbViewSet(k);
  if(k==='topics'&&kb){renderKb();if(kbSel)loadKbTopic();}
}
function briefTime(sec,zone='local',short=false){
  if(!sec)return '—';
  const tz={cn:'Asia/Shanghai',jp:'Asia/Tokyo','utc-5':'Etc/GMT+5'}[zone];
  return new Date(sec*1000).toLocaleString('sv',{timeZone:tz}).slice(short?11:5,16);   // sv 写成 2026-12-22 16:02:00
}
function briefOptions(list,value){
  return list.map(([key,name])=>`<option value="${esc(String(key))}" ${String(key)===String(value)?'selected':''}>${esc(name)}</option>`).join('');
}
function briefEqual(a,b){return a[0]===b[0]&&a[1]===b[1];}
function briefName(b,key){return b.chats.find(c=>briefEqual(c.key,key))?.name||key[1];}
function briefVerified(b){
  const spec=b.data.runs[0]?.spec,cur=b.spec;
  return spec&&spec.time===cur.time&&spec.zone===cur.zone&&spec.period===cur.period&&
    cur.sources.length===spec.sources.length&&cur.sources.every((key,i)=>briefEqual(spec.sources[i],key));
}
async function briefEnter(){
  if(!teamPageScope||!resumeAllowed())return briefArchive();
  if(briefLive(briefDesk)&&briefDesk.busy)return;
  ++inListSeq;++inSelectSeq;inPoll=null;
  const {namespace,epoch}=teamPageScope;
  const b=briefDesk={g:teamPageGeneration,scope:{namespace,epoch},seq:0,history:0,query:'',busy:false,loading:true};
  const el=$('briefDesk');
  $('page-in').classList.add('brief-personal');briefSeg('desk');
  el.hidden=false;
  el.innerHTML=`<div class="nds-empty" role="status">${W('正在读取群聊…','Loading chats…')}</div>`;
  try{
    const data=await briefRequest(b,'open');
    if(!briefLive(b))return;
    b.data=data;b.spec=structuredClone(data.spec);b.chats=data.chats||[];
    if(!b.spec.sources.length&&!data.rev)b.spec.sources=b.chats.slice(0,2).map(c=>c.key);
    b.spec.sources.forEach(key=>{if(!b.chats.some(x=>briefEqual(x.key,key)))b.chats.push({key,name:key[1],gone:true});});
    briefDraw(b);
    await Promise.all([briefPreview(b),briefRecall(b,b.returnRun||data.runs[0]?.id,false)]);
  }catch(e){
    if(briefLive(b))el.innerHTML=dsErr(e.message,'briefEnter()');
  }
}
function briefDraw(b){
  if(!briefLive(b))return;
  const {data,spec}=b,locked=!!data.plan,disabled=locked||b.busy?'disabled':'';
  const label=data.plan==='on'?W('每日运行','Daily'):locked?W('已暂停','Paused'):data.runs.length?W('单次分析','Run once'):W('未运行','Not run');
  const prior=$('briefPaper')?.scrollTop||0;
  $('briefDesk').innerHTML=`<div class="brief-pair">
    <main class="brief-paper" id="briefPaper">
      <div class="brief-line"><h2>${W('每日工作简报','Daily work brief')}</h2><span class="nds-state">${label}</span></div>
      <section class="brief-block">
        <div class="brief-line"><h3>${W('来源范围','Source chats')}</h3>
          <label>${W('时间','Period')} <nt-select id="briefPeriod" onchange="briefEdit('period',this.value)" ${disabled}>${briefOptions([['today',W('当天','Today')],['recent',W('最近两天','Last two days')]],spec.period)}</nt-select></label></div>
        ${lkFold('briefSrc','<span id="briefPicked"></span>',`${b.chats.length>6?`<input id="briefFilter" type="search" class="pj-search" aria-label="${W('搜索群聊','Search chats')}" placeholder="${W('搜索群聊','Search chats')}" value="${esc(b.query)}" oninput="briefFilterChats(this.value)">`:''}
        <div id="briefChats"></div>`,{open:b.srcOpen??!spec.sources.length,on:'if(briefDesk)briefDesk.srcOpen=this.open'})}
        <div class="brief-line"><h3>${W('范围预览','Preview')}</h3><small id="briefCount"></small></div>
        <div id="briefRows"></div>
      </section><section id="briefRuns" tabindex="-1" class="brief-block" hidden></section>
    </main>
    <aside><div class="brief-side"><div class="brief-line"><h3>${W('执行方式','Schedule')}</h3><span class="nds-state archive">${W('仅我可见','Private')}</span></div>
      <label>${W('时区','Time zone')}<nt-select id="briefZone" onchange="briefEdit('zone',this.value)" ${disabled}>${briefOptions([
        ['local',W('本机时区','Local time')],['cn',W('上海 UTC+8','Shanghai UTC+8')],['utc-5','UTC−5'],['jp',W('东京 UTC+9','Tokyo UTC+9')]],spec.zone)}</nt-select></label>
      <label>${W('每天','Daily')}<input id="briefTime" type="time" value="${esc(spec.time)}" onchange="briefEdit('time',this.value)" ${disabled}></label>
      <div class="brief-next" id="briefNext" aria-live="polite"></div>
      <div id="briefNotice" role="status"></div>
      <button type="button" class="nds-link" onclick="briefArchive();if($('cardDigest').hidden)inPanel()">${W('关注与知识汇总、推送设置','Digest & delivery settings')} ${ndsIcon('next')}</button>
    </div><footer id="briefFoot"></footer></aside></div>`;
  briefFilterChats(b.query);
  briefRows(b);
  briefRuns(b);
  $('briefPaper').scrollTop=prior;
}
function briefFilterChats(text){
  const b=briefDesk;if(!briefLive(b))return;
  b.query=text;
  const mixed=new Set(b.chats.map(c=>c.key[0])).size>1;
  const html=b.chats.map((c,i)=>{
    const checked=b.spec.sources.some(k=>briefEqual(k,c.key));
    if(!c.name.toLowerCase().includes(text.trim().toLowerCase())&&!checked)return '';
    return `<label class="brief-chat"><input type="checkbox" ${checked?'checked':''} ${b.data.plan||b.busy?'disabled':''} onchange="briefPick(${i},this)">
      <span><b translate="no" title="${esc(c.name)}">${esc(c.name)}</b>${c.gone||mixed?`<small>${esc(c.gone?W('来源不可用','Unavailable'):platName(c.key[0]))}</small>`:''}</span></label>`;
  }).join('');
  briefPicked(b);
  $('briefChats').innerHTML=html||`<p>${b.chats.length?W('未找到群聊','No matching chats'):W('暂无可用的本地群聊','No local chats available')}</p>
    <button class="ghost-pill" onclick="srcOpen()">${W('来源','Sources')}</button>`;
}
// 收着时看得见选了哪几个群
function briefPicked(b){
  const on=b.chats.filter(c=>b.spec.sources.some(k=>briefEqual(k,c.key))),el=$('briefPicked');
  if(el)el.textContent=on.map(c=>c.name).join(W('、',', '))||W('选择群聊','Choose chats');
}
function briefPick(i,el){
  const b=briefDesk;if(!briefLive(b)||b.data.plan||b.busy)return;
  const key=b.chats[i].key;
  if(el.checked&&b.spec.sources.length>=24){el.checked=false;return toast(W('最多选择 24 个群聊','Choose up to 24 chats'));}
  const selected=b.spec.sources.filter(k=>!briefEqual(k,key));
  if(el.checked)selected.push(key);
  briefEdit('sources',selected);briefPicked(b);
}
function briefEdit(key,value){
  const b=briefDesk;if(!briefLive(b)||b.data.plan||b.busy)return;
  b.spec[key]=value;
  b.failed=b.message='';briefPreview(b);
}
async function briefPreview(b){
  const seq=++b.seq;
  b.preview=null;b.previewError='';
  const ok=!!(b.spec.time&&b.spec.sources.length);
  b.loading=ok;briefRows(b);
  if(!ok)return;
  try{
    const result=await briefRequest(b,'preview',{spec:b.spec});
    if(briefLive(b)&&seq===b.seq)b.preview=result;
  }catch(e){
    if(briefLive(b)&&seq===b.seq)b.previewError=e.message;
  }finally{
    if(briefLive(b)&&seq===b.seq){b.loading=false;briefRows(b);}
  }
}
function briefOpenQuote(part,index){
  const b=briefDesk;if(!briefLive(b))return;
  const row=(part==='history'?b.result:b.preview)?.items[index];
  const source=(part==='history'?b.result?.spec:b.spec)?.sources[row?.group];
  if(!row||!source)return;
  return openThread({platform:source[0],kind:'message',id:row.id},null,()=>briefLive(b));
}
function briefRows(b){
  if(!briefLive(b))return;
  const {spec,data,preview,loading}=b;
  const n=spec.sources.length,m=preview?.items?.length||0;
  $('briefCount').textContent=W(`${n} 个群聊`,`${n} chats`)+(preview?W(` · ${m}${preview.limited?'+':''} 条记录`,` · ${m}${preview.limited?'+':''} records`):'');
  const note=!n?W('至少选择一个群聊','Select at least one chat'):!spec.time?W('尚未填写执行时间','Enter the daily time'):
    loading?W('读取中…','Loading…'):W('该时段没有记录','No records in this time range');
  const rows=preview?.items||[];
  $('briefRows').innerHTML=b.previewError?`<p class="brief-problem" role="alert">${esc(tr(b.previewError))} <button type="button" class="nds-link" onclick="briefEnter()">${W('重新读取','Reload')}</button></p>`:!m?`<p role="status">${esc(note)}</p>`:rows.map((item,i)=>
    `<button type="button" class="brief-quote" onclick="briefOpenQuote('preview',${i})">
      <span translate="no">${esc(item.author||briefName(b,spec.sources[item.group]))}　${wxEmo(esc(item.text||W('媒体消息','Media')))}</span>
      <small>${esc(briefTime(item.time,spec.zone))}</small>${ndsIcon('next')}</button>`).join('');
  const next=data.plan==='on'?data.next:preview?.next;
  $('briefNext').innerHTML=data.plan==='paused'?W('暂停中，历史简报仍可查看','Paused. Previous runs are still available.'):
    `<small>${data.plan?W('下次执行','Next run'):W('开启后首次执行','First scheduled run')}</small>
    <b>${next?esc(briefTime(next,spec.zone)):'—'}</b>${next&&spec.zone!=='local'?`<small>${W('本机','Local')} · ${briefTime(next)}</small>`:''}`;
  const verified=briefVerified(b);
  const status=b.failed||data.error;
  const notice=status||b.message||(b.previewError?'':!data.auto?W('简报自动执行已关闭。可在任务设置中调整。','Automatic briefs are disabled in task settings.'):
    data.plan?W('仅汇总新增记录，在这台电脑运行','Only new records are included on this device'):
    !verified?W('先运行一次，确认结果后再开启定时','Review a one-off run before scheduling'):W('已试跑，可开启定时','Trial complete. Ready to schedule.'));
  $('briefNotice').innerHTML=`<p class="${status?'brief-problem':''}">${esc(notice)}</p>`+
    (preview?.limited?`<p>${W('仅选取最近 200 条','Up to 200 recent messages are included')}</p>`:'')+
    (status?`<button type="button" class="nds-link" onclick="briefEnter()">${W('重新读取','Reload')}</button>`:'');
  const act=(cmd,label,primary,off=false)=>`<button type="button" class="${primary?'btn-ok':'ghost-pill'}" ${b.busy||off?'disabled':''} onclick="briefPlanAct('${cmd}')">${label}</button>`;
  const blocked=loading||!preview||!n||!spec.time;
  $('briefFoot').innerHTML=data.plan?act('cancel',W('取消定时','Cancel schedule'))+
    (data.plan==='on'?act('pause',W('暂停定时','Pause'),true):act('resume',W('恢复定时','Resume'),true,blocked||!data.auto)):
    act('run',b.failed?W('重试一次','Retry'):W('单次运行','Run once'),!verified,blocked)+
    act('start',W('开启定时','Schedule'),verified,blocked||!data.auto||!verified||!!b.failed);
}
async function briefRecall(b,run,focus=true){
  if(!run||!briefLive(b))return;
  const seq=++b.history;
  b.run=+run;b.result=null;b.readError='';briefRuns(b);
  try{
    const out=await briefRequest(b,'read',{run:+run});
    if(briefLive(b)&&seq===b.history)b.result=out;
  }catch(e){if(briefLive(b)&&seq===b.history)b.readError=e.message;}
  if(!briefLive(b)||seq!==b.history)return;
  briefRuns(b);
  if(focus){$('briefRuns').focus({preventScroll:true});$('briefRuns').scrollIntoView({block:'start'});}
}
function briefRuns(b){
  const runs=b.data.runs,el=$('briefRuns');
  el.hidden=!runs.length;
  if(!runs.length)return;
  const options=runs.map(r=>[r.id,[briefTime(r.at,r.spec.zone),r.automatic?W('定时','Scheduled'):W('单次','Manual'),W(`${r.count} 条`,`${r.count} records`)].join(' · ')]);
  const result=b.result;
  let body='';
  if(b.readError)body=`<p class="brief-problem" role="alert">${esc(b.readError)}</p>`;
  else if(!result)body=tmLoadingState();
  else{
    const {items,spec}=result;
    body=`<p>${esc(spec.sources.map(k=>briefName(b,k)).join(W('、',', ')))} · ${spec.period==='today'?W('当天','Today'):W('最近两天','Last two days')}</p>`;
    if(result.missing)body+=`<p>${W(`${result.missing} 条原话已不可用`,`${result.missing} messages are unavailable`)}</p>`;
    if(!items.length&&!result.missing)body+=`<p>${W('没有新内容，本次未生成简报','Nothing new. No brief was generated.')}</p>`;
    if(items.length){
      body+=`<h3>${W('每日工作简报','Daily work brief')}</h3><small>${W('每组摘录最近一条，点击人名回看原话','Latest message per chat. Select a name for the original.')}</small>`;
      spec.sources.forEach((key,i)=>{
        const sources=items.map((row,index)=>({row,index})).filter(x=>x.row.group===i);
        if(!sources.length)return;
        body+=`<div class="brief-result"><b translate="no">${esc(briefName(b,key))}</b>
          <p translate="no">${esc(sources[0].row.text||W('媒体消息','Media'))}</p><div>
          ${sources.map(({row,index})=>`<button type="button" class="nds-link" onclick="briefOpenQuote('history',${index})">
            ${esc(row.author||W('查看原话','Message'))} · ${esc(briefTime(row.time,spec.zone,true))} ${ndsIcon('arrow')}</button>`).join('')}
          </div></div>`;
      });
      body+=`<button type="button" class="ghost-pill" onclick="reportEnter(${Number(b.run)})">${ndsIcon('send')} ${W('外发与导出','Delivery and export')}</button>`;
    }
  }
  el.innerHTML=`<div class="brief-line"><h3>${W('运行记录','Run history')}</h3>
    <small>${W(`最近 ${runs.length} 次`,`Last ${runs.length} runs`)}</small></div>
    <label>${W('查看简报','View brief')}<nt-select id="briefRun" onchange="briefRecall(briefDesk,this.value)">${briefOptions(options,b.run||runs[0].id)}</nt-select></label>${body}`;
}
async function briefPlanAct(action){
  const b=briefDesk;if(!briefLive(b)||b.busy)return;
  if(action==='run'&&(!b.preview||b.loading||b.data.plan))return;
  if(action==='start'&&!briefVerified(b))return;
  const spec=structuredClone(b.spec),revision=b.data.rev;
  b.busy=true;b.failed=b.message='';briefDraw(b);
  let current;
  try{
    if(['start','resume','cancel'].includes(action)){
      const cancel=action==='cancel';
      const ok=await askPop(null,{title:cancel?W('取消定时？','Cancel schedule?'):W('确认定期简报','Confirm scheduled brief'),
        msg:cancel?W('不再自动运行，历史简报保留','Stop automatic runs. Keep run history.'):
          W(`每天 ${spec.time} 在这台电脑整理 ${spec.sources.length} 个群聊。首次执行 ${briefTime(b.preview.next,spec.zone)}。仅本人可见，不自动推送。`,
            `Run daily at ${spec.time} on this device for ${spec.sources.length} chats. First run ${briefTime(b.preview.next,spec.zone)}. Private, without delivery.`),
        input:false,ok:cancel?W('取消定时','Cancel schedule'):W('确认开启','Confirm')});
      if(ok===null||!briefLive(b))return;
    }
    const data=await briefRequest(b,action==='run'?'run':'plan',{spec,revision,change:action,approved:true});
    if(!briefLive(b))return;
    b.data={...b.data,...data};
    if(action==='run')current=data.runs[0]?.id;
    b.message=action==='cancel'?W('定时已取消，运行记录保留','Schedule cancelled. History kept.'):'';
  }catch(e){if(briefLive(b))b.failed=e.message;}
  finally{
    b.busy=false;
    if(briefLive(b)){
      briefDraw(b);
      if(current)await briefRecall(b,current);
    }
  }
}
// 简报设置收在按钮里（只有这一张）
function inPanel() {
  if(!$('briefDesk').hidden)briefArchive();
  const el = $('cardDigest'), open = el.hidden;
  el.hidden = !open;
  $('inDgBtn').setAttribute('aria-expanded', open);
  ndsBriefState();
  if (open) el.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
}
// 洞察页开着时，等待中的任务随轮询更新进度；有任务完成就整页重载一次
async function inTickJobs() {
  const list = ins, generation = teamPageGeneration;
  if (!list || inPoll || $('inRes').hasAttribute('aria-busy') || $('inRes').querySelector('[data-in-retry]')) return;
  const ws = list.jobs.filter(j => j.status === 'waiting' || (j.run && !j.run.error));
  if (!ws.length) return;
  inPoll = ws;
  const got = await Promise.all(ws.map(j => req('/api/insights/job?id=' + j.id).catch(() => null)));
  if (inPoll !== ws) return;
  inPoll = null;
  if (list !== ins || generation !== teamPageGeneration || view !== 'in') return;
  if (got.some((g,i) => g && (g.id !== ws[i].id || g.updated !== ws[i].updated))) return loadInsights();
  got.forEach((g,i) => { if (g) Object.assign(ws[i], { progress: g.progress, run: g.run }); });
  renderInJobs();
}
// 简易 Markdown：标题、列表、加粗、段落；先整体转义
const artifactLinks = s => s.replace(/\[([^\]]+)\]\((\/api\/bot\/artifacts\?id=([0-9a-f]{32}))\)/g, (_,label,url,id)=>`<button type="button" class="olink bc-artifact-file" onclick="bcArtifactOpen('${id}')">${label.replace(/<\/?b>/g,'').replace(/^(?:下载|Download)\s*/i,'')}</button>`);
// 行内写法（传进来的已经转义过；成品页的 pieces.rs inline_html 同一套规则）：代码先摘出来，里面的星号原样；
// 单星号 = 斜体，两边贴着字才算：「3 * 4」、通配符、网址、角标（「价格*、数量*」）不动
const mdInl = t => {
  const c = [];
  return t.replace(/(`+)(.+?)\1(?!`)/g, (_, q, x) => `\x02${c.push(x.trim()) - 1}\x02`)
    .replace(/\*\*(.+?)\*\*/g, '<b>$1</b>').replace(/(^|[^*\w/=])\*([^*\s.,、，。；：）)](?:[^*]*[^*\s])?)\*(?![*\w/=])/g, '$1<i>$2</i>').replace(/~~(\S(?:.*?\S)?)~~/g, '<s>$1</s>')
    .replace(/\x02(\d+)\x02/g, (_, i) => `<code class="md">${c[i]}</code>`);
};
// 列表项里的「[x] 做完了」「[ ] 还没做」：拆成 [勾选框, 后面的字]；不是就 null
const mdTick = t => {
  const m = t.match(/^\[([ xX])\]\s+(.*)$/), no = m?.[1] === ' ';
  return m && [`<i${no ? '' : ' class="on"'} role="img" aria-label="${no ? L(['未完成', 'To do']) : L(['已完成', 'Done'])}"></i>`, m[2]];
};
// 逐行问在不在代码块里：0 外面，1 开头那行，2 里面，3 收尾那行。
// 里面再开的带着语言名，光秃秃的记号先给它收尾（AI 常把一整段 Markdown 连同里面的代码块再包一层）
const mdFence = () => {
  let mark = '', deep = 0;
  return l => {
    const f = l.match(/^\s*(`{3,}|~{3,})([^`]*)$/);
    if (!mark) { if (f) { mark = f[1]; deep = 0; } return f ? 1 : 0; }
    if (!f?.[1].startsWith(mark)) return 2;
    if (f[2].trim()) deep++; else if (deep) deep--; else { mark = ''; return 3; }
    return 2;
  };
};
// 行内代码、代码块、有序列表真正渲染（原来反引号原样显示、路径和命令混在正文里，「1. 2. 3.」变成圆点）。
// 编号照原文写死在 value 上：夹在中间的小点也是同一个列表里的项，让浏览器自己数会数成 1、6、9
const mdLite = s => mdLines(esc(s || '').split('\n'));
function mdLines(lines) {
  const out = [];
  let list = '', pre = null, pad = 0, gap = false, ind = [];   // pad：代码块缩进几格；ind：各层列表从第几格开始
  const fen = mdFence();
  const inl = t => artifactLinks(mdInl(t));
  const close = () => { if (list) { out.push(`</${list}>`); list = ''; } };
  for (let i = 0; i < lines.length; i++) {
    const raw = lines[i], at = raw.replace(/\t/g, '    ').search(/[^ ]/), k = fen(raw);
    if (k === 1) { close(); pre = []; pad = at; }
    else if (k === 2) pre.push(raw.slice(Math.max(0, Math.min(pad, at))));
    else if (k === 3) { out.push(`<pre class="md">${pre.join('\n')}</pre>`); pre = null; }
    if (k) continue;
    if (!raw.trim()) { gap = true; continue; }
    const li = raw.match(/^\s*(?:([-*])|(\d+)\.)\s+(.*)$/), h = raw.match(/^(#{1,6})\s+(.*)$/), kind = li ? (li[1] ? 'ul' : 'ol') : '', sub = !!list && at > 1;   // 缩进的行归上一项：小点退一格，字接在它后面
    if (list && !sub && (gap || kind !== list)) close();
    gap = false;
    if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(raw)) { close(); out.push('<hr>'); }
    else if (/^\s*&gt;/.test(raw)) {   // 引用：连着的几行合成一块，里面的列表、代码照样画
      const q = []; for (; /^\s*&gt;/.test(lines[i] || ''); i++) q.push(lines[i].replace(/^\s*&gt; ?/, ''));
      i--; close(); out.push(`<blockquote>${mdLines(q)}</blockquote>`);
    }
    else if (h) { const n = h[1].length < 3 ? 3 : 4; out.push(`<h${n}>${inl(h[2])}</h${n}>`); }
    else if (li) {
      if (!list) { out.push(`<${list = kind}>`); ind = [at]; }
      while (ind.length > 1 && at < ind.at(-1)) ind.pop();
      if (at > ind.at(-1) + 1) ind.push(at);
      const box = mdTick(li[3]), cls = [ind.length > 1 && 'l' + Math.min(3, ind.length), box && 'ck'].filter(Boolean).join(' ');
      out.push(`<li${li[2] ? ` value="${li[2]}"` : ''}${cls ? ` class="${cls}"` : ''}>${box ? box[0] : ''}${inl(box ? box[1] : li[3])}</li>`);
    }
    else if (sub) out.push(`${out.pop().slice(0, -5)}<br>${inl(raw.trim())}</li>`);
    else out.push(`<p>${inl(raw)}</p>`);
  }
  close();
  if (pre) out.push(`<pre class="md">${pre.join('\n')}</pre>`);
  return out.join('');
}
const inCanRun = c => !!c?.managed || !!c?.model && (c.has_key || /^http:\/\/(localhost|127\.0\.0\.1)[:/]/.test(c.base_url));
const IN_SVG = {
  bot: '<rect x="4" y="8" width="16" height="12" rx="3"/><path d="M12 4v4M9 13h.01M15 13h.01M9 17h6"/>',
  spark: '<path d="M12 3l1.8 5.2L19 10l-5.2 1.8L12 17l-1.8-5.2L5 10l5.2-1.8z"/><path d="M19 15l.8 2.2L22 18l-2.2.8L19 21l-.8-2.2L16 18l2.2-.8z"/>',
};
const inIcon = k => `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${IN_SVG[k]}</svg>`;
// 没在跑、也没交回：两个大按钮二选一（点一下就知道怎么做，不要一堆说明）
function inChoose(j, llm) {
  const can = inCanRun(llm);
  return `<div class="in-choose">
    <button class="in-opt" onclick="inCopyPrompt(this)">${inIcon('bot')}<b>${L(['交给我的 AI', 'Hand to my AI'])}</b><span>${L(['复制指令', 'Copy prompt'])}</span></button>
    <button class="in-opt pri" onclick="${can ? `inUseModel(false,${j.id})` : "llmOpen()"}">${inIcon('spark')}<b>${can ? L(['用我的模型', 'Use my model']) : L(['配置我的模型', 'Set up my model'])}</b><span translate="no">${can ? esc(llm.model) : L(['填写一次 Key，之后自动处理', 'Add a key once, then it runs itself'])}</span></button>
  <pre hidden>${esc(j.prompt)}</pre></div>`;
}
async function inCopyPrompt(btn) {
  await navigator.clipboard.writeText(btn.closest('.in-choose').querySelector('pre').textContent);
  btn.querySelector('span').textContent = L(['已复制', 'Copied']);
  btn.classList.add('ok');
}
// 结果页：一句话结论 → 强弱 / 类别两张小图 → 重点大卡 → 其他折叠行 → 完整报告折叠
// 要点正文：一条一行，不露列表符号
const inMark = t => esc(String(t || '').replace(/(^|\n)\s*[-*•]\s+/g, '$1').trim()).replace(/\*\*(.+?)\*\*/g, '<mark>$1</mark>').replace(/\n+/g, '<br>');
const LEVEL = { high: ['强信号', 'Strong'], mid: ['值得关注', 'Watch'], low: ['零星', 'Weak'] };
// 一句原话：点开回到原文（洞察弹窗与首页结论卡共用）
const inQuote = q => `<a tabindex="0" title="${esc(q.quote || '')}" onclick="openThread({platform:${jsq(q.platform)},kind:${jsq(q.kind)},id:${jsq(q.id)}})"><q>${q.stance === 'against' ? `<b class="in-anti">${L(['反方', 'Against'])}</b>` : ''}${wxEmo(esc(q.quote || q.id))}</q><span class="p">${appIco(appOf(q.platform, q.kind), 'xs')} ${esc(appOf(q.platform, q.kind).name)} ›</span></a>`;
// 定时分析：盯着这次的范围，每周只分析新进来的内容，结论进简报；简报、勾选的几条内容不能定时
const inWatchRow = j => j.scenario === 'brief' || j.scope?.items?.length ? '' : `<label class="pf-sw" style="margin-top:var(--sp-3)">
  <span class="track${j.watching ? ' on' : ''}" role="switch" aria-checked="${!!j.watching}" tabindex="0" onclick="inWatch(${j.id},this)" onkeydown="if(event.key===' '||event.key==='Enter'){event.preventDefault();this.click()}"><span class="knob"></span></span>
  ${L(['每周自动分析新内容，结论进简报', 'Weekly: analyze new items into the brief'])}</label>`;
async function inWatch(id, el) {
  // 开关已由全局点击当帧翻过去，按翻过去的样子提交
  const on = el.classList.contains('on');
  try { await postJ('/api/insights/watch', { job_id: id, on }); } catch (e) {
    if (el.isConnected) { el.classList.toggle('on', !on); el.setAttribute('aria-checked', String(!on)); }
    toast(e.message); return;
  }
  toast(on ? L(['已开启每周分析', 'Weekly analysis on'])
    : L(['已关闭每周分析', 'Weekly analysis off']));
}
function inDone(j, llm, running) {
  const n = inCnt, es = inLevels(j), max = Math.max(0, ...es.map(n));
  const hi = es.filter(e => e.lv === 'high'), rest = es.filter(e => e.lv !== 'high');
  const many = max > 1;   // 每条都只被提到 1 次（如只分析了一条内容）时次数没有信息量，不显示
  const quotes = es.reduce((a, e) => a + e.evidence.length, 0);
  const head = j.headline || (j.report || '').replace(/[#>*`]/g, '').trim().split(/(?<=[。！？.!?])\s*/)[0] || j.title;
  // 印证度：几个平台、几人提及；有反方说法要让人看见
  const sup = e => e.support ? `<span class="in-sup">${L([`${e.support.platforms} 个平台 · ${e.support.people} 人提及`, `${e.support.platforms} platforms · ${e.support.people} people`])}${e.support.against ? ` · <b>${L([`${e.support.against} 条反方说法`, `${e.support.against} opposing`])}</b>` : ''}</span>` : '';
  const tagOf = e => e.tag ? `<span class="in-tag">${esc(e.tag)}</span>` : '';
  // 人的判断：只有「这条不对」，可补一句；以前已采纳的标「已采纳」。AI 读得到、改不了
  const vdOf = e => e.verdict ? `<span class="stt${e.verdict.verdict === 'adopt' ? ' on' : ''}">${L(e.verdict.verdict === 'adopt' ? ['已采纳', 'Adopted earlier'] : ['已标记有误', 'Marked wrong'])}</span>` : '';
  const vd = e => `<div class="in-vd">${e.verdict?.verdict === 'reject'
    ? `${vdOf(e)}${e.verdict.note ? `<span class="nt" translate="no" title="${esc(e.verdict.note)}">${esc(e.verdict.note)}</span>` : ''}<span class="grow"></span><a href="#" class="olink" onclick="event.preventDefault();inVerdict(${e.rank},null)">${L(['撤销', 'Undo'])}</a>`
    : `${vdOf(e)}<span class="grow"></span>${wkMore(`<button class="ghost" onclick="inVerdict(${e.rank},'reject')">${L(['标记有误…', 'This is wrong…'])}</button>`)}`}</div>`;
  // 小图一：强弱分布（堆叠条）；小图二：类别（横条，按提到次数）
  const cnt = k => es.filter(e => e.lv === k).length;
  const tags = {};
  es.forEach(e => { if (e.tag) tags[e.tag] = (tags[e.tag] || 0) + n(e); });
  const tagRows = Object.entries(tags).sort((a, b) => b[1] - a[1]), tmax = Math.max(1, ...tagRows.map(x => x[1]));
  return `<section class="in-hero">
      
      <h2 translate="no">${inMark(head)}</h2>
      <div class="in-meta"><span><b>${es.length}</b> ${L(['条结论', 'findings'])}</span><span class="hi"><b>${hi.length}</b> ${L(['条强信号', 'strong'])}</span>
        <span><b>${quotes}</b> ${L(['条原话', 'quotes'])} <em>✓ ${L(['逐字核对', 'verified'])}</em></span><span>${L([`来自 ${j.contents} 条内容 · ${j.comments} 条评论`, `from ${j.contents} posts · ${j.comments} comments`])}</span>
        ${j.dropped ? `<span class="in-drop">${L([`另有 ${j.dropped} 条引用与原文不符，已丢弃`, `${j.dropped} more quotes didn't match the source and were dropped`])}</span>` : ''}</div>
    ${inWatchRow(j)}</section>
    ${es.length ? `<div class="in-charts${tagRows.length ? '' : ' one'}">
      <div class="in-chart"><span class="lb">${L(['信号强弱', 'Signal strength'])}</span>
        <div class="in-stack">${['high', 'mid', 'low'].map(k => cnt(k) ? `<i class="lv-${k}" style="flex:${cnt(k)}"></i>` : '').join('')}</div>
        <div class="in-leg">${['high', 'mid', 'low'].map(k => `<span><i class="lv-${k}"></i>${L(LEVEL[k])} <b>${cnt(k)}</b></span>`).join('')}</div></div>
      ${tagRows.length ? `<div class="in-chart"><span class="lb">${L(['类别', 'Kinds'])}</span>
        ${tagRows.slice(0, 5).map(([t, c]) => `<div class="in-hbar"><span translate="no">${esc(t)}</span><span class="bar"><i style="width:${(c / tmax * 100).toFixed(1)}%"></i></span><b>${c}</b></div>`).join('')}</div>` : ''}
    </div>` : ''}
    ${hi.length ? `<h3 class="in-sec">${L(['重点', 'Act on these'])}</h3>${hi.map(e => `<article class="in-key">
        <div class="top"><span class="in-lv lv-high">${L(LEVEL.high)}</span>${tagOf(e)}<span class="grow"></span>${many ? `<span class="num"><b>${n(e)}</b> ${L(['次提到', 'mentions'])}</span>` : ''}</div>
        <h4 translate="no">${esc(e.title)}</h4>${sup(e)}
        ${e.detail ? `<p translate="no">${inMark(e.detail)}</p>` : ''}
        <div class="in-ev" translate="no">${e.evidence.slice(0, 3).map(inQuote).join('')}${e.evidence.length > 3 ? `<details><summary>${L([`其余 ${e.evidence.length - 3} 条`, `${e.evidence.length - 3} more`])}</summary>${e.evidence.slice(3).map(inQuote).join('')}</details>` : ''}</div>
        ${vd(e)}
      </article>`).join('')}` : ''}
    ${rest.length ? `<h3 class="in-sec">${L(['其他', 'Others'])}</h3><div class="in-rest">${rest.map(e => `<details>
        <summary><span class="in-lv lv-${e.lv}">${L(LEVEL[e.lv])}</span>${tagOf(e)}<b translate="no">${esc(e.title)}</b>${vdOf(e)}${many ? `<span class="num">${n(e)}</span>` : ''}</summary>
        ${sup(e) ? `<p>${sup(e)}</p>` : ''}${e.detail ? `<p translate="no">${inMark(e.detail)}</p>` : ''}<div class="in-ev" translate="no">${e.evidence.map(inQuote).join('')}</div>${vd(e)}</details>`).join('')}</div>` : ''}
    ${!es.length ? `<div class="empty">${L(['暂无结论', 'No findings'])}</div>` : ''}
    ${j.report ? `<details class="in-full"><summary>${L(['完整报告', 'Full report'])}</summary><div class="in-md" translate="no">${mdLite(j.report)}</div></details>` : ''}
    ${inBy(j, llm, running)}`;
}
// 结果底部一行（从 inDone 拆出，洞察页与小窗弹窗共用）：谁处理的 · 多久前 · 重新处理（去掉「推送采纳的 N 条」）
function inBy(j, llm, running) {
  // 简报由程序拼成：没有「重新处理」；处理方写「囤囤鼠」
  if (j.scenario === 'brief') return `<div class="in-by sub"><span translate="no">${esc(aiBy(j.executor))}</span> · ${fmtAgo(j.updated)}</div>`;
  return `<div class="in-by sub"><span translate="no">${esc(aiBy(j.executor))}</span> · ${fmtAgo(j.updated)}${inCanRun(llm) && !running ? ` · <a class="olink" href="#" onclick="event.preventDefault();inUseModel(true,${j.id})">${L(['重新处理', 'Re-run'])}</a>` : ''}</div>`;
}
// 这条不对（只留这一种判断，存成 reject），可补一句；v = null 是撤销。洞察页、小窗弹窗和首页结论卡共用
async function verdictSet(job_id, title, v) {
  let note = '';
  if (v) {
    note = await askPop(document.activeElement, { title: L(['标记有误', 'This is wrong']),
      msg: L(['移至末尾，可补充原因', 'Moves to the bottom; add a reason if you like']),
      placeholder: L(['例如：这是刷量评论', 'e.g. these comments look fake']), area: true, ok: L(['标记有误', 'Mark wrong']) });
    if (note === null) return false;
  }
  const r = await post('/api/insights/verdict', { job_id, title, verdict: v, note });
  if (r.error) toast(r.error);
  return !r.error;
}
async function inVerdict(rank, v) {
  const e = inJob?.entries.find(x => x.rank === rank);
  if (e && await verdictSet(inJob.id, e.title, v)) { openIn(inJob.id); if (inSel === inJob.id) inLoadSel(true); }
}
// 完整窗口：跳到洞察页并选中这一次（方案 7.3：弹窗和页面重复）；小窗没有洞察页，仍开弹窗
function inGo(id) {
  ++inDialogSeq;
  if (dlgIn.open) dlgIn.close();
  if (inSelJ?.id !== id) {
    ++inSelectSeq; inReadWait(); put($('inJsw'), '');
  }
  inSel = id; inF = { lv: '', plat: '' }; inOrd = null;
  briefShowArchive();
  pgTo({ top: 0, behavior: 'smooth' });
}
async function openIn(id, quiet) {
  if (!quiet && !fcMQ.matches) return inGo(id);
  if (quiet && (!dlgIn.open || inCur !== id)) return;
  const seq = ++inDialogSeq, generation = teamPageGeneration, wasOpen = dlgIn.open;
  const live = () => seq === inDialogSeq && generation === teamPageGeneration && (!wasOpen || dlgIn.open);
  const llmP = req('/api/llm').catch(() => null);
  let j;
  try {
    j = await req('/api/insights/job?id=' + id);
    if (j?.id !== id || (j.status === 'done' && !Array.isArray(j.entries))) throw new Error(L(['无法读取这份简报', 'Could not load this brief']));
  } catch (e) {
    if (!live()) return;
    if (wasOpen && inCur === id && [401,403,404].includes(e.status)) {
      inDropDialog();
    }
    if (!quiet || !dlgIn.open) toast(e.message);
    return;
  }
  if (!live()) return;
  const key = x => x && `${x.status}|${x.updated}|${x.run ? (x.run.error ? 'e' : 'r') : ''}|${x.progress ? 1 : 0}`;
  if (quiet && inJob && inJob.updated !== j.updated) loadInsights();
  // 还在等 / 模型还在跑：只更新状态与进度，不重绘正文
  if (quiet && key(inJob) === key(j)) { inJob = j; put($('inStt'), inStt(j)); put($('inProg'), inProg(j)); return; }
  const llm = await llmP, running = j.run && !j.run.error;
  if (!live()) return;
  inCur = id; inJob = j;
  $('inDialogTitle').textContent = `#${j.id} ${inTitle(j)}`;
  put($('inStt'), inStt(j));
  put($('inBody'), `<div class="in-prog" id="inProg">${inProg(j)}</div>` + (j.status === 'done' ? inDone(j, llm, running)
    : running || j.progress ? '' : inChoose(j, llm)));
  if (!dlgIn.open) dlgIn.showModal();
}
async function inUseModel(again, id = inCur) {
  let c;
  try { c = await req('/api/llm'); } catch (e) { return toast(e.message); }
  const j = (inJob?.id === id && inJob) || ins?.jobs.find(x => x.id === id) || inSelJ, consent = !c.consented;
  if (consent || again) {
    const msg = [consent ? L([`${j.contents} 条内容与 ${j.comments} 条评论将发送到 ${c.to || c.base_url}（${c.model}），按你的 Key 计费`, `${j.contents} posts and ${j.comments} comments go to ${c.to || c.base_url} (${c.model}), billed to your key`]) : '',
      again ? L(['完成后替换当前结论与报告', 'Replaces the current findings when done']) : ''].filter(Boolean).join('\n');
    const ok = await ask({ title: L(['用我的模型', 'Run on my model']), msg, input: false, ok: L(['开始', 'Start']) });
    if (ok === null) return;
  }
  try { await postJ('/api/insights/run', { id, consent }); } catch (e) { return toast(e.message); }
  if (dlgIn.open) openIn(id);
  loadInsights();
}
// 设置 → 模型：Key 只显示是否已存与末 4 位，留空保存 = 不改
let llmCfg;
