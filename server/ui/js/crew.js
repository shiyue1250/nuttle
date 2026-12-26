// 打开小组会话
const crewOpen = pid => asSwap('in', () => crewGo(pid));
function crewGo(pid) {
  if (pid == null) return toast(L(['该会话不在任何小组中', 'This chat is not in a group']));
  if (view === 'as' && ses.sid) {
    ses.previous = ses.sid;
    if (!resumeRestoring) { resumeSave(true); resumePending = null; ++resumeSeq; } }
  let old = null;
  if (ses.crew !== pid) {
    asStash();
    const g = crew.groups.find(g => g.project === pid);   // 会话里已经取过这个小组：第一次打开也不用等
    old = asSeen.get(asSeenKey('g' + pid));
    ses.xt?.close(); ses.mode = 'chat'; ses.pane = innerWidth >= 1200 && localStorage.crewPane !== '0' ? { k: 'mem' } : null; ses.crew = pid; ses.pid = pid; ses.sid = null; ses.hist = null; crewAtClose(); $('asMain')._end = 1;
    crew = old?.crew || crewNew('g' + pid);
    if (old) crew.seen = crewSeen(pid);
    if (g) crewTake(g);
  }
  asNow(); tab('as');
  feedTo($('asFeed'), old?.y);
  setTimeout(() => view === 'as' && ses.crew === pid && $('asTx')?.focus({ preventScroll: true }), 0);
}
// 往前翻一页
async function crewEarlier(btn) {
  const pid = ses.crew, first = Math.min(...crew.all.keys());
  btn.disabled = true;
  const r = await req('/api/agent/crew?project=' + pid + '&before=' + first).catch(e => { toast(e.message); return null; });
  btn.disabled = false;
  if (!r || ses.crew !== pid) return;
  const ms = r.groups?.[0]?.msgs || [];
  for (const x of ms) crew.all.set(x.id, x);
  crew.end = ms.length < 50;
  asRender();
}
// 小组会话收下一份新的：合进已有的消息，看过的位置往前记
function crewTake(g) {
  crew.groups = [g];
  for (const x of g.msgs) crew.all.set(x.id, x);
  if (!crew.sig) { crew.end = g.msgs.length < 50; crew.seen = crewSeen(ses.crew); crew.sig = 'on'; }
  const last = g.msgs.at(-1)?.id || 0;
  if (last > crewSeen(ses.crew) && !document.hidden) localStorage.setItem('crewSeen:' + ses.crew, last);
}
async function crewLoad() {
  const at = crewHere();
  if (!at || ses.mode === 'term' || view !== 'as') return;
  const r = await req('/api/agent/crew?' + (ses.crew ? 'project=' + ses.crew : 'session=' + encodeURIComponent(at))).catch(() => null);
  await asSettled();
  if (!r || at !== crewHere()) return;
  if (crew.sid !== at) crew = crewNew(at);
  crew.groups = r.groups || [];
  if (!ses.crew) { crew.g = Math.min(crew.g, Math.max(0, crew.groups.length - 1)); return; }   // 会话里先取好，点小组时不用等
  crew.groups[0] ? crewTake(crew.groups[0]) : crew.sig = 'on';
  if (view === 'as' && ses.ag) asRender();
}
// 看过的最后一条（按群记）：按钮上的新消息数从它往后数
const crewSeen = p => +localStorage.getItem('crewSeen:' + p) || 0;
const crewSt = m => m.st === 'running' ? ['ok', L(['在跑', 'Running'])] : m.st === 'error' ? ['hot', L(['出错', 'Error'])] : m.st === 'waiting' ? ['warn', L(['等你', 'Needs you'])] : ['', L(['空闲', 'Idle'])];
// 成员叫什么：自己起过名的用名字；拿第一句话当名字的（以 … 结尾或太长）只叫是哪家 AI，编号另写
const crewAuto = t => /…$/.test(t || '') || (t || '').length > 30;
const crewAi = a => a === 'claude' ? 'Claude' : agName(a);
const crewName = (id, n, m) => id === ses.sid ? L(['本会话', 'This chat']) : id === 'me' ? L(['我', 'Me']) : !crewAuto(n) ? n : m ? crewAi(m.agent) : n.split(/[，。,. ]/)[0].slice(0, 10);
const crewItem = m => m.item || +(String(m.title).match(/#(\d{2,})/) || [])[1] || crew.jobs?.findLast(j => j.item && j.ids.has(m.id))?.item || 0;
// 小组里提到的人：在组里的是成员；已经不在组里的从会话清单里找，拿得到是哪家 AI（那边的 item 是一件事项，成员的是编号）
const crewWho = id => crew.groups[crew.g]?.members.find(m => m.id === id) || (s => s && { ...s, item: s.item?.id || s.item, project: ses.ag.projects.find(c => c.id === s.project)?.project_id === ses.crew ? null : s.project })(ses.ag?.sessions?.find(s => s.id === id));
// 每次重画先把名字排好：编号 = 它为哪件事开的，不跟着后来的活变；没有编号的叫标题开头那一小句（和左栏里的字对得上）；重名的后面接 -1、-2
function crewNames() {
  const ids = new Set(crew.groups[crew.g].members.map(m => m.id)), out = new Map(), seat = new Map();
  for (const x of crew.all.values()) for (const i of [x.from, ...x.to.map(t => t.id)]) ids.add(i);
  for (const id of [...ids].sort()) {
    const m = crewWho(id);
    if (!m) continue;
    const n = crewName(id, m.title, m), i = m.item || +(String(m.title).match(/#(\d{2,})/) || [])[1];
    if (!crewAuto(m.title) || id === ses.sid) { out.set(id, n); continue; }
    const k = i ? `${n} #${i}` : String(m.title).split(/[，。；：、,;:…]/)[0].trim().slice(0, 24) || n;
    (seat.get(k) || seat.set(k, []).get(k)).push(id);
  }
  for (const [k, l] of seat) l.forEach((id, j) => out.set(id, l.length > 1 ? `${k}-${j + 1}` : k));
  return out;
}
const crewFull = m => crew.nm?.get(m.id) || crewName(m.id, m.title, m);
// 成员的标记 = 哪家 AI；同一家的几个靠名字和编号分
const crewFace = (id, m, n = 16) => id === 'me' ? `<i class="crew-f me" aria-hidden="true">${L(['我', 'Me'])}</i>` : agMark(m?.agent, n);
const crewIsAsk = x => /^委托[：:]/.test(x.text);
// 消息收成一件件事：答复跟着它答的那句，其余先认 #编号（看板上有的事项），没写编号的接在同一拨人一小时内的那件后面
function crewJobs(g) {
  const items = new Map((bdPg[g.project]?.items || []).map(i => [i.id, i])), jobs = [], at = new Map();
  for (const x of g.msgs) {
    const to = x.to.map(t => t.id), hit = [...x.text.matchAll(/#(\d{2,})/g)].map(m => +m[1]).find(n => items.has(n));
    let j = x.re ? at.get(x.re) : hit ? jobs.find(j => j.item === hit) : jobs.findLast(j => x.at - j.at < 3600 && to.some(t => j.ids.has(t)) && (['me', 'nuttle'].includes(x.from) || j.ids.has(x.from)));
    if (!j) jobs.push(j = { key: hit ? 'i' + hit : 'm' + x.id, item: hit || 0, it: items.get(hit), ids: new Set(), msgs: [] });
    at.set(x.id, j); j.msgs.push(x); j.at = x.at; for (const i of [x.from, ...to]) if (i !== 'nuttle') j.ids.add(i);
  }
  for (const j of jobs) j.title = j.it?.title || j.msgs[0].text.replace(/^委托[：:]\s*/, '').split(/[\n。；]/)[0].slice(0, 60);
  return jobs.sort((a, b) => a.at - b.at);
}
// 看板事项还没读过，或消息里提到了更新的编号：读一次
function crewBoard(g) {
  const pg = bdPg[g.project], max = Math.max(0, ...(pg?.items || []).map(i => i.id)), top = Math.max(0, ...g.msgs.flatMap(x => [...x.text.matchAll(/#(\d{2,6})\b/g)].map(m => +m[1])));
  const key = g.project + ':' + (pg ? top : 0);
  if ((pg && top <= max) || smp || crewBoard.asked === key) return;
  crewBoard.asked = key;
  req('/api/work/project?id=' + g.project).then(x => { if (!x || x.error) return; bdPg[g.project] = x; if (crew.groups[crew.g]?.project === g.project && view === 'as' && ses.ag) asRender(); }).catch(() => {});
}
const crewItSt = i => !i ? '' : i.kind === 'block' && !FU_DONE.includes(i.status) ? `<span class="f-st hot">${L(['受阻', 'Blocked'])}</span>` : i.status === 'doing' ? `<span class="f-st ok">${L(['在做', 'Doing'])}</span>` : wkFin(i.status) ? `<span class="f-st">${wkSt(i.status)}</span>` : '';
// 成员清单：右栏「成员」；点一行打开那个会话
function crewMemHtml(g) {
  const items = new Map((bdPg[g.project]?.items || []).map(i => [i.id, i.title]));
  // 谁派过活给谁：接活的排在派活的那位下面
  const by = new Set(g.members.map(m => m.id)), boss = new Map(), kids = new Map(), top = id => { while (boss.has(id)) id = boss.get(id); return id; };
  for (const x of [...crew.all.values()].sort((a, b) => a.id - b.id)) if (crewIsAsk(x) && by.has(x.from)) for (const { id } of x.to) if (by.has(id) && top(x.from) !== id) boss.set(id, x.from);
  for (const m of g.members) if (boss.has(m.id)) { const t = top(m.id); (kids.get(t) || kids.set(t, []).get(t)).push(m); }
  const row = (m, sub) => { const [c, t] = crewSt(m), i = crewItem(m); return `<div class="crew-row${sub ? ' sub' : ''}" translate="no" role="button" tabindex="0" title="${esc(m.title)}" onclick="if(!event.target.closest('.nds-icon'))crewTo1(${m.project ? 'null' : g.project},${jsq(m.id)})" onkeydown="keyAct(event,this)">${crewFace(m.id, m, sub ? 17 : 21)}<span translate="no"><b>${esc(crewFull(m))}</b><small>${esc([i ? '#' + i + ' ' + (items.get(i) || '') : agName(m.agent), m.project || ''].filter(Boolean).join(' · '))}</small></span>${c ? `<span class="f-st ${c}">${t}</span>` : ''}<button type="button" class="nds-icon" onclick="crewMember(${jsq(m.id)},false)" title="${L(['移出小组', 'Remove from group'])}" aria-label="${L(['移出小组', 'Remove from group'])}">${ndsIcon('close')}</button></div>`; };
  return `<div class="crew-mem">${g.members.filter(m => !boss.has(m.id)).map(m => row(m) + (kids.get(m.id) || []).map(k => row(k, true)).join('')).join('') || dsNone('users', L(['暂无成员', 'No members yet']))}</div>`;
}
// 一件派出去的事画成一块：上面是哪件事、谁派的，下面一人一支——派给谁、交代了什么、回了什么（2026-12-26 用户：谁给谁派活、回复要直观）
function crewCard(j, root, go) {
  const br = new Map(), notes = [], hm = t => new Date(t * 1000).toTimeString().slice(0, 5), day = t => fuDay0(new Date(t * 1000)) === fuDay0(new Date(j.at * 1000)) ? hm(t) : fuRel(t, true);   // 这块按最近一次动静排，前几天的写上日子
  for (const x of j.msgs) {
    const ws = (x.from === root || ['me', 'nuttle'].includes(x.from) || crewIsAsk(x) ? x.to.map(t => t.id) : [x.from]).filter(i => i !== root);
    if (!ws.length) { notes.push(x); continue; }
    const k = [...br.keys()].find(k => k.split(',').some(w => ws.includes(w))) || ws.join(',');
    br.has(k) ? br.get(k).push(x) : br.set(k, [x]);
  }
  const face = (id, n) => { const m = crewWho(id); return m ? `<button type="button" class="cj-f" onclick="${go(m)}" title="${L(['打开会话', 'Open chat'])}">${crewFace(id, m, n)}</button>` : `<span class="cj-f">${crewFace(id, null, n)}</span>`; };
  const name = (id, n) => { const m = crewWho(id); return m ? `<button type="button" class="crew-who" onclick="${go(m)}" title="${esc(m.title)}" translate="no">${esc(crewFull(m))}</button>` : `<b translate="no">${esc(crewName(id, n))}</b>`; };
  const say = (x, ids) => {
    const back = ids.includes(x.from), [t, pics] = asImgs(x.text.replace(/^委托[：:]\s*/, '')), tx = j.item ? t.replace(new RegExp(`^#${j.item}\\s*`), '') : t;
    const long = tx.length > (back ? 420 : 150) || tx.split('\n').length > (back ? 10 : 3);
    return `<div class="cj-m${back ? ' back' : ''}"${back ? ` data-from="${esc(x.from)}"` : ''} title="${hm(x.at)}">${back || x.from === root ? '' : `<i>${crewFace(x.from, crewWho(x.from), 15)}</i>`}<div class="bc-a${long ? ' crew-long' : ''}" translate="no">${bcMd(tx)}${pics}</div>${long ? `<button type="button" class="crew-more" data-more="${L(['展开', 'More'])}" data-less="${L(['收起', 'Less'])}" onclick="this.parentNode.classList.toggle('open')"></button>` : ''}${x.missed.length ? `<small class="crew-err">${L(['未送达', 'Not delivered'])}</small>` : ''}</div>`;
  };
  const tool = (act, icon, label) => `<button type="button" class="nds-icon" title="${label}" aria-label="${label}" onclick="${act}">${ndsIcon(icon)}</button>`;
  const branch = ([k, ms]) => {
    const ids = k.split(','), m = crewWho(ids[0]), last = ms.at(-1), back = ids.includes(last.from), end = ms.findLast(x => x.answer)?.answer.st;
    const [c, t] = last.missed.length ? ['bad', L(['未送达', 'Not delivered'])] : m?.st === 'waiting' ? ['wait', L(['等你', 'Needs you'])] : back ? ['ok', L(['已回复', 'Replied'])] : m?.st === 'running' ? ['run', L(['在做', 'Working'])] : end === 'error' ? ['bad', L(['出错', 'Error'])] : end === 'stopped' ? ['', L(['已停止', 'Stopped'])] : end === 'done' ? ['ok', L(['已做完', 'Done'])] : ['', L(['未回复', 'No reply'])];
    // 中间来回的几句收着：先看交代了什么、最后回了什么
    const mid = ms.length > 3 ? ms.slice(1, -1) : [], rows = mid.length ? [say(ms[0], ids), `<details class="cj-mid"><summary>${L([`中间 ${mid.length} 条`, `${mid.length} in between`])}</summary>${mid.map(x => say(x, ids)).join('')}</details>`, say(last, ids)] : ms.map(x => say(x, ids));
    return `<div class="cj-br"><div class="cj-hd">${ids.map(i => face(i, 19)).join('')}${name(ids[0], ms.flatMap(x => [...x.to, { id: x.from, name: x.from_name }]).find(t => t.id === ids[0])?.name || '')}${ids.length > 1 ? `<small>${L([`等 ${ids.length} 位`, `and ${ids.length - 1} more`])}</small>` : ''}<span class="cj-st ${c}">${c === 'ok' ? ndsIcon('check') : `<i class="sq ${c}"></i>`}${t}</span><span class="grow"></span><span class="cj-tl">${by(m) ? tool(`crewAnswer(${jsq(m.id)},${j.item})`, 'reply', L(['回复', 'Reply'])) : ''}${back ? tool(`crewCopy(this,${last.id})`, 'copy', L(['复制回复', 'Copy reply'])) : ''}</span><time>${day(ms[0].at)}${last.at - ms[0].at > 59 ? ' → ' + (hm(last.at) < hm(ms[0].at) ? day(last.at) : hm(last.at)) : ''}</time></div>${rows.join('')}</div>`;
  };
  const by = m => m && crew.groups[crew.g].members.some(x => x.id === m.id), n = [...br.keys()].join(',').split(',').length;
  return `<section class="cj">${j.item ? `<button type="button" class="cj-t" onclick="fuCard(${j.item})" title="${esc(j.title)}" translate="no"><span>#${j.item}</span><b>${esc(j.title)}</b>${crewItSt(j.it)}</button>` : ''}
    <div class="cj-hd">${face(root, 22)}${name(root, j.msgs.find(x => x.from === root)?.from_name)}<small>${n > 1 ? L([`派给 ${n} 位`, `to ${n} members`]) : L(['派活', 'assigned'])}</small></div>${notes.map(x => `<div class="cj-nt">${say(x, [])}</div>`).join('')}${[...br].map(branch).join('')}</section>`;
}
// 小组会话的对话流：AI 之间派活一件事一块，人说的话照常一条条放；按最近有动静的排，有人等批准接在最后
function crewFeed() {
  const g = crew.groups[0];
  if (!g) return crew.sig ? dsNone('chat', L(['暂无消息', 'No messages yet'])) : tmLoadingState();
  crew.nm = crewNames();
  // 派活的答复（后端从对方会话里取的）当成对方回的一句
  const by = new Map(g.members.map(m => [m.id, m])), sent = [...crew.all.values(), ...(crew.sent ? [crew.sent] : [])].flatMap(x => x.answer?.text ? [x, { id: x.id + .5, re: x.id, from: x.to[0].id, from_name: x.to[0].name, to: [{ id: x.from, name: x.from_name }], text: x.answer.text, missed: [], at: Math.max(x.at, x.answer.at) }] : [x]).sort((a, b) => a.at - b.at || a.id - b.id);
  const jobs = crew.jobs = crewJobs({ ...g, msgs: sent });
  crewBoard(g);
  const nm = (id, n) => { const m = by.get(id); return m ? crewFull(m) : crewName(id, n); }, hm = t => new Date(t * 1000).toTimeString().slice(0, 5);
  const go = m => `crewTo1(${m.project ? 'null' : g.project},${jsq(m.id)})`;
  const head = (id, n, small) => { const m = by.get(id); return m ? [`<button type="button" class="bt-av" onclick="${go(m)}" title="${L(['打开会话', 'Open chat'])}" aria-label="${esc(L(['打开会话 ', 'Open chat ']) + nm(id, n))}">${crewFace(id, m, 21)}</button>`, `<div class="nds-answer-name" translate="no"><button type="button" class="crew-who" onclick="${go(m)}" title="${esc(m.title)}">${esc(nm(id, n))}</button><small>${small}</small></div>`] : [`<span class="bt-av">${crewFace(id, null, 21)}</span>`, `<div class="nds-answer-name" translate="no"><b>${esc(nm(id, n))}</b><small>${small}</small></div>`]; };
  const out = [];
  let day = null, fresh = false;
  for (const j of jobs) {
    const d = fuDay0(new Date(j.at * 1000)) / 1000, ask = j.msgs.find(x => x.to.length && !['me', 'nuttle'].includes(x.from));
    if (d !== day) { out.push(`<div class="bt-day">${fuRel(d)}</div>`); day = d; }
    if (!fresh && crew.seen && j.msgs.some(x => Math.floor(x.id) > crew.seen && x.from !== 'me')) { fresh = true; if (out.length > 1) out.push(`<div class="crew-fresh">${L(['新消息', 'New'])}</div>`); }
    if (ask && j.msgs[0].from !== 'me') { out.push(crewCard(j, ask.from, go)); continue; }
    if (j.item) out.push(`<button type="button" class="crew-topic" onclick="fuCard(${j.item})" translate="no"><span>#${j.item}</span><b>${esc(j.title)}</b>${crewItSt(j.it)}</button>`);
    for (const x of j.msgs) {
    if (x.from === 'nuttle') { out.push(`<div class="as-sys" translate="no">${esc(x.text)} · ${hm(x.at)}</div>`); continue; }
    const to = x.to.map(t => esc(nm(t.id, t.name))).join(W('、', ', ')), miss = x.missed.length ? `<small class="crew-err">${L(['未送达：', 'Not delivered: '])}${x.missed.map(t => esc(nm(t, x.to.find(y => y.id === t)?.name))).join(W('、', ', '))}</small>` : '';
    const [t, pics] = asImgs(x.text.replace(/^委托[：:]\s*/, ''));
    if (x.from === 'me') { out.push(`<div class="crew-tome" translate="no">${to ? ndsIcon('arrow') + to : L(['只记录', 'Note'])} · ${hm(x.at)}</div><div class="bc-u" translate="no">${esc(t)}${pics}</div>${miss}`); continue; }
    const tx = j.item ? t.replace(new RegExp(`^#${j.item}\\s*`), '') : t, long = tx.length > 420 || tx.split('\n').length > 10, [av, name] = head(x.from, x.from_name, `${to ? ndsIcon('arrow') + to + ' · ' : ''}${hm(x.at)}`);
    const tool = (act, icon, label) => `<button type="button" class="nds-icon" title="${label}" aria-label="${label}" onclick="${act}">${ndsIcon(icon)}</button>`;
    out.push(`<div class="bt-bm nds-answer crew-a" data-from="${by.has(x.from) ? esc(x.from) : ''}">${av}<div class="bt-bd">${name}<div><div class="bc-a${long ? ' crew-long' : ''}" translate="no">${bcMd(tx)}${pics}</div>${long ? `<button type="button" class="crew-more" data-more="${L(['展开', 'More'])}" data-less="${L(['收起', 'Less'])}" onclick="this.parentNode.classList.toggle('open')"></button>` : ''}</div>${miss}<footer class="nds-answer-foot"><span class="nds-answer-tools">${by.has(x.from) ? tool(`crewAnswer(${jsq(x.from)},${j.item})`, 'reply', L(['回复', 'Reply'])) : ''}${tool(`crewCopy(this,${x.id})`, 'copy', L(['复制原文', 'Copy text']))}</span></footer></div></div>`);
    }
  }
  for (const m of g.members) {
    const asks = ses.ag.asks.filter(a => a.session === m.id), last = sent.findLast(x => x.to.some(t => t.id === m.id));
    const work = m.st === 'running' && last?.from === 'me' && !sent.some(x => x.from === m.id && x.id > last.id);   // 派出去的活在自己那块里写着「在做」
    if (!asks.length && !work) continue;
    const [av, name] = head(m.id, m.title, asks.length ? L(['等你', 'Needs you']) : '');
    out.push(`<div class="bt-bm nds-answer crew-a${asks.length ? '' : ' live'}">${av}<div class="bt-bd">${name}${asks.map(a => asAskHtml(a)).join('') || `<span class="as-on"><i class="sq run"></i><span class="cut">${L(['正在囤…', 'Gathering…'])}</span></span>`}</div></div>`);
  }
  if (!out.length) return dsNone('chat', L(['暂无消息', 'No messages yet']));
  return (crew.end ? '' : `<button type="button" class="mini bc-earlier" onclick="crewEarlier(this)">${L(['更早的对话', 'Earlier messages'])}</button>`) + out.join('');
}
// 回到来的那个会话；不是从成员会话进来的，就回最近动过的成员
function crewBack() {
  const ms = crew.groups[0]?.members || [], m = ms.find(m => m.id === ses.previous) || ms[0], pid = ses.crew;
  if (!m) return asBack();
  crewTo1(m.project ? null : pid, m.id);
}
const crewTo1 = (pid, sid) => asSwap('out', () => { asOpen(pid, sid); $('asTx')?.focus({ preventScroll: true }); });
// 输入框上方：成员一排，点一下就是说给他
function crewPick() {
  const ms = crew.groups[0]?.members || [], rank = m => ['waiting', 'error', 'running'].indexOf(m.st) + 1 || 9;
  // 进来时按状态排一次，之后位置不动、新来的排在后面：状态随时在变，跟着换位置会点错人
  if (crew.seats?.[0] !== ses.crew) crew.seats = [ses.crew, []];
  const seats = crew.seats[1];
  seats.push(...ms.filter(m => !seats.includes(m.id)).sort((a, b) => rank(a) - rank(b)).map(m => m.id));
  setTimeout(() => { const p = document.querySelector('#asMain .crew-pick'); if (p && p.scrollLeft !== (crew.x || 0)) p.scrollTo({ left: crew.x || 0, behavior: 'instant' }); }, 0);   // 重画不丢滑到哪
  return `<div class="crew-at" id="crewAt" hidden></div><div class="crew-pick slide" role="group" aria-label="${L(['说给谁', 'Send to'])}" onwheel="slideBy(event,this)" onpointerdown="slideDrag(event,this)" onscroll="crew.x=this.scrollLeft">${[...ms].sort((a, b) => seats.indexOf(a.id) - seats.indexOf(b.id)).map(m => `<button type="button" class="sec-link" data-id="${esc(m.id)}" data-st="${esc(m.st)}" aria-pressed="${crew.to.has(m.id)}" onclick="crewTo(${jsq(m.id)})" title="${esc(m.title)}" translate="no">${crewFace(m.id, m)}<span>${esc(crewFull(m))}</span>${rank(m) < 9 ? `<i class="run-dot" role="img" aria-label="${crewSt(m)[1]}"></i>` : ''}</button>`).join('')}</div>`;
}
const crewPh = () => {
  const by = new Map((crew.groups[crew.g]?.members || []).map(m => [m.id, m])), n = crew.to.size, one = n === 1 && by.get([...crew.to][0]);
  return one ? L([`说给 ${crewFull(one)}`, `Message ${crewFull(one)}`]) : n ? L([`说给这 ${n} 位`, `Message ${n} members`]) : L(['点击头像选择成员，或直接记录', 'Pick someone, or leave a note']);
};
function crewAnswer(who, item) {
  const tx = $('asTx');
  if (!tx) return;
  crew.to = new Set([who]);
  if (item && !tx.value.includes('#' + item)) { tx.value = `#${item} ` + tx.value; chatInput('as', tx); }
  asRender(); $('asTx').focus(); $('asTx').selectionStart = $('asTx').selectionEnd = $('asTx').value.length;
}
async function crewCopy(btn, id) { try { const x = crew.all.get(Math.floor(id)); await navigator.clipboard.writeText((id % 1 ? x?.answer?.text : x?.text) || ''); okMark(btn, L(['已复制', 'Copied'])); } catch (e) { toast(e.message); } }
// 小组会话里发一句：先画出来再等后端；收件人留着，接着说不用再选
async function crewSay() {
  const tx = $('asTx'), text = tx?.value.trim() || '', pid = ses.crew, box = crew;
  if (!tx || !crew.groups[0] || (!text && !ses.imgs.length) || ses.sending) return;
  const dk = CHAT.as.dk(), images = ses.imgs, to = [...crew.to], generation = teamPageGeneration, body = text || L(['见图', 'See image']);
  const done = chatBegin(dk, tx, false, images);
  if (!done) return;
  ses.sending = dk; ses.imgs = [];
  box.sent = { id: 9e15, from: 'me', to: to.map(id => ({ id, name: '' })), text: body, missed: [], at: Math.floor(Date.now() / 1000) };
  $('asMain')._end = 1; asRender();
  const r = await postJ('/api/agent/crew/say', { project: pid, to, text: body, images }).catch(chatError);
  ses.sending = 0; box.sent = null;
  const here = generation === teamPageGeneration && dk === CHAT.as.dk();
  done(r.error ? r : null, here && $('asTx'));
  if (r.error && images.length) { if (here) ses.imgs = [...images, ...ses.imgs]; else if (generation === teamPageGeneration) resumeImages.set(dk, [...images, ...(resumeImages.get(dk) || [])]); }
  if (!here) return;
  if (r.error) return asRender();
  if (r.missed?.length) toast(L(['部分成员未收到', 'Some members did not get it']));
  $('asMain')._end = 1;
  await crewLoad();
}
function crewTo(id) { crew.to.has(id) ? crew.to.delete(id) : crew.to.add(id); asRender(); $('asTx')?.focus(); setTimeout(() => document.querySelector(`.crew-pick [data-id="${CSS.escape(id)}"]`)?.scrollIntoView({ block: 'nearest', inline: 'nearest' }), 0); }
let crewAtQ = null, crewAtI = 0;
function crewAtOpen(q) {
  const g = crew.groups[crew.g], box = $('crewAt');
  if (!g || !box) return;
  const ql = q.toLowerCase(), list = g.members.filter(m => !crew.to.has(m.id) && (!ql || m.title.toLowerCase().includes(ql) || agName(m.agent).toLowerCase().includes(ql)));
  crewAtQ = q; crewAtI = Math.min(crewAtI, Math.max(0, list.length - 1));
  box.hidden = !list.length;
  box.innerHTML = list.map((m, i) => { const [c, t] = crewSt(m); return `<button type="button" class="crew-row${i === crewAtI ? ' on' : ''}" data-id="${esc(m.id)}" onmousedown="event.preventDefault()" onclick="crewAtPick(${jsq(m.id)})" translate="no">${crewFace(m.id, m)}<span><b>${esc(crewFull(m))}</b><small>${esc(agName(m.agent))}</small></span><span class="f-st ${c}">${t}</span></button>`; }).join('');
  if (!list.length) crewAtQ = null;
  $('asTx')?.focus();
}
function crewAtClose() { crewAtQ = null; crewAtI = 0; const b = $('crewAt'); if (b) b.hidden = true; }
function crewAtPick(id) {
  const tx = $('asTx');
  if (tx && crewAtQ !== null) { const p = tx.selectionStart, s = tx.value.slice(0, p), k = s.lastIndexOf('@'); if (k >= 0 && s.slice(k + 1) === crewAtQ) { tx.value = s.slice(0, k) + tx.value.slice(p); tx.selectionStart = tx.selectionEnd = k; chatInput('as', tx); } }
  crewAtClose(); crew.to.add(id); asRender(); tx?.focus();
}
function crewAtTyped(tx) {
  const m = tx.value.slice(0, tx.selectionStart).match(/(?:^|\s)@([^\s@]*)$/);
  m ? crewAtOpen(m[1]) : crewAtClose();
}
// @ 清单开着时的方向键、回车、Esc
function crewAtKey(e) {
  const box = $('crewAt'), open = box && !box.hidden;
  if (!open) return false;
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { const n = box.children.length; crewAtI = (crewAtI + (e.key === 'ArrowDown' ? 1 : n - 1)) % n; crewAtOpen(crewAtQ ?? ''); }
  else if (e.key === 'Enter' || e.key === 'Tab') crewAtPick(box.children[crewAtI]?.dataset.id);
  else if (e.key === 'Escape') { e.stopPropagation(); crewAtClose(); }
  else return false;
  e.preventDefault();
  return true;
}
async function crewMember(id, on) {
  const g = crew.groups[crew.g];
  const r = await post('/api/agent/crew/member', { project: g.project, session: id, on });
  if (r.error) return toast('✗ ' + r.error);
  crewLoad();
}
async function crewAdd(btn) {
  const g = crew.groups[crew.g], have = new Set(g.members.map(m => m.id));
  const own = s => +(s._pid === g.project), list = pjSesAllList(ses.ag, true).filter(s => !have.has(s.id) && s.agent !== 'pi' && s.st !== 'stopped').sort((a, b) => own(b) - own(a) || b.updated - a.updated);
  if (!list.length) return toast(L(['没有可以拉进的会话', 'No other chats to add']));
  const v = await askPop(btn, { title: L(['拉进小组', 'Add to group']), many: true, options: list.map(s => [s.id, s.title, { icon: agMark(s.agent, 20), sub: [s._pn, fmtAgo(s.updated)].filter(Boolean).join(' · ') }]), ok: L(['拉进', 'Add']) });
  for (const id of v || []) await crewMember(id, true);
}
