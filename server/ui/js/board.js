// 项目看板：看板（受阻、在做、要做，空的一栏不摆）｜会话｜完成 三页。会话不和事项挤在一屏，左栏也列着最近几条。
// 卡片能在栏之间拖，也能拖到标题栏的「完成」；没摆出来的那一栏，拖起来时在底部给一个落点
const bdPg = {}, bdMode = {}, bdEl = () => $('wkBd');
// 换页；第一次进来时有没做完的事项看看板，没有就看会话（bdRender）
const bdGo = (pid, k) => { bdMode[pid] = k; bdRender(bdEl(), pid); sideRender(); };
let bdOnce = 0, bdWho = '';   // 正展开「只说过一句的」的项目；只看谁的（从团队成员点进来）
const bdRk = i => i.rank ?? 1e15;
function bdCols(items) {
  const needs = items.filter(i => i.kind === 'need' && i.status !== 'dropped' && !i.dismissed);
  const urg = i => i.due ? new Date(i.due + 'T00:00:00') / 1000 : 9e12;
  const doingAll = needs.filter(i => i.status === 'doing' || fuOff(i) || (fuLegacy(i) && fuChk(i))), stale = doingAll.filter(fuStale);
  return {
    // 人在列里拖过的顺序（rank）优先，没拖过的照原来自动排
    todo: needs.filter(i => i.status === 'raised').sort((a, b) => bdRk(a) - bdRk(b) || b.created - a.created),
    doing: doingAll.filter(i => !stale.includes(i)).sort((a, b) => bdRk(a) - bdRk(b) || urg(a) - urg(b) || fuOff(b) - fuOff(a) || b.updated - a.updated), stale,
    live: needs.filter(i => ['delivered', 'accepted'].includes(i.status) && !fuOff(i) && !(fuLegacy(i) && fuChk(i))).sort((a, b) => fuOn(b) - fuOn(a)),
    chk: items.filter(fuChk),
  };
}
// 哪个会话在做这件事：正认领着的，没有就最后派出去的那个
function bdAi(i) {
  const all = agData?.sessions || [], on = all.filter(s => s.item?.id === i.id).sort((a, b) => b.updated - a.updated)[0];
  const id = on?.id || (i.events || []).filter(e => e.kind === 'ai_start' && e.ref_id).sort((a, b) => b.id - a.id)[0]?.ref_id, s = on || all.find(s => s.id === id);
  const agent = s?.agent || String(i.ai?.who || '').split(' · ')[0];
  return id || agent ? { id, agent, title: s?.title || i.ai?.who || '' } : null;
}
function bdAiBtn(i, pid) {
  const a = bdAi(i);
  if (!a) return '';
  return a.id && pid ? `<button type="button" class="lk-wo" translate="no" title="${esc(a.title || L(['打开会话', 'Open chat']))}" aria-label="${L(['打开会话', 'Open chat'])}" onclick="event.stopPropagation();asOpen(${pid},${jsq(a.id)})">${agMark(a.agent)}</button>` : `<span class="lk-wo" translate="no" title="${esc(a.title)}">${agMark(a.agent)}</span>`;
}
function bdCard(i, pid, own, client) {
  const block = i.kind === 'block', team = pid === TM_BD, [due, cls] = i.due ? fuDue(i.due) : [fuRel(i.created), ''], x = (t, c = '') => `<span${c ? ` class="${c}"` : ''}>${t}</span>`;
  const st = i.ai?.live ? (i.ai.wait ? `<span class="lk-st wait"><i class="sq wait"></i>${L(['等你', 'Needs you'])}</span>` : `<span class="lk-st"><i class="sq run"></i>${L(['在跑', 'Running'])}</span>`) : '';
  const meta = (fuOff(i) ? x(L(['说法不一致', 'Mismatch']), 'warn') : '') + (i.wait ? x(L(['等确认', 'Pending']), 'warn') : '') + st + x(esc(due), cls)
    + (i.waits?.length ? `<span title="${esc(i.waits.map(n => fuFind(n)?.title || '#' + n).join('\n'))}">${L([`等 ${i.waits.length} 项`, `After ${i.waits.length}`])}</span>` : '')
    + (i.asker && i.asker !== client && i.asker !== i.owner && !wkMe(i.asker) ? x(`${esc(i.asker)} ${L(['提', 'asked'])}`) : '') + (i.owner && !wkMe(i.owner) ? x(esc(i.owner)) : '');
  const tool = (icon, t, js) => `<button type="button" class="lk-wo lk-hv" title="${t}" aria-label="${t}" onclick="event.stopPropagation();${js}">${ndsIcon(icon)}</button>`;
  return `<article class="lk-tk" data-id="${i.id}" data-need="${block ? '' : 1}" tabindex="0" title="${esc(i.title)}" onclick="fuCard(${i.id})" onkeydown="bdKey(event,this,${i.id})"${block ? '' : ' draggable="true"'}>
    <b translate="no">${esc(i.title)}</b><footer translate="no">${meta}<i></i>${!block && !team && !i.ai?.live ? tool('bot', L(['派给 AI', 'Give to AI']), `aiGive(this,{pid:${pid},item:${i.id},title:${jsq(i.title)}})`) : ''}${block ? '' : tool('check', L(['完成', 'Done']), `fuSet(${i.id},{status:'delivered'})`)}${bdAiBtn(i, own)}</footer></article>`;
}
// 标题栏右边：看板｜会话｜完成，和 ⋯
function bdBar(pid, pg, done, items, chats) {
  const team = pid === TM_BD, p = (pj?.projects || []).find(x => x.id === pid), b = (js, t, n) => `<button class="ghost" onclick="${js}">${t}${n ? `<small class="num">${n}</small>` : ''}</button>`;
  const seg = !bdEl() ? '' : `<div class="seg-pill">${[['', L(['看板', 'Board'])], ['ses', L(['会话', 'Chats']), chats], ['done', L(['完成', 'Done']), done]].map(([k, t, n]) => `<button type="button" aria-pressed="${(bdMode[pid] || '') === k}"${k === 'done' ? ' data-k="live"' : ''} onclick="bdGo(${pid},'${k}')">${t}${n ? `<span class="num">${n}</span>` : ''}</button>`).join('')}</div>`;
  for (const k of ['bd-mine', 'bd-wait', 'bd-dec']) delete fuMore[k];   // 上一个项目的
  if (team) return seg;
  const open = items.filter(i => !FU_DONE.includes(i.status) && !i.dismissed), outs = (pg.outputs || []).length + (pg.pieces || []).length;
  const lists = [['bd-mine', L(['我的待办', 'My to-dos']), open.filter(i => i.kind === 'todo' && wkMe(i.owner))], ['bd-wait', L(['等待他人的', 'Waiting on others']), open.filter(i => i.kind === 'todo' && !wkMe(i.owner))], ['bd-dec', L(['已定事项', 'Decided']), items.filter(i => i.kind === 'decision' && !i.dismissed)]].filter(x => x[2].length);
  for (const [k, t, l] of lists) fuMore[k] = [t, l.map(i => fuRow({ t: esc(i.title), sm: k === 'bd-wait' ? esc(i.owner || '') : '', st: fuRel(i.created), open: `fuCard(${i.id})` }))];
  return seg + agMore(b(`fuReg(this,${pid},'raised')`, L(['登记事项', 'Add item'])) + (outs ? b(`pjOutList(${pid})`, L(['成品', 'Deliverables']), outs) : '')
    + b(`bdMode[${pid}]='rp';rpRender(bdEl(),${pid})`, L(['汇报', 'Report'])) + (smp ? '' : b(`tab('pj');pjWeekOpen(${pid},undefined,${pid})`, L(['项目周报', 'Weekly report'])))
    + lists.map(([k, t, l]) => b(`fuList('${k}')`, t, l.length)).join('') + '<hr class="wk-hr">'
    + ((pg.topics || []).length ? ['post', 'script', 'storyboard', 'selection'].map(k => b(`wkCreate(this.closest('details'),'${k}')`, W('生成', 'Write ') + L(WK_OUT[k]))).join('') + '<hr class="wk-hr">' : '')
    + b(`ntOpen(${pid})`, L(['笔记', 'Notes'])) + b(`pjRuleOpen(${pid})`, L(['项目规则', 'Project rules'])) + b(`tsScopeOpen(${pid})`, L(['共享范围', 'Sharing scope'])) + b(`pjCfgOpen(${pid})`, L(['项目配置', 'Setup'])));
}
function bdSesHtml(p, team) {
  const all = pjSesOf(p), few = all.filter(s => !sesMain(s)), show = bdOnce === p?.id ? all : all.filter(s => !few.includes(s));
  if (!team && !smp && !(p?.dirs || []).length && !all.length) return `<button type="button" class="lk-add" onclick="pjAttach(${p?.id})">${ndsIcon('folder')}${L(['选择工作目录', 'Pick a working folder'])}</button>`;
  const crew = !team && (agData?.crews || []).some(x => x.project === p?.id);
  return `<div class="lk-sh"><button type="button" class="lk-add" data-tour="wk-as" onclick="${team ? 'tmBdAi()' : p?.dirs?.length || smp ? `asOpen(${p.id},null)` : `pjAttach(${p.id})`}">${ndsIcon('add')}${L(['新会话', 'New chat'])}</button>${crew ? nwLink(L(['小组', 'Group']), `crewOpen(${p.id})`) : ''}</div>`
    + show.map(s => `<div class="lk-ln">${agMark(s.agent)}<button type="button" class="lk-x" title="${esc(s.title)}" onclick="asOpen(${p.id},${jsq(s.id)})"><b translate="no">${esc(s.title || L(['新会话', 'New chat']))}</b>${asDoing(s) ? `<small translate="no">${esc(asDoing(s))}</small>` : ''}</button>${pjSesSt(s)}<button type="button" class="nds-icon lk-hv" title="${L(['更多操作', 'More'])}" aria-label="${L(['更多操作', 'More'])}" aria-haspopup="menu" onclick="sesMenu(this,${jsq(s.id)})">${ndsIcon('more')}</button></div>`).join('')
    + (few.length ? `<button type="button" class="lk-rest" onclick="bdOnce=${bdOnce === p.id ? 0 : p.id};bdRender(bdEl(),${team ? TM_BD : p.id})">${bdOnce === p.id ? L(['收起', 'Show less']) : L([`只说过一句的 ${few.length} 个`, `${few.length} with one message`])}</button>` : '');
}
function bdRender(el, pid) {
  const pg = bdPg[pid], items = pg.items || [], team = pid === TM_BD, p = team ? tmBdPart() : (pj?.projects || []).find(x => x.id === pid), own = p?.id || 0;
  const mine = i => !bdWho || i.owner === bdWho, all = bdCols(items), client = fuClient(items.filter(i => i.kind === 'need'));
  const c = { todo: all.todo.filter(mine), doing: all.doing.filter(mine), stale: all.stale.filter(mine), live: all.live.filter(mine), chk: all.chk };
  const block = items.filter(i => i.kind === 'block' && !FU_DONE.includes(i.status) && !i.dismissed && mine(i)), card = i => bdCard(i, pid, own, client);
  const chats = pjSesOf(p).filter(sesMain).length;
  if (bdMode[pid] === 'rp') bdMode[pid] = '';
  if (bdMode[pid] == null) { bdMode[pid] = !chats || block.length + c.doing.length + c.stale.length + c.todo.length + c.chk.length ? '' : 'ses'; sideRender(); }
  const at = bdMode[pid], done = at === 'done';
  put($('wkBdR'), bdBar(pid, pg, all.live.length, items, chats));
  const today = fuYmd(new Date()), late = items.filter(i => !wkFin(i.status) && !i.dismissed && i.due && i.due < today && mine(i)).sort((a, b) => a.due.localeCompare(b.due));   // 口径同项目卡上的「逾期」
  fuMore['bd-late'] = [L(['逾期', 'Overdue']), late.map(i => fuItemRow(i, 'due'))];
  const top = at ? '' : (bdWho ? `<button type="button" class="lk-rest" onclick="bdWho='';bdRender(bdEl(),${pid})">${L(['只看 ', 'Only '])}<b translate="no">${esc(bdWho === '我' ? L(['我', 'me']) : bdWho)}</b> ✕</button>` : '')
    + (late.length ? `<button type="button" class="lk-more" onclick="fuList('bd-late')">${L([`逾期 ${late.length} 项`, `${late.length} overdue`])}</button>` : '')
    + (c.chk.length ? `<button type="button" class="lk-more bd-chk" onclick="fuCheck(bdCols(bdPg[${pid}].items).chk)">${L([`${c.chk.length} 条 AI 判断待核对`, `${c.chk.length} AI calls to check`])}</button>` : '');
  // 栏没变就只换变了的那一栏：滚到哪儿还在哪儿
  const add = team ? 'tmBdAdd(this)' : `fuReg(this,${pid},'raised')`;
  const cols = at ? [] : [['block', L(['受阻', 'Blocked']), block.length, block.map(card).join('')],
    ['doing', L(['在做', 'Doing']), c.doing.length + c.stale.length, c.doing.map(card).join('') + (c.stale.length ? `<button type="button" class="lk-rest" onclick="bdMore(${pid})">${L([`三周没有进展的 ${c.stale.length} 项`, `${c.stale.length} with no news for 3 weeks`])}</button>` : '')],
    ['todo', L(['要做', 'To do']), c.todo.length, c.todo.map(card).join('')]].filter(x => x[2]);
  const sig = [pid, at, ...cols.map(x => x[0])].join();
  if (el.dataset.sig !== sig || !el.firstChild) {
    el.dataset.sig = sig; el.dataset.pid = pid;
    const sq = { block: 'bad', doing: 'run', todo: '' }, ic = (icon, t, js, more = '') => `<button type="button" class="nds-icon" title="${t}" aria-label="${t}" onclick="${js}"${more}>${ndsIcon(icon)}</button>`;
    put(el, '');
    put(el, `<div class="lk-bt" style="--n:${cols.length || 3}"></div>` + (done ? `<div class="lk-pg" data-k="live"><div class="lk-dn"></div></div>` : at === 'ses' ? '<div class="lk-pg"><div class="lk-sl"></div></div>'
      : !cols.length ? `<div class="lk-pg">${dsNone('board', L(['看板暂无事项', 'Nothing on the board']), '', `<button type="button" class="btn-ok" onclick="${add}">${L(['登记事项', 'Add item'])}</button>${fuMore['bd-mine']?.[1].length ? `<button type="button" class="ghost-pill" onclick="fuList('bd-mine')">${L([`我的待办 ${fuMore['bd-mine'][1].length}`, `My to-dos ${fuMore['bd-mine'][1].length}`])}</button>` : ''}`)}</div>`
      : `<div class="lk-kb" style="--n:${cols.length}">${cols.map(([k, t]) => `<section class="lk-kc" data-k="${k}"><header><i class="sq ${sq[k]}"></i><b>${t}</b><span class="num"></span><i></i>${k === 'todo' ? ic('add', L(['登记事项', 'Add item']), add) : ''}</header><div></div></section>`).join('')}</div>
      <div class="lk-drop">${[['todo', L(['要做', 'To do'])], ['doing', L(['在做', 'Doing'])], ['live', L(['完成', 'Done'])]].filter(x => !cols.some(y => y[0] === x[0])).map(([k, t]) => `<div data-k="${k}">${t}</div>`).join('')}</div>`));
  }
  const bar = el.querySelector('.lk-bt'); put(bar, top); bar.hidden = !top;
  for (const [k, , n, html] of cols) { const s = el.querySelector(`.lk-kc[data-k="${k}"]`); s.querySelector('.num').textContent = n; put(s.lastElementChild, html); }
  if (at === 'ses') put(el.querySelector('.lk-sl'), bdSesHtml(p, team));
  // 做完的一页：按天收成一行一组，最近一天开着；不对就退回，点开看经过
  if (done) {
    const day = i => fuRel(fuOn(i)), days = new Map();
    for (const i of c.live) days.set(day(i), [...days.get(day(i)) || [], i]);
    const by = c.live.length > 8 && days.size > 1, row = i => `<div class="lk-ln" data-id="${i.id}"><button type="button" class="lk-x" title="${esc(i.title)}" onclick="fuCard(${i.id})"><b translate="no">${esc(i.title)}</b></button><button type="button" class="lk-more lk-hv" onclick="fuSet(${i.id},{status:'doing'})">${L(['退回', 'Send back'])}</button>${bdAiBtn(i, own)}${by ? '' : `<time>${esc(day(i))}</time>`}</div>`;
    put(el.querySelector('.lk-dn'), (by ? [...days].map(([k, l], n) => lkFold('d:' + k, esc(k), l.map(row).join(''), { n: l.length, by: 'bdDone', open: !n })) : c.live.map(row)).join('') || `<p class="lk-none">${L(['暂无完成的事项', 'Nothing finished yet'])}</p>`);
  }
  bdDrag(el, pid, items);
}
// 拖到别的栏就改状态，栏内拖就是排顺序；拖起来时标题栏的「完成」和底部没摆出来的栏也能放
const BD_TO = { todo: 'raised', doing: 'doing', live: 'delivered' };
function bdDrag(el, pid, items) {
  const page = el.closest('.page'), off = () => { el.classList.remove('drag'); page.querySelectorAll('.drop').forEach(x => x.classList.remove('drop')); };
  el.querySelectorAll('.lk-tk[draggable]').forEach(x => {
    x.ondragstart = e => { e.dataTransfer.setData('application/x-nuttle-task', pid + ':' + x.dataset.id); e.dataTransfer.effectAllowed = 'move'; requestAnimationFrame(() => el.classList.add('drag')); };
    x.ondragend = off;
  });
  page.querySelectorAll('[data-k]').forEach(cl => {
    const k = cl.dataset.k, to = BD_TO[k];
    if (!to) return;
    cl.ondragover = e => { if (!el.classList.contains('drag')) return; e.preventDefault(); cl.classList.add('drop'); };
    cl.ondragleave = e => { if (!cl.contains(e.relatedTarget)) cl.classList.remove('drop'); };
    cl.ondrop = e => {
      e.preventDefault(); off();
      const [scope, key] = e.dataTransfer.getData('application/x-nuttle-task').split(':'), id = +key, it = items.find(x => x.id === id);
      if (scope !== String(pid) || !it || it.kind !== 'need' || it.status === 'accepted') return;
      const cards = [...cl.querySelectorAll('.lk-tk')], from = cards.find(x => +x.dataset.id === id);
      if (!from) return it.status !== to && fuSet(id, { status: to });
      if (pid === TM_BD) return;   // 团队项目的顺序不进投影，列内拖动不改
      const rest = cards.filter(x => x !== from), ids = rest.map(x => +x.dataset.id), before = rest.find(x => { const r = x.getBoundingClientRect(); return e.clientY < r.top + r.height / 2; });   // 松手处下面的第一张
      ids.splice(before ? ids.indexOf(+before.dataset.id) : ids.length, 0, id);
      bdReorder(pid, ids);
    };
  });
}
// 卡片聚焦后 ← → 改状态（要做 ⇄ 在做 ⇄ 完成）；回车照旧打开
const BD_ST = ['raised', 'doing', 'delivered'];
function bdMove(id, d) {
  const it = (bdPg[$('wkBd')?.dataset.pid]?.items || []).find(x => x.id === id), k = it ? BD_ST.indexOf(it.status === 'accepted' ? 'delivered' : it.status) : -1, to = BD_ST[k + d];
  if (it && k >= 0 && to && it.kind === 'need' && it.status !== 'accepted') fuSet(id, { status: to });
}
function bdKey(e, el, id) {
  if (e.target !== el) return;
  if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') { e.preventDefault(); return bdMove(id, e.key === 'ArrowLeft' ? -1 : 1); }
  keyAct(e, el);
}
async function bdGoal(at, pid) {
  const v = await askPop(at, { title: L(['一句话目标', 'Goal in one line']), value: (pj?.projects || []).find(x => x.id === pid)?.goal || '', ok: L(['保存', 'Save']) });
  if (v == null) return;
  const r = await post('/api/work/projects', { id: pid, goal: v.trim() });
  if (r.error) return toast('✗ ' + r.error);
  wkRefresh(); await loadPj(); if ($('drPjCfg').open) pjCfgRender();
}
// 「项目配置」抽屉：一行一样，只放这个项目自己的；整个应用共用的（组件、定时与自动）在各自的页面。动作打开的仍是原来的选择框 / 抽屉
let pjCfg = 0;
function pjCfgOpen(pid) { pjCfg = pid; pjCfgRender(); drOpen('drPjCfg'); }
function pjCfgRender() {
  const pid = pjCfg, p = (pj?.projects || []).find(x => x.id === pid), pg = bdPg[pid] || {}, cv = pg.convos || (p?.convos || []).map((c, i) => ({ ...c, name: p.groups?.[i] })), done = p?.status === 'done';
  const row = (k, v, btn, js) => `<div class="set-row cfg-row"><span class="set-k">${k}</span><span class="cfg-v" translate="no">${v}</span><button class="mini" onclick="${js}">${btn}</button></div>`;
  const n = (x, u) => x ? L([`${x} ${u[0]}`, `${x} ${u[1]}`]) : L(['未设置', 'Not set']), to = js => `drClose('drPjCfg');${js}(${pid})`;
  $('pjCfgT').textContent = pjDlgT(L(['项目配置', 'Setup']), p?.name || pg.project?.name);
  put($('pjCfgB'), row(L(['项目目标', 'Goal']), esc(p?.goal || '') || n(0), L(['修改', 'Edit']), `bdGoal(this,${pid})`)
    + row(L(['工作目录', 'Folders']), esc((p?.dirs || []).map(d => pjShort(d.dir)).join(W('、', ', '))) || n(0), (p?.dirs || []).length ? L(['管理', 'Manage']) : L(['选择', 'Pick']), to('pjDirOpen'))
    + row(L(['群聊与单聊', 'Chats']), esc(cv.map(x => x.name || x.chat_id).join(W('、', ', '))) || n(0), cv.length ? L(['管理', 'Manage']) : L(['绑定', 'Link']), to(cv.length ? 'pjCvOpen' : 'pjGrpOpen'))
    + row(L(['关联知识', 'Knowledge']), n((pg.topics || p?.topics || []).length, ['个主题', 'topics']), L(['管理', 'Manage']), to('pjKbOpen'))
    + row(L(['直播间', 'Live rooms']), n((pg.lives || p?.lives || []).length, ['个', 'rooms']), L(['管理', 'Manage']), to('pjLvOpen'))
    + row(L(['项目状态', 'Status']), done ? L(['已完成', 'Done']) : L(['进行中', 'Active']), done ? L(['重新打开', 'Reopen']) : L(['标为完成', 'Mark done']), `drClose('drPjCfg');fuPjDone(${pid},${!done})`));
}
// 三周没有进展的，逐条过一遍
function bdMore(pid) {
  fuMore.stale = [L(['超过三周无进展', 'No news for 3+ weeks']), bdCols(bdPg[pid].items).stale.map(i => `<div class="rw" role="button" tabindex="0" onclick="fuCard(${i.id})" onkeydown="keyAct(event,this)"><div class="t" translate="no">${esc(i.title)}<small>${fuRel(i.updated)}</small></div>`
    + `<span class="f-go" onclick="event.stopPropagation();fuSet(${i.id},{});this.closest('.rw').remove()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['仍在进行', 'Still on it'])}</span><span class="f-go" onclick="event.stopPropagation();fuSet(${i.id},{status:'dropped'});this.closest('.rw').remove()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['不做了', 'Drop'])}</span></div>`)];
  fuList('stale');
}
// 项目名、目标原地改（点了直接输入，不要再弹一个小框）
function pjNmEdit(pid) {
  const h = document.querySelector('#wkMain .pj-nm');
  if (!h || h.querySelector('input')) return;
  const old = h.textContent, i = document.createElement('input');
  i.className = 'pj-nm-in'; i.value = old; i.setAttribute('aria-label', L(['项目名', 'Name']));
  const fit = () => { i.style.width = Math.max(4, [...i.value].reduce((n, c) => n + (c.charCodeAt(0) > 255 ? 2 : 1.15), 0) + 1) + 'ch'; };
  let done = false;
  const end = async save => {
    if (done) return; done = true;
    const v = i.value.trim(); h.textContent = save && v ? v : old;
    if (!save || !v || v === old) return;
    const r = await post('/api/work/projects', { id: pid, name: v });
    if (r.error) { h.textContent = old; return toast('✗ ' + r.error); }
    await loadPj(); wkRefresh();
  };
  i.oninput = fit;
  i.onkeydown = e => { e.stopPropagation(); if (e.key === 'Enter') { e.preventDefault(); end(true); } else if (e.key === 'Escape') { e.preventDefault(); end(false); } };
  i.onkeyup = e => { e.stopPropagation(); if (e.key === ' ') e.preventDefault(); };   // 名字在切换下拉的 summary 里：空格抬起会把下拉点开
  i.onclick = e => { e.preventDefault(); e.stopPropagation(); };
  i.onblur = () => end(true);
  h.textContent = ''; h.append(i); fit(); i.focus(); i.select();
}
async function pjGoalSave(el, pid) {
  const v = el.value.trim();
  if (v === el.defaultValue.trim()) { el.value = el.defaultValue; return; }
  const r = await post('/api/work/projects', { id: pid, goal: v });
  if (r.error) { el.value = el.defaultValue; return toast('✗ ' + r.error); }
  el.defaultValue = v; wkRefresh();
}
async function fuPjRename(btn, pid) {
  const v = await askPop(btn.closest('details') || btn, { title: L(['项目名', 'Name']), value: bdPg[pid]?.project?.name || '', ok: L(['保存', 'Save']) });
  if (v === null) return;
  const r = await post('/api/work/projects', { id: pid, name: v.trim() });
  if (r.error) return toast('✗ ' + r.error);
  fuRefresh();
}
async function fuPjDone(pid, done = true) {
  const st = d => d ? 'done' : 'active', r = await post('/api/work/projects', { id: pid, status: st(done) });
  if (r.error) return toast('✗ ' + r.error);
  toast(done ? L(['项目已标为完成', 'Project marked done']) : L(['项目已重新打开', 'Project reopened']), { label: L(['撤销', 'Undo']), run: () => postT('/api/work/projects', { id: pid, status: st(!done) }).then(fuRefresh) });
  fuRefresh();
}

