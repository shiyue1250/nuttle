// 阅读页从哪来回哪去，回去时回到原来的滚动位置。
// 第三阶段：阅读页可以一层层往下读（稿件 → 引用的方案），rdStack 记每一层的对象、滚动位置和点开它的那一行；
// 返回先退一层（恢复位置与焦点），退到底才回来源页。读取失败不推新层，上一层不动
let rdFrom = 'wk', rdY = 0, rdStack = [], rdSeq = 0, rdEl = null, rdBacking = false;   // rdEl：在来源页点开阅读页的那个控件，退到底时焦点回到它
const rdCl = new Map();   // 本次阅读里读过的方案：编号 → 方案；null = 已删除
async function rdBack() {
  rdSeq++;   // 还在路上的「打开方案」作废
  if (rdStack.length > 1) {
    rdStack.pop();
    const p = rdStack.at(-1);
    if (p.t === 'out') await wkOutShow(p.o); else rdClaimRender(p.c);
    pgTo(0, p.y || 0);
    if (p.focus) document.querySelector(p.focus)?.focus({ preventScroll: true });
    return;
  }
  const y = rdY, el = rdEl; rdStack = []; rdBacking = true; tab(rdFrom); rdBacking = false;
  const from = rdFrom;
  requestAnimationFrame(() => { pgTo(0, y); if (from === 'kb' && kbSc() === $('kbMain')) $('kbMain').scrollTop = kbY;   // 宽屏知识页是 #kbMain 在滚
    (el?.isConnected ? el : el?.dataset?.oid && document.querySelector(`#page-${view} [data-oid="${el.dataset.oid}"]`))?.focus?.({ preventScroll: true }); });
}
function rdBackLabel() {
  const p = rdStack.at(-2);
  if (p) return '‹ ' + (p.t === 'claim' ? L([`方案 #${p.c.id}`, `Solution #${p.c.id}`]) : p.o.kind !== 'client_report' && wkHead(p.o.body) || L(WK_OUT[p.o.kind] || [p.o.kind, p.o.kind]));
  if(rdFrom==='pj'&&pjReport)return '‹ '+W('项目周报','Project report');
  return '‹ ' + (rdFrom === 'wk' && wkPage?.project?.name || rdFrom === 'kb' && kbPg?.topic?.name
    || L({ wk: ['项目', 'Projects'], ov: ['此刻', 'Now'], bot: ['Bot', 'Bot'], kb: ['经验', 'Experience'] }[rdFrom] || ['返回', 'Back']));
}
async function rdClaimsGet(ids) {
  const miss = ids.filter(i => !rdCl.has(i));
  if (miss.length) {
    const r = await req('/api/kb/claims?ids=' + miss.join(','));
    for (const c of r.claims) rdCl.set(c.id, c);
    for (const i of miss) if (!rdCl.has(i)) rdCl.set(i, null);
  }
  return ids.map(i => rdCl.get(i));
}
// 打开一条方案：从稿件的引用依据点进来是往下一层；从知识页点进来是新开一摞（返回回知识主题）
async function rdClaim(id, el) {
  const seq = ++rdSeq;
  if (view !== 'rd') rdCl.clear();
  let c;
  try { [c] = await rdClaimsGet([id]); } catch { return toast('✗ ' + L(['方案读取失败，可重试', 'Could not load the solution — try again'])); }
  if (seq !== rdSeq) return;   // 连点了别的：只认最后一次
  if (!c) return toast(L(['该方案已删除，无法读取', 'This solution was deleted']));
  if (view !== 'rd') { rdFrom = view; rdY = pgY(); rdStack = []; rdEl = document.activeElement; }
  else if (rdStack.length) Object.assign(rdStack.at(-1), { y: pgY(), focus: el ? `[data-cid="${id}"]` : '' });
  rdStack.push({ t: 'claim', c });
  rdClaimRender(c);
  if (view !== 'rd') { dlgWx.open && dlgWx.close(); tab('rd'); }
  pgTo(0, 0);
}
function rdClaimRender(c) {
  const ev = c.evidence || [], ps = String(c.detail || '').split(/\n+|(?<=[。！？])/).map(x => x.trim()).filter(Boolean);
  $('rdBack').textContent = rdBackLabel(); $('rdBack').title = $('rdBack').textContent.slice(2);
  $('wkOutTitle').textContent = c.topic_name || L([`方案 #${c.id}`, `Solution #${c.id}`]);
  put($('wkOutMeta'), '');
  const badge = c.verdict === 'reject' ? L(['已标记有误', 'Marked wrong']) : c.status !== 'current' ? (c.superseded_by ? L([`已被 #${c.superseded_by} 取代`, `Replaced by #${c.superseded_by}`]) : L(['历史', 'History'])) : c.verdict === 'adopt' ? L(['已验证', 'Verified']) : L(['待核对', 'To review']);
  put($('wkOutLead'), '');
  $('wkOutFrame').hidden = true; $('wkOutDoc').hidden = false;
  put($('wkOutDoc'), `<h3>${esc(c.title)}</h3><div class="lk-mt"><span class="stt ${c.verdict === 'reject' ? 'bad' : c.verdict === 'adopt' ? 'on' : c.status === 'current' ? 'warn' : ''}">${badge}</span><span>${c.basis === 'inferred' ? L(['AI 推断', 'Inferred by AI']) : L(['来自原文', 'From the sources'])}</span><span>${kbDate(c.updated)}</span><span>#${c.id}</span></div>`
    + ps.map(p => `<p>${esc(p)}</p>`).join('')
    + (ev.length ? `<h4>${L(['原始出处', 'Sources'])}<span class="cnt">${ev.length}</span></h4>${ev.map(rdQuote).join('')}` : `<p class="sub">${L(['暂无可用原话', 'No quotes available'])}</p>`));
  put($('wkOutBasis'), ''); $('wkOutNote').textContent = '';
  // 从知识页直接打开的，返回就是知识页，不再放「在知识页打开」。已被取代的不再问它对不对，主按钮去看取代它的那条
  put($('wkOutActs'), (rdStack.length > 1 || rdFrom !== 'kb' ? `<button onclick="rdKb(${c.topic_id},${c.id})">${L(['在「经验」中打开', 'Open in Experience'])}</button>` : '')
    + (c.superseded_by && c.verdict !== 'reject' ? `<button class="btn-ok" onclick="rdClaim(${c.superseded_by},this)">${L([`查看 #${c.superseded_by}`, `Open #${c.superseded_by}`])}</button>` : `<button class="btn-ok" onclick="rdVerdict(${c.id},${c.verdict === 'adopt' ? 'null' : "'adopt'"})">${c.verdict === 'adopt' ? L(['✓ 已验证', '✓ Verified']) : L(['确认有效', 'Confirm'])}</button><button onclick="rdVerdict(${c.id},${c.verdict === 'reject' ? 'null' : "'reject'"})">${c.verdict === 'reject' ? L(['已标为有误', 'Marked wrong']) : L(['标为有误', 'Mark wrong'])}</button>`));
}
// 方案详情页头的两个判断：写回后重读这一条
async function rdVerdict(id, v) {
  const r = await post('/api/kb/verdict', { claim_id: id, verdict: v });
  if (r.error) return toast('✗ ' + r.error);
  rdCl.delete(id); kbPg = null; loadHome();
  const [c] = await rdClaimsGet([id]).catch(() => []);
  if (c && view === 'rd') rdClaimRender(c);
}
// 原话照录；超过 240 字先显示 8 行，「展开」看全文
const rdQuote = e => {
  const long = [...(e.quote || '')].length > 240;
  return `<figure class="rd-q"><blockquote${long ? ' class="long"' : ''} translate="no">${e.quote ? wxEmo(esc(e.quote)) : `<span class="sub">${L(['（未记录原话文字）', '(No text recorded)'])}</span>`}</blockquote>`
    + `<figcaption>${esc(srcKind(e.platform, e.kind))}${e.time ? ' · ' + esc(kbDate(e.time)) : ''}<span class="grow"></span>`
    + (long ? `<a role="button" tabindex="0" onkeydown="keyAct(event,this)" onclick="rdQuoteMore(this)">${L(['展开', 'Expand'])}</a>` : '')
    + `<a role="button" tabindex="0" onkeydown="keyAct(event,this)" data-q="${esc(e.quote || '')}" onclick="citeOpen();thCite={quote:this.dataset.q};openThread({platform:${jsq(e.platform)},kind:${jsq(e.kind)},id:${jsq(e.id)}${e.device ? `,device:${jsq(e.device)}` : ''}})">${L(['查看原文 ›', 'Open source ›'])}</a></figcaption></figure>`;
};
// 设置页「测试连接」：用已保存的主力模型发一次请求，报模型名与用时
async function llmPing(btn) {
  btn.disabled = true;
  try { const r = await postJ('/api/llm/test'); toast(L([`连接正常 · ${r.model} · ${(r.ms / 1000).toFixed(1)} 秒`, `Connected · ${r.model} · ${(r.ms / 1000).toFixed(1)} s`])); }
  catch (e) { toast('✗ ' + e.message); }
  btn.disabled = false;
}
function rdQuoteMore(a) { const f = a.closest('figure'); a.textContent = f.classList.toggle('open') ? L(['收起', 'Collapse']) : L(['展开', 'Expand']); }
function rdKb(topic, id) { kbSel = topic; kbFocus = id; kbPg = null; tab('kb'); }
// 稿件的「引用依据」：按主题分组；只写需要注意的（已删除 / 已被取代 / 标记有误）、AI 推断与原话条数
function rdRefsHtml(used, failed) {
  if (!used.length) return '';
  const by = new Map();
  for (const u of used) { const c = rdCl.get(u.id), t = c?.topic_name || u.topic || ''; by.has(t) ? by.get(t).push([u, c]) : by.set(t, [[u, c]]); }
  return `<h3 class="lk-h">${L(['引用依据', 'Sources'])}<span class="num">${used.length}</span></h3>`
    + (failed ? `<p class="lk-none">${L(['依据状态读取失败', 'Couldn’t load evidence status'])}</p>` : '')
    + [...by].map(([t, rs]) => `${by.size > 1 ? `<div class="rd-rg" translate="no">${esc(t)}</div>` : ''}` + rs.map(([u, c]) => {
      const f = [c === null ? `<em class="warn">${L(['已删除，无法读取', 'Deleted'])}</em>` : '', c && c.status !== 'current' ? `<em class="warn">${L(['已被取代', 'Superseded'])}</em>` : '',
        c?.verdict === 'reject' ? `<em class="warn">${L(['已标记有误', 'Marked wrong'])}</em>` : '', c?.basis === 'inferred' ? L(['AI 推断', 'Inferred']) : '',
        c ? L([`${(c.evidence || []).length} 条原话`, `${(c.evidence || []).length} quotes`]) : ''].filter(Boolean).join(' · ');
      return `<button type="button" class="lk-ln" data-cid="${u.id}" onclick="rdClaim(${u.id},this)"><span class="lk-x"><b translate="no">${esc(u.title)}</b>${f ? `<small>${f}</small>` : ''}</span></button>`;
    }).join('')).join('');
}
async function rdRefsFill(o) {
  const used = o.meta?.used || [];
  if (!used.length) return;
  let failed = false;
  try { await rdClaimsGet(used.map(u => u.id)); } catch { failed = true; }   // 失败照样可点，页上写明
  if (wkOutCur === o && $('rdRefs')) put($('rdRefs'), rdRefsHtml(used, failed));
}
function rdWeeklySources(o){
  if(o.kind!=='weekly'||!(o.project_id>0))return '';
  const picks=o.meta?.weekly_selection||[];
  const refs=(o.body||'').split('\n').map(line=>line.match(/^· (.+?)\s*\[#(\d+) V(\d+)\]$/)).filter(Boolean);
  const verified=refs.filter(r=>!Array.isArray(o.meta?.weekly_selection)||picks.some(v=>v[0]===+r[2]&&v[1]===+r[3]));
  const links=verified.map(m=>`<button type="button" class="lk-ln" onclick="dvOpen(${+m[2]},${+o.project_id},${+m[3]})"><span class="lk-x"><b translate="no">${esc(m[1])}</b><small>#${m[2]} · ${W('第 '+m[3]+' 版','V'+m[3])}</small></span></button>`).join('');
  return links&&`<h3 class="lk-h">${W('验收记录','Accepted versions')}<span class="num">${verified.length}</span></h3>${links}`;
}
async function wkOutShow(o, seq) {
  wkOutCur = o;
  if (view !== 'rd') { rdFrom = view; rdY = pgY(); rdStack = []; rdCl.clear(); rdEl = document.activeElement; }
  if (rdStack.at(-1)?.t === 'out') rdStack.at(-1).o = o; else rdStack = [{ t: 'out', o }];
  $('rdBack').textContent = rdBackLabel(); $('rdBack').title = $('rdBack').textContent.slice(2);
  const rep = o.kind === 'client_report', content = wkContent(o.kind), m = o.meta || {}, cp = m.copied || [];
  $('wkOutTitle').textContent = L(WK_OUT[o.kind] || [o.kind, o.kind]);
  const span = o.since ? fmtSpan(o.since, o.until - 1) : wkDay(o.until || o.created);
  put($('wkOutMeta'), `<span class="num">${esc(span)}</span>`
    + (o.status === 'delivered' ? `<span class="stt on">${L(['已交付', 'Delivered'])} · ${fmtAgo(o.delivered_at)}</span>` : `<span class="num">${L(['草稿', 'Draft'])}</span>`)
    + (content ? (cp.length ? `<span class="stt warn">${L([`${cp.length} 处直接引用原话`, `${cp.length} copied passages`])}</span>` : '') : '')
    + (rep ? `<span class="num">${L(['仅含有客户参与的会话', 'Client-facing chats only'])}</span>` : ''));
  // 开头一句（模型写的，AI 紫）：周报、我的周报、阶段总结、交付报告有；出稿和需求池没有
  const lead = !content && !rep && o.kind !== 'backlog';   // 交付报告自己带着开头语，在标题栏改
  put($('wkOutLead'), !lead ? '' : o.summary ? `<div class="wk-lead-b"><p>${esc(o.summary)}</p><button type="button" class="lk-more" onclick="wkOutResum(this)">${L(['修改', 'Edit'])}</button></div>`
    : `<button type="button" class="lk-more" onclick="wkOutResum(this)">${L(['添加开头语', 'Add an opening line'])}</button>`);
  $('wkOutDoc').hidden = rep; $('wkOutFrame').hidden = !rep;
  if (rep) $('wkOutFrame').srcdoc = o.body; else put($('wkOutDoc'), wkDocHtml(o));
  put($('wkOutBasis'), !content ? rdWeeklySources(o) : (cp.length ? `<h3 class="lk-h">${L(['发布前改写以下原话', 'Reword these before publishing'])}<span class="num">${cp.length}</span></h3>${cp.map(c => `<p class="wk-copied" translate="no">${esc(c)}</p>`).join('')}` : '')
    + `<div id="rdRefs">${rdRefsHtml(m.used || [], false)||`<p class="lk-none">${W('未附引用记录','No sources attached')}</p>`}</div>`);
  $('wkOutNote').textContent = content ? ''
    : rep ? ''
    : L(['复制、推送的文本不含原话', 'Copied or pushed text has no quotes']);
  if (!rep && !content && !wkPushT) wkPushT = (await fetch('/api/push').then(x => x.json()).catch(() => ({}))).targets?.filter(t => t.format !== 'feishu_bitable');
  put($('wkOutActs'), pcResumeControl(o.project_id)+(rep ? `<button onclick="wkOutResum(this)">${L(['开头语', 'Opening line'])}</button><button onclick="$('wkOutFrame').contentWindow.print()">${L(['打印 / 保存为 PDF', 'Print / Save as PDF'])}</button><button class="pri" onclick="wkOutDownload()">${L(['下载 HTML', 'Download HTML'])}</button>`
    : content ? `<button class="pri" onclick="wkOutCopy()">${L(['复制', 'Copy'])}</button>`
    : (wkPushT?.length ? `<details class="more"><summary>${L(['推送到…', 'Push to…'])}</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false">${wkPushT.map(t => `<button class="ghost" onclick="wkOutPush(this,${t.id})">${esc(t.name)}</button>`).join('')}</div></details>` : '')
      + `<button class="pri" onclick="wkOutCopy()">${L(['复制', 'Copy'])}</button>`));
  if (seq != null && seq !== rdSeq) return;   // 等推送目标时用户已去了别处
  if (view !== 'rd') { dlgWx.open && dlgWx.close(); tab('rd'); pgTo(0, 0); }   // 小窗里会话浮层盖在页面上，同 wkGo 先收起
  if (content) await rdRefsFill(o);   // 返回到稿件时要等它画完再恢复滚动位置
}
async function wkOutResum(btn) {
  const v = await askPop(btn, { title: L(['开头语', 'Opening line']), value: wkOutCur.summary || '', area: true, ok: L(['保存', 'Save']) });
  if (v === null) return;
  const r = await post('/api/work/output', { id: wkOutCur.id, summary: v.trim() });
  if (r.error) return toast('✗ ' + r.error);
  wkOutShow(r);
}
async function wkDeliver(via, extra) {
  const r = await post('/api/work/output/deliver', { id: wkOutCur.id, via, ...extra });
  if (r.error) return toast('✗ ' + r.error);
  wkOutCur.status = 'delivered'; wkOutCur.delivered_at = Math.floor(Date.now() / 1000);
  wkOutShow(wkOutCur); wkRefresh();
  return true;
}
const wkAsk = msg => toast(msg, { label: L(['标为已交付', 'Mark delivered']), run: () => wkDeliver(wkOutCur.kind === 'client_report' ? 'download' : 'copy') });
async function wkOutCopy() {
  await navigator.clipboard.writeText(wkOutCur.body);
  wkAsk(L(['已复制', 'Copied']));
}
function wkOutDownload() {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([wkOutCur.body], { type: 'text/html' }));
  a.download = `${(wkPage?.project?.name || 'report').replace(/[\\/:*?"<>|]/g, '')}-${L(['交付报告', 'delivery-report'])}.html`;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 5000);
  wkAsk(L(['已下载', 'Downloaded']));
}
async function wkOutPush(btn, id) {
  if (await wkDeliver('push', { push_id: id })) toast(L(['已推送并标为已交付', 'Pushed and marked delivered']));
}
// 在做页
// 并进团队项目的那份（任务 133 第 2 步）：打开时进团队看板——它的事项在那里和别人的合在一起；raw 才进本机这份（配置、笔记）
// 换项目：标题先写上名字，不让上一个项目的内容留着
const wkHold = (name, body) => put($('wkMain'), `<div class="sub-hd" data-bar><div class="sub-hd-l"><h2 class="sub-title" translate="no">${esc(name || '')}</h2></div></div>` + (body || tmLoadingState()));
const wkGo = (id, raw) => { bdWho = ''; const sh = !raw && id > 0 && tm?.shares?.['project:' + id]; if (sh?.parent && (tm.teams || []).some(t => t.id === sh.team && (t.projects || []).some(p => p.obj === sh.parent && p.readable))) return wkTmGo(sh.team, sh.parent); if (id === -1) { mwWk = null; mwSel = null; } wkLooseY = null; if (id !== wkCur) wkHold(id > 0 ? (pj?.projects || []).find(p => p.id === id)?.name : L(id ? ['我的周报', 'My weekly report'] : ['未归属', 'Not in a project'])); wkCur = id; wkTm = null; dlgWx.open && dlgWx.close(); tab('wk'); };
