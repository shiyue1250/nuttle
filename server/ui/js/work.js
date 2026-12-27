// ── 在做：会话右侧面板（会话三选一、事项、挂着的在做、成员）+ 在做页 + 交付物抽屉 ──
const WK_P = 'wechat-local';
const WK_KIND = { need: ['需求', 'Request'], todo: ['待办', 'To-do'], block: ['卡点', 'Blocked'], decision: ['决定', 'Decision'] };
const WK_ST = { raised: ['要做', 'To do'], doing: ['在做', 'Doing'], delivered: ['已完成', 'Done'], accepted: ['已验收', 'Accepted'], dropped: ['已取消', 'Dropped'],
  open: ['待做', 'Open'], done: ['已完成', 'Done'], resolved: ['已解决', 'Resolved'], noted: ['记录', 'Noted'] };
const WK_STS = { need: ['raised', 'doing', 'delivered', 'accepted', 'dropped'], todo: ['open', 'done', 'dropped'], block: ['open', 'resolved'], decision: ['noted'] };
const wkFin = s => ['delivered', 'accepted', 'done', 'resolved', 'dropped', 'noted'].includes(s);
const wkWait = i => i.status === 'delivered' && !!i.asker && !wkMe(i.asker);   // 做完了、还要等提的那个人点头：只有别人提的才有这一步（同 work.rs waits）
const wkMe = o => o === '我' || /^me$/i.test(o || '');
const wkSt = s => WK_ST[s] ? L(WK_ST[s]) : esc(String(s ?? ''));  // 认不出的原样显示也要转义：团队成员发来的状态不可信
const wkDay = fmtDay;
const wkProg = g => L([`需求 ${g.need} · 已完成 ${g.accepted + g.delivered}${g.blocked ? ` · 受阻 ${g.blocked}` : ''}`,
  `${g.need} requests · ${g.accepted + g.delivered} done${g.blocked ? ` · ${g.blocked} blocked` : ''}`]);
