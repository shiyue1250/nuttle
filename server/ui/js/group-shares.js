const shSvg = d => `<svg viewBox="0 0 24 24" width="17" height="17" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">${d}</svg>`;
const SH_CAT = { doc: ['文档与教程', 'Docs & guides', shSvg('<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5M9 13h6M9 17h4"/>')],
  tool: ['工具与开源', 'Tools & open source', shSvg('<path d="M14.7 6.3a4 4 0 0 0-5.4 5.4L3 18l3 3 6.3-6.3a4 4 0 0 0 5.4-5.4l-2.5 2.5-2.4-.6-.6-2.4z"/>')],
  article: ['文章', 'Articles', shSvg('<rect x="4" y="4" width="16" height="16" rx="2"/><path d="M8 9h8M8 13h8M8 17h5"/>')],
  event: ['活动', 'Events', shSvg('<rect x="3" y="5" width="18" height="16" rx="2"/><path d="M3 10h18M8 3v4M16 3v4"/>')],
  news: ['资讯', 'News', shSvg('<path d="M4 5h13v14H6a2 2 0 0 1-2-2zM17 9h3v8a2 2 0 0 1-2 2"/><path d="M8 9h5M8 13h5"/>')],
  '': ['待整理', 'Not sorted', shSvg('<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"/>')] };
