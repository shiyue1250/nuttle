// ── 从原话登记 / 更新事项：跟进中的会话里，每条消息悬停 / 键盘聚焦 / 点选时出「登记 ›」；已在某个事项经过里的消息标「已登记」──
// 类型与谁来做分开；发这句的人只是原话来源，不默认当提出人或执行人（点名字一下填上）；项目两种模式共用、换项目清空已选；提交加锁
const wr = { m: null, mode: 'new', kind: 'need', who: 'me', sel: null, st: '', lim: 3, busy: false, back: null };
// 群详情消息栏（原型 renderL2Group）：标题行、类型筛选与搜索只在已读入的这批消息里筛，底栏报显示条数
let wxMsgTyV = 'all';
function wxMsgFilter(ty) {
  if (ty) {wxMsgTyV = ty;if(view==='wx')ndsTrailSync();}
  const box = $('wxConvoMsgs'), q = ($('wxMsgQ')?.value || '').trim().toLowerCase(), ms = wxRecMsgs || [];
  const flt = wxMsgTyV !== 'all' || !!q;
  let n = 0, all = 0;
  box.querySelectorAll('.wx-msg').forEach(el => {
    const m = ms[+el.dataset.i]; if (!m) return; all++;
    const ok = (wxMsgTyV === 'all' || (wxMsgTyV === 'voice' ? !!m.voice : wxMsgTyV === 'forward' ? !!(m.url || m.record || m.finder) : !!el.querySelector('.wx-regd')))
      && (!q || ((m.text || '') + ' ' + (m.from || '') + ' ' + (m.title || '')).toLowerCase().includes(q));
    el.style.display = ok ? '' : 'none'; if (ok) n++;
  });
  // 筛选时只留符合的消息：「撤回了一条消息」这类系统行也收起；一条都没有时写明，并能清掉筛选
  box.querySelectorAll('.wx-sys').forEach(el => { el.hidden = flt; });
  box.querySelector(':scope>.wx-none')?.remove();
  if (flt && all && !n) box.insertAdjacentHTML('beforeend', `<div class="wx-none">${dsMiss(L(['没有匹配的消息', 'No matching messages']), "$('wxMsgQ').value='';wxMsgFilter('all')")}</div>`);
  put($('wxMsgTy'), [['all', L(['全部', 'All'])], ['voice', L(['语音', 'Voice'])], ['forward', L(['转发', 'Shared'])], ['reg', L(['已登记', 'Registered'])]].map(([k, t]) => `<button type="button" aria-pressed="${wxMsgTyV === k}" onclick="wxMsgFilter('${k}')">${t}</button>`).join(''));
  // 页头三选一（参与 / 关注 / 忽略）：沿用会话的处理方式
  const md = $('wxMode'), rel = wkU === wxConvoU ? (wk?.relation || 'ignore') : null;
  md.hidden = !rel;
  if (rel) put(md, [['participate', L(['参与', 'Participate'])], ['watch', L(['关注', 'Follow'])], ['ignore', L(['忽略', 'Ignore'])]].map(([k, t]) => `<button aria-pressed="${rel === k}" onclick="${k === rel ? '' : k === 'participate' ? 'fuFollow()' : `wkRel('${k}')`}">${t}</button>`).join(''));
}
function wxRegDecorate() {
  const box = $('wxConvoMsgs');
  if (!box) return;
  const on = !!wk && wkU === wxConvoU && !!(wk.projects || []).length, done = {};
  if (on) (wk.items || []).forEach(it => (it.events || []).forEach(e => { if (e.ref_id && !done[e.ref_id]) done[e.ref_id] = it; }));
  box.querySelectorAll('.wx-msg[data-mid]').forEach(el => {
    const it = done[el.dataset.mid], k = on && (it ? it.id + it.title : 'x'), now = el.querySelector('.wx-reg,.wx-regd');
    if (el._reg === k && !!now === on) return;   // 标记没变的不动：长会话每来一条消息要重做几千处
    el._reg = k; now?.remove();
    if (on) el.insertAdjacentHTML('beforeend', it ? `<a class="wx-regd" role="button" tabindex="0" onclick="fuCard(${it.id})" onkeydown="keyAct(event,this)" title="${esc(it.title)}">${L(['已登记：', 'Logged: '])}${esc(it.title)} ›</a>`
      : `<a class="wx-reg" role="button" tabindex="0" onclick="wrOpen(${el.dataset.i})" onkeydown="keyAct(event,this)">${L(['登记 ›', 'Log ›'])}</a>`);
  });
  if (on) wrFocusBack();
}
// 关掉登记后焦点回到那条消息：按消息编号找，消息列表重画过也找得到（原来回到 body，要从页顶重找）
function wrFocusBack() {
  if (!wr.back || dlgWxReg.open) return;
  const a = document.activeElement;
  if (a && a !== document.body && a.isConnected) { if (!a.closest(`.wx-msg[data-mid="${CSS.escape(wr.back)}"]`)) wr.back = null; return; }   // 焦点已经在别处（用户点了别的），不抢
  const t = document.querySelector(`#wxConvoMsgs .wx-msg[data-mid="${CSS.escape(wr.back)}"]`)?.querySelector('.wx-reg,.wx-regd');
  if (t) t.focus({ preventScroll: true });   // 不清 wr.back：保存后列表还会重画一次，重画完再回来
}
dlgWxReg.addEventListener('close', () => setTimeout(wrFocusBack));
// 点一下消息算选中，「登记 ›」留着（鼠标移开不消失）
$('wxConvoMsgs').addEventListener('click', e => {
  const el = e.target.closest('.wx-msg');
  if (!el) return;
  $('wxConvoMsgs').querySelectorAll('.wx-msg.sel').forEach(x => x !== el && x.classList.remove('sel'));
  el.classList.add('sel');
});
const wrText = m => (m?.text || '').trim() || L(['[图片或其他消息]', '[image or other message]']);
const wrFrom = () => !wr.m.self && wr.m.from ? wr.m.from : '';
function wrOpen(i) {
  const m = wxRecMsgs[i];
  if (!m) return;
  Object.assign(wr, { m, generation: wxChatGeneration, kind: m.self ? 'todo' : 'need', who: 'me', sel: null, st: '', lim: 3, busy: false, back: m.id });
  put($('wrQ'), `<small>${L(['原话 · ', 'Quote · '])}${esc(m.self ? L(['我', 'Me']) : m.from || '')} · ${esc(new Date(m.ts * 1000).toLocaleString([], { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit' }))}</small>${esc(wrText(m))}`);
  ['wrT', 'wrDue', 'wrS', 'wrOther', 'wrAsk', 'wrCriteria'].forEach(k => $(k).value = '');
  $('wrT').placeholder = wrText(m).slice(0, 40); $('wrAll').checked = false; $('wrGo').disabled = false;
  // 发这句的人点一下就填进去，不默认填：转述别人的需求时，发言人不是提出人，也不是答应去做的人
  document.querySelectorAll('#dlgWxReg .wr-fill').forEach(x => x.remove());
  if (wrFrom()) ['wrOther', 'wrAsk'].forEach(k => $(k).insertAdjacentHTML('afterend', `<button class="mini wr-fill" onclick="$('${k}').value=wrFrom();drDirty('dlgWxReg')" title="${L(['填发这句的人', 'Use the sender'])}" translate="no">${esc(wrFrom())}</button>`));
  const ps = fuData?.projects || [], cur = (wk?.projects || [])[0]?.id;
  put($('wrPj'), ps.map(p => `<option value="${p.id}"${p.id === cur ? ' selected' : ''}>${esc(p.name)}</option>`).join(''));
  wrMode('new');
  dlgWxReg.showModal();
  $('wrT').focus();
}
// 换项目：已选的事项和要改的状态都清掉，免得附到别的项目的事项上
function wrPjSet() { wr.sel = null; wr.st = ''; wr.lim = 3; wrList(); wrGoText(); }
function wrMode(k) {
  wr.mode = k;
  [...$('wrSeg').children].forEach((b, j) => b.classList.toggle('act', (j === 1) === (k === 'upd')));
  $('wrNew').hidden = k !== 'new'; $('wrUpd').hidden = k !== 'upd';
  const chips = (id, key, opts) => put($(id), opts.map(([v, t]) => `<button class="${wr[key] === v ? 'on' : ''}" onclick="wr.${key}='${v}';drDirty('dlgWxReg');wrMode('new')">${esc(t)}</button>`).join(''));
  chips('wrKind', 'kind', [['need', L(['需求（进看板）', 'Request (on the board)'])], ['todo', L(['待办', 'To-do'])]]);
  chips('wrWho', 'who', [['me', L(['我', 'Me'])], ['other', L(['对方', 'Them'])]]);
  $('wrWhoR').style.display = 'contents';
  $('wrCriteriaR').hidden=wr.kind!=='need';
  $('wrCriteriaLabel').textContent=W('验收条件','Acceptance criteria');
  $('wrOtherR').hidden = wr.who !== 'other';
  $('wrAskR').style.display = wr.kind === 'todo' && wr.who === 'other' ? 'none' : '';   // 等对方做的，提出人就是我
  if (k === 'upd') wrList();
  wrGoText();
}
// 按钮写清这次会改什么：只附原话 / 附原话并改状态（原状态 → 新状态）；新状态用芯片上的同一个词
const WR_ST = { need: [['doing', ['在做', 'In progress']], ['delivered', ['已上线', 'Live']], ['accepted', ['客户已确认', 'Confirmed by client']]], todo: [['done', ['已完成', 'Done']], ['open', ['重新打开', 'Reopen']]], block: [['resolved', ['已解决', 'Resolved']], ['open', ['重新打开', 'Reopen']]] };
const wrStName = (k, v) => { const x = (WR_ST[k] || []).find(x => x[0] === v); return x ? L(x[1]) : wkSt(v); };
function wrGoText() {
  const it = (fuData?.items || []).find(i => i.id === wr.sel);
  $('wrGo').textContent = wr.mode === 'new' ? L(['登记', 'Log'])
    : wr.st && it ? L([`附原话并标为「${wrStName(it.kind, wr.st)}」（原：${wkSt(it.status)}）`, `Attach and mark ${wkSt(wr.st)} (was ${wkSt(it.status)})`])
    : L(['附上原话', 'Attach quote']);
}
// 候选：所选项目的事项（默认未完成；勾「含已完成」连已完成 / 已取消一起），按与原话共有的字对排序（ponytail：同义说法排不到前面，靠搜索）
function wrList() {
  if (wr.mode !== 'upd') return;
  const pid = +$('wrPj').value, q = $('wrS').value.trim(), all = $('wrAll').checked, bg = t => new Set([...String(t).replace(/\s/g, '')].map((c, i, a) => c + (a[i + 1] || '')).filter(x => x.length === 2));
  const mine = bg(wrText(wr.m)), score = it => [...bg(it.title)].filter(x => mine.has(x)).length;
  const hit = (fuData?.items || []).filter(i => i.project_id === pid && (all || !FU_DONE.includes(i.status)) && !i.dismissed && (!q || i.title.includes(q)))
    .map(i => [i, score(i)]).sort((a, b) => b[1] - a[1]).map(x => x[0]);
  if (wr.sel && !hit.some(i => i.id === wr.sel)) { wr.sel = null; wr.st = ''; }
  const it = hit.find(i => i.id === wr.sel), l = hit.slice(0, wr.lim);
  if (it && !l.includes(it)) l.unshift(it);   // 选中的那条一直留在列表里
  wr.hit = hit;
  put($('wrL'), l.map(i => `<button data-id="${i.id}" class="${wr.sel === i.id ? 'on' : ''}" onclick="wr.sel=${i.id};wr.st='';drDirty('dlgWxReg');wrList()" translate="no"><span>${esc(i.title)}</span><em>${esc(wkMe(i.owner) ? L(['我', 'me']) : i.owner || '')} · ${wkSt(i.status)}</em></button>`).join('')
    || `<span class="sub" style="padding:8px 12px">${q ? L([`没有含「${esc(q)}」的事项`, 'No matching item']) : L(['该项目暂无事项', 'No items in this project'])}${all ? '' : L(['（只找了未完成的）', ' (open only)'])}</span>`);
  const scope = all ? L(['全部', 'all']) : L(['未完成', 'open']), shown = Math.min(hit.length, wr.lim);
  put($('wrN'), hit.length ? L([`${scope} ${hit.length} 条`, `${hit.length} ${scope}`]) + (hit.length > shown ? L([`，显示前 ${shown} 条 · `, `, showing ${shown} · `]) + `<button type="button" class="wx-link" onclick="wrMore()">${L(['更多', 'More'])}</button>` : '') : '');
  const ST = WR_ST[it?.kind] || [];
  put($('wrSt'), [['', ['不改', 'No change']], ...ST.filter(([v]) => v !== it?.status && !(v === 'open' && !FU_DONE.includes(it?.status)))].map(([v, t]) => `<button class="${wr.st === v ? 'on' : ''}" onclick="wr.st='${v}';drDirty('dlgWxReg');wrList()">${L(t)}</button>`).join(''));
  wrGoText();
}
// 「更多」：多列 20 条，焦点放到新露出的第一条（键盘用户接着往下看；第五批复核：原来是不能聚焦的 <a>）
function wrMore() {
  const k = wr.lim;
  wr.lim += 20; wrList();
  $('wrL').querySelector(`[data-id="${wr.hit[k]?.id}"]`)?.focus();
}
// 按钮与输入框回车共用这一把锁：发出去没回来前再按不重发；失败解锁、输入都留着
async function wrSave() {
  if (wr.busy) return;
  const m = wr.m, base = { platform: WK_P, ref_id: m.id, msg_ts: m.ts, quote: wrText(m), chat_generation: wr.generation };
  let u, b;
  if (wr.mode === 'new') {
    const title = $('wrT').value.trim(), other = wr.kind === 'todo' && wr.who === 'other', owner = wr.who==='other' ? $('wrOther').value.trim() : '我';
    if (!title) return $('wrT').focus();
    if (!owner) return $('wrOther').focus();
    u = '/api/work/register';
    b = { ...base, project_id: +$('wrPj').value, chat_id: wxConvoU, title, via: '群聊', kind: wr.kind, owner, asker: other ? '我' : $('wrAsk').value.trim(), due: $('wrDue').value, criteria:wr.kind==='need'?$('wrCriteria').value.trim():undefined };
  } else {
    if (!wr.sel) return toast(L(['先选一条事项', 'Pick an item first']));
    u = '/api/work/item';
    b = { ...base, id: wr.sel, ...(wr.st ? { status: wr.st } : {}) };
  }
  const prev = document.activeElement;   // 回车提交在输入框、点按钮在按钮：失败后回到原处，键盘用户直接重试（按钮禁用时焦点会掉到 body）
  wr.busy = true; $('wrGo').disabled = true;
  const r = await post(u, b).catch(e => ({ error: e.message }));
  wr.busy = false; $('wrGo').disabled = false;
  if (r.error) { prev?.isConnected && prev.focus(); return toast('✗ ' + r.error); }
  const st = wr.mode === 'upd' && wr.st && wrStName((fuData?.items || []).find(i => i.id === wr.sel)?.kind, wr.st);
  dlgWxReg.close();
  toast(wr.mode === 'new' ? L(['已登记', 'Logged']) : st ? L([`已附上原话，并标为「${st}」`, `Quote attached, marked ${st}`]) : L(['已附上原话，状态未更改', 'Quote attached; status unchanged']));
  fuRefresh();
}
async function fuRefresh() {
  wkPjs = null;
  if (view === 'wk') loadWk();
  if (wkU && wxShown()) wkLoad(wkU);
  await fuLoad(true);
  if ($('drFuCard').open && fuCur) fuCard(fuCur);
}
const fuFind = id => [...(fuData?.items || []), ...Object.values(bdPg).flatMap(p => p.items || []), ...(wk?.items || []), ...(wkLoose || [])].find(i => i.id === id);
const fuLateDays = due => Math.max(1, Math.floor((Date.now() - new Date(due + 'T00:00:00')) / 86400000));
async function fuLateAsk(at, id) {
  const it = fuFind(id);
  if (!it) return;
  const need = it.kind === 'need';
  const v = await askPop(at, { title: it.title, msg: L([`截止 ${it.due}，已过 ${fuLateDays(it.due)} 天`, `Due ${it.due}, ${fuLateDays(it.due)} days overdue`]) + (it.asker && !wkMe(it.asker) ? ' · ' + it.asker : '') + L(['。取消后原话与记录保留。', '. Cancelling keeps the original messages and history.']),
    actions: [['done', need ? L(['标记已上线', 'Mark shipped']) : L(['标记完成', 'Mark done']), 'pri'], ['due', L(['修改截止日期', 'Change due date'])], ['drop', L(['取消该事项', 'Cancel this item']), 'danger']] });
  if (v === 'done') fuSet(id, { status: need ? 'delivered' : 'done' });
  else if (v === 'due') fuDueAsk(at, id);
  else if (v === 'drop') fuSet(id, { status: 'dropped' });
}
async function fuDueAsk(at, id) {
  const it = fuFind(id), v = await askPop(at, { title: L(['修改截止日期', 'Change due date']), value: it?.due || '', placeholder: 'YYYY-MM-DD', ok: L(['保存', 'Save']) });
  if (v !== null) fuSet(id, { due: v.trim() });
}