// 摘要写字的下拉（同 wkMore 的 ⋯）：「＋ 新建」「复制为…」这类一个按钮下几种做法
const dropMenu = (label, inner) => `<details class="more txt" onclick="event.stopPropagation()"><summary>${label}</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false">${inner}</div></details>`;
// 项目页各视图标题行最前的返回（CLARITY-R2：返回与标题同层，不单占一行）
const wkMore = inner => `<details class="more" onclick="event.stopPropagation()"><summary aria-label="${L(['更多操作', 'More'])}">⋯</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false">${inner}</div></details>`;
let wkDays = 30;
let wk = null, wkU = '', wkT = 0, wkPjs = null, wkCur = null, wkPage = null, wkLoose = [];
const wkFind = id => [...(wk?.items || []), ...(wkPage?.items || []), ...wkLoose].find(i => i.id === id);
async function wkPjsLoad() {
  const r = await fetch('/api/work/projects').then(x => x.json()).catch(() => null);
  if (r && !r.error) { wkPjs = r.projects; wkLoose = r.loose || []; wkMine = r.mine || []; }
  return r;
}
// 打开会话时取面板；该自动整理了（有新消息、距上次 ≥ 10 分钟）就在后台整理，整理中每 3 秒再取一次
async function wkLoad(u = wxConvoU) {
  clearTimeout(wkT);
  if (!u) return;
  // 换群：不借用上一个群的内容，先写「正在读取」（原来先清空，读不到就一直空白）
  if (wkU !== u) { wk = null; wkErr = ''; put($('wkPanel'), `<div class="wk-card" aria-busy="true"><span class="sub">${L(['正在读取跟进事项…', 'Loading follow-up items…'])}</span></div>`); }
  wkU = u;
  const r = await fetch(`/api/work/convo?platform=${WK_P}&chat_id=${encodeURIComponent(u)}`).then(x => x.json()).catch(e => ({ error: e.message || String(e) }));
  if (wkU !== u || wxConvoU !== u) return;   // 已切到别的群：旧请求不覆盖新群
  if (!r || r.error) { wkErr = r?.error || L(['读取失败', 'Failed']); return wkRender(); }   // 没取到：就地说明 + 重试；同一群有上次的就留着标「未能更新」
  wkErr = '';
  if (!wkPjs) await wkPjsLoad();
  wk = r;
  if (r.due) { const s = await post('/api/work/convo/update', { platform: WK_P, chat_id: u, auto: true }); if (!s.error && !s.skipped) wk.running = true; }
  if (!fuData) fuLoad().then(() => wkU === u && wk && wkRender());   // @你 来自「今天」那份数据
  wkRender();
  wxMsgFilter();   // 页头「参与 / 关注 / 忽略」跟着处理方式走
  wxRegDecorate();
  if (wk.running && wxShown()) wkT = setTimeout(() => wkLoad(u), 3000);
}
function wkItem(it, page, move) {
  const ev = it.events || [], ai = ev.find(e => e.by === 'ai' && !e.applied), q = page && ev.find(e => e.quote);
  const meta = [it.owner && (wkMe(it.owner) ? L(['我', 'me']) : it.owner), it.due && L([`${fmtYmd(it.due)} 前`, `due ${fmtYmd(it.due)}`]), wkSt(it.status)].filter(Boolean).join(' · ');
  // ⋯ 菜单：最上面一排状态胶囊（当前的高亮），下面是改字段，最后隔开放「划掉」
  const menu = wkMore((WK_STS[it.kind].length > 1 ? `<div class="wk-mst"><span>${L(['状态', 'Status'])}</span><div>${WK_STS[it.kind].map(s => `<button class="${s === it.status ? 'act' : ''}" onclick="wkSet(${it.id},{status:'${s}'})">${wkSt(s)}</button>`).join('')}</div></div>` : '')
    + ['owner', 'due', 'title'].map(f => `<button class="ghost" onclick="wkEdit(this,${it.id},'${f}')">${L({ owner: ['修改负责人…', 'Change owner…'], due: ['修改截止日期…', 'Change due date…'], title: ['修改标题…', 'Rename…'] }[f])}</button>`).join('')
    + ((wkPjs || []).length ? `<button class="ghost" onclick="wkEdit(this,${it.id},'project')">${L(['修改归属…', 'Move to project…'])}</button>` : '')
    + (it.kind === 'need' ? `<button class="ghost" onclick="botAskFromK(${jsq(L([`/评估 ${it.title}（项目里的需求条目 #${it.id}）`, `/assess ${it.title} (request item #${it.id})`]))})">${L(['交给 Bot 评估', 'Assess with Bot'])}</button>` : '')
    + `<hr class="wk-hr"><button class="ghost danger-t" onclick="wkSet(${it.id},{dismissed:true},true)">${L(['标为无关', 'Dismiss'])}</button>`);
  // 未归属页（W06）：逾期的标出来；「归到项目…」露在行上，用的还是 ⋯ 里那个归属弹窗（菜单里的照旧在）
  const late = move && it.due && it.due < new Date().toLocaleDateString('sv') && !wkFin(it.status);
  const mv = move && (wkPjs || []).length ? `<a class="wk-mv" role="button" tabindex="0" onclick="event.stopPropagation();wkLooseMove(this,${it.id})" onkeydown="event.stopPropagation();keyAct(event,this)">${L(['归到项目…', 'Move to project…'])}</a>` : '';
  return `<div class="wk-it" onclick="wkJump(${it.id}${q && q.id != null ? ',' + jsq(q.id) : ''})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${late ? `<span class="f-st warn">${L(['逾期', 'Overdue'])}</span>` : ''}<span class="wk-k ${it.kind}">${L(WK_KIND[it.kind] || [it.kind, it.kind])}</span><span class="t" translate="no">${esc(it.title)}<i>${esc(meta)}${it.by === 'human' ? L([' · 已手动修改', ' · edited by you']) : ''}</i>`
    + `${ai ? `<i class="ai">${L(['AI 认为：', 'AI thinks: '])}${wkSt(ai.to_status)}</i>` : ''}${q ? `<span class="wk-q" title="${esc(q.quote)}">${W('「', '“')}${wxEmo(esc(q.quote))}${W('」', '”')}</span>` : ''}</span>${mv}${menu}</div>`;
}
// 群右栏（第 8、9 页）：没跟进时一句说明 + 「跟进该群」；跟进后只说这个群要你做什么（同首页「今天」的同一份数据）、三个数点了去看板。
// 「只存进知识 / 不再跟进」、成员与客户、立即整理收在右上「⋯」
// 右栏页签：只有完整的跟进卡片才分页签；关键词命中仍是原来的 #wxHits，按页签显隐
let wkTab = 'todo', wkTabs = false, wxHitN = 0, wkErr = '';
function wkSideSync() { $('wxHits').hidden = !wxHitN || (wkTabs && wkTab !== 'hit'); }
function wkTabSet(k) { wkTab = k; wkRender(); $('wkTab-' + k)?.focus(); }
function wkRender() {
  wkTabs = false; wkRender0();
  // 跟进事项没取到（78B）：没有旧内容就整块写「无法读取 · 重试」，有同一群上次的就在顶上标「未能更新」；不写成 0 条或「暂无事项」
  if (wkErr) {
    const el = $('wkPanel'), a = `<a class="olink" role="button" tabindex="0" onclick="wkRetry()" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a>`;
    if (!wk) put(el, `<div class="wk-card"><div class="wk-err" role="alert">${L(['无法读取跟进事项：', 'Couldn’t load follow-up items: '])}${esc(wkErr)} · ${a}</div></div>`);
    else { el.insertAdjacentHTML('afterbegin', `<div class="wk-err" role="alert">${L(['未能更新：', 'Couldn’t update: '])}${esc(wkErr)}${L(['，以下是上次读到的', ' — showing the last copy'])} · ${a}</div>`); el._h = null; }   // 绕过了 put，下次要整块重写
  }
  wkSideSync();
}
// 重试只重新读当前群的事项，左侧消息和滚动不动；回来后焦点放到页签（或仍失败时的重试）上
async function wkRetry() { await wkLoad(wkU); ($('wkTab-' + wkTab) || $('wkPanel').querySelector('.wk-err a'))?.focus(); }
function wkRender0() {
  const r = wk, c = r?.convo, el = $('wkPanel');
  const rel = r ? r.relation || (c?.enabled ? 'participate' : 'ignore') : '';
  $('wxView').classList.toggle('wk-lite', !!r && rel !== 'participate');
  if (!r) return put(el, '');
  if (rel !== 'participate') {
    $('wkMini').textContent = L(['跟进', 'Track']);
    // 处理方式在页头「参与 / 关注 / 忽略」里改，这里不再写一遍
    return put(el, `<div class="wk-card"><div class="fu-hd"><b>${L(['客户事项', 'Client items'])}</b>${tmTip([(r.model_ready ? `读近 30 天的消息，发送至 ${hostOf(r.model_url)}；之后每小时检查一次新消息` : '需要先配置模型') + (c ? '；以前整理的事项保留' : ''), (r.model_ready ? `Reads the last 30 days via ${hostOf(r.model_url)}, then hourly` : 'Needs a model first') + (c ? '; earlier items are kept' : '')])}<span class="grow"></span>
      <button class="mini pri" onclick="fuFollow()">${L([wkU.endsWith('@chatroom') ? '跟进该群' : '跟进该会话', 'Follow this chat'])}</button></div></div>`);
  }
  const items = r.items || [], pj = (r.projects || [])[0], g = fuGroups(items), at = fuAtRows(fuData?.at, wkU);
  const more = wkMore(`<button class="ghost" onclick="wkUpdate()">${L(['现在整理新消息', 'Track new messages now'])}${r.pending ? ` · ${r.pending}` : ''}</button><button class="ghost" onclick="wkRolesOpen()">${L(['成员与客户…', 'Members & clients…'])}</button>`
    + `<hr class="wk-hr"><button class="ghost" onclick="wkRel('watch')">${L(['只存进知识', 'Knowledge only'])}</button><button class="ghost danger-t" onclick="wkRel('ignore')">${L(['不再跟进', 'Stop following'])}</button>`);
  const head = `<div class="fu-hd"><span class="wk-foot" translate="no">${L(['跟进中', 'Following'])}${pj ? ' · ' + esc(pj.name) : ''}</span><span class="grow"></span>${more}</div>`
    + (c.last_error ? `<div class="err">${esc(oneLang(c.last_error))} <a onclick="wkUpdate()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a></div>` : '');
  // 第一次读：数字边读边涨，看得到它在干活
  if (!c.last_run_at) {
    const n = k => items.filter(k).length;
    $('wkMini').textContent = L(['正在读…', 'Reading…']);
    return put(el, `<div class="wk-card">${head}<b>${L(['正在读近 30 天的消息…', 'Reading the last 30 days…'])}</b><div class="bar busy"><i></i></div>
      <div class="fu-nums"><div class="r"><span>${L(['找到需求', 'Requests found'])}</span><b>${n(i => i.kind === 'need')}</b></div><div class="r"><span>${L(['客户欠你的', 'Owed by the client'])}</span><b>${n(i => ['todo', 'block'].includes(i.kind) && !wkMe(i.owner))}</b></div><div class="r"><span>${L(['定下的事', 'Decisions'])}</span><b>${n(i => i.kind === 'decision')}</b></div></div>
      ${pj ? `<span class="wk-foot" translate="no">${L([`已建好项目「${esc(pj.name)}」，名字可以改。以后每小时自动看新消息。`, `Project “${esc(pj.name)}” is set up; rename it any time. New messages are checked hourly.`])}</span>` : ''}</div>`);
  }
  const rows = [...at, ...g.due.map(i => fuItemRow(i, 'due')), ...g.off.map(i => fuItemRow(i, 'off')), ...g.mine.map(i => fuItemRow(i, 'mine'))];
  // 同看板口径（待核对的留在在做）；数的是整个项目、点了也去项目看板（原来只数本会话，与看板对不上）
  const pItems = pj && fuData ? fuData.items.filter(i => i.project_id === pj.id) : items;
  const bc = bdCols(pItems), cnt = { raised: bc.todo.length, doing: bc.doing.length + bc.stale.length, live: bc.live.length };
  $('wkMini').textContent = L([`待你处理 ${rows.length}`, `${rows.length} for you`]);
  // 右栏分三类、一次只看一类：待处理 / AI 待核对 / 关键词命中；左侧消息不动，切页签不滚动左侧
  wkTabs = true;
  const tabs = [['todo', ['待处理', 'For you'], rows.length], ['chk', ['AI 待核对', 'AI to check'], g.chk.length], ['hit', ['关键词命中', 'Keyword hits'], wxHitN]];
  const body = wkTab === 'chk' ? (g.chk.length ? g.chk.map(i => fuRow({ t: esc(i.title), st: L(['待核对', 'To check']), open: `fuCard(${i.id})` })).join('') + `<a class="f-go" style="text-align:left" onclick="fuCheck(fuGroups(wk.items).chk)" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['逐条核对 ›', 'Check them one by one ›'])}</a>` : `<span class="sub">${L(['没有待核对的 AI 判断', 'No AI calls to check'])}</span>`)
    : wkTab === 'hit' ? (wxHitN ? '' : `<span class="sub">${L(['这段对话里没有命中关注的关键词', 'No followed keywords in this chat'])}</span>`)   // 命中列表本身是下面的 #wxHits
    : rows.length ? fuCardGrp('wk', L(['待你处理', 'For you']), rows, { max: 6 }) : `<span class="sub">${L(['该群暂无待你处理的事项', 'Nothing for you in this chat right now'])}</span>`;
  put(el, `<div class="wk-card">${head}${r.running ? `<span class="wk-foot">${L(['整理中…', 'Tracking…'])}</span>` : ''}
    <div class="seg wk-tabs" role="group">${tabs.map(([k, t, n]) => `<button id="wkTab-${k}" class="${wkTab === k ? 'act' : ''}" aria-pressed="${wkTab === k}" onclick="wkTabSet('${k}')">${L(t)}${n ? ` <small>${n}</small>` : ''}</button>`).join('')}</div>
    ${body}
    ${pj ? `<div class="fu-cnt">${[['raised', ['要做', 'To do']], ['doing', ['在做', 'Doing']], ['live', ['完成', 'Done']]].map(([k, t]) => `<button onclick="wkGo(${pj.id})"><b>${cnt[k]}</b>${L(t)}</button>`).join('')}</div>
      <div class="fu-hd"><a class="f-go" style="text-align:left" onclick="wkGo(${pj.id})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['打开看板 ›', 'Open board ›'])}</a><span class="grow"></span><a class="f-go" onclick="bdPg[${pj.id}] ||= { items: wk.items };fuReg(this,${pj.id})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['＋ 记一条需求', '+ Add a request'])}</a></div>`
    : `<button class="mini" onclick="fuBoard()">${L(['建看板', 'Create a board'])}</button>`}</div>`);
}
// 以前设成「参与」、还没挂项目的群：用群名建一个并挂上
async function fuBoard() {
  const c = (wxChatData || []).find(x => x.username === wkU), name = [...(c?.name || $('wxHdTitle').textContent || '').trim()].slice(0, 40).join('') || L(['新项目', 'New project']);
  const r = await post('/api/work/projects', { name });
  if (r.error) return toast('✗ ' + r.error);
  const a = await post('/api/work/projects', { id: r.id, add_convo: { platform: WK_P, chat_id: wkU } });
  if (a.error) return toast('✗ ' + a.error);
  fuRefresh();
}
// 会话三选一：设参与后立刻整理一次；从参与改走时提示条带撤销（整理过的事项保留）
async function wkRel(rel) {
  const u = wkU, prev = wk?.relation, c = (wxChatData || []).find(x => x.username === u);
  const r = await post('/api/work/convo', { platform: WK_P, chat_id: u, relation: rel, days: wkDays, name: c?.name || $('wxHdTitle').textContent });
  if (r.error) return toast('✗ ' + r.error);
  if (rel === 'participate') await postT('/api/work/convo/update', { platform: WK_P, chat_id: u });
  else if (prev === 'participate') toast(rel === 'watch' ? L(['已改为关注，事项保留', 'Switched to Follow; items kept']) : L(['已改为不处理，事项保留', 'Switched to Ignore; items kept']),
    { label: L(['撤销', 'Undo']), run: () => postT('/api/work/convo', { platform: WK_P, chat_id: u, relation: 'participate' }).then(() => { wkLoad(u); poll(); }) });
  wkLoad(u); poll();
}
async function wkUpdate() {
  const r = await post('/api/work/convo/update', { platform: WK_P, chat_id: wkU });
  if (r.error) return toast('✗ ' + r.error);
  wkLoad(wkU);
}
// 点事项：在这个会话里就滚到原句闪一下，不在就打开会话再定位（同「回到现场」）
function wkJump(id, eventId) {
  const it = (eventId != null && fuFind(id)) || wkFind(id);   // 行上显示哪条原话就跳哪条，不取第一条
  const e = it?.events?.find(x => x.ref_id && x.msg_ts && (eventId == null || (x.id != null && String(x.id) === eventId)));
  if (!e) return toast(L(['原话已不可用', 'Source unavailable']));
  if (eventId != null && $('drFuCard').open) drClose('drFuCard');
  if (!it.chat_id) return openThread({ platform: e.platform, kind: e.kind, id: e.ref_id });   // 从简报交来的待办
  const quote = e.quote || '';
  if (wxShown() && wxConvoU === it.chat_id) { wxJumpTo = { ts: e.msg_ts, text: quote, id:e.ref_id }; wxJump(wxRecMsgs); }
  else wxGoto(it.chat_id, e.msg_ts, quote, e.ref_id);
}
async function wkEdit(btn, id, f) {
  const it = wkFind(id);
  if (!it) return;
  const at = btn.closest('details') || btn;
  // 归属从进行中的在做里选（原来要手打名字，打错就「不存在该在做」）；现归属不在进行中也列上，免得一保存就被清掉
  if (f === 'project') {
    const ps = (wkPjs || []).filter(p => p.status === 'active' || p.id === it.project_id);
    const v = await askPop(at, { title: L(['归属的项目', 'Project']), options: [['', L(['不归属', 'None']), { on: !it.project_id }], ...ps.map(p => [p.id, p.name, { icon: ndsIcon('folder'), on: p.id === it.project_id }])], pick: true });
    if (v === null) return;
    const p = ps.find(p => String(p.id) === v);
    return wkSet(id, { project_id: p ? p.id : null });
  }
  const [t, val, msg = '', ph = ''] = { owner: [['负责人', 'Owner'], it.owner, L(['本人填「我」', 'Type “me” for yourself'])], due: [['截止日期', 'Due date'], it.due || '', '', 'YYYY-MM-DD'], title: [['标题', 'Title'], it.title] }[f];
  const v = await askPop(at, { title: L(t), value: val, msg, placeholder: ph, ok: L(['保存', 'Save']) });
  if (v !== null) wkSet(id, { [f]: v.trim() });
}
async function wkSet(id, b, undo) {
  const r = await post('/api/work/item', { id, ...b });
  if (r.error) return toast('✗ ' + r.error);
  if (undo) toast(L(['已标为无关', 'Dismissed']), { label: L(['撤销', 'Undo']), run: () => wkSet(id, { dismissed: false }) });
  wkRefresh();
}
function wkRefresh() { wkPjs = null; if (view === 'wk') loadWk(); if (wkU && wxShown()) wkLoad(wkU); }
// 成员与客户：分组（客户 / 同事 / 其他成员）+ 头像 + 发言数 + 两个按钮的分段，点一下就存；再点一次取消。AI 猜的标「AI 猜的」
function wkRolesOpen() { $('wkRolesQ').value = ''; wkRolesRender(); drOpen('drWkRoles'); }
function wkRolesRender() {
  const q = $('wkRolesQ').value.trim().toLowerCase();
  const ms = (wk?.members || []).filter(m => !m.self && m.name && m.name !== 'null' && (!q || m.name.toLowerCase().includes(q)));
  const row = m => `<div class="wk-role"><span class="fl-av" style="--h:${flHue(m.name)}" aria-hidden="true" translate="no">${esc(flInit(m.name))}</span>
    <span class="nm"><b translate="no">${flNick(m.name)}</b><i>${L([`${m.count} 条消息`, `${m.count} messages`])}${m.role && m.by === 'ai' ? L([' · AI 推断', ' · guessed by AI']) : ''}</i></span>
    <span class="seg">${[['client', ['客户', 'Client']], ['colleague', ['同事', 'Colleague']]].map(([k, t]) => `<button class="${m.role === k ? 'act' : ''}" onclick="wkRoleSet(${jsq(m.name)},'${k}')">${L(t)}</button>`).join('')}</span></div>`;
  const grp = (t, l) => l.length ? `<div class="wk-sec">${t} ${l.length}</div>${l.map(row).join('')}` : '';
  put($('wkRoles'), grp(L(['客户', 'Clients']), ms.filter(m => m.role === 'client')) + grp(L(['同事', 'Colleagues']), ms.filter(m => m.role === 'colleague'))
    + ((l, few) => !l.length || few ? grp(L(['其他成员', 'Others']), l) : lkFold('others', L(['其他成员', 'Others']), l.map(row).join(''), { n: l.length }))(ms.filter(m => !m.role), !!q || !ms.some(m => m.role))   // 搜索时、一个都没标过时直接列
    || (q ? dsMiss(L(['没有匹配的成员', 'No matching members']), "$('wkRolesQ').value='';wkRolesRender()") : dsNone('users', L(['暂无成员', 'No members yet']))));
}
async function wkRoleSet(name, role) {
  const m = wk.members.find(x => x.name === name), next = m.role === role && m.by !== 'ai' ? null : role;
  const r = await post('/api/work/convo', { platform: WK_P, chat_id: wkU, roles: { [name]: next } });
  if (r.error) return toast('✗ ' + r.error);
  Object.assign(m, { role: next, by: next ? 'human' : null });
  wkRolesRender(); wkRender();
}
// 交付物：生成草稿 → 抽屉里改总结、预览 → 复制 / 下载 / 推送，推送与导出标记为已交付
let wkOutCur = null, wkPushT = null;
const WK_OUT = { weekly: ['项目周报', 'Weekly report'], client_report: ['客户交付报告', 'Delivery report'], post: ['图文稿', 'Photo post'], script: ['口播稿', 'Talking-head script'], storyboard: ['分镜脚本', 'Storyboard'],
  mine: ['我的周报', 'My weekly report'], recap: ['阶段总结', 'Recap'], backlog: ['需求池', 'Backlog'], selection: ['选品报告', 'Selection report'] };
