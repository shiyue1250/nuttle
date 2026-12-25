// 项目个人笔记（CLARITY-R2，接口）：看板页头「笔记」→ 右侧抽屉，同一栏写 / 读 / 改 / 删；只给自己看。
// 没记下的草稿按项目留在内存里（关抽屉、换项目都还在）；改 / 删带上读到时的 updated，别处改过就 409、重读，不覆盖
const nt = { pid: null, list: null, err: '', edit: null, eb: null, draft: {}, busy: {}, gen: 0 };
// 响应回来时抽屉还开着、看的还是同一个项目，才刷新 / 聚焦 / 报错（R2-REV-01）
const ntHere = pid => nt.pid === pid && $('drNote').open;
async function ntOpen(pid) {
  if (nt.pid !== pid) { nt.edit = null; nt.eb = null; }
  nt.pid = pid;
  drOpen('drNote');
  await ntLoad();
  $('ntIn')?.focus();
}
async function ntLoad() {
  nt.list = null; nt.err = ''; ntRender();
  const pid = nt.pid, g = ++nt.gen, r = await fetch('/api/work/notes?project=' + pid).then(x => x.json()).catch(e => ({ error: e.message || String(e) }));
  if (pid !== nt.pid || g !== nt.gen) return;   // 只认最后一次读取
  if (r.error) nt.err = r.error; else nt.list = r.notes || [];
  ntRender();
}
function ntRender() {
  const d = nt.draft[nt.pid] || '', busy = !!nt.busy[nt.pid];
  // 重画时守住正在打的字：焦点和光标位置照原样放回（列表刷新不打断输入）
  const a = document.activeElement, fid = $('ntBody').contains(a) && ['ntIn', 'ntE'].includes(a.id) ? a.id : '', sel = fid && [a.selectionStart, a.selectionEnd];
  const item = n => nt.edit === n.id
    ? `<div class="nt-it"><textarea id="ntE" rows="4" aria-label="${L(['编辑笔记', 'Edit note'])}" oninput="nt.eb=this.value">${esc(nt.eb ?? n.body)}</textarea><div class="nt-act"><span class="nt-err" id="ntEErr"></span><button class="mini" onclick="nt.edit=null;nt.eb=null;ntRender()">${L(['取消', 'Cancel'])}</button><button class="mini pri" onclick="ntSave(${n.id},this)">${L(['保存', 'Save'])}</button></div></div>`
    : `<div class="nt-it"><div class="nt-b" translate="no">${esc(n.body)}</div><div class="nt-m"><span>${fuRel(n.updated, true)}</span><a class="f-go" role="button" tabindex="0" onclick="nt.edit=${n.id};nt.eb=null;ntRender();$('ntE')?.focus()" onkeydown="keyAct(event,this)">${L(['编辑', 'Edit'])}</a><a class="f-go" role="button" tabindex="0" onclick="ntDel(${n.id})" onkeydown="keyAct(event,this)">${L(['删除', 'Delete'])}</a></div></div>`;
  put($('ntBody'), `<p class="sub nt-p">${L(['仅自己可见', 'Only visible to you'])}</p>`
    + `<textarea id="ntIn" rows="5" data-nodirty placeholder="${L(['记下想法、沟通备忘或背景信息…', 'Ideas, call notes, background…'])}" aria-label="${L(['新笔记', 'New note'])}" oninput="nt.draft[nt.pid]=this.value;$('ntAdd').disabled=!this.value.trim()||!!nt.busy[nt.pid]">${esc(d)}</textarea>`
    + `<div class="nt-act"><span class="nt-err" id="ntErr"></span><button class="mini pri" id="ntAdd" onclick="ntAdd(this)"${d.trim() && !busy ? '' : ' disabled'}>${L(['记下', 'Save'])}</button></div>`
    + (nt.err ? `<div class="side-alert">${L(['笔记读取失败：', 'Could not load notes: '])}${esc(nt.err)} <a class="olink" onclick="ntLoad()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a></div>`
      : nt.list ? nt.list.map(item).join('') : `<p class="sub">${L(['正在读取…', 'Loading…'])}</p>`));
  const e = fid && $(fid); if (e) { e.focus(); e.setSelectionRange(...sel); }
}
async function ntAdd(btn) {
  // 提交那一刻的项目和草稿原文定下来；等待中继续打字、换项目、关抽屉都不受回来的响应影响（R2-REV-01）
  const pid = nt.pid, raw = $('ntIn').value, body = raw.trim();
  if (!body || nt.busy[pid]) return;
  nt.busy[pid] = true; btn.disabled = true;
  const r = await post('/api/work/notes', { project: pid, body });
  delete nt.busy[pid];
  if (r.error) { if (ntHere(pid)) { $('ntAdd').disabled = !(nt.draft[pid] || '').trim(); $('ntErr').textContent = r.error; } else toast('✗ ' + r.error); return; }   // 失败内容不清，原因写在下面
  if ((nt.draft[pid] ?? raw) === raw) nt.draft[pid] = '';   // 只清没再改过的那份草稿
  if (!ntHere(pid)) return;
  const typing = document.activeElement?.id === 'ntIn';
  await ntLoad();
  if (!typing && ntHere(pid)) $('ntIn')?.focus();
}
const ntAt = id => (nt.list || []).find(n => n.id === id)?.updated;
async function ntSave(id, btn) {
  const body = $('ntE').value.trim();
  if (!body) return ($('ntEErr').textContent = L(['笔记不能是空的', 'Note can’t be empty']));
  const pid = nt.pid;
  btn.disabled = true;
  const r = await post('/api/work/notes', { id, body, at: ntAt(id) });
  const here = ntHere(pid) && nt.edit === id;
  if (r.error && !/别处修改|别处改过/.test(r.raw)) { if (here) { btn.disabled = false; $('ntEErr').textContent = r.error; } else toast('✗ ' + r.error); return; }
  if (r.error) toast(L(['该笔记在别处修改过，已刷新', 'This note changed elsewhere; reloaded']));
  if (nt.pid === pid && nt.edit === id) { nt.edit = null; nt.eb = null; }
  if (ntHere(pid)) await ntLoad();
}
async function ntDel(id) {
  const pid = nt.pid, r = await post('/api/work/notes', { id, delete: true, at: ntAt(id) });
  if (r.error) { toast('✗ ' + r.error); return ntHere(pid) && ntLoad(); }
  if (ntHere(pid)) await ntLoad();
  toast(L(['已删除笔记', 'Note deleted']), { label: L(['撤销', 'Undo']), run: async () => { const x = await post('/api/work/notes', { id, restore: true }); if (x.error) toast('✗ ' + x.error); if (ntHere(pid)) ntLoad(); } });
}
