function wxFlash(i) {
  const el = $('wxm-' + i);
  if (!el) return;
  // 屏幕外的消息只按估计高度占位（content-visibility），直接滚会偏上千像素：先全量排版再滚；
  // 撤掉再滚又会塌回估计高度，所以这个会话这次就全量排版，换会话或换范围时（wxConvoLoad）再恢复
  $('wxConvoMsgs').classList.add('wx-full');
  el.scrollIntoView({ block: 'center' });
  el.classList.remove('wx-hl'); void el.offsetWidth; el.classList.add('wx-hl');
}
// 回到现场：从搜索、洞察的原话点进来，打开会话滚到那一句；不在已读出的范围里就多读一些再找
let wxJumpTo = null;
function wxJump(msgs) {
  const { ts, text, id } = wxJumpTo;
  // A missing referenced ID must never resolve to a lookalike.
  const matches = [];
  msgs.forEach((m,i) => {
    if (m.ts !== ts || m.system) return;
    if (id != null ? m.id != null && String(m.id) === String(id) : !text || (m.text || '').startsWith(text)) matches.push(i);
  });
  if (matches.length > 1) {
    wxJumpTo = null;
    return toast(L(['同一时间有多条相似消息，需在会话中核对','Multiple matches. Check the conversation.']));
  }
  if (matches.length) {
    wxJumpTo = null;
    const chat = wxConvoU, generation = teamPageGeneration;
    return setTimeout(() => {
      if (generation === teamPageGeneration && chat === wxConvoU && msgs === wxRecMsgs && wxShown()) wxFlash(matches[0]);
    }, 50);
  }
  // 比已读的更早：只取那句往前 30 条到现在，不一级级放大到「全部」再渲染几万条
  const sel = $('wxConvoRange');
  if (msgs.length && ts < msgs[0].ts && !sel.value.startsWith('since:')) {
    sel.querySelector('[data-since]')?.remove();
    sel.add(new Option(L([`从 ${wkDay(ts)} 起`, `Since ${wkDay(ts)}`]), 'since:' + ts));
    sel.lastChild.dataset.since = 1;
    sel.value = 'since:' + ts;
    return wxConvoLoad(false);
  }
  const more = { '500': '2000', '2000': 'all' }[sel.value];
  if (more) { sel.value = more; return wxConvoLoad(false); }
  wxJumpTo = null;
  toast(L(['该消息已不在本机微信中', 'No longer in WeChat on this computer']));
}
// 打开一个会话：完整窗口里去「微信」页；小窗里把同一块挂进对话框，只看对话
const wxLabels = () => { ndsLabel($('wxFind'), W('搜索', 'Search')); $('wxFind').innerHTML = ndsIcon('search'); ndsLabel($('wkSideX'), W('关闭', 'Close')); $('wkSideX').innerHTML = ndsIcon('close'); $('wxFlQ').placeholder = W('搜索群聊', 'Search chats'); $('wxCiteB').textContent = W('引用到会话', 'Quote in chat'); $('wxSum').textContent = W('总结', 'Summarize'); $('wxMsgFind').textContent = W('在此会话中查找', 'Find in this chat'); $('wxCopyRef').textContent = W('复制引用编号', 'Copy reference'); };
function wxGoto(u, ts, text, id) {
  wxPend = { u, ts, text, id, from: view === 'wx' ? 'list' : view };
  wxKb = view === 'kb' ? { v: kn.v, y: pgY(), my: $('kbMain').scrollTop, el: document.activeElement } : null;
  if (!fcMQ.matches) { if (view === 'wx') wxEnter(); else tab('wx'); return; }
  $('dlgWx').append($('wxView'));
  wxLabels();
  $('wxCloseBtn').hidden = false;
  if (!dlgWx.open) dlgWx.showModal();
  wxEnter();
}
dlgWx.addEventListener('close', () => { prRestoreAnchor(); $('page-wx').append($('wxView')); $('wxCloseBtn').hidden = true; });
function wxBack() {
  clearTimeout(wkT); wkU = ''; wk = null; $('wxView').classList.remove('wk-open', 'convo', 'imp');
  const on = !!wxStatus?.chats;
  $('wxConvoView').hidden = $('wxListView').hidden = true;
  $('wxOff').hidden = on || !wxStatus; $('wxTwo').hidden = !on;
  $('wxSeg').hidden = true;
  wxFlwDraw(); ndsTrailSync();
}
// 两栏放得下时右边不空着：接着看上次那个，没有就看最近有新消息的
function wxFirst() {
  if (view !== 'wx' || wxBad || !ndsTwoCols.matches || $('wxTwo').hidden || !$('wxConvoView').hidden) return;
  const u = wxFlws().find(x => x.source === 'wechat' && x.id === wxConvoU) || wxFlws().find(x => x.source === 'wechat' && !x.missing);
  if (u) wxOpenConvo(u.id, u.name);
}
// 左列：关注的会话，新的在上；搜索时把没关注的也找出来
const wxFlws = () => flView.filter(x => !x._gone && ['wechat', 'feishu', 'telegram'].includes(x.source)).sort((a, b) => (b.last_time || 0) - (a.last_time || 0));
function wxFlwDraw() {
  put($('wxTabs'), recTabs('wx'));
  if (view !== 'wx' || $('wxTwo').hidden) return;
  const q = $('wxFlQ').value.trim().toLowerCase(), has = t => !q || String(t || '').toLowerCase().includes(q), all = wxFlws(), ids = new Set(all.map(x => x.id));
  const row = (id, name, sum, t, un, src = 'wechat') => `<button type="button" class="lk-rc" ${src === 'wechat' && id === wxConvoU && !$('wxConvoView').hidden ? 'aria-current="true"' : ''} onclick="${src === 'wechat' ? `wxOpenConvo(${jsq(id)},${jsq(name)})` : `flOpen(${jsq(src)},${jsq(id)})`}"><span><b translate="no">${esc(name)}</b><time>${t ? esc(wxShortT(t)) : ''}</time></span><span><small translate="no">${wxEmo(esc(sum || ''))}</small>${un > 0 ? `<i class="num">${un > 99 ? '99+' : un}</i>` : ''}</span></button>`;
  const cur = wxChatData.find(c => c.username === wxConvoU), out = all.filter(x => has(x.name || x.id));
  put($('wxFlw'), (cur && !q && !ids.has(wxConvoU) && !$('wxConvoView').hidden ? row(cur.username, cur.name, cur.summary, cur.last_time) : '')
    + out.map(x => row(x.id, x.name || x.id, x.missing ? L(['待读取', 'Not read yet']) : x.summary, x.last_time, x.unread, x.source)).join('')
    + (out.length && !q ? `<button type="button" class="lk-add" onclick="wxImportOpen()">${ndsIcon('add')}<span>${L(['读入更多聊天', 'Add more chats'])}</span></button>` : '')
    + (q ? wxChatData.filter(c => !ids.has(c.username) && has(c.name)).slice(0, 60).map(c => row(c.username, c.name || c.username, c.summary, c.last_time)).join('') : '')
    || (q ? dsNone('search', L(['没有匹配的会话', 'No matching chats'])) : dsNone('chat', L(['尚未关注群聊', 'No chats followed yet']), '', `<button type="button" class="btn-ok" onclick="flRemoteLoad(true);drOpen('drFollowMgr')">${W('管理关注', 'Follows')}</button>`)));
}
function wxFindGo() {
  const on = $('wxView').classList.toggle('find'); $('wxFind').setAttribute('aria-pressed', on);
  if (on) $('wxFlQ').focus(); else { $('wxFlQ').value = ''; wxFlwDraw(); }
}
// 读入更多聊天：勾选、范围、数据目录，另开一屏，左上角返回
function wxImportOpen() {
  $('wxView').classList.add('imp'); $('wxView').classList.remove('convo', 'wk-open');
  $('wxTwo').hidden = $('wxConvoView').hidden = $('wxSeg').hidden = true; $('wxListView').hidden = false;
  wxChatFilter(); ndsTrailSync();
}
function wxCite() {
  const u = wxConvoU, name = $('wxHdTitle').textContent, s = getSelection();
  const sel = s?.rangeCount && $('wxConvoMsgs').contains(s.getRangeAt(0).commonAncestorContainer) ? selText().slice(0, 1500) : '';
  ndsQuoteRecord({ t: 'item', platform: 'wechat-local', kind: 'chat', id: u, author: sel ? name : '', title: sel || name }, () => view === 'wx' && wxConvoU === u, async () => true);
}
const wxSumGo = () => botAskFromK(L(['总结「', 'Summarize “']) + $('wxHdTitle').textContent + L(['」今天的结论和待办', '”: today’s conclusions and to-dos']));
function wxMsgFindGo() {
  const off = $('wxMsgTools').hidden = !$('wxMsgTools').hidden;
  if (off) { $('wxMsgQ').value = ''; wxMsgFilter('all'); } else { wxTab('chat'); $('wxMsgQ').focus(); }
}
const wxInner = () => $('wxView').classList.contains('imp') || !$('wxConvoView').hidden && (wxFrom !== 'list' || !ndsTwoCols.matches);
// 返回：从首页、在做等别处点进来的，回到那里；从会话列表点进来的，回列表
function wxBackGo() {
  if (dlgWx.open) return dlgWx.close();
  if ($('wxView').classList.contains('imp')) { wxBack(); return wxFirst(); }
  const f = wxFrom;
  wxFrom = 'list';
  if (f && f !== 'list' && resumeStack.at(-1)?.page === f && resumeAllowed()) {
    wxBack(); return resumeReturn();
  }
  if (f && f !== 'list' && f !== 'wx') { wxBack(); return f === 'kb' && wxKb ? wxKbBack() : tab(f); }
  wxBack();
}
// 从知识的主题 / 案例点进微信原文的：回到那个子页、原滚动位置和点开它的控件（Codex 复验 R74-02：原来只记一级页，落到知识首页）
let wxKb = null;
function wxKbBack() {
  const k = wxKb; wxKb = null; kbKeep = k.v; tab('kb');
  requestAnimationFrame(() => { pgTo(0, k.y); $('kbMain').scrollTop = k.my; (k.el?.isConnected ? k.el : k.el?.id && $(k.el.id))?.focus?.({ preventScroll: true }); });
}
async function wxImportCurrent() {
  toast(L(['读入中…', 'Reading…']));
  const lim = $('wxConvoRange').value;
  const r = await post('/api/wechat-local/import', { usernames: [wxConvoU], limit: lim === 'all' || lim.startsWith('since:') ? 'all' : +lim });
  toast(r.error ? ('✗ ' + r.error) : L([`已读入 ${r.messages || 0} 条`, `Imported ${r.messages || 0}`]));
  if(!r.error){poll();await wxLoad();if(!wxBad)await wxChats(false);}
}
// 去「微信 · 聊天记录」页（平台详情、旧插件卡的入口）
function wxOpen() { wxPend = null; tab('wx'); }
