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
    ses.xt?.close(); ses.mode = 'chat'; ses.pane = null; ses.crew = pid; ses.pid = pid; ses.sid = null; ses.hist = null; crewAtClose(); $('asMain')._end = 1;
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
// 成员叫什么：自己起过名的用名字；拿第一句话当名字的（以 … 结尾）只叫是哪家 AI，编号另写
const crewAi = a => a === 'claude' ? 'Claude' : agName(a);
const crewName = (id, n, m) => id === ses.sid ? L(['本会话', 'This chat']) : id === 'me' ? L(['我', 'Me']) : !/…$/.test(n || '') ? n : m ? crewAi(m.agent) : n.split(/[，。,. ]/)[0].slice(0, 10);
const crewItem = m => m.item || +(String(m.title).match(/#(\d{2,})/) || [])[1] || crew.jobs?.findLast(j => j.item && j.ids.has(m.id))?.item || 0;
const crewFull = m => {
  const n = crewName(m.id, m.title, m), i = crewItem(m);
  if (!/…$/.test(m.title) || m.id === ses.sid) return n;
  if (i) return `${n} #${i}`;
  const same = crew.groups.flatMap(g => g.members || []).filter(x => x.agent === m.agent && /…$/.test(x.title) && x.id !== ses.sid && !crewItem(x)).map(x => x.id).sort();
  return same.length > 1 ? `${n} ${same.indexOf(m.id) + 1}` : n;
};
// 成员的标记 = 哪家 AI；同一家的几个靠名字和编号分
const crewFace = (id, m, n = 16) => id === 'me' ? `<i class="crew-f me" aria-hidden="true">${L(['我', 'Me'])}</i>` : agMark(m?.agent, n);
// 消息收成一件件事：先认 #编号（看板上有的事项），没写编号的接在同一拨人一小时内的那件后面
function crewJobs(g) {
  const items = new Map((bdPg[g.project]?.items || []).map(i => [i.id, i])), jobs = [];
  for (const x of g.msgs) {
    const to = x.to.map(t => t.id), hit = [...x.text.matchAll(/#(\d{2,})/g)].map(m => +m[1]).find(n => items.has(n));
    let j = hit ? jobs.find(j => j.item === hit) : jobs.findLast(j => x.at - j.at < 3600 && to.some(t => j.ids.has(t)) && (['me', 'nuttle'].includes(x.from) || j.ids.has(x.from)));
    if (!j) jobs.push(j = { key: hit ? 'i' + hit : 'm' + x.id, item: hit || 0, it: items.get(hit), ids: new Set(), msgs: [] });
    j.msgs.push(x); j.at = x.at; for (const i of [x.from, ...to]) if (i !== 'nuttle') j.ids.add(i);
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
const crewItSt = i => !i ? '' : i.kind === 'block' && !FU_DONE.includes(i.status) ? `<span class="f-st hot">${L(['受阻', 'Blocked'])}</span>` : i.status === 'delivered' ? `<span class="f-st warn">${L(['待验收', 'To sign off'])}</span>` : i.status === 'doing' ? `<span class="f-st ok">${L(['在做', 'Doing'])}</span>` : i.status === 'accepted' || FU_DONE.includes(i.status) ? `<span class="f-st">${L(['已验收', 'Accepted'])}</span>` : '';
// 成员清单：右栏「成员」；点一行打开那个会话
function crewMemHtml(g) {
  const items = new Map((bdPg[g.project]?.items || []).map(i => [i.id, i.title]));
  return `<div class="crew-mem">${g.members.map(m => { const [c, t] = crewSt(m), i = crewItem(m); return `<div class="crew-row" role="button" tabindex="0" title="${esc(m.title)}" onclick="if(!event.target.closest('.nds-icon'))crewTo1(${m.project ? 'null' : g.project},${jsq(m.id)})" onkeydown="keyAct(event,this)">${crewFace(m.id, m)}<span translate="no"><b>${esc(crewFull(m))}</b><small>${esc([i ? (crewFull(m).endsWith('#' + i) ? '' : '#' + i + ' ') + (items.get(i) || '') || agName(m.agent) : agName(m.agent), m.project || ''].filter(Boolean).join(' · '))}</small></span><span class="f-st ${c}">${t}</span><button type="button" class="nds-icon" onclick="crewMember(${jsq(m.id)},false)" aria-label="${L(['移出小组', 'Remove from group'])}">${ndsIcon('close')}</button></div>`; }).join('') || dsNone('users', L(['暂无成员', 'No members yet']))}</div>`;
}
// 小组会话的对话流：谁说的、说给谁、说的是哪件事；有人在做、有人等批准，接在最后
function crewFeed() {
  const g = crew.groups[0];
  if (!g) return crew.sig ? dsNone('chat', L(['暂无消息', 'No messages yet'])) : '';
  const by = new Map(g.members.map(m => [m.id, m])), msgs = [...crew.all.values()].sort((a, b) => a.id - b.id), sent = crew.sent ? [...msgs, crew.sent] : msgs;
  const jobs = crew.jobs = crewJobs({ ...g, msgs: sent }), jobOf = new Map(jobs.flatMap(j => j.msgs.map(x => [x.id, j])));
  crewBoard(g);
  const nm = (id, n) => { const m = by.get(id); return m ? crewFull(m) : crewName(id, n); }, hm = t => new Date(t * 1000).toTimeString().slice(0, 5);
  const go = m => `crewTo1(${m.project ? 'null' : g.project},${jsq(m.id)})`;
  const head = (id, n, small) => { const m = by.get(id); return m ? [`<button type="button" class="bt-av" onclick="${go(m)}" title="${L(['打开会话', 'Open chat'])}" aria-label="${esc(L(['打开会话 ', 'Open chat ']) + nm(id, n))}">${crewFace(id, m, 21)}</button>`, `<div class="nds-answer-name"><button type="button" class="crew-who" onclick="${go(m)}" title="${esc(m.title)}">${esc(nm(id, n))}</button><small>${small}</small></div>`] : [`<span class="bt-av">${crewFace(id, null, 21)}</span>`, `<div class="nds-answer-name"><b>${esc(nm(id, n))}</b><small>${small}</small></div>`]; };
  const out = [];
  let day = null, job = null, fresh = false;
  for (const x of sent) {
    const d = fuDay0(new Date(x.at * 1000)) / 1000, j = jobOf.get(x.id);
    if (d !== day) { out.push(`<div class="bt-day">${fuRel(d)}</div>`); day = d; job = null; }
    if (!fresh && crew.seen && x.id > crew.seen && x.from !== 'me') { fresh = true; if (out.length > 1) out.push(`<div class="crew-fresh">${L(['新消息', 'New'])}</div>`); }
    if (j !== job && x.from !== 'nuttle') { if (j.item) out.push(`<button type="button" class="crew-topic" onclick="fuCard(${j.item})" translate="no"><span>#${j.item}</span><b>${esc(j.title)}</b>${crewItSt(j.it)}</button>`); job = j; }
    if (x.from === 'nuttle') { out.push(`<div class="as-sys" translate="no">${esc(x.text)} · ${hm(x.at)}</div>`); continue; }
    const to = x.to.map(t => esc(nm(t.id, t.name))).join(W('、', ', ')), miss = x.missed.length ? `<small class="crew-err">${L(['未送达：', 'Not delivered: '])}${x.missed.map(t => esc(nm(t, x.to.find(y => y.id === t)?.name))).join(W('、', ', '))}</small>` : '';
    const [t, pics] = asImgs(x.text.replace(/^委托[：:]\s*/, ''));
    if (x.from === 'me') { out.push(`<div class="crew-tome" translate="no">${to ? ndsIcon('arrow') + to : L(['只记录', 'Note'])} · ${hm(x.at)}</div><div class="bc-u" translate="no">${esc(t)}${pics}</div>${miss}`); continue; }
    const tx = j.item ? t.replace(new RegExp(`^#${j.item}\\s*`), '') : t, long = tx.length > 420 || tx.split('\n').length > 10, [av, name] = head(x.from, x.from_name, `${to ? ndsIcon('arrow') + to + ' · ' : ''}${hm(x.at)}`);
    const tool = (act, icon, label) => `<button type="button" class="nds-icon" title="${label}" aria-label="${label}" onclick="${act}">${ndsIcon(icon)}</button>`;
    out.push(`<div class="bt-bm nds-answer crew-a" data-from="${by.has(x.from) ? esc(x.from) : ''}">${av}<div class="bt-bd">${name}<div><div class="bc-a${long ? ' crew-long' : ''}" translate="no">${bcMd(tx)}${pics}</div>${long ? `<button type="button" class="crew-more" data-more="${L(['展开', 'More'])}" data-less="${L(['收起', 'Less'])}" onclick="this.parentNode.classList.toggle('open')"></button>` : ''}</div>${miss}<footer class="nds-answer-foot"><span class="nds-answer-tools">${by.has(x.from) ? tool(`crewAnswer(${x.id})`, 'reply', L(['回复', 'Reply'])) : ''}${tool(`crewCopy(this,${x.id})`, 'copy', L(['复制原文', 'Copy text']))}</span></footer></div></div>`);
  }
  for (const m of g.members) {
    const asks = ses.ag.asks.filter(a => a.session === m.id), last = sent.findLast(x => x.to.some(t => t.id === m.id));
    const work = m.st === 'running' && last && !sent.some(x => x.from === m.id && x.id > last.id);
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
  return `<div class="crew-at" id="crewAt" hidden></div><div class="crew-pick" role="group" aria-label="${L(['说给谁', 'Send to'])}">${[...ms].sort((a, b) => seats.indexOf(a.id) - seats.indexOf(b.id)).map(m => `<button type="button" class="sec-link" data-st="${esc(m.st)}" aria-pressed="${crew.to.has(m.id)}" onclick="crewTo(${jsq(m.id)})" title="${esc(m.title)}" translate="no">${crewFace(m.id, m)}<span>${esc(crewFull(m))}</span>${rank(m) < 9 ? `<i class="run-dot" role="img" aria-label="${crewSt(m)[1]}"></i>` : ''}</button>`).join('')}</div>`;
}
const crewPh = () => {
  const by = new Map((crew.groups[crew.g]?.members || []).map(m => [m.id, m])), n = crew.to.size, one = n === 1 && by.get([...crew.to][0]);
  return one ? L([`说给 ${crewFull(one)}`, `Message ${crewFull(one)}`]) : n ? L([`说给这 ${n} 位`, `Message ${n} members`]) : L(['点击头像选择成员，或直接记录', 'Pick someone, or leave a note']);
};
function crewAnswer(id) {
  const x = crew.all.get(id), j = crew.jobs.find(j => j.msgs.some(m => m.id === id)), tx = $('asTx');
  if (!x || !tx) return;
  crew.to = new Set([x.from]);
  if (j?.item && !tx.value.includes('#' + j.item)) { tx.value = `#${j.item} ` + tx.value; chatInput('as', tx); }
  asRender(); $('asTx').focus(); $('asTx').selectionStart = $('asTx').selectionEnd = $('asTx').value.length;
}
async function crewCopy(btn, id) { try { await navigator.clipboard.writeText(crew.all.get(id)?.text || ''); okMark(btn, L(['已复制', 'Copied'])); } catch (e) { toast(e.message); } }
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
function crewTo(id) { crew.to.has(id) ? crew.to.delete(id) : crew.to.add(id); asRender(); $('asTx')?.focus(); }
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
  const list = pjSesAllList(ses.ag, true).filter(s => !have.has(s.id) && s.agent !== 'pi' && s.st !== 'stopped').sort((a, b) => b.updated - a.updated).slice(0, 40);
  if (!list.length) return toast(L(['没有可以拉进的会话', 'No other chats to add']));
  const v = await askPop(btn, { title: L(['拉进小组', 'Add to group']), options: list.map(s => [s.id, s.title + (s._pn ? ' · ' + s._pn : '')]), ok: L(['拉进', 'Add']) });
  if (v) crewMember(v, true);
}