const wkContent = k => ['post', 'script', 'storyboard', 'selection'].includes(k);
async function wkOut(pid, kind, brief) {
  toast(L(['正在生成…', 'Generating…']));
  const r = await post('/api/work/output', { project_id: pid, kind, brief });
  if (r.error) return toast('✗ ' + r.error);
  // 新生成的周报回执省略项目编号，沿用发起时的项目，避免切换后串到别的项目。
  wkOutShow(kind === 'weekly' ? { ...r, project_id: r.project_id ?? pid } : r);
  if (view === 'wk') loadWk();
}
// 出稿：先问一句要求（可空），素材只用这件在做挂着的知识分类
async function wkCreate(btn, kind) {
  const brief = await askPop(btn, { title: L([`生成${L(WK_OUT[kind])}`, `New ${L(WK_OUT[kind]).toLowerCase()}`]), placeholder: L(['读者、篇幅、风格（选填）', 'Audience, length, style (optional)']), area: true, ok: L(['开始生成', 'Write']) });
  if (brief !== null) wkOut(wkCur, kind, brief.trim());
}
// 打开稿件：连点只认最后一次、中途去了别的页就作废（rdSeq）；读取失败当场说，留在原页，再点一次即重试
async function wkOutOpen(id) {
  const seq = ++rdSeq;
  const r = await fetch('/api/work/output?id=' + id).then(x => x.ok ? x.json() : x.json().catch(() => ({ error: 'HTTP ' + x.status }))).catch(() => null);
  if (seq !== rdSeq) return;
  if (!r || r.error) return toast('✗ ' + L(['稿件读取失败，可再次重试', 'Could not load the draft — click again to retry']) + (r?.error ? '（' + r.error + '）' : ''));
  wkOutShow(r, seq);
}
// 交付物抽屉：顶上一排状态胶囊；正文按段落 / 小标题 / 列表排成一张「纸」；模型写的开头一句单独一块，点「改这句」在贴边小弹层里改；
// 出稿的依据收进可展开的一行，照抄原话的片段排在最前面
function wkDocHtml(o) {
  const out = []; let list = null;
  const flush = () => { if (list) { out.push(`<ul>${list.join('')}</ul>`); list = null; } };
  (o.body || '').split('\n').forEach((ln, i) => {
    const t = ln.trim(); let m;
    if (i === 0) return out.push(`<h3>${esc(t)}</h3>`);
    if (!t) return flush();
    if (/^(一句话|In short)[:：]/.test(t)) return;   // 开头一句在上面单独一块
    if(t.startsWith('· ') && o.kind==='weekly' && o.project_id>0 && (m=t.match(/\[#(\d+) V(\d+)\]$/))) {
      return (list ||= []).push(`<li>${esc(t.slice(2,m.index))}<button class="ghost-pill" onclick="dvOpen(${+m[1]},${+o.project_id},${+m[2]})">#${m[1]} V${m[2]} ›</button></li>`);
    }
    if (t.startsWith('· ')) return (list ||= []).push(`<li>${esc(t.slice(2))}</li>`);
    flush();
    if ((m = t.match(/^(.{1,24}?)[（(](\d+)[）)]$/))) return out.push(`<h4>${esc(m[1])}<span class="cnt">${m[2]}</span></h4>`);
    if (/^(镜头|Shot)\s*\d+\s*\|/.test(t)) return out.push(wkShotHtml(t));
    out.push(`<p>${esc(t).replace(/^【[^】]{1,12}】/, x => `<em>${x}</em>`)}</p>`);   // 只有段首的提示单独成行，段中的照原文
  });
  flush();
  return out.join('');
}
// 分镜一行「镜头1 | 画面 | 台词：… | 4」→ 一镜一组；不是正好四段的原样整行显示，不丢字、不补时长
function wkShotHtml(t) {
  const f = t.split('|').map(x => x.trim());
  if (f.length !== 4) return `<p>${esc(t)}</p>`;
  const [no, scene, line, dur] = f, m = line.match(/^(字幕|台词|旁白|Caption|Line|VO)\s*[:：]\s*/);
  return `<div class="wk-shot"><div class="sh-h"><span>${esc(no)}</span><span>${esc(/^\d+(\.\d+)?$/.test(dur) ? dur + L([' 秒', 's']) : dur)}</span></div>`
    + `<p class="sh-s">${esc(scene)}</p><p class="sh-l">${m ? `<i>${esc(m[1])}</i>${esc(line.slice(m[0].length))}` : esc(line)}</p></div>`;
}
