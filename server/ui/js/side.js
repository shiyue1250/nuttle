// ── 左栏的会话：等你的在「新会话」下面；再往下一行一个项目，点开才列它的看板、小组和会话，一次只开一个 ──
const SIDE_PJ = 10, SIDE_MAX = 8;   // 左栏最多几个项目、打开的项目里最多几条会话；其余在项目页、看板里
const SIDE_ALL = 200;   // 会话清单一次最多给这么多（agent.rs 的 view）
let sesAt = 0, sidePid = +localStorage.sidePj || 0, sideCur = 0, sideOrd = [];   // 打开着的项目；正在看的页面属于哪个项目；上一次画出来的次序
// 跟着 3 秒那一轮走，6 秒取一次；会话页、项目页自己在取的时候（agSet）不重复取。
// 树要会话和项目两份清单，手里没有项目清单（刚打开、刚进出示例）时一起取，先到的先画；小窗的「接着做」用的是同一份
function sideTick() {
  if (document.hidden || Date.now() - sesAt < (pj && agData ? 6000 : 2500)) return;
  sesAt = Date.now();
  const generation = teamPageGeneration, sample = smp, live = () => generation === teamPageGeneration && sample === smp;
  if (!pj) req('/api/projects').then(x => { if (live()) { pj ||= x; sideRender(); } }).catch(() => {});
  req('/api/agent').then(a => { if (live()) agSet(a); }).catch(() => {});
}
function sideRender(shown) {
  if (!pj || !agData) sideTick();
  const now = Date.now() / 1000, crewAt = view === 'as' && ses.crew || 0, here = view === 'as' && !crewAt ? ses.sid : '', board = view === 'wk' && wkCur > 0 ? wkCur : 0, cur = board || view === 'as' && ses.pid || 0;
  if (cur !== sideCur) { sideCur = cur; if (cur) localStorage.sidePj = sidePid = cur; }   // 进到哪个项目就打开哪个；自己收起来的，换页之前不再撑开
  document.documentElement.classList.toggle('in-team', !!tm?.teams?.length);
  const waits = s => s.asks > 0 || s.st === 'waiting', runs = s => !waits(s) && s.st === 'running';
  const row = (on, go, icon, t, tail = '', cls = '', tip = '') => `<a class="ses${on ? ' act' : ''}${cls}" role="button" tabindex="0" onclick="${go}" onkeydown="keyAct(event,this)"${tip ? ` title="${esc(tip)}"` : ''}${on ? ' aria-current="page"' : ''}>${icon}<span${tip ? ' translate="no"' : ''}>${t}</span>${tail}</a>`;
  const chat = s => {
    const on = s.id === here, t = s.title || L(['新会话', 'New chat']), draft = !on && String(chatDraft(resumeKey('asDraft:' + s.id))).trim();
    return `<div class="ses-r">${row(on, `asOpen(${s._pid},${jsq(s.id)})`, agMark(s.agent), esc(t), runs(s) ? `<small><i class="sq run"></i>${L(['在跑', 'Running'])}</small>` : draft ? `<small>${L(['草稿', 'Draft'])}</small>` : '', waits(s) ? ' wait' : '', [agName(s.agent), t, fmtAgo(s.updated)].join(' · '))}<button type="button" class="nds-icon" title="${L(['更多操作', 'More'])}" aria-label="${L(['更多操作', 'More'])}" aria-haspopup="menu" onclick="sesMenu(this,${jsq(s.id)})">${ndsIcon('more')}</button></div>`;
  };
  // 指针停在左栏上时次序不动，免得点下去那一刻换了行
  const ord = [], hold = (l, id) => $('sideSes').matches(':hover') ? l.sort((a, b) => sideOrd.indexOf(id(a)) - sideOrd.indexOf(id(b))) : l;
  const wait = pjSesAllList().filter(waits), rows = pjRows().filter(r => r.pid);
  const list = hold(rows.filter((r, i) => i < SIDE_PJ && r.s.length && r.p.status !== 'done' || r.pid === cur), r => r.pid);
  const need = wait.length ? `<div class="ses-g"><i class="sq wait"></i>${L(['等你', 'Needs you'])}</div>${wait.map(chat).join('')}` : '';
  const html = list.map(({ p, pid, s }) => {
      const all = s.filter(x => !waits(x) && (!x.once || runs(x) || x.id === here || now - x.updated < 86400)), some = hold(all.filter((x, i) => i < SIDE_MAX || x.id === here), x => x.id), n = all.filter(runs).length, on = sidePid === pid, c = (agData?.crews || []).find(x => x.project === pid), nm = esc(p.name);
      ord.push(pid, ...some.map(x => x.id));
      return `<div class="sp${on ? ' open' : ''}${cur === pid ? ' cur' : ''}" data-p="${pid}"><div class="sp-h"><button type="button" class="sp-t" aria-expanded="${on}" onclick="sidePick(${pid})" title="${nm}">${ndsIcon('folder')}${ndsIcon('folderOpen')}<span translate="no">${nm}</span>${n ? `<small title="${L([`${n} 个在跑`, `${n} running`])}"><i class="sq run"></i>${n}</small>` : ''}</button><button type="button" class="nds-icon" onclick="asOpen(${pid},null)" title="${L(['新会话', 'New chat'])}" aria-label="${L(['新会话', 'New chat'])}">${ndsIcon('add')}</button></div><div class="sp-l"><div>${
        row(board === pid && bdMode[pid] !== 'ses', `bdMode[${pid}]='';wkGo(${pid})`, ndsIcon('board'), L(['看板', 'Board']))}${c?.n > 1 ? row(crewAt === pid, `crewOpen(${pid})`, ndsIcon('users'), L(['小组', 'Group']), crewFresh(c) ? crewDot() : '') : ''}${some.map(x => chat({ ...x, _pid: pid })).join('')}${all.length > some.length ? row(board === pid && bdMode[pid] === 'ses', `bdMode[${pid}]='ses';wkGo(${pid})`, ndsIcon('list'), L(['全部会话', 'All chats'])) : ''}</div></div></div>`;
    }).join('');
  sideOrd = ord;
  put($('sideWait'), need); shown ? putMark($('sideSes'), html) : put($('sideSes'), html);
  if (fcMQ.matches) renderFocus(); else if (view === 'ov' && !nw.sub) put($('nwGo'), nwGoH());   // 首页、小窗的「接着做」用的是同一份
  // 会话、看板在树里已经标出来了，「项目」就不再亮
  if (view === 'as' || view === 'wk') { const on = !document.querySelector('#sideSes :is(.act,.sp.cur),#sideWait .act'); $('navPj').classList.toggle('act', on); on ? $('navPj').setAttribute('aria-current', 'page') : $('navPj').removeAttribute('aria-current'); }
}
// 点项目：展开它、收起别的；再点一下收起。只换样式不重画，展开收起才有过程
function sidePick(p) {
  localStorage.sidePj = sidePid = sidePid === p ? 0 : p;
  for (const g of $('sideSes').querySelectorAll('.sp')) { const on = +g.dataset.p === sidePid; g.classList.toggle('open', on); g.querySelector('.sp-t').setAttribute('aria-expanded', on); if (on) setTimeout(() => g.scrollIntoView({ block: 'nearest', behavior: 'smooth' }), 240); }
  sideRender(true);
}
// 会话行右边的「⋯」：改名、到外部终端接着做、删除（会话标题栏那个菜单里也有）
function sesMenu(btn, id) {
  const s = pjRows().flatMap(r => r.s).find(x => x.id === id), pop = $('sesPop'); if (!s) return;
  const it = (run, t, cls = '') => `<button type="button" class="ghost${cls}" onclick="$('sesPop').hidePopover();${run}">${t}</button>`;
  put(pop, it(`agRenameSession(${jsq(id)},${jsq(s.title)})`, L(['改名', 'Rename'])) + (s.resumable && s.agent !== 'pi' ? it(`agHandoff(${jsq(id)})`, L(['在外部终端打开', 'Open in an external terminal'])) : '')
    + it(`agDelSession(${jsq(id)})`, L(['删除', 'Delete']), ' danger-t'));
  pop.showPopover(); placeMenu(pop, btn);
  btn.setAttribute('aria-expanded', true);   // 菜单开着时按钮不收起来
  pop.ontoggle = e => { if (e.newState === 'closed') btn.removeAttribute('aria-expanded'); };
}
// 新会话：在哪个项目里就开在哪个项目，别的页开在左栏打开着的、最近用的那个；一个项目都没接就去问 Bot
function sideNew() {
  const p = view === 'as' && ses.pid > 0 ? ses.pid : view === 'wk' && wkCur > 0 ? wkCur : sidePid || pjSesAllList().sort((a, b) => b.updated - a.updated)[0]?._pid;
  p > 0 ? asOpen(p, null) : tab('bot');
}
// 收起左栏：自己收的记在本机；窗口窄自动收，这时展开是盖在内容上，点别处收回
const sideNarrow = matchMedia('(max-width:1039px)');
function sideTips() {   // 收起后只剩图标，指到写名字
  const mini = document.documentElement.classList.contains('side-mini');
  for (const a of document.querySelectorAll('.side .nav a')) a.title = mini ? [...a.childNodes].map(n => n.nodeType === 3 || /^(span|em)$/.test(n.localName) ? n.textContent.trim() : '').join('') : '';
}
function sideFit(over = false) {
  const c = document.documentElement.classList;
  c.toggle('side-over', over);
  c.toggle('side-mini', !over && (sideNarrow.matches || localStorage.sideFold === '1'));
  ndsLabel($('railFold'), c.contains('side-mini') ? W('展开左栏', 'Expand sidebar') : W('收起左栏', 'Collapse sidebar'));
  sideTips();
}
function railFold() {
  const c = document.documentElement.classList;
  if (sideNarrow.matches) return sideFit(!c.contains('side-over'));
  localStorage.sideFold = c.contains('side-mini') ? '' : '1';
  sideFit();
}
sideNarrow.addEventListener('change', () => sideFit());
document.addEventListener('pointerdown', e => { if (document.documentElement.classList.contains('side-over') && !e.target.closest('.side,#railPop,#sesPop')) sideFit(); });
// 项目会话的抽屉撤掉了（搬到「项目」页）：改完刷新正在看的项目页 / 会话页
function agRender() {
  if (view === 'as') asLoad();
  if (view === 'pj' || view === 'wk') { pjAi = null; loadPj().then(() => cpOn() && cpLoad()); if (view === 'wk') loadWk(); }
}
// 自定义 AI：任何支持 ACP 的命令
function agCustomForm() {
  const f = $('agCustom');
  f.hidden = false;
  put(f, `<label>${L(['名字', 'Name'])} <input id="agcName" maxlength="40" placeholder="${L(['如 Gemini', 'e.g. Gemini'])}"></label>
    <label>${L(['命令', 'Command'])} <input id="agcCmd" class="mono" placeholder="gemini" translate="no"></label>
    <label>${L(['参数', 'Arguments'])} <input id="agcArgs" class="mono" placeholder="--experimental-acp" translate="no"></label>
    <span class="sub">${L(['要支持 ACP（Agent Client Protocol）的命令；参数用空格分开', 'The command must speak ACP (Agent Client Protocol); separate arguments with spaces'])}</span>
    <span class="sub danger-t" id="agcErr"></span>
    <div style="display:flex;gap:var(--sp-2)"><button class="mini pri" onclick="agAddCustom(this)">${L(['添加', 'Add'])}</button><button class="mini" onclick="$('agCustom').hidden=true">${L(['取消', 'Cancel'])}</button></div>`);
}
async function agAddCustom(btn) {
  btn.disabled = true;
  const r = await postJ('/api/agent/custom', { name: $('agcName').value, command: $('agcCmd').value, args: $('agcArgs').value }).catch(e => { put($('agcErr'), esc(e.message)); return null; });
  btn.disabled = false;
  if (r) { agRender(await agLoad()); if (cpOn()) cpLoad(true); }
}
async function agDelCustom(id, name, el) {
  if (await askPop(el, { title: L([`删除 ${name}？`, `Delete ${name}?`]), msg: L(['登记的项目里不再能选它；已有的会话记录留着', 'Projects can no longer use it; existing session history is kept']), input: false, danger: true, ok: L(['删除', 'Delete']) }) === null) return;
  await postJ('/api/agent/custom/remove', { id }).catch(e => toast(e.message));
  agRender(await agLoad()); if (cpOn()) cpLoad(true);
}
async function asMode(id, mode) {
  document.querySelectorAll('#asMain details.more[open]').forEach(d => d.open = false);
  const r = await postJ('/api/agent/projects/update', { id, mode }).catch(e => ({ error: e.message }));
  if (r.error) return toast('✗ ' + r.error);
  asLoad();
}
async function agRenameSession(session, title, el) {
  const v = await askPop(el, { title: L(['改名', 'Rename']), value: title, ok: L(['保存', 'Save']) });
  if (v === null || !v.trim()) return;
  await postJ('/api/agent/rename', { session, title: v }).catch(e => toast(e.message));
  agRender(await agLoad());
}
async function agDelSession(session, el) {
  if (await askPop(el, { title: L(['删除该会话？', 'Delete this session?']), msg: L(['对话记录一并删除，Claude Code / Codex 自身的记录不受影响', 'Its history here is deleted; Claude Code / Codex keep their own records']), input: false, danger: true, ok: L(['删除', 'Delete']) }) === null) return;
  await postJ('/api/agent/remove', { session }).catch(e => toast(e.message));
  if (view === 'as' && ses.sid === session) asOpen(ses.pid, null);   // 删的是正开着的：回到这个项目的新会话，不留在「无法访问」
  agRender(await agLoad());
}
async function agStop(session) {
  await postJ('/api/agent/stop', { session }).catch(e => toast(e.message));
  agRender(await agLoad());
}
async function agHandoff(session) {
  const r = await postJ('/api/agent/handoff', { session }).catch(e => { toast(e.message); return null; });
  if (!r) return;
  const mac = /Mac/.test(navigator.platform);
  // 电脑已在新终端窗口里接着跑；命令同时复制好
  const term = mac ? '终端' : ' PowerShell ';
  await navigator.clipboard.writeText(r.cmd).catch(() => {});
  toast(r.opened
    ? L([`已在${term}里继续，命令也已复制`, `Continued in ${mac ? 'Terminal' : 'PowerShell'}; command copied too`])
    : L([`未能打开${term}，命令已复制，在 ${r.dir} 里粘贴运行`, `Couldn't open ${mac ? 'Terminal' : 'PowerShell'}; command copied — run it inside ${r.dir}`]));
  agRender(await agLoad());
}
async function agDecide(rid, choice, btn, text) {
  if (btn) btn.disabled = true;
  const ok = await postJ('/api/agent/decide', { rid, choice, text }).then(() => true, e => { toast(e.message); if (btn) btn.disabled = false; return false; });
  agRender(await agLoad());
  return ok;
}
async function agKeep(rid, el) {
  const v = await askPop(el, { title: L(['继续规划', 'Keep planning']), placeholder: L(['写意见', 'Your notes']), area: true, ok: L(['发送', 'Send']) });
  if (v !== null) agDecide(rid, 'keep', null, v);
}
// 问题卡：选项直接点（单选点了就走，多选勾完再发），也能自己写；多题一题一题来，答完一起交
const asQ = {}, asQRec = /\s*[（(](recommended|推荐)[)）]\s*$/i;
function asQHtml(a, foot) {
  const qs = a.body.questions || [], st = asQ[a.rid] ||= { i: 0, ans: [], pick: [] }, q = qs[st.i] || {}, rid = jsq(a.rid);
  const os = (q.options || []).map((o, k) => `<button type="button" class="as-q-o${st.pick.includes(k) ? ' act' : ''}"${q.multi ? ` aria-pressed="${st.pick.includes(k)}"` : ''}${st.busy ? ' disabled' : ''} onclick="asQPick(${rid},${k})"><i class="num">${k + 1}</i><b translate="no">${esc(String(o).replace(asQRec, ''))}${asQRec.test(o) ? `<span class="chip">${L(['推荐', 'Recommended'])}</span>` : ''}</b>${q.descs?.[k] ? `<small translate="no">${esc(q.descs[k])}</small>` : ''}</button>`).join('');
  const back = st.i ? `<button type="button" class="bt" onclick="asQBack(${rid})">${L(['上一题', 'Back'])}</button>` : '', next = input => `<button type="button" class="bt pri"${st.busy ? ' disabled' : ''} onclick="asQNext(${rid},${input})">${st.i < qs.length - 1 ? L(['下一题', 'Next']) : L(['发送', 'Send'])}</button>`;
  return `<p translate="no">${esc(q.q || a.body.sum || '')}${qs.length > 1 ? `<span class="num">${st.i + 1}/${qs.length}</span>` : ''}</p>${os ? `<div class="as-q-os">${os}</div>` : ''}`
    + (!foot ? `<footer>${back}<input placeholder="${L(['或者自己写', 'Or write your own'])}" aria-label="${L(['自己写', 'Your own answer'])}" onkeydown="if(event.key==='Enter'&&!event.isComposing)asQNext(${rid},this)">${next('this.previousElementSibling')}</footer>`
      : back || q.multi ? `<footer>${back}<span class="grow"></span>${q.multi ? next(`$('asTx')`) : ''}</footer>` : '');
}
function asQPick(rid, k) {
  const st = asQ[rid], q = agData.asks.find(x => x.rid === rid)?.body.questions[st.i];
  if (!q) return;
  if (!q.multi) return void asQPut(rid, [k], '');
  st.pick = st.pick.includes(k) ? st.pick.filter(x => x !== k) : [...st.pick, k].sort((a, b) => a - b);
  asRender();
}
async function asQNext(rid, input) {
  const st = asQ[rid], text = input.value.trim();
  if (!text && !st.pick.length) return input.focus();
  if (await asQPut(rid, st.pick, text) && input.id === 'asTx') { input.value = ''; chatInput('as', input); }
}
function asQBack(rid) { const st = asQ[rid]; st.i--; st.pick = st.ans[st.i]?.pick || []; asRender(); }
async function asQPut(rid, pick, text) {
  const st = asQ[rid], qs = agData.asks.find(x => x.rid === rid)?.body.questions || [], q = qs[st.i];
  if (!q || st.busy) return false;
  // text 是整句答案（选中的选项原文 + 自己写的），两家 AI 都按它收
  st.ans[st.i] = { pick, text: [...pick.map(k => q.options[k]), text].filter(Boolean).join(', ') };
  if (st.i < qs.length - 1) { st.i++; st.pick = st.ans[st.i]?.pick || []; asRender(); return true; }
  st.busy = 1; st.pick = pick; asRender();
  const r = await postJ('/api/agent/decide', { rid, choice: 'answer', answers: st.ans }).catch(e => ({ error: e.message }));
  if (r?.error) { st.busy = 0; toast('✗ ' + r.error); asRender(); return false; }
  delete asQ[rid];
  agRender(await agLoad());
  return true;
}
