// ── 左栏的会话清单：每一页都一样。等你的在最前，其余按项目；在跑的位置固定，不因为谁先更新就上下跳 ──
const SIDE_MAX = 4, SIDE_DAYS = 7;   // 每个项目最多几条、几天内的；更早的在搜索和项目页里
const sideHue = name => `<i class="pt" style="--h:${flHue(name)}"></i>`;
let sesAt = 0;
// 跟着 3 秒那一轮走，6 秒取一次；会话页、项目页自己在取的时候（agSet）不重复取
function sideTick() {
  if (document.hidden || fcMQ.matches || Date.now() - sesAt < 6000) return;
  sesAt = Date.now();
  const generation = teamPageGeneration, sample = smp;
  req('/api/agent').then(a => { if (generation === teamPageGeneration && sample === smp) agSet(a); }).catch(() => {});
}
function sideRender() {
  const now = Date.now() / 1000, here = view === 'as' && !ses.crew ? ses.sid : '', board = view === 'wk' && wkCur > 0 ? wkCur : view === 'as' && ses.crew ? ses.pid : 0;
  const waits = s => s.asks > 0 || s.st === 'waiting', runs = s => !waits(s) && s.st === 'running';
  const list = pjSesAllList().filter(s => waits(s) || runs(s) || s.id === here || (now - s.updated < SIDE_DAYS * 86400 && !(s.once && now - s.updated > 86400)));
  const at = s => runs(s) ? Infinity : s.updated;
  list.sort((a, b) => at(b) - at(a) || (a.id < b.id ? -1 : 1));
  const row = s => {
    const on = s.id === here, t = s.title || L(['新会话', 'New chat']), draft = !on && String(chatDraft(resumeKey('asDraft:' + s.id))).trim();
    return `<a class="ses${on ? ' act' : ''}${waits(s) ? ' wait' : runs(s) ? ' run' : ''}" role="button" tabindex="0" onclick="asOpen(${s._pid},${jsq(s.id)})" onkeydown="keyAct(event,this)" title="${esc(t)}"${on ? ' aria-current="page"' : ''}>${agMark(s.agent)}<span translate="no">${esc(t)}</span>${runs(s) ? `<small class="on"><i class="sq run"></i>${L(['在跑', 'Running'])}</small>` : draft ? `<small class="on">${L(['草稿', 'Draft'])}</small>` : `<small>${esc(fmtAgo(s.updated))}</small>`}</a>`;
  };
  const wait = list.filter(waits), rest = list.filter(s => !waits(s)), pids = [...new Set(rest.map(s => s._pid))];
  put($('sideSes'), (wait.length ? `<div class="ses-g wait"><i class="sq wait"></i>${L(['等你', 'Needs you'])}</div>${wait.map(row).join('')}` : '')
    + pids.map(p => {
      const all = rest.filter(s => s._pid === p), name = all[0]._pn;
      return `<div class="ses-g${board === p ? ' act' : ''}"><button type="button" onclick="wkGo(${p})"${board === p ? ' aria-current="page"' : ''}>${sideHue(name)}<span translate="no">${esc(name)}</span></button><button type="button" class="nds-icon" onclick="asOpen(${p},null)" title="${L(['新会话', 'New chat'])}" aria-label="${L(['新会话', 'New chat'])}">${ndsIcon('add')}</button></div>${all.filter((s, i) => i < SIDE_MAX || s.id === here).map(row).join('')}`;
    }).join(''));
  // 会话、看板在清单里已经标出来了，上面的「项目」就不再亮
  if (view === 'as' || view === 'wk') { const on = !$('sideSes').querySelector('.act'); $('navPj').classList.toggle('act', on); on ? $('navPj').setAttribute('aria-current', 'page') : $('navPj').removeAttribute('aria-current'); }
}
// 新会话：在哪个项目里就开在哪个项目，别的页开在最近用的那个；一个项目都没接就去问 Bot
function sideNew() {
  const p = view === 'as' && ses.pid > 0 ? ses.pid : view === 'wk' && wkCur > 0 ? wkCur : pjSesAllList().sort((a, b) => b.updated - a.updated)[0]?._pid;
  p > 0 ? asOpen(p, null) : tab('bot');
}
// 收起左栏：自己收的记在本机；窗口窄自动收，这时展开是盖在内容上，点别处收回
const sideNarrow = matchMedia('(max-width:1039px)');
function sideFit(over = false) {
  const c = document.documentElement.classList;
  c.toggle('side-over', over);
  c.toggle('side-mini', !over && (sideNarrow.matches || localStorage.sideFold === '1'));
  ndsLabel($('railFold'), c.contains('side-mini') ? W('展开左栏', 'Expand sidebar') : W('收起左栏', 'Collapse sidebar'));
}
function railFold() {
  const c = document.documentElement.classList;
  if (sideNarrow.matches) return sideFit(!c.contains('side-over'));
  localStorage.sideFold = c.contains('side-mini') ? '' : '1';
  sideFit();
}
sideNarrow.addEventListener('change', () => sideFit());
document.addEventListener('pointerdown', e => { if (document.documentElement.classList.contains('side-over') && !e.target.closest('.side,#railPop')) sideFit(); });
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
