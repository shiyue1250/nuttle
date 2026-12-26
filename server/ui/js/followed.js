// 关注：首页一张卡，关注的微信群 / 人与飞书群有没有新消息
// 会话列表的写法（嫌粗糙）：头像 + 平台角标；第一行名字与时间，第二行摘要与未读数；取消关注悬停才出现
const flPf = x => x.source === 'wechat' ? ['wechat', L(['微', 'W']), L(['微信', 'WeChat'])] : x.source === 'feishu' ? ['feishu', L(['飞', 'F']), L(['飞书', 'Feishu'])]
  : x.source === 'telegram' ? ['telegram','T','Telegram'] : x.source === 'keyword' ? ['keyword', '#', L(['关键词', 'Keywords'])] : [x.platform, catOf(x.platform)?.letter || x.platform.slice(0, 1).toUpperCase(), platName(x.platform)];
const flHue = t => [...String(t)].reduce((h, c) => (h * 31 + c.codePointAt(0)) % 360, 7);
// 头像首字：跳过「【」「@」、emoji 等符号，取第一个字 / 字母 / 数字（原来群名「【龙华区】」显示成「【」）
// 名字里只有看不见的字符：写「空白昵称」，不留一截空白
const flNick = t => /[^\s\u3164\u115f\u1160\uffa0\u200b-\u200f\u2060\ufeff\u{e0000}-\u{e0fff}]/u.test(t || '') ? esc(t) : `<i class="sub">${L(['空白昵称', 'Blank name'])}</i>`;
const flInit = t => ([...String(t || '')].find(c => /[\p{L}\p{N}]/u.test(c) && !/[\u3164\u115f\u1160\uffa0]/.test(c)) || '?').toUpperCase();
function flRow(x) {
  const [, letter] = flPf(x), name = x.name || x.id;
  const av = x.source === 'keyword' ? '#' : flInit(name);
  // 关注的关键词在这个会话里命中：先看说了什么，「命中 剪映 2 · Claude」降为摘要后面的小字
  const hit = (x.hits || []).map(h => `${h.k}${h.n > 1 ? ' ' + h.n : ''}`).join(' · ');
  return `<div class="fl-item${x.unread > 0 ? ' unread' : ''}${x.missing ? ' miss' : ''}${x._dev && !x._on ? ' off' : ''}${hit ? ' hit' : ''}" role="button" tabindex="0" onclick="flOpen(${jsq(x.source)},${jsq(x.id)})" onkeydown="keyAct(event,this)">
    <span class="fl-av${x.source === 'keyword' ? ' kw' : ''}" style="--h:${flHue(name)}" aria-hidden="true" translate="no">${esc(av)}${x.source === 'keyword' ? '' : `<i>${esc(letter)}</i>`}</span>
    <div class="fl-mid">
      <div class="fl-l1"><span class="fl-name" translate="no">${esc(name)}</span>${x._dev && flTab !== 'dev:' + x._dev ? `<span class="fl-devtag" title="${esc(x._devName)}" translate="no">${esc(x._tag)}${x._on ? '' : L([' · 不在线', ' · offline'])}</span>` : ''}<span class="fl-time">${x.last_time ? fmtAgo(x.last_time) : ''}</span></div>
      <div class="fl-l2"><span class="fl-sum" translate="no">${x._gone ? L(['所有电脑均无法读取', 'Not on any computer']) : x._dev && !x._on ? L(['该电脑离线，暂无动态', 'That computer is offline']) : x.missing ? L(['待读取', 'Not read yet']) : wxEmo(esc(x.summary || (x.source === 'keyword' ? L(['暂无内容', 'Nothing yet']) : '')))}</span>${hit ? `<span class="fl-hit" translate="no">${L(['命中', 'Hit'])} ${esc(hit)}</span>` : ''}${x.unread > 0 ? `<b class="fl-badge">${x.unread > 99 ? '99+' : x.unread}</b>` : ''}</div>
    </div>
    <button class="fl-x" title="${x.source === 'feishu' ? L(['在飞书设置中取消', 'Unfollow in Feishu settings']) : L(['取消关注', 'Unfollow'])}" aria-label="${L(['取消关注', 'Unfollow'])}" onclick="event.stopPropagation();flUnfollow(${jsq(x.source)},${jsq(x.id)})">✕</button></div>`;
}
let follows = null, flChats = [], flSel = new Set(), flTab = '';
// 关注跨电脑：本机读不到的关注会话去问别的电脑；只在打开关注页、点刷新时问，不轮询
let flRemote = null, flRemoteAt = 0, flView = [];
async function flRemoteLoad(force) {
  if (!follows?.items.some(i => i.source === 'wechat' && i.missing)) return;
  if (!force && flRemote && Date.now() - flRemoteAt < 60000) return;
  flRemoteAt = Date.now();
  const r = await req('/api/follows/remote').catch(() => null);
  if (r && !r.error) { flRemote = r; renderFollows(); }
}
// 本机读不到的：那台有就归那台（动静取自那台）；名字表记着在哪台就归哪台（不在线灰）；其他电脑都在线且都没有 = 失效；拿不准照旧「待读取」
function flEnrich(items) {
  const devs = flRemote?.devices || [], dn = id => devs.find(d => d.id === id)?.name || L(['另一台电脑', 'Another computer']);
  const allOn = devs.length > 0 && devs.every(d => d.online);
  const out = items.map(x => {
    if (x.source !== 'wechat' || !x.missing) return x;
    if (x.name === x.id) x = { ...x, name: /@chatroom$/.test(x.id) ? L(['名称未知的群', 'Unnamed group']) : L(['名称未知的联系人', 'Unnamed contact']) };   // 哪台电脑都没给出名字：不把编号当名字摆出来
    const r = flRemote?.items?.[x.id];
    if (r) return { ...x, ...r, missing: false, _dev: r.device, _on: true };
    if (x.at) return { ...x, missing: false, _dev: x.at, _on: !flRemote || !!devs.find(d => d.id === x.at)?.online };
    return allOn ? { ...x, _gone: true } : x;
  });
  // 设备小标：只写平台；同平台两台以上都有会话时写设备名
  const used = [...new Set(out.filter(x => x._dev).map(x => x._dev))], plat = id => dn(id).split(' · ')[0];
  for (const x of out) if (x._dev) { x._devName = dn(x._dev); x._tag = used.filter(d => plat(d) === plat(x._dev)).length > 1 ? (dn(x._dev).split(' · ')[1] || dn(x._dev)) : plat(x._dev); }
  // 本机的在前；别的电脑按设备挨在一起，有新消息的在前
  const local = out.filter(x => !x._dev), far = out.filter(x => x._dev);
  far.sort((a, b) => used.indexOf(a._dev) - used.indexOf(b._dev) || (b.unread > 0) - (a.unread > 0) || (b.last_time || 0) - (a.last_time || 0));
  return [...local, ...far];
}
async function flClean(btn) {
  const gone = new Set(flView.filter(x => x._gone).map(x => x.id));
  if (await askPop(btn, { title: L([`取消关注这 ${gone.size} 个会话？`, `Unfollow these ${gone.size} chats?`]), msg: L(['所有电脑的微信中均已不存在；其他电脑将同步取消关注', 'They are gone from every computer; your other computers unfollow them too']), input: false, ok: L(['清理', 'Clean up']) }) === null) return;
  const r = await post('/api/follows', { wechat: (follows.wechat || []).filter(id => !gone.has(id)) });
  if (r.error) return toast(r.error);
  flTab = ''; loadFollows();
}
// 同时只发一个：微信每一两秒一次新动态都会叫这里，原来不等上一个回来就再发，直播时一次要 35 秒，
// 越叠越多把浏览器对本机的 6 个连接全占了，评论、录音、别的页面全卡住；
// 在取的路上又叫了，等这个回来再取一次（几次叫都并成这一次），await 的人拿到的是这次之后的新数据
let flP = null, flNext = null;
function loadFollows() {
  if (flP) return flNext ||= flP.then(() => { flNext = null; return loadFollows(); });
  const sample = smp, generation = teamPageGeneration;
  flAt = Date.now();
  return flP = req('/api/follows').catch(() => null).then(v => {
    if (sample !== smp || generation !== teamPageGeneration) return;
    if (v) follows = v;
    renderFollows();
    if (!flRemote) flRemoteLoad(false);
  }).finally(() => { flP = null; });
}
// 只按手上的 follows 重画：切标签、点开一条清掉「新」都不等 /api/follows（要扫内容表，0.15~0.3 秒）
function renderFollows() {
  if (!follows) return;
  const all = flView = flEnrich(follows.items); wxFlwDraw(); wxFirst();
  const it = all.filter(x => !x._gone), gone = all.filter(x => x._gone), sg = follows.suggest || {};
  // 候选：关注少于 3 个时给出（近期常看的作者、微信近期会话），点一下就关注
  const sugg = it.length >= 3 ? '' : [
    sg.authors?.length ? `<div class="fl-sec">${L(['近期常看的作者', 'Authors you see a lot'])}</div><div class="fl-sug">${sg.authors.map(a => `<button class="mini" translate="no" onclick="flFollowAuthor(${jsq(a.platform)},${jsq(a.author_id || '')},${jsq(a.author)},this)">
        + <span translate="no">${esc(a.author)}</span><small translate="no">${esc(platName(a.platform))} · ${a.n}</small></button>`).join('')}</div>` : '',
    sg.chats?.length ? `<div class="fl-sec">${L(['微信近期会话', 'Recent WeChat chats'])}</div><div class="fl-sug">${sg.chats.map(c => `<button class="mini" translate="no" onclick="flFollowChat(${jsq(c.id)},this)">
        + <span translate="no">${esc(c.name)}</span>${c.is_group ? `<small>${L(['群', 'group'])}</small>` : ''}</button>`).join('')}</div>` : ''].join('');
  const hint = follows.wechat_enabled ? '' : `<div class="sub" style="margin-top:var(--sp-3)">${L(['开启微信本机数据后可关注会话', 'Turn on WeChat local data to follow chats'])}</div>`;
  // 微信看门狗（SSE 真推）接管实时刷新：去掉「N 秒前检查过 / 每 N 分钟」那行——
  // 会话列表自带更新时间，右上角还有手动刷新按钮；后台另有固定 5 分钟静默兜底，防看门狗漏事件 / 微信关着。
  const fresh = it.filter(i => i.unread > 0).length;
  $('flNew').textContent = fresh ? L([`${fresh} 个有更新`, `${fresh} with news`]) : '';
  const tabs = [];
  for (const x of it) { const [k, , n] = flPf(x); const t = tabs.find(t => t.k === k); t ? t.n++ : tabs.push({ k, name: n, n: 1 }); }
  // 设备与失效两个筛选
  for (const x of it) if (x._dev) { const k = 'dev:' + x._dev, t = tabs.find(t => t.k === k); t ? t.n++ : tabs.push({ k, name: x._devName + (x._on ? '' : L([' · 不在线', ' · offline'])), n: 1 }); }
  if (gone.length) tabs.push({ k: 'gone', name: L(['失效', 'Gone']), n: gone.length });
  if (!tabs.some(t => t.k === flTab)) flTab = '';
  const candidates = flTab === 'gone' ? gone : flTab.startsWith('dev:') ? it.filter(x => 'dev:' + x._dev === flTab) : flTab ? it.filter(x => flPf(x)[0] === flTab) : it;
  const tg=sideSources.find(x=>x.n&&/telegram/i.test(x.platform));
  $('tgArchive').hidden=!tg;if(tg)$('tgArchive').dataset.s=tg.name;
  const q=$('followQ');
  q.placeholder=L(['搜索会话、作者或设备','Find a chat, author or device']);
  q.setAttribute('aria-label',q.placeholder);
  $('followUnreadLabel').textContent=L(['仅有更新','Unread']);
  const shown=candidates.filter(x=>(!$('followUnread').checked || x.unread>0) &&
    [x.name,x.author,x.id,x._devName,flPf(x)[2]].join(' ').toLowerCase().includes(q.value.trim().toLowerCase()));
  $('followCount').textContent=shown.length+' / '+candidates.length;
  const list = (tabs.length > 1 ? `<div class="fl-tabs" role="tablist">${[{ k: '', name: L(['全部', 'All']), n: it.length }, ...tabs].map(t => `<button role="tab" aria-selected="${t.k === flTab}" class="${t.k === flTab ? 'act' : ''}" onclick="flTab=${jsq(t.k)};renderFollows()"><span translate="no">${esc(t.name)}</span><small>${t.n}</small></button>`).join('')}</div>` : '')
    + (flTab === 'gone' ? `<div class="fl-gonebar"><span>${L([`${gone.length} 个会话在所有电脑的微信中均已不存在，可能已退群或删除`, `These ${gone.length} chats are gone from every computer`])}</span><span class="grow"></span><button class="mini" onclick="flClean(this)">${L(['清理', 'Clean up'])}</button></div>` : '')
    + `<div class="fl-list">${shown.map(flRow).join('') || dsMiss(L(['没有匹配的关注','No matching follows']),"$('followQ').value='';$('followUnread').checked=false;flTab='';renderFollows()")}</div>`;
  put($('flCheck'), '');
  put($('flBody'), (all.length ? list
    : dsNone('talks', L(['暂无关注', 'Nothing followed yet']), '', smp ? '' : `<button class="mini" onclick="gpStart('g2')">${L(['体验示例', 'Try the sample'])}</button>`))
    + (sugg ? `<div style="margin-top:var(--sp-4)">${sugg}</div>` : '') + (it.length ? '' : hint));
  $('flRefresh').hidden = !follows.wechat_enabled || !it.some(i => i.source === 'wechat');
  renderFocus();
  nwRender();
}
async function flFollowAuthor(platform, author_id, author, btn) {
  btn.disabled = true;
  const r = await post('/api/follows/author', { platform, author_id, author, on: true });
  if (r.error) { btn.disabled = false; return toast(r.error); }
  loadFollows();
}
async function flFollowChat(id, btn) {
  btn.disabled = true;
  const r = await post('/api/follows', { wechat: [...(follows.wechat || []), id] });
  if (r.error) { btn.disabled = false; return toast(r.error); }
  loadFollows();
}
async function flKwAdd() {
  const k = await askPop(document.querySelector('#cardFollow .fl-add>summary'), { title: L(['关注关键词', 'Follow a keyword']), ok: L(['关注', 'Follow']) });
  if (!k || !k.trim()) return;
  const r = await post('/api/follows', { keywords: [...(follows?.keywords || []), k.trim()] });
  if (r.error) return toast(r.error);
  loadFollows();
}
// 取消关注能撤销：直接做，提示条给「撤销」（方案 6.3：能撤销就别二次确认）
async function flUnfollow(src, id) {
  if (src === 'keyword') return flKwDel(id);
  if (src === 'feishu') return fsOpen();
  const x = follows.items.find(i => i.source === src && i.id === id);
  let r, undo;
  if (src === 'wechat') {
    const before = follows.wechat || [];
    r = await post('/api/follows', { wechat: before.filter(u => u !== id) });
    undo = () => postT('/api/follows', { wechat: before }).then(loadFollows);
  } else {
    const a = (follows.authors || []).find(a => `${a.platform}/${a.author_id || a.author}` === id);
    r = a ? await post('/api/follows/author', { platform: a.platform, author_id: a.author_id, author: a.author, on: false }) : { error: L(['未找到该作者', 'Author not found']) };
    undo = () => postT('/api/follows/author', { platform: a.platform, author_id: a.author_id, author: a.author, on: true }).then(loadFollows);
  }
  if (r.error) return toast(r.error);
  loadFollows();
  toast(L([`已取消关注 ${x?.name || id}`, `Unfollowed ${x?.name || id}`]), { label: L(['撤销', 'Undo']), run: undo });
}
async function flKwDel(k) {
  const before = follows?.keywords || [];
  const r = await post('/api/follows', { keywords: before.filter(x => x !== k) });
  if (r.error) return toast(r.error);
  loadFollows();
  toast(L([`已取消关注「${k}」`, `Unfollowed “${k}”`]), { label: L(['撤销', 'Undo']), run: () => postT('/api/follows', { keywords: before }).then(loadFollows) });
}
// 看过：本地先把「新」清掉当帧重画，再告诉服务端、按它的结果重画
function flSeen(src, id) {
  const x = follows?.items.find(i => i.source === src && i.id === id);
  if (x) { x.unread = 0; renderFollows(); }
  // 调用处都不等结果：记已读失败时重读关注列表，未读数回到库里的真值（原来抛成未捕获异常，页面上的 0 也不对，Codex SCR02）
  return post('/api/follows/seen', { source: src, id }).then(loadFollows, () => loadFollows());
}
async function flOpen(src, id) {
  // 关键词：打开搜索、填好这个词，列出所有含它的内容
  if (src === 'keyword') { flSeen(src, id); kpOpen(); $('kpIn').value = id; return kpInput(); }
  if (src === 'author') {
    const x = follows.items.find(i => i.source === src && i.id === id);
    flSeen(src, id);
    return x && x.ref ? openThread(x.ref) : toast(L(['暂无该作者的内容', 'Nothing from this author yet']));
  }
  if (src === 'telegram') return openThread({platform:'telegram',kind:'chat',id});
  if (src === 'feishu') { flSeen(src, id); return openThread({ platform: 'feishu', kind: 'chat', id }); }
  // 关注的会话：先打开、直接显示后台读好的消息；会话列表（上千个）放后面加载，回「列表」时已经在了
  wxGoto(id);
}
async function flRefresh(btn) {
  btn.disabled = true; btn.classList.add('spin');
  const r = await post('/api/follows/refresh', {});
  btn.disabled = false; btn.classList.remove('spin');
  if (r.error) toast(r.error);
  await loadFollows();
  flRemoteLoad(true);
}
async function flPick() {
  if (!follows?.wechat_enabled) return toast(L(['先开启微信本机数据', 'Turn on WeChat local data first']), { label: L(['去开启', 'Turn on']), run: () => pfGo('weixin') });
  const r = await req('/api/wechat-local/chats').catch(e => ({ error: e.message }));
  if (r.error) return toast(r.error);
  flChats = (r.chats || []).filter(c => !c.sys); flSel = new Set(follows.wechat || []);
  $('flSearch').value = '';
  flPickRender();
  dlgFollow.showModal();
}
const flPickShown = () => { const kw = $('flSearch').value.trim().toLowerCase(); return [kw, flChats.filter(c => !kw || (c.name || '').toLowerCase().includes(kw))]; };
// 批量选——勾「全选」选中当前列出的（搜索结果）全部，再勾一次全部取消；单个勾选只刷新这一行，不重画列表（不跳滚动位置）
function flPickHead() {
  const [kw, list] = flPickShown();
  const all = list.length > 0 && list.every(c => flSel.has(c.username));
  put($('flPickAll'), list.length ? `<label><input type="checkbox"${all ? ' checked' : ''} onchange="flPickAll(this.checked)"><b>${kw ? L([`全选搜索结果（${list.length}）`, `Select all results (${list.length})`]) : L([`全选（${list.length}）`, `Select all (${list.length})`])}</b></label>
    <span class="sub">${L([`已选 ${flSel.size}`, `${flSel.size} selected`])}</span>` : '');
}
function flPickRender() {
  const [, list] = flPickShown();
  flPickHead();
  put($('flPickList'), list.length ? list.map(c => `<label><input type="checkbox" value="${esc(c.username)}"${flSel.has(c.username) ? ' checked' : ''} onchange="this.checked ? flSel.add(this.value) : flSel.delete(this.value);flPickHead()">
      <span translate="no">${esc(c.name)}</span>${c.is_group ? `<span class="sub">${L(['群', 'group'])}</span>` : ''}</label>`).join('')
    : dsMiss(L(['没有匹配的会话', 'No matching chats']), "$('flSearch').value='';flPickRender()"));
}
function flPickAll(on) {
  flPickShown()[1].forEach(c => on ? flSel.add(c.username) : flSel.delete(c.username));
  flPickRender();
}
async function flPickSave() {
  const sample = smp, generation = teamPageGeneration;
  const r = await post('/api/follows', { wechat: [...flSel] });
  if (sample !== smp || generation !== teamPageGeneration) return;
  if (r.error) return toast(r.error);
  dlgFollow.close(); toast(L(['已保存', 'Saved']));
  loadFollows();
  fuLoad(true);   // 群聊变化立即反映到「今天」，不等下一轮定时刷新
}