let sh = null, shCat = '', shSeq = 0;
const shChat = id => follows?.items.find(i => i.source === 'wechat' && i.id === id)?.name || id;
// 模型没写标题时先用说明，再用卡片标题、域名（只有一个链接、什么都看不出的，如实只写域名）
// 没整理过的用原话里链接之外的那句，都没有才写网址
const shTitle = x => x.title || x.card || x.note || [...(x.msgs?.[0]?.text || '').replace(/https?:\/\/\S+/g, ' ').replace(/\s+/g, ' ').trim()].slice(0, 60).join('') || x.host || x.key.replace(/^file:/, '');
const shDay = ts => { const d = new Date(ts * 1000); return `${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`; };
// 先给存着的；auto=1 且已登录、模型确认过时后台整理新分享，一批一批出来，整理中每 4 秒再取一次（同群问答）
let shT = 0;
async function shLoad(auto) {
  const my = ++shSeq;
  clearTimeout(shT);
  if (!sh) put($('kbSharesView'), `<div class="sh-sum">${L(['读取中…', 'Loading…'])}</div>`);
  const r = await fetch(`/api/shares?auto=${auto ? 1 : 0}`).then(x => x.json()).catch(() => null);
  if (my !== shSeq) return;
  if (!r || r.error && !r.items) return put($('kbSharesView'), `<div class="sh-sum">✗ ${esc(r?.error || L(['读取失败', 'Failed']))}</div>`);
  sh = r;
  shRender();
  if (r.running && view === 'kb' && kbView === 'shares') shT = setTimeout(() => shLoad(0), 4000);
}
async function shRun() {
  const m = await kbModel(L(['关注的会话里新分享的链接与上下文', 'New links shared in followed groups, with context']));
  if (!m) return;
  try { sh = await postJ('/api/shares', m); } catch (e) { return toast(e.message); }
  shRender();
  if (sh.running) shT = setTimeout(() => shLoad(0), 4000);
}
function shRow(x) {
  const c = SH_CAT[x.category] || SH_CAT[''], ms = x.msgs || [], who = [...new Set(ms.map(m => m.from).filter(Boolean))];
  // 私聊的会话名就是对方的名字，不写两遍
  const where = x.chats > 1 || who.includes(shChat(ms[0]?.chat_id)) ? '' : shChat(ms[0]?.chat_id);
  const meta = [who.slice(0, 2).join(W('、', ', ')) + (who.length > 2 ? L([` 等 ${who.length} 人`, ` +${who.length - 2}`]) : ''), where, x.source ? (x.host.includes('weixin') ? zu('公众号 ') + x.source : x.source) : x.host || (x.key.startsWith('file:') ? L(['文件', 'File']) : '')].filter(Boolean).join(' · ');
  return `<div class="sh-r" role="button" tabindex="0" onclick="shOpen(${jsq(x.key)})" onkeydown="keyAct(event,this)"><i class="sh-ic c-${x.category}" aria-hidden="true">${c[2]}</i>
    <b translate="no">${esc(shTitle(x))}${x.chats > 1 ? `<span class="sh-two">${L([`${x.chats} 个群`, `${x.chats} groups`])}</span>` : ''}</b><time>${shDay(x.last_ts)}</time><span class="m" translate="no">${esc(meta)}</span></div>`;
}
function shRender() {
  const d = sh, items = d.items.filter(x => !shCat || x.category === shCat), fp = new Set(gtFollowedNames());
  const cats = ['doc', 'tool', 'article', 'event', 'news'].filter(k => d.items.some(x => x.category === k));
  if (!d.items.length && !d.pending) return put($('kbSharesView'), `<div class="sh-card"><div class="gt-empty">${(follows?.wechat || []).length ? L(['近 30 天关注的会话中暂无分享', 'No shares in followed chats in the last 30 days']) : L(['未关注群或联系人', 'Not following any chats'])}</div></div>`);
  put($('kbSharesView'), `<div class="sh-sum">${L([`分享 <b>${d.msgs}</b> 条 → 整理成 <b>${d.items.length}</b> 条`, `<b>${d.msgs}</b> shares → <b>${d.items.length}</b> items`])}${d.promo ? L([`（略过推广邀请 ${d.promo} 条）`, ` (${d.promo} promotions skipped)`]) : ''}${d.running ? L([' · 整理中', ' · Sorting']) : ''}</div>
    <div class="sh-g"><div class="sh-card">
      ${d.running ? '' : d.error ? `<div class="sh-pend"><span>✗ ${esc(d.error)}</span><span class="grow"></span><button class="mini pri" onclick="shRun()">${L(['重试', 'Retry'])}</button></div>` : d.pending ? `<div class="sh-pend"><span>${L([`${d.pending} 条新分享待整理`, `${d.pending} new shares to sort`])}</span><span class="grow"></span><button class="mini pri" onclick="shRun()">${L(['整理', 'Sort'])}</button></div>` : ''}
      ${cats.length > 1 ? `<div class="sh-chips">${['', ...cats].map(k => `<button class="${shCat === k ? 'act' : ''}" onclick="shCat=${jsq(k)};shRender()">${k ? L(SH_CAT[k]) : L(['全部', 'All'])}</button>`).join('')}</div>` : ''}
      ${items.map(shRow).join('') || `<div class="gt-empty">${L(['暂无', 'None'])}</div>`}</div>
    <div class="col" style="display:flex;flex-direction:column;gap:var(--sp-3)">
      ${d.people.length ? `<div class="sh-card"><div class="gt-hd"><b>${L(['常分享的人', 'Frequent sharers'])}</b></div>${d.people.map(p => `<div class="sh-who"><span class="av" translate="no">${flInit(p.name)}</span><span translate="no">${esc(p.name)}</span><span class="sub">${L([`${p.count} 条`, `${p.count}`])}</span>
        <button class="mini" onclick="shFollow(${jsq(p.name)})">${fp.has(p.name) ? L(['★ 已关注', '★ Following']) : L(['关注', 'Follow'])}</button></div>`).join('')}</div>` : ''}
      ${d.sources.length ? `<div class="sh-card"><div class="gt-hd"><b>${L(['常被转的来源', 'Frequent sources'])}</b></div>${d.sources.map(s => `<div class="sh-who"><span class="av v3" translate="no">${flInit(s.name)}</span><span translate="no">${esc(s.name)}</span><span class="sub">${L([`${s.count} 条`, `${s.count}`])}</span></div>`).join('')}</div>` : ''}</div></div>`);
}
async function shFollow(name) {
  const on = !gtFollowedNames().includes(name);
  const r = await post('/api/follows/author', { platform: 'wechat-local', author: name, on });
  if (r.error) return toast('✗ ' + r.error);
  await loadFollows();
  toast(on ? L([`已关注 ${name}，发言在「今天」单列`, `Following ${name}`]) : L([`已取消关注 ${name}`, `Unfollowed ${name}`]));
  if (sh && !$('kbSharesView').hidden) shRender();
}
// 一条分享：类别 · 来源 · 时间 → 标题 → 一句说明 → 打开 / 复制 → 主题（已归入 / AI 建议 / 选一个）→ 原话（点了回到聊天）
let shCur = null;
function shOpen(key) {
  const x = sh?.items.find(i => i.key === key) || gtShares?.find(i => i.key === key);
  if (!x) return;
  shCur = x;
  const c = SH_CAT[x.category] || SH_CAT[''], ms = x.msgs || [];
  const topics = (kb?.topics || []).map(t => `<button class="ghost" onclick="shLink(${t.id})" translate="no">${esc(t.name)}</button>`).join('');
  const pick = topics ? wkMore(topics) : '';
  const topic = x.linked ? `<div class="sh-topic"><span>${L(['已归入主题「', 'Filed under “'])}<b translate="no">${esc(x.linked.name)}</b>${L(['」', '”'])}</span><span class="grow"></span><button class="mini" onclick="shLink(${x.linked.id},false)">${L(['撤销', 'Undo'])}</button></div>`
    : x.suggest?.name ? `<div class="sh-topic"><span>${L(['AI 建议归入主题「', 'AI suggests the topic “'])}<b translate="no">${esc(x.suggest.name)}</b>${L(['」', '”'])}</span><span class="grow"></span><button class="mini pri" onclick="shLink(${x.suggest.id})">${L(['归入', 'File'])}</button>${pick}</div>`
    : topics ? `<div class="sh-topic pick">${dropMenu(L(['归入主题', 'File under a topic']) + ndsIcon('down'), topics)}</div>` : '';
  put($('shBody'), `<div class="sh-meta"><span>${L(c)}</span>${esc([x.source || x.host, thTime(x.last_ts)].filter(Boolean).join(' · '))}</div>
    <h2 class="kbc-t" translate="no">${esc(shTitle(x))}</h2>
    ${x.note ? `<p translate="no">${esc(x.note)}</p>` : ''}
    <div class="sh-acts">${x.url ? `<button class="mini pri" onclick="openUrl(${jsq(x.url)})">${L(['打开链接', 'Open link'])}</button><button class="mini" onclick="navigator.clipboard.writeText(${jsq(x.url)}).then(()=>toast(L(['已复制','Copied'])))">${L(['复制链接', 'Copy link'])}</button>` : ''}</div>
    ${topic}
    <div class="kb-h">${L([`原话 ${ms.length} 条`, `${ms.length} message${ms.length > 1 ? 's' : ''}`])}</div>
    <div class="kb-ev">${ms.slice().reverse().map(m => `<a onclick="drClose('drSh');wxGoto(${jsq(m.chat_id)},${+m.ts},${jsq((m.text || '').slice(0, 20))})" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(m.from ? m.from + W('：', ': ') : '')}${wxEmo(esc(m.text || ''))} <i>${esc(shChat(m.chat_id))} · ${esc(thTime(m.ts))}</i></a>`).join('')}</div>`);
  if (!$('drSh').open) drOpen('drSh');
}
async function shLink(topic, on = true) {
  const m = shCur?.msgs?.[0];
  if (!m) return;
  const r = await post('/api/kb/link', { topic_id: topic, platform: 'wechat-local', kind: 'message', id: m.id, on });
  if (r.error) return toast('✗ ' + r.error);
  toast(on ? L(['已归入主题', 'Filed']) : L(['已撤销', 'Undone']));
  const key = shCur.key;
  if (!$('kbSharesView').hidden) await shLoad(0);
  if (gtShares) await gtSharesLoad();
  shOpen(key);
}
// 群里的问答：整理在后台跑（第一次回看 7 天，可能十几分钟），跑着的时候每 4 秒取一次列表，整理到的先显示
const QA_ST = { solved: ['已解决', 'Solved'], answered: ['有回答', 'Answered'], unsolved: ['未解决', 'Unsolved'] };
const QA_TIP = { solved: ['提问者确认已解决', 'The asker confirmed it worked'], answered: ['已有回答，提问者未确认', 'Answered; the asker has not confirmed'], unsolved: ['提问者反馈仍未解决', 'The asker says it still does not work'] };
let qa = null, qaSt = '', qaT;
async function qaLoad(auto) {
  clearTimeout(qaT);
  if (!qa) put($('kbQaView'), `<div class="sh-sum">${L(['读取中…', 'Loading…'])}</div>`);
  const r = await fetch(`/api/qa?auto=${auto ? 1 : 0}`).then(x => x.json()).catch(() => null);
  if (!r || r.error && !r.items) return put($('kbQaView'), `<div class="sh-sum">✗ ${esc(r?.error || L(['读取失败', 'Failed']))}</div>`);
  qa = r;
  qaRender();
  if (r.running && view === 'kb' && kbView === 'qa') qaT = setTimeout(() => qaLoad(0), 4000);
}
async function qaRun() {
  const m = await kbModel(L(['关注的群里的聊天（按段发送，只找提问和回答）', 'Chats in followed groups (sent in parts, to find questions and answers)']));
  if (!m) return;
  try { qa = await postJ('/api/qa', m); } catch (e) { return toast(e.message); }
  qaRender();
  if (qa.running) qaT = setTimeout(() => qaLoad(0), 4000);
}
const qaWho = x => [x.asker + L([' 问', ' asked']), x.answerers.slice(0, 2).join(W('、', ', ')) + (x.answerers.length > 2 ? L([` 等 ${x.answerers.length} 人`, ` +${x.answerers.length - 2}`]) : '') + L([' 答', ' answered']), shChat(x.chat_id)].join(' · ');
function qaRow(x) {
  return `<div class="qa-r" role="button" tabindex="0" onclick="qaOpen(${x.id})" onkeydown="keyAct(event,this)"><b translate="no"><span class="qa-st ${x.status}" title="${esc(L(QA_TIP[x.status]))}">${L(QA_ST[x.status])}</span>${esc(x.question)}</b><time>${shDay(x.q_ts)}</time>
    <span class="a" translate="no">${esc(x.answer)}</span><span class="m" translate="no">${esc(qaWho(x))}</span></div>`;
}
function qaRender() {
  const d = qa, items = d.items.filter(x => !qaSt || x.status === qaSt), fp = new Set(gtFollowedNames());
  const groups = (follows?.wechat || []).filter(u => u.endsWith('@chatroom'));
  const bar = d.running ? '' : d.error ? `<div class="sh-pend"><span>✗ ${esc(d.error)}</span><span class="grow"></span><button class="mini pri" onclick="qaRun()">${L(['重试', 'Retry'])}</button></div>`
    : d.pending ? `<div class="sh-pend"><span>${L([`${d.pending} 条新消息待整理`, `${d.pending} new messages to sort`])}</span><span class="grow"></span><button class="mini pri" onclick="qaRun()">${L(['整理', 'Collect'])}</button></div>` : '';
  if (!d.items.length && !bar && !d.running) return put($('kbQaView'), `<div class="sh-card"><div class="gt-empty">${groups.length ? L(['关注的群中暂无问答', 'No Q&A in followed groups']) : L(['未关注群', 'Not following any groups'])}</div></div>`);
  put($('kbQaView'), `<div class="sh-sum">${[d.items.length ? L([`共 <b>${d.items.length}</b> 组`, `<b>${d.items.length}</b> pairs`]) : '', d.running ? L(['整理中', 'Sorting']) : ''].filter(Boolean).join(' · ')}</div>
    <div class="sh-g"><div class="sh-card">${bar}
      ${d.items.length ? `<div class="sh-chips">${['', 'solved', 'answered', 'unsolved'].map(k => `<button class="${qaSt === k ? 'act' : ''}" title="${esc(L(QA_TIP[k] || ['', '']))}" onclick="qaSt=${jsq(k)};qaRender()">${k ? L(QA_ST[k]) : L(['全部', 'All'])}</button>`).join('')}</div>` : ''}
      ${items.map(qaRow).join('') || (d.items.length ? `<div class="gt-empty">${L(['暂无', 'None'])}</div>` : '')}</div>
    <div style="display:flex;flex-direction:column;gap:var(--sp-3)">
      ${d.people.length ? `<div class="sh-card"><div class="gt-hd"><b>${L(['常回答的人', 'Frequent answerers'])}</b></div>${d.people.map(p => `<div class="sh-who"><span class="av" translate="no">${flInit(p.name)}</span><span translate="no">${esc(p.name)}</span><span class="sub">${L([`${p.count} 组`, `${p.count}`])}</span>
        <button class="mini" onclick="shFollow(${jsq(p.name)}).then(qaRender)">${fp.has(p.name) ? L(['★ 已关注', '★ Following']) : L(['关注', 'Follow'])}</button></div>`).join('')}</div>` : ''}</div></div>`);
}
let qaCur = null;
function qaOpen(id) {
  const x = qa?.items.find(i => i.id === id) || gtQas?.find(i => i.id === id);
  if (!x) return;
  qaCur = x;
  const after = x.msgs.find(m => m.role === 'after');
  const topics = (kb?.topics || []).map(t => `<button class="ghost" onclick="qaLink(${t.id})" translate="no">${esc(t.name)}</button>`).join('');
  const pick = topics ? wkMore(topics) : '';
  const topic = x.linked ? `<div class="sh-topic"><span>${L(['已归入主题「', 'Filed under “'])}<b translate="no">${esc(x.linked.name)}</b>${L(['」', '”'])}</span><span class="grow"></span><button class="mini" onclick="qaLink(${x.linked.id},false)">${L(['撤销', 'Undo'])}</button></div>`
    : x.suggest?.name ? `<div class="sh-topic"><span>${L(['AI 建议归入主题「', 'AI suggests the topic “'])}<b translate="no">${esc(x.suggest.name)}</b>${L(['」', '”'])}</span><span class="grow"></span><button class="mini pri" onclick="qaLink(${x.suggest.id})">${L(['归入', 'File'])}</button>${pick}</div>`
    : topics ? `<div class="sh-topic pick">${dropMenu(L(['归入主题', 'File under a topic']) + ndsIcon('down'), topics)}</div>` : '';
  put($('qaBody'), `<div class="sh-meta"><span class="qa-st ${x.status}" title="${esc(L(QA_TIP[x.status]))}">${L(QA_ST[x.status])}</span><span translate="no">${esc([x.asker + L([' 问', ' asked']), shChat(x.chat_id), thTime(x.q_ts)].join(' · '))}</span></div>
    <h2 class="kbc-t" translate="no">${esc(x.question)}</h2>
    ${x.points.length ? `<ul class="qa-pts" translate="no">${x.points.map(p => `<li>${esc(p.text || '')}${p.who?.length ? `<i>${esc(p.who.join(W('、', ', ')))}</i>` : ''}</li>`).join('')}</ul>` : `<p translate="no">${esc(x.answer)}</p>`}
    ${after && x.status !== 'answered' ? `<div class="qa-after ${x.status}" translate="no">${L(['提问人回复：', 'Asker replied: '])}${W('「', '“')}${wxEmo(esc(after.text))}${W('」', '”')}</div>` : ''}
    ${topic}
    <div class="kb-h">${L([`原话 ${x.msgs.length} 条`, `${x.msgs.length} messages`])}</div>
    <div class="kb-ev">${x.msgs.map(m => `<a onclick="drClose('drQa');wxGoto(${jsq(x.chat_id)},${+m.ts},${jsq((m.text || '').slice(0, 20))})" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(m.from ? m.from + W('：', ': ') : '')}${wxEmo(esc(m.text || ''))} <i>${esc(thTime(m.ts))}</i></a>`).join('')}</div>`);
  if (!$('drQa').open) drOpen('drQa');
}
async function qaLink(topic, on = true) {
  if (!qaCur) return;
  const r = await post('/api/kb/link', { topic_id: topic, platform: 'wechat-local', kind: 'message', id: qaCur.q_id, on });
  if (r.error) return toast('✗ ' + r.error);
  toast(on ? L(['已归入主题', 'Filed']) : L(['已撤销', 'Undone']));
  const id = qaCur.id;
  if (!$('kbQaView').hidden) await qaLoad(0);
  if (gtQas) await gtSharesLoad();
  qaOpen(id);
}
