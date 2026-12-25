// 我的周报（第二步）：一页里直接读，按周切换。三种状态：
// 本周没生成 → 实时概览（按事项记录算，不调模型、不能复制推送）；保存过 → 读保存的那份（有快照按分组；旧格式原文照旧 + 一行现状提示，不改原文）；
// 以前的周没生成 → 只给生成按钮，不拿今天的状态倒推那一周
// mwSel：本周看哪个（W05）——null = 当前概览，id = 那份保存的；从项目页进来回到当前概览，刚生成的停在新报告上
let mwWk = null, mwSeq = 0, mwCur = null, mwSel = null;
const mwMon = (t = Date.now() / 1000) => { const d = new Date(t * 1000); d.setHours(0, 0, 0, 0); d.setDate(d.getDate() - (d.getDay() + 6) % 7); return d / 1000; };
const mwEnd = s => { const d = new Date(s * 1000); d.setDate(d.getDate() + 7); return d / 1000; };
const mwSpan = s => `${wkDay(s)}–${wkDay(mwEnd(s) - 1)}`;
const mwOuts = s => (wkMine || []).filter(o => Math.abs(o.since - s) < 3600);   // 同一周可能有几版，新的在前
const mwStt = o => o.status === 'delivered' ? L(['已交付', 'Delivered']) : L(['草稿', 'Draft']);
const mwHm = t => { const d = new Date(t * 1000); return `${d.getMonth() + 1}/${d.getDate()} ${d.toTimeString().slice(0, 5)}`; };
function mwGo(s) { mwWk = s; mwSel = null; wkMinePage(); }
function mwView(id) { mwSel = id; wkMinePage(); }
async function wkMinePage() {
  const cur = mwMon();
  if (mwWk == null) mwWk = cur;
  const s = mwWk, u = mwEnd(s), outs = mwOuts(s), isCur = s === cur, seq = ++mwSeq;
  // 以前的周：有保存就读最新那份；本周：按切换看当前概览或选中的那份（找不到就回当前概览）
  const o = isCur ? (mwSel && outs.find(x => x.id === mwSel)) || null : outs[0];
  const sw = isCur && outs.length ? `<span class="seg mw-seg"><button class="${o ? '' : 'act'}" onclick="mwView(null)">${L(['当前概览', 'Live overview'])}</button><button class="${o ? 'act' : ''}" onclick="mwView(${outs[0].id})">${L([`已保存 ${outs.length} 份`, `Saved (${outs.length})`])}</button></span>` : '';
  wkPage = { items: [], outputs: wkMine };
  mwCur = null;
  const gen = t => `<button class="mini pri" onclick="mwGen(this)">${t}</button>`;
  if (o && !wkPushT) wkPushT = (await fetch('/api/push').then(x => x.json()).catch(() => ({}))).targets?.filter(t => t.format !== 'feishu_bitable') || [];
  if (seq !== mwSeq) return;
  const acts = o ? (wkPushT.length ? `<details class="more"><summary>${L(['推送到…', 'Push to…'])}</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false">${wkPushT.map(t => `<button class="ghost" onclick="mwPush(${t.id})">${esc(t.name)}</button>`).join('')}</div></details>` : '')
      + `<button class="mini pri" onclick="mwCopy()">${L(['复制', 'Copy'])}</button>`
      + wkMore(`<button class="ghost" onclick="mwResum(this.closest('details'))">${L(['修改开头语…', 'Edit opening line…'])}</button><button class="ghost" onclick="wkOutOpen(${o.id})">${L(['在阅读页打开', 'Open in reader'])}</button>`
        + `<button class="ghost" onclick="mwGen(this)">${L(['重新生成为新版本', 'Regenerate as a new version'])}</button>`
        + outs.slice(1).map(x => `<button class="ghost" onclick="wkOutOpen(${x.id})">${L(['旧版本 ', 'Earlier version '])}${mwHm(x.created)}</button>`).join(''))
    : isCur ? gen(outs.length ? L(['再生成一份', 'Write a new version']) : L(['生成本周周报', 'Write this week’s report'])) : '';
  mwTag = o ? `${L(['已保存', 'Saved'])} · ${mwStt(o)} · ${mwHm(o.created)} ${zu('生成')}` : '';
  put($('wkMain'), `<div class="sub-hd" data-bar><div class="sub-hd-l"><h2 class="sub-title">${L(['我的周报', 'My weekly report'])}</h2><span class="mw-nav"><button class="mini" onclick="mwGo(${mwMon(s - 4 * 86400)})" aria-label="${L(['上一周', 'Previous week'])}">‹</button><b>${mwSpan(s)}</b><button class="mini" onclick="mwGo(${u})" aria-label="${L(['下一周', 'Next week'])}"${u > cur ? ' disabled' : ''}>›</button></span></div><div class="sub-hd-r">${sw}${acts}</div></div>`
    + `<div class="lk-pg"><div class="pj-g mw"><div><section class="card pj-c" id="mwBody"><p class="sub">${L(['正在读取…', 'Loading…'])}</p></section></div><aside class="pj-side" id="mwSide">${mwHist(s, cur)}<div id="mwSideX"></div></aside></div></div>`);
  if (!o && !isCur) return put($('mwBody'), `<div class="mw-blank"><b>${L([`${mwSpan(s)} 没有保存的周报`, `No saved report for ${mwSpan(s)}`])}</b>`
    + `<p class="sub">${L(['未完成的事项按生成时的状态记', 'Open items are recorded as of generation'])}</p>${gen(L([`生成 ${mwSpan(s)} 周报`, `Write ${mwSpan(s)}`]))}</div>`);
  if (o) {
    const r = await fetch('/api/work/output?id=' + o.id).then(x => x.json()).catch(() => null);
    if (seq !== mwSeq || !$('mwBody')) return;
    if (!r || r.error) return put($('mwBody'), `<p class="sub">${L(['周报读取失败，可切换周次后重试', 'Could not load the report'])}</p>`);
    mwCur = r;
    if (r.meta?.mine) return mwFill(r.meta.mine, r);
    // 旧格式（没有快照）：原文照旧显示，上方一行现状提示
    const f = await fetch('/api/work/mine?id=' + o.id).then(x => x.json()).catch(() => null);
    if (seq !== mwSeq || !$('mwBody')) return;
    const note = f && f.total ? `<div class="mw-note">${L([`「接下来」共 ${f.total} 项，截至今天已完成 ${f.finished} 项（周报原文不变）`, `Status today (report unchanged): ${f.finished} of the ${f.total} “next” items are done`])}${f.left.length ? L(['；还剩：', '; still open: ']) + f.left.map(x => esc(x.title) + (x.status ? `${W('（',' (')}${wkSt(x.status)}${W('）',')')}` : '')).join(W('、', ', ')) : ''}</div>` : '';
    return put($('mwBody'), note + mwLead(r) + `<div class="wk-doc" translate="no">${wkDocHtml(r)}</div>`);
  }
  const d = await fetch(`/api/work/mine?since=${s}&until=${u}`).then(x => x.json()).catch(() => null);
  if (seq !== mwSeq || !$('mwBody')) return;
  if (!d || d.error) return put($('mwBody'), `<p class="sub">${L(['读取失败', 'Failed to load'])}${d?.error ? W('：', ': ') + esc(d.error) : ''}</p>`);
  mwFill(d, null);
}
// 开头一句：保存的是模型写的（紫）；实时概览是程序按数字拼的（灰），写明还没生成
let mwTag = '';
function mwLead(r) {
  return r.summary ? `<div class="mw-one"><small>${mwTag || L(['一句话', 'In short'])}</small><span translate="no">${esc(r.summary)}</span><a onclick="mwResum(this)" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['修改', 'Edit'])}</a></div>`
    : `<p class="mw-add"><a onclick="mwResum(this)" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['＋ 添加开头语', '+ Add an opening line'])}</a></p>`;
}
function mwFill(d, r) {
  const n = k => (d[k] || []).length, multi = new Set(['blocked', 'waiting', 'doing', 'raised', 'todo', 'accepted', 'delivered', 'done'].flatMap(k => (d[k] || []).map(v => v.project || ''))).size > 1;
  const due = v => v.due ? L([`排期 ${v.due.slice(5).replace('-', '/')}`, `due ${v.due.slice(5).replace('-', '/')}`]) : '';
  const pjName = v => v.project || L(['未归属', 'No project']);
  // 实时概览里的事项标题直接打开事项抽屉（W03）；保存的报告是那一周的记录，不链到今天的事项
  const ttl = v => r ? `<span class="t" translate="no">${esc(v.title)}</span>` : `<a class="t mw-it" role="button" tabindex="0" onclick="fuOpen(${v.id},${v.pid || 0})" onkeydown="keyAct(event,this)" translate="no">${esc(v.title)}</a>`;
  // 项目名：组里只有一个项目就写在组标题旁一次，混着几个项目才逐行写（整页只有一个项目时都不写）
  const sec = (title, list, row, sub = '') => {
    if (!list.length) return '';
    const one = new Set(list.map(v => v.project || '')).size === 1, pjRow = multi && !one;
    const li = v => { const [tag, m] = row(v); return `<li>${tag || ''}${ttl(v)}<span class="m">${esc([m, pjRow ? pjName(v) : ''].filter(Boolean).join(' · '))}</span></li>`; };
    const note = [multi && one ? pjName(list[0]) : '', sub].filter(Boolean).join(' · ');
    return `<div class="mw-sec"><h4>${title} <span class="n">${list.length}</span>${note ? `<small>${esc(note)}</small>` : ''}</h4><ul>${list.slice(0, 3).map(li).join('')}</ul>`
      + (list.length > 3 ? `<details class="mw-more"><summary><span class="o">${L([`其余 ${list.length - 3} 项`, `${list.length - 3} more`])}</span><span class="c">${L(['收起', 'Show less'])}</span></summary><ul>${list.slice(3).map(li).join('')}</ul></details>` : '') + '</div>';
  };
  const tg = (c, t) => `<span class="f-st ${c}">${t}</span>`;
  const byDay = l => Object.entries(l.reduce((a, v) => (a[wkDay(v.t)] = (a[wkDay(v.t)] || 0) + 1, a), {})).sort((a, b) => a[0].localeCompare(b[0], 'en', { numeric: true })).map(([k, c]) => L([`${k} ${c} 项`, `${k}: ${c}`])).join(' · ');
  const dated = (d.doing || []).filter(v => v.due).length;
  const say = [n('accepted') || n('delivered') ? L([`本周登记验收 ${n('accepted')} 项、交付 ${n('delivered')} 项`, `${n('accepted')} signed off and ${n('delivered')} delivered this week`]) : L(['本周没有登记验收或交付', 'Nothing signed off or delivered this week']),
    n('waiting') ? L([`现有 ${n('waiting')} 项等客户验收`, `${n('waiting')} awaiting sign-off`]) : '',
    n('doing') ? L([`${n('doing')} 项在做${dated ? `，其中 ${dated} 项有排期` : ''}`, `${n('doing')} in progress${dated ? `, ${dated} scheduled` : ''}`]) : '',
    n('blocked') ? L([`${n('blocked')} 项受阻`, `${n('blocked')} blocked`]) : ''].filter(Boolean).join(L(['；', '; '])) + L(['。', '.']);
  // 保存的周报：未完事项是生成那一刻的状态，一律写实际截止时间（补生成以前的周也照实写，不压成周末）
  const k = (v, t, c = '') => `<div class="${c}"><b>${v}</b><span>${t}</span></div>`, thisWk = Math.abs(d.since - mwMon()) < 3600;   // 以前的周不写「本周」
  put($('mwBody'), (r ? mwLead(r) : `<div class="mw-one prog"><small>${mwOuts(d.since).length ? L(['实时概览', 'Live overview']) : L(['实时概览 · 按事项记录计算，尚未生成', 'Live overview · from your records, not written yet'])}</small><span>${esc(say)}</span></div>`)
    + `<div class="mw-kcap"><span>${r ? L([`未完事项 · 截至 ${mwHm(d.at)}`, `Open items · as of ${mwHm(d.at)}`]) : L(['现在', 'Now'])}</span><span></span><span>${L([`${mwSpan(d.since)} 登记`, `Recorded ${mwSpan(d.since)}`])}</span></div>`
    + `<div class="mw-kpi">${k(n('blocked'), L(['受阻', 'Blocked']), n('blocked') ? 'hot' : '')}${k(n('waiting'), L(['等客户验收', 'Awaiting sign-off']))}${k(n('doing'), L(['在做', 'Doing']))}<div class="sep"></div>${k(n('accepted'), L(['验收', 'Signed off']))}${k(n('delivered'), L(['交付', 'Delivered']))}</div>`
    + sec(L(['要你处理', 'Needs you']), [...(d.blocked || []).map(v => ({ ...v, _b: 1 })), ...(d.todo || [])], v => [v._b ? tg('hot', L(['受阻', 'Blocked'])) : v.late ? tg('warn', L(['过期', 'Overdue'])) : tg('ok', L(['待办', 'To-do'])), v._b || !v.due ? '' : L([`${v.due.slice(5).replace('-', '/')} 前`, `by ${v.due.slice(5).replace('-', '/')}`])])
    + sec(L(['等客户验收', 'Awaiting sign-off']), d.waiting || [], v => ['', v.t ? L([`交付 ${wkDay(v.t)}`, `delivered ${wkDay(v.t)}`]) : ''])
    + sec(L(['在做', 'Doing']), d.doing || [], v => ['', due(v) || L(['未排期', 'no date'])])
    + sec(L(['要做', 'To do']), d.raised || [], v => ['', due(v)])
    + sec(thisWk ? L(['本周登记验收', 'Signed off this week']) : L(['登记验收', 'Signed off']), d.accepted || [], v => ['', wkDay(v.t)], L([`按登记时间：${byDay(d.accepted || [])}，含补登记`, `by record time: ${byDay(d.accepted || [])}`]))
    + sec(thisWk ? L(['本周登记交付', 'Delivered this week']) : L(['登记交付', 'Delivered']), d.delivered || [], v => ['', wkDay(v.t)])
    + sec(L(['待办完成', 'To-dos done']), d.done || [], v => ['', wkDay(v.t)])
    + (n('blocked') + n('todo') + n('waiting') + n('doing') + n('raised') + n('accepted') + n('delivered') + n('done') ? '' : `<p class="sub" style="margin:16px 0 0">${L(['这一周没有记录', 'Nothing recorded this week'])}</p>`));
  // 右栏：按项目（「完成登记」= 这周最后落在验收 / 交付 / 待办完成的事项数）、别人负责的卡点（不进「我负责」）
  // 放进自己的容器整块替换（W07）：重点已选中的周时页面骨架没变、put 不重写，原来往 #mwSide 追加会越叠越多
  const side = $('mwSideX');
  if (!side) return;
  put(side, ((d.projects || []).length ? `<section class="card pj-c"><div class="pj-ch"><b>${L(['按项目', 'By project'])}</b></div>${d.projects.map(p => `<div class="mw-r"><span class="t" translate="no">${esc(p.name || L(['未归属', 'No project']))}</span><span class="m">${L([`完成登记 ${p.changed} · 未完 ${p.open}`, `${p.changed} done · ${p.open} open`])}</span></div>`).join('')}</section>` : '')
    + ((d.others || []).length ? `<section class="card pj-c"><div class="pj-ch"><b>${L(['别人负责的卡点', 'Blocked on others'])}</b><span class="n">${d.others.length}</span></div>${d.others.map(v => `<div class="mw-r">${r ? `<span class="t" translate="no">${esc(v.title)}</span>` : `<a class="t mw-it" role="button" tabindex="0" onclick="fuOpen(${v.id},${v.pid || 0})" onkeydown="keyAct(event,this)" translate="no">${esc(v.title)}</a>`}<span class="m" translate="no">${esc(v.owner)}</span></div>`).join('')}</section>` : ''));
}
// 事项标题直接打开事项抽屉（W03）：按事项 id 找；缓存里没有就先读它所在的项目（或未归属列表），读不到当场说。
// 只认最后一次点击（W04）：读回来时已点了别的、离开了这页、换了周，旧的读取结果只进缓存、不开抽屉；读得慢给一句「正在读取」
let fuOpenSeq = 0;
const fuCtx = () => `${view}|${wkCur}|${mwWk}|${mwSel}`;
async function fuOpen(id, pid) {
  const seq = ++fuOpenSeq, ctx = fuCtx(), live = () => seq === fuOpenSeq && fuCtx() === ctx;
  if (!fuFind(id)) {
    const t = setTimeout(() => live() && toast(L(['正在读取事项…', 'Loading item…'])), 400);
    if (pid > 0) { const p = await fetch('/api/work/project?id=' + pid).then(x => x.json()).catch(() => null); if (p && !p.error) bdPg[pid] = p; }
    else await wkPjsLoad();
    clearTimeout(t);
  }
  if (!live()) return;
  if (fuFind(id)) fuCard(id); else toast('✗ ' + L(['无法读取该事项，刷新后重试', 'Could not load this item — refresh and retry']));
}
// 历次周报：近 4 周 + 保存过的周，点一行切过去
function mwHist(s, cur) {
  const set = new Set([0, 1, 2, 3].map(k => mwMon(cur - k * 7 * 86400 + 3600)));
  for (const o of wkMine || []) if (o.since) set.add(mwMon(o.since + 3600));
  return `<section class="card pj-c"><div class="pj-ch"><b>${L(['历次周报', 'Reports'])}</b></div>` + [...set].sort((a, b) => b - a).slice(0, 8).map(w => {
    const os = mwOuts(w);
    return `<div class="mw-r mw-h${w === s ? ' act' : ''}" role="button" tabindex="0" onclick="mwGo(${w})" onkeydown="keyAct(event,this)"><span class="t">${mwSpan(w)}</span><span class="m">${os.length ? mwStt(os[0]) + (os.length > 1 ? L([` · ${os.length} 版`, ` · ${os.length} versions`]) : '') : w === cur ? L(['本周', 'This week']) : L(['未生成', 'Not written'])}</span></div>`;
  }).join('') + '</section>';
}
async function mwGen(btn) {
  if (btn) btn.disabled = true;
  toast(L(['正在生成…', 'Generating…']));
  const r = await post('/api/work/output', { kind: 'mine', since: mwWk, until: mwEnd(mwWk) });
  if (btn) btn.disabled = false;
  if (r.error) return toast('✗ ' + r.error);
  mwSel = r.id;
  await wkPjsLoad();
  if (wkCur === -1 && view === 'wk') wkMinePage();
}
async function mwResum(at) {
  if (!mwCur) return;
  const v = await askPop(at, { title: L(['开头语', 'Opening line']), value: mwCur.summary || '', area: true, ok: L(['保存', 'Save']) });
  if (v === null) return;
  const r = await post('/api/work/output', { id: mwCur.id, summary: v.trim() });
  if (r.error) return toast('✗ ' + r.error);
  wkMinePage();
}
async function mwDeliver(via, extra) {
  const r = await post('/api/work/output/deliver', { id: mwCur.id, via, ...extra });
  if (r.error) return toast('✗ ' + r.error), false;
  await wkPjsLoad(); wkMinePage();
  return true;
}
async function mwCopy() {
  if (!mwCur) return;
  await navigator.clipboard.writeText(mwCur.body);
  toast(L(['已复制（含全部条目）', 'Copied (all items)']), { label: L(['标为已交付', 'Mark delivered']), run: () => mwDeliver('copy') });
}
async function mwPush(id) {
  if (mwCur && await mwDeliver('push', { push_id: id })) toast(L(['已推送并标为已交付', 'Pushed and marked delivered']));
}
async function wkPjDel(btn) {
  if (await askPop(btn.closest('details') || btn, { title: L(['删除该项目？', 'Delete this project?']), msg: L(['周报、报告与文稿一并删除，事项移入「未归属」', 'Reports and drafts go too; items move to Not in a project']), input: false, danger: true, ok: L(['删除', 'Delete']) }) === null) return;
  await wkPjSave({ delete: true });
  wkCur = null; wkRefresh();
}
async function wkPjSave(b) {
  const r = await post('/api/work/projects', { id: wkCur, ...b });
  if (r.error) return toast('✗ ' + r.error);
  wkRefresh();
}
