// 打开会话：有缓存立刻显示（后台已经把关注会话的新消息读好了）；后台正在读新消息时给一行小字，读完自动补上。
let wxConvoT, wxConvoSeq = 0;
async function wxConvoLoad(refresh, quiet) {
  const lim = $('wxConvoRange').value, u = wxConvoU, my = ++wxConvoSeq, had = $('wxConvoMsgs');
  clearTimeout(wxConvoT);
  // 安静地补新消息：已经画着更多条（2000 / 全部）时只取最近 500 条接上去——原来每来一条就把整个群重取一遍（全部 = 9 MB、7 秒）
  const tail = quiet === true && had._ms?.length > 500;
  if (!quiet) {
    had._ms = had._rows = null;
    $('wxHdSub').textContent = '';
    $('wxConvoMsgs').innerHTML = ''; $('wxConvoMsgs')._h = null;   // put() 按上次写入的字符串判断，清空后要一起忘掉
    $('wxConvoMsgs').classList.remove('wx-full');
    wxHitN = 0; $('wxHits').hidden = true;
    // 有缓存时应用忙也可能慢一两秒，只写「加载中」；超过 6 秒才是真在解密（1.5 秒就说「第一次打开」会误报）
    const say = t => { if (wxConvoU === u) $('wxConvoMsgs').innerHTML = `<div class="empty">${t}</div>`; };
    wxConvoT = setTimeout(() => {
      say(L(['正在读取…', 'Loading…']));
      wxConvoT = setTimeout(() => say(L(['首次打开需解密，约 1 分钟…', 'First open: decrypting, about a minute…'])), 4500);
    }, 600);
  }
  const since = lim.startsWith('since:') ? lim.slice(6) : '';
  const r = await fetch(wxRemote ? `/api/wechat-local/remote_chat?device=${encodeURIComponent(wxRemote._dev)}&username=${encodeURIComponent(u)}&limit=500`
    : `/api/wechat-local/chat?username=${encodeURIComponent(u)}&limit=${tail ? 500 : since ? 'all' : lim}${since && !tail ? '&since=' + since : ''}&refresh=${refresh ? 1 : 0}`).then(x => x.json()).catch(() => null);
  clearTimeout(wxConvoT);
  if (my !== wxConvoSeq || wxConvoU !== u || !wxShown()) return;   // 换了会话或范围、或已经离开：这份是旧的
  if (!r || r.error) {
    const why = oneLang(r?.error) || L(['读取失败', 'Couldn’t load']);
    if (quiet) $('wxHdSub').textContent = why;
    else $('wxConvoMsgs').innerHTML = `<div class="empty">${esc(why)} <button class="mini" onclick="wxConvoLoad(true)">${L(['重试', 'Retry'])}</button></div>`;
    return;
  }
  const box = $('wxConvoMsgs'), atEnd = box.scrollHeight - box.scrollTop - box.clientHeight < 40;
  // 和已画的接上：窗口外的旧消息留着，往上翻看时画面不跳；取回来的反而更旧（存着的那份还没更新）就先不动
  const was = quiet && box._ms, at0 = was ? was.findIndex(m => m.id && m.id === r.messages[0]?.id) : -1;
  if (at0 >= 0) r.messages = (r.messages.at(-1).ts || 0) >= (was.at(-1).ts || 0) ? [...was.slice(0, at0), ...r.messages] : was;
  else if (tail) return wxConvoLoad(refresh, 'all');   // 新消息超过 500 条，接不上：按原来的范围整个取
  // 条数下拉框里已经写了，页头不再重复；后台读新消息超过 0.7 秒才说一声，免得一闪
  $('wxHdSub').textContent = r.updating && quiet ? L(['正在读取新消息…', 'Reading new messages…']) : oneLang(r.late) || '';
  const kws = follows?.keywords || [], grp = u.endsWith('@chatroom'), fp = new Set(gtFollowed());
  wxRecMsgs = r.messages;
  wxChatGeneration = wxRemote ? undefined : r.chat_generation;
  // 群里点发言人的名字关注 / 取消关注；关注的名字前带 ★
  const who = m => !m.from ? '' : !grp ? `<span class="wx-from">${esc(m.from)}</span>`
    : `<span class="wx-from fl${gtIsFollowed(fp, m.from, m.from_id) ? ' on' : ''}" onclick="wxFollowPerson(${jsq(m.from)},${jsq(m.from_id || '')})" title="${esc(gtIsFollowed(fp, m.from, m.from_id) ? L(['取消关注', 'Unfollow']) : L(['关注此人', 'Follow']))}">${esc(m.from)}</span>`;
  const from = (m, i) => { const p = r.messages[i - 1]; return p && !p.system && !p.self && p.from === m.from && m.ts - p.ts < 600 ? '' : `<span class="wx-by">${who(m)}<time>${m.ts ? esc(wxShortT(m.ts)) : ''}</time></span>`; };
  const rows = r.messages.map((m, i) => m.system ? (m.text && m.text !== '[系统消息]' ? `<div class="wx-sys">${esc(m.text)}</div>` : '') :
    `<div class="wx-msg ${m.self ? 'me' : ''}" id="wxm-${i}" data-i="${i}"${m.id ? ` data-mid="${esc(m.id)}"` : ''} translate="no">${m.self ? '' : from(m, i)}${m.record ? wxRecCard(m, `recOpen(wxRecMsgs[${i}])`) : m.img ? wxImg(m) : m.video ? wxVideo(m) : m.voice ? wxVoice(m) : m.finder ? wxFinderCard(m) : m.url ? wxLinkCard(m) : `<span class="wx-bubble">${wxEmo(hl(m.text || '', kws))}</span>`}${m.id ? refChip('wechat-local', 'message', m.id, '', 1) : ''}</div>`
  ), html = rows.join(''), old = quiet && box._rows;
  if (old && rows.length > old.length && putSame(box, box._h) && old.every((x, i) => x === rows[i])) { box.insertAdjacentHTML('beforeend', rows.slice(old.length).join('')); putMark(box, html); }
  else put(box, html);
  box._ms = r.messages; box._rows = rows;
  wxHitsRender(r.messages, kws);
  wxRegDecorate();
  wxMsgFilter();
  if (wxJumpTo) wxJump(r.messages);
  else if (!quiet || atEnd) box.scrollTop = box.scrollHeight;
  // 后台正在读（多半半秒内读完）：过一会儿安静地再取一次（只读缓存，不解密），读完的新消息就补上了；没读完就隔 3 秒再取
  if (r.updating) wxConvoT = setTimeout(() => wxConvoLoad(false, true), quiet ? 3000 : 700);
}
// 关键词命中：这段对话里含关注的关键词的消息，新的在上；点一条滚到那句
function wxHitsRender(msgs, kws) {
  const lk = kws.map(k => k.toLowerCase());
  const hits = msgs.map((m, i) => ({ m, i, k: !m.system && kws[lk.findIndex(k => (m.text || '').toLowerCase().includes(k))] })).filter(x => x.k).reverse();
  wxHitN = hits.length;
  if (wkTabs) { const b = $('wkTab-hit'); if (b) put(b, L(['关键词命中', 'Keyword hits']) + (wxHitN ? ` <small>${wxHitN}</small>` : '')); }   // 页签上的数跟着更新，不重画整块
  wkSideSync();
  put($('wxHits'), hits.length ? `<div class="cap">${L([`关键词命中 ${hits.length} 条`, `${hits.length} keyword hits`])}</div>` + hits.map(({ m, i, k }) =>
    `<button class="wx-hit" onclick="wxFlash(${i})"><b translate="no">${esc(k)}</b><span translate="no">${esc(m.from ? m.from + '：' : '')}${hl(m.text, kws)}</span><i>${esc(thTime(m.ts))}</i></button>`).join('') : '');
}
function wxTab(t) {
  const day = t === 'today';
  $('wxView').classList.toggle('today', day);
  $('wxToday').hidden = !day;
  $('wxConvoView').querySelector('.wx-convo-row').hidden = day;
  $('wxSeg').querySelectorAll('button').forEach(b => b.setAttribute('aria-pressed', b.dataset.t === t));
  if (day) gtLoad(1); else if (!wxJumpTo) { const b = $('wxConvoMsgs'); b.scrollTop = b.scrollHeight; }
}
let gtData = null, gtSeq = 0;
const gtMsg = t => put($('wxToday'), `<div class="gt"><div class="gt-empty">${t}</div></div>`);
// 先给存着的；auto=1 且该重整（stale）时后台整理（约半分钟，要已登录、模型确认过），整理完换上
let gtT = 0;
async function gtLoad(auto) {
  const u = wxConvoU, my = ++gtSeq, on = () => my === gtSeq && u === wxConvoU;
  const get = a => fetch(`/api/wechat-local/today?username=${encodeURIComponent(u)}&auto=${a}`).then(x => x.json()).catch(() => null);
  clearTimeout(gtT);
  if (gtData?.u !== u) { gtData = null; gtMsg(L(['读取中…', 'Loading…'])); }
  let r = await get(0) || {};
  if (!on()) return;
  if (auto && r.stale) {
    gtData = { ...r, u, running: true }; gtRender();
    const n = await get(1);
    if (!on()) return;
    if (!n || n.error) toast('✗ ' + (n?.error || L(['整理失败', 'Could not sort'])));
    else r = n.running ? { ...r, running: true } : n;
  }
  gtData = { ...r, u };
  gtRender();
  gtSharesLoad();
  if (r.running) gtT = setTimeout(() => on() && $('wxView').classList.contains('today') && gtLoad(1), 4000);
}
async function gtRun() {
  const m = await kbModel(L(['本群今日消息', 'Today in this group']));
  if (!m) return;
  const u = wxConvoU, my = ++gtSeq;
  gtData = { ...gtData, u, running: true }; gtRender();
  let r;
  try { r = await postJ('/api/wechat-local/today', { username: u, ...m }); } catch (e) { toast(e.message); return gtLoad(0); }
  if (my !== gtSeq || u !== wxConvoU) return;
  gtData = { ...r, u };
  gtRender();
}
function gtRender() {
  const d = gtData, now = d.now_total || 0, ts = d.topics || [];
  if (d.error) return gtMsg('✗ ' + esc(d.error));
  if (d.running && !d.date) return gtMsg(L(['正在整理今天的消息，约半分钟…', 'Sorting today’s messages, about half a minute…']));
  if (!now && !ts.length) return gtMsg(L(['今日暂无消息', 'No messages today']));
  const hd = sub => `<div class="gt-hd"><b>${L(['今天聊了什么', 'What was discussed today'])}</b><span class="sub">${sub}</span>`;
  if (!d.date) return put($('wxToday'), `<div class="gt">${hd(L([`${now} 条`, `${now} messages`]))}</div>
    <div style="margin-top:var(--sp-2)"><button class="mini pri" onclick="gtRun()">${L(['整理今天', 'Sort today'])}</button></div></div>`);
  const all = d.total || 1, more = now - (d.total || 0), o = d.other || {};
  const pct = n => `${L([`${n} 条`, `${n}`])} · ${Math.round(n * 100 / all)}%`;
  put($('wxToday'), `<div class="gt-wrap"><div class="gt">${hd(L([`${d.total} 条 · ${d.speakers} 人发言`, `${d.total} messages · ${d.speakers} people`]))}<span class="grow"></span>
    ${d.running ? `<span class="sub">${L(['整理中', 'Sorting'])}</span>` : more > 0 ? `<span class="sub">${L([`之后又有 ${more} 条`, `${more} more since`])}</span><button class="mini" onclick="gtRun()">${L(['重新整理', 'Sort again'])}</button>` : ''}</div>
    <div class="gt-bar">${ts.map((x, i) => `<i class="gt-c${i}" style="flex:${x.count}"></i>`).join('')}${o.count ? `<i class="gt-cx" style="flex:${o.count}"></i>` : ''}</div>
    ${ts.map((x, i) => `<div class="gt-t" role="button" tabindex="0" onclick="gtOpen(${i})" onkeydown="keyAct(event,this)"><i class="d gt-c${i}"></i><b translate="no">${esc(x.title || '')}</b><span class="n">${pct(x.count)}</span><p translate="no">${esc(x.summary || '')}</p></div>`).join('')}
    ${o.count ? `<div class="gt-t other"><i class="d gt-cx"></i><b>${L(['其他', 'Other'])}</b><span class="n">${pct(o.count)}</span><p translate="no">${esc(o.summary || '')}</p></div>` : ''}</div>
    ${gtPeople(d)}</div>`);
}
// 关注的人：微信群里关注的人复用「关注作者」（platform = wechat-local，按名字认）
// 有微信号的按 `id:<wxid>` 认（同名不串人），旧的只存名字的仍按名字；gtKey 给一条发言 / 一个成员算同一个键
const gtFollowed = () => (follows?.authors || []).filter(a => a.platform === 'wechat-local').map(a => a.author_id ? 'id:' + a.author_id : a.author);
const gtFollowedNames = () => (follows?.authors || []).filter(a => a.platform === 'wechat-local').map(a => a.author);
const gtKey = (name, id) => id ? 'id:' + id : name;
const gtIsFollowed = (fp, name, id) => fp.has(gtKey(name, id)) || fp.has(name);
const GT_K = { share: ['分享', 'Shared'], answer: ['解答', 'Answered'], view: ['观点', 'View'], chat: ['闲聊', 'Chat'] };
function gtPeople(d) {
  const ps = d.people || [], pend = d.people_pending || [];
  const body = ps.map((p, pi) => {
    const real = p.segs.map((x, si) => ({ x, si })).filter(({ x }) => x.kind !== 'chat'), chat = p.segs.filter(x => x.kind === 'chat');
    const by = k => p.segs.filter(x => x.kind === k).length;
    const sum = [L([`今天 ${p.count} 条`, `${p.count} today`]), ...['share', 'answer', 'view'].filter(by).map(k => L([`${by(k)} 段${GT_K[k][0]}`, `${by(k)} ${GT_K[k][1].toLowerCase()}`]))].join(' · ');
    return `<div class="gt-p"><div class="gt-who"><span class="av" translate="no">${flInit(p.name)}</span><div><b translate="no">${esc(p.name)}</b><span class="sub">${sum}</span></div>
      ${wkMore(`<button class="ghost" onclick="wxFollowPerson(${jsq(p.name)},${jsq((p.key || '').startsWith('id:') ? p.key.slice(3) : '')})">${L(['取消关注', 'Unfollow'])}</button>`)}</div>
      ${real.map(({ x, si }) => `<div class="gt-s" role="button" tabindex="0" onclick="gtSeg(${pi},${si})" onkeydown="keyAct(event,this)"><time>${esc(thTime(x.ts).split(' ').pop())}</time><div translate="no"><span class="gt-k ${x.kind}">${L(GT_K[x.kind])}</span>${esc(x.title)}</div></div>`).join('')}
      ${chat.length ? `<div class="gt-fold" role="button" tabindex="0" onclick="gtSeg(${pi},-1)">${L([`闲聊 ${chat.length} 段已折叠`, `${chat.length} chat segment${chat.length > 1 ? 's' : ''} folded`])}</div>` : ''}</div>`;
  }).join('');
  const note = pend.length ? `<div class="gt-empty"><span translate="no">${esc(pend.map(k => k.startsWith('id:') ? ((follows?.authors || []).find(a => a.author_id === k.slice(3))?.author || k.slice(3)) : k).join('、'))}</span> ${L(['刚关注，整理后出现', 'just followed — sort again to include them'])}</div>${d.running ? '' : `<button class="mini" onclick="gtRun()">${L(['重新整理', 'Sort again'])}</button>`}` : '';
  const empty = !body && !note ? `<div class="gt-empty">${gtFollowed().length ? L(['关注的人今天未发言', 'No one you follow spoke today']) : L(['暂无关注的人', 'No one followed yet'])}</div>` : '';
  const qas = gtQas?.length ? `<div class="gt"><div class="gt-hd"><b>${L(['今天的问答', 'Q&A today'])}</b><span class="sub">${L([`${gtQas.length} 组`, `${gtQas.length}`])}</span></div>${gtQas.map(qaRow).join('')}</div>` : '';
  const shares = gtShares?.length ? `<div class="gt"><div class="gt-hd"><b>${L(['今天的分享', 'Shared today'])}</b><span class="sub">${L([`${gtShares.length} 条`, `${gtShares.length}`])}</span></div>${gtShares.map(shRow).join('')}</div>` : '';
  return `<div style="display:flex;flex-direction:column;gap:var(--sp-3)"><div class="gt"><div class="gt-hd"><b>${L(['关注的人', 'People you follow'])}</b><span class="grow"></span><button class="mini gt-add" onclick="gtPick()" title="${esc(L(['关注群成员', 'Follow members']))}" aria-label="${esc(L(['关注群成员', 'Follow members']))}">+</button></div>${body}${note}${empty}</div>${qas}${shares}</div>`;
}
// 这个群今天的分享：和知识页「分享」同一份数据，不另外整理
let gtShares = null, gtQas = null;
async function gtSharesLoad() {
  const u = wxConvoU, d = new Date(); d.setHours(0, 0, 0, 0);
  const q = `chat=${encodeURIComponent(u)}&since=${Math.floor(d / 1000)}`;
  const [r, a] = await Promise.all([`/api/shares?${q}`, `/api/qa?${q}`].map(x => fetch(x).then(x => x.json()).catch(() => null)));
  if (u !== wxConvoU) return;
  gtShares = r?.items || [];
  gtQas = a?.items || [];
  if (gtData?.date && $('wxView').classList.contains('today')) gtRender();
}
// 一段发言的原话；si = -1 是这个人折起来的闲聊
function gtSeg(pi, si) {
  const p = gtData?.people?.[pi];
  if (!p) return;
  const segs = si < 0 ? p.segs.filter(x => x.kind === 'chat') : [p.segs[si]];
  gtDrawer(si < 0 ? L([`${p.name} · 闲聊`, `${p.name} · chat`]) : p.segs[si].title, si < 0 ? '' : `${L(GT_K[p.segs[si].kind])} · ${p.name}`, segs.flatMap(x => x.msgs));
}
async function wxFollowPerson(name, id = '') {
  const on = !gtIsFollowed(new Set(gtFollowed()), name, id);
  const r = await post('/api/follows/author', { platform: 'wechat-local', author: name, author_id: id, on });
  if (r.error) return toast('✗ ' + r.error);
  await loadFollows();
  toast(on ? L([`已关注 ${name} · 发言在「今天」单独列出`, `Following ${name} — listed separately in Today`]) : L([`已取消关注 ${name}`, `Unfollowed ${name}`]), { label: L(['撤销', 'Undo']), run: () => wxFollowPerson(name, id) });
  if ($('wxView').classList.contains('today')) gtLoad(1); else wxConvoLoad(false, true);
}
// 勾选群成员：在本群说过话的人，按条数排；确定时按增减逐个关注 / 取消
let gtMembers = [], gtSel = new Set();
async function gtPick() {
  const r = await req('/api/wechat-local/members?username=' + encodeURIComponent(wxConvoU)).catch(e => ({ error: e.message }));
  if (r.error) return toast('✗ ' + r.error);
  gtMembers = r.members || []; const fp = new Set(gtFollowed()); gtSel = new Set(gtMembers.filter(m => gtIsFollowed(fp, m.name, m.id)).map(m => gtKey(m.name, m.id)));
  $('gtPickQ').value = '';
  gtPickRender();
  dlgGtPick.showModal();
}
function gtPickRender() {
  const kw = $('gtPickQ').value.trim().toLowerCase();
  const list = gtMembers.filter(m => !kw || m.name.toLowerCase().includes(kw)).slice(0, 300);
  put($('gtPickList'), list.length ? list.map(m => `<label><input type="checkbox" value="${esc(gtKey(m.name, m.id))}"${gtSel.has(gtKey(m.name, m.id)) ? ' checked' : ''} onchange="this.checked ? gtSel.add(this.value) : gtSel.delete(this.value)">
      <span translate="no">${esc(m.name)}</span><span class="sub">${L([`${m.count} 条`, `${m.count}`])}</span></label>`).join('')
    : gtMembers.length ? dsMiss(L(['没有匹配的成员', 'No matching members']), "$('gtPickQ').value='';gtPickRender()") : dsNone('users', L(['暂无成员', 'No members yet'])));
}
async function gtPickSave() {
  const fp = new Set(gtFollowed()), ch = gtMembers.map(m => [m, gtIsFollowed(fp, m.name, m.id), gtSel.has(gtKey(m.name, m.id))]).filter(([, was, now]) => was !== now);
  for (const [m, , on] of ch) {
    const r = await post('/api/follows/author', { platform: 'wechat-local', author: m.name, author_id: m.id || '', on });
    if (r.error) return toast('✗ ' + r.error);
  }
  dlgGtPick.close();
  await loadFollows();
  if (ch.length) toast(L(['已保存', 'Saved']));
  gtLoad(1);
}
// 话题的原话：右侧抽屉，一句一行；点一句回到聊天里那一句
function gtOpen(i) {
  const x = gtData?.topics?.[i];
  if (x) gtDrawer(x.title || '', x.summary || '', x.msgs);
}
let gtDr = [];
function gtDrawer(title, lead, msgs) {
  gtDr = msgs;
  $('gtTitle').textContent = title;
  put($('gtBody'), `${lead ? `<p translate="no">${esc(lead)}</p>` : ''}<div class="kb-h">${L([`原话 ${msgs.length} 条`, `${msgs.length} messages`])}</div>
    <div class="kb-ev">${msgs.map((m, j) => `<a onclick="gtJump(${j})" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(m.from ? m.from + '：' : '')}${wxEmo(esc(m.text || ''))} <i>${esc(thTime(m.ts).split(' ').pop())}</i></a>`).join('')}</div>`);
  drOpen('drGt');
}
function gtJump(j) {
  const m = gtDr[j];
  drClose('drGt');
  wxJumpTo = { ts:m.ts, text:m.text, id:m.id };
  wxTab('chat');
  wxJump(wxRecMsgs);
}