// 卡片详情：提出 → 排期 → 完成（别人提的再加一步验收）；经过带原话；底下补一句 + 一个主按钮
let fuCur = null;
// 疑似重复：同一个项目里、都没完成、标题很像的另一条。只提示，人点了才合；点过「不是」的那一对记在本机不再提示
const fuNorm = t => String(t || '').replace(/[\s，。、；：:,.!！?？（）()【】\[\]「」/\\-]/g, '').toLowerCase();
const fuSim = (a, b) => { a = fuNorm(a); b = fuNorm(b); if (a.length < 4 || b.length < 4) return 0; const g = s => { const m = new Map(); for (let i = 0; i < s.length - 1; i++) { const k = s.slice(i, i + 2); m.set(k, (m.get(k) || 0) + 1); } return m; }; const x = g(a), y = g(b); let n = 0; for (const [k, v] of x) n += Math.min(v, y.get(k) || 0); return 2 * n / (a.length - 1 + b.length - 1); };
const fuNotDup = () => { try { return JSON.parse(localStorage.getItem('fuNotDup') || '[]'); } catch { return []; } };
// 阈值 0.7：真实库上量过，真重复 0.71~1.00，只是同提到一个词的 ≤ 0.61
function fuDup(it) {
  const no = fuNotDup(), live = x => !['accepted', 'done', 'dropped'].includes(x.status);
  if (!it.project_id || !live(it)) return null;
  return (fuData?.items || []).filter(x => x.id !== it.id && x.project_id === it.project_id && live(x) && !no.includes([it.id, x.id].sort().join('-')))
    .map(x => [fuSim(it.title, x.title), x]).filter(p => p[0] >= 0.7).sort((p, q) => q[0] - p[0])[0]?.[1] || null;
}
async function fuMerge(id, other) {
  const r = await post('/api/work/item', { id, merge: other });
  if (r.error) return toast('✗ ' + r.error);
  toast(L(['已合并', 'Merged']), { label: L(['撤销', 'Undo']), run: async () => { await postT('/api/work/item', { id, unmerge: r.undo }); fuRefresh(); } });
  await fuRefresh(); if (fuCur === id && $('drFuCard').open) fuCard(id);
}
function fuDupNo(id, other) { localStorage.setItem('fuNotDup', JSON.stringify([...fuNotDup(), [id, other].sort().join('-')].slice(-200))); fuCard(id); }
