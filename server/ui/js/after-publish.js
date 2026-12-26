// ── 发布后（21d）：认出发布的是哪条采到的内容、每天的数和对标并排、满 3 天的复盘建议（每条依据带出处）──
const PC_M = [['views', ['播放', 'Views']], ['likes', ['点赞', 'Likes']], ['comments', ['评论', 'Comments']], ['shares', ['转发', 'Shares']], ['collects', ['收藏', 'Saves']], ['sales', ['成交', 'Sales']]];
const pcAfterCols = c => { const st = c.after.stats || [], b = c.after.bench?.data || {}; return pcM(c).filter(([k]) => st.some(s => s.data[k] != null) || b[k] != null); };
function pcAfterTable(c) {
  const a = c.after, st = a.stats || [], b = a.bench?.data || {}, cols = pcAfterCols(c), n = v => v == null ? '—' : indNum(v);
  return cols.length && st.length ? `<table class="pc-tb"><thead><tr><th>${L(['日期', 'Day'])}</th>${cols.map(([, l]) => `<th>${L(l)}</th>`).join('')}</tr></thead>
      <tbody>${st.map(s => `<tr><td>${esc(s.day)}</td>${cols.map(([k]) => `<td>${n(s.data[k])}</td>`).join('')}</tr>`).join('')}
      ${a.bench ? `<tr class="pc-bench"><td><a class="olink" onclick="pcRef(${jsq(a.bench.ref)})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['对标（现在）', 'Benchmark (now)'])}</a></td>${cols.map(([k]) => `<td>${n(b[k])}</td>`).join('')}</tr>` : ''}</tbody></table>` : '';
}
const PC_ACT = { '放大': 'Scale up', '换品': 'Change the product', '换脚本': 'Rewrite the script', '换脚本（只换开头）': 'Rewrite the opening' };
function pcAfterRv(c) {
  const r = c.after.review || {};
  return r.ready ? `<div class="pc-rv"><b>${L(['复盘建议', 'Review'])} · ${esc(L([r.action, PC_ACT[r.action] || r.action]))}</b><span>${esc(r.say)}</span>
      <ul>${(r.basis || []).map(x => `<li>${x.ref ? `<a class="olink" onclick="pcRef(${jsq(x.ref)})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(x.text)}</a>` : esc(x.text)}</li>`).join('')}</ul>
      <small class="sub">${L(['基于规则', 'Rule-based'])}</small></div>` : r.why ? `<small class="sub">${esc(r.why)}</small>` : '';
}
// 视频作品的「发布后」折叠（成品阅读态用 pcAfterView）
function pcAfter(c) {
  const t = c.after.track || {};
  const who = t.how === 'candidate' ? pcCand(t) : t.ref ? `<a class="olink" onclick="pcRef(${jsq(t.ref)})" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(t.title || t.ref)}</a><small>${L({ url: ['按地址关联', 'linked by URL'], title: ['按标题与时间关联', 'linked by title and time'], human: ['手动关联', 'linked manually'] }[t.how] || ['', ''])}</small>`
    : `<span class="sub">${t.how === 'none' ? L(['已解绑，不再自动识别', 'Unlinked by you']) : L(['未关联：填写发布地址，或在平台上打开一次', 'Not linked: add the post URL, or open it once on the platform'])}</span>`;
  return `<details class="pc-after" open><summary>${L(['发布后', 'After publishing'])}</summary>
    <div class="pc-wk-hd"><span>${t.how === 'candidate' ? '' : L(['发布的是：', 'Published as: '])}${who}</span><button class="mini" onclick="pcBind(this)">${L(['手动指定', 'Set manually'])}</button>${t.ref ? `<button class="mini ghost" onclick="pcBind(this, true)">${L(['解绑', 'Unlink'])}</button>` : ''}</div>
    ${pcAfterTable(c)}${pcAfterRv(c)}</details>`;
}
// 只按标题和时间对上的：只是候选，确认前不记效果（NDS 28 approve）
const pcCand = t => `<span class="sub">${L(['疑似是', 'Possibly'])} <a class="olink" onclick="pcRef(${jsq(t.ref)})" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(t.title || t.ref)}</a></span> <button class="mini" onclick="pcWorkCall('/api/review/bind',{ref:${jsq(t.ref)}})">${L(['确认关联', 'Confirm link'])}</button> <button class="mini ghost" onclick="pcWorkCall('/api/review/bind',{ref:''})">${L(['不是此条', 'Not this one'])}</button>`;
async function pcBind(btn, off) {
  const ref = off ? '' : (await askPop(btn, { title: L(['关联哪条内容', 'Link which item']), msg: L(['粘贴详情页 # 编号复制的引用', 'Paste the reference copied from the # badge on the detail page']), placeholder: 'nuttle:douyin/video/…', ok: L(['指定', 'Set']) }))?.trim();
  if (ref == null || (!off && !ref)) return;
  pcWorkCall('/api/review/bind', { ref });
}
// 分镜页「做同款」：以这条对标的镜头表为初稿新建作品，去成品页接着做
async function sbWork(btn) {
  const target=sb,generation=teamPageGeneration;
  const live=()=>sb===target&&teamPageGeneration===generation&&view==='sb'&&btn.isConnected;
  if(!live()||btn.disabled)return;
  btn.disabled=true;
  try {
    const r=await postJ('/api/works/from_bench',target.ref);
    if(live()){pc.mode='view';pc.sec=null;pc.want=r.id;tab('pc');}
  }catch(err){if(live()){btn.disabled=false;toast(err.message);}}
}
// 预览用公众号导出的同一套转换（后端）；同一刻连着叫几次只取一次
let pcPvT = 0, pcSaveT = 0;
function pcPreview(restore=0) {
  if (pc.mode !== 'view' || !$('pcPv') || !pc.cur) return;
  clearTimeout(pcPvT);
  const seq = ++pcPreviewRequest, c = pc.cur, version = pc.ver, pv = $('pcPv'), generation = teamPageGeneration;
  const stale = () => seq !== pcPreviewRequest || c.id !== pc.cur?.id || version !== pc.ver || pv !== $('pcPv') || generation !== teamPageGeneration;
  pcPvT = setTimeout(async () => {
    if (stale() || !await pcFlush() || stale()) return;
    const r = await req(`/api/pieces/export?id=${pc.cur.id}&fmt=wechat&pv=1${pc.ver ? '&version=' + pc.ver : ''}`).catch(() => null);
    if (stale()) return;
    if (!r) {
      pv.textContent = L(['预览读取失败，可重试','Preview failed. Try again.']);
      const retry = document.createElement('button');
      retry.className = 'mini'; retry.textContent = L(['重试','Retry']); retry.onclick = pcPreview;
      pv.append(retry); return;
    }
    pv.innerHTML = r.text;   // 后端已转义正文，只生成固定几种标签
    const f = $('pcPv')?.firstElementChild;   // 正文第一行就是标题时阅读里不再重复（页头已有；复制、导出不受影响）
    if (f && f.textContent.trim() === (pc.cur?.title || '').trim()) f.remove();
    if (pv.querySelector('svg.nt-chart')) {
      const markdown = version ? (await req('/api/pieces/export?id=' + c.id + '&fmt=md&version=' + version).catch(() => null))?.text : pc.cur.body;
      if (stale()) return;
      pcChartSources(pv,pc.cur,version,markdown || '');
    }
    longBlocks(pv); if (restore > 0) pv.classList.add('tx-full');
    const ims = [...($('pcPv')?.querySelectorAll('figure img') || [])];   // 正文插图点开看原图（信息图缩在正文宽度里看不清字）
    ims.forEach((im, i) => { im.style.cursor = 'zoom-in'; im.onclick = () => picOpen(ims.map(x => x.src), i, ims.map(x => x.alt)); });
    if ($('pcPics')) { $('pcPics').innerHTML = ims.map((im, i) => `<button type="button" class="media-thumb" title="${esc(im.alt)}" onclick="$('pcPv').querySelectorAll('figure img')[${i}].click()"><img src="${esc(im.getAttribute('src'))}" loading="lazy" alt=""></button>`).join(''); pcPart('pcPicsF', ims.length); }
    const hs = [...($('pcPv')?.querySelectorAll('h2,h3,h4') || [])];   // 右栏目录跟着正文标题走
    if (pc.findQ) pcFind(0);   // 正文重画后重新标出本文搜索
    if ($('pcToc')) { $('pcToc').innerHTML = hs.map((h, i) => `<a class="pc-toc-${h.tagName.toLowerCase()}" onclick="pcTocGo(${i})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(h.textContent)}</a>`).join(''); pcPart('pcTocF', hs.length > 1 ? hs.length : 0); }
    const pane = pv.closest('.pc-rd');
    if(pane&&Number.isFinite(restore)&&restore>0)pane.scrollTop=restore;
    if (pane && hs.length) {
      const links = $('pcToc')?.querySelectorAll('a');
      pane.onscroll = () => {
        const top = pane.getBoundingClientRect().top + 48;
        const active = Math.max(0,hs.findLastIndex(h => h.getBoundingClientRect().top <= top));
        links?.forEach((link,i) => link.toggleAttribute('aria-current',i === active));
      };
      pane.onscroll();
    }
    pcTbWire();
  });
}
// 阅读页里直接改表格（只在看最新版时）：后端给每行带了正文里的行号（data-l），改的是 Markdown 那一行，存下就是新的一版。
// 单元格的切法和后端一样（去掉两头的竖线再按竖线切）；格子里的竖线换成全角、换行换成 <br>
const pcTbCells = l => l.trim().replace(/^\|+|\|+$/g, '').split('|').map(c => c.trim());
const pcTbLine = cs => '| ' + cs.join(' | ') + ' |';
function pcTbWire() {
  const pv = $('pcPv');
  if (!pv || pc.ver || !pc.cur) return;
  pv.querySelectorAll('section[data-tb]').forEach(s => s.insertAdjacentHTML('afterend', `<div class="pc-tb-acts"><button type="button" class="mini" onclick="pcTbAdd(this,'row')">${L(['＋ 行', '+ Row'])}</button><button type="button" class="mini" onclick="pcTbAdd(this,'col')">${L(['＋ 列', '+ Column'])}</button></div>`));
  pv.ondblclick = e => { const td = e.target.closest('td,th'); if (td?.parentNode.dataset.l && !td.isContentEditable) pcTbEdit(td); };
  if (pc.tbFocus != null) { const td = pv.querySelector(`tr[data-l="${pc.tbFocus}"]`)?.cells[0]; pc.tbFocus = null; if (td) pcTbEdit(td); }
}
function pcTbEdit(td) {
  const tr = td.parentNode, ln = +tr.dataset.l, j = td.cellIndex, raw = pcTbCells((pc.cur.body || '').split('\n')[ln] || '')[j] ?? '', old = td.innerHTML;
  td.contentEditable = 'plaintext-only'; td.textContent = raw; td.classList.add('pc-tb-ed'); td.focus();
  getSelection().selectAllChildren(td);
  let done = false;
  const end = save => {
    if (done) return;
    done = true;
    const v = td.textContent.replace(/\r?\n/g, '<br>').replace(/\|/g, '｜').trim();
    td.contentEditable = 'false'; td.classList.remove('pc-tb-ed'); td.onblur = td.onkeydown = null;
    if (!save || v === raw) { td.innerHTML = old; return; }
    td.textContent = v;
    const lines = (pc.cur.body || '').split('\n'), cs = pcTbCells(lines[ln] || '');   // 现取：上一格刚改完的也在里面
    if (cs.length !== tr.cells.length) return pcPreview();   // 正文在别处变了，对不上：不写，重画
    cs[j] = v; lines[ln] = pcTbLine(cs);
    pcTbSave(lines);
  };
  td.onblur = () => end(true);
  td.onkeydown = e => {
    if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); end(false); }
    else if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) { e.preventDefault(); end(true); }
    else if (e.key === 'Tab') {   // 连着填：Tab 到下一格，行末换到下一行
      const all = [...td.closest('table').querySelectorAll('tr[data-l]>*')], nx = all[all.indexOf(td) + (e.shiftKey ? -1 : 1)];
      e.preventDefault(); end(true);
      if (nx) pcTbEdit(nx);
    }
  };
}
function pcTbAdd(btn, what) {
  const trs = [...btn.parentNode.previousElementSibling.querySelectorAll('tr[data-l]')], lines = (pc.cur.body || '').split('\n');
  const a = +trs[0].dataset.l, b = +trs[trs.length - 1].dataset.l;
  if (what === 'row') { lines.splice(b + 1, 0, pcTbLine(Array(pcTbCells(lines[a]).length).fill(''))); pc.tbFocus = b + 1; }
  else for (let i = a; i <= b; i++) {
    if (!lines[i].trim().startsWith('|')) continue;
    const cs = pcTbCells(lines[i]);
    lines[i] = pcTbLine([...cs, cs.every(c => /^:?-+:?$/.test(c)) ? '---' : i === a ? L(['新列', 'New']) : '']);
  }
  pcTbSave(lines);
}
// 先把手头这份正文换成新的（连着改下一格时读到的就是最新的），再存；没有格子还在改才重画
async function pcTbSave(lines) {
  pc.cur.body = lines.join('\n');
  await pcSave({ body: pc.cur.body }, true);
  if ($('pcPv') && !$('pcPv').querySelector('.pc-tb-ed')) pcPreview();
}
function pcAutosave() { clearTimeout(pcSaveT); pcSaveT = setTimeout(() => pc.dirty && pcSave({ body: $('pcBody').value }, true), 1500); }
// 保存排队发（旧请求晚回不会盖掉新的）；返回是否存上。正文：存上且框里还是发出去那版才算干净，
// 失败不清 dirty、不动框里的字，就地显示「保存失败，修改已保留 · 重试」（Codex 复验 R74-01：原来发请求前就清 dirty，失败后切预览字就没了）
let pcSaveQ = Promise.resolve();
function pcSave(b, quiet) { const run = () => pcSave0(b, quiet); return (pcSaveQ = pcSaveQ.then(run, run)); }
async function pcSave0(b, quiet) {
  if (!pc.cur) return false;
  const r = await postJ('/api/pieces', { id: pc.cur.id, ...b }).catch(e => ({ error: e.message || String(e) }));
  if (!r || r.error) {
    // 类型 / 状态存不上：控件退回已存的值（put 见 HTML 没变会跳过，下拉还停在新选的值上，所以清掉缓存强制重画）
    if (!('body' in b) && !('title' in b)) { toast('✗ ' + (r?.error || '')); if ($('pcView')) $('pcView')._h = null; pcRender(); return false; }
    Object.keys(b).forEach(k => pc.fail.add(k)); pcSavedMark();
    toast(L([`保存失败：${r?.error || ''}`, `Save failed: ${r?.error || ''}`]), { label: L(['重试', 'Retry']), run: () => pcFlush() });
    return false;
  }
  const keepBody = $('pcBody')?.value;
  if ('body' in b && (keepBody == null || keepBody === b.body)) pc.dirty = false;
  if ('title' in b && (pcTitleEl() == null || pcTitleV() === b.title)) pc.dirtyT = false;   // 标题与正文各算各的：正文存上不代表标题存上（R74-03）
  Object.keys(b).forEach(k => pc.fail.delete(k));
  pc.cur = r;
  if (quiet) { pcSavedMark(); const it = pc.items.find(x => x.id === r.id); if (it) Object.assign(it, { title: r.title, updated: r.updated }); return true; }
  await pcLoad(r.id);
  if (keepBody != null && $('pcBody') && pc.dirty) $('pcBody').value = keepBody;
  return true;
}
// 用正文之前 / 切走之前先存：存不上就留在原处；leave = 切预览、换一篇这类离开，可以明确放弃修改再走
async function pcFlush(leave) {
  clearTimeout(pcSaveT);
  const left = () => pc.dirty && $('pcBody') || pc.dirtyT && pcTitleEl();
  for (let n = 0; n < 3 && left(); n++) {   // 标题、正文都要存上；存的时候又打了字：再存一次
    let ok = true;
    if (pc.dirtyT && pcTitleEl()) ok = await pcSave({ title: pcTitleV() }, true) && ok;
    if (pc.dirty && $('pcBody')) ok = await pcSave({ body: $('pcBody').value }, true) && ok;
    if (!ok) break;
  }
  if (!left()) return true;
  if (!leave || await ask({ title: L(['修改尚未保存', 'Edits not saved']), msg: L(['保存失败。放弃修改？不放弃则留在编辑中，可以重试。', 'Saving failed. Discard these edits? Otherwise stay and retry.']), input: false, danger: true, ok: L(['放弃修改', 'Discard edits']) }) === null) { $('pcBody')?.focus(); return false; }
  pc.dirty = pc.dirtyT = false; pc.fail.clear();
  return true;
}
// 保存状态：哪个字段还没存上就一直显示「保存失败 · 重试」（正文存上不能把标题的失败抹掉）；都存上才写「已保存」
function pcSavedMark() {
  const e = $('pcSaved');
  if (!e) return;
  if (pc.fail.size && (pc.dirty || pc.dirtyT)) put(e, `<span class="warn">${L(['保存失败，修改已保留', 'Save failed — your edits are kept'])}</span> · <a class="olink" onclick="pcFlush()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a>`);
  else put(e, pc.dirty || pc.dirtyT ? '' : esc(L(['已保存', 'Saved'])));
}
// 成品：一排筛选 + 一墙封面。按标题和编号找在 Ctrl K；多选收在 ⋯ 里
const pcG = { kind: '', st: '', pj: '', pick: false, sel: new Set() };
const pcPjName = id => (pj?.projects || fuData?.projects || []).find(p => p.id === id)?.name || '';
// 一份成品一张卡：封面（图 → 视频取一帧 → 正文第一页），一行类型 · 时间、待发在右边，标题最多两行。此刻与成品页同一块
const lkSheet = s => `<span class="lk-sheet"><span translate="no">${esc(s)}</span></span>`;
const lkTile = (go, t, face, sub, o = '') => `<button type="button" class="lk-oc" ${o} onclick="${go}" title="${esc(t)}"><span class="lk-cv">${face}</span><b translate="no">${esc(t)}</b><small>${sub}</small></button>`;
const pcText = x => { const s = tkPlain(x.excerpt); return x.title && s.startsWith(x.title) ? s.slice(x.title.length).replace(/^[\s·：:—-]+/, '') : s; };
const pcReady = x => x.status === 'ready' && !PC_DOC.has(x.kind);
function pcTile(x, go, o = '') {
  const m = Array.isArray(x.media) ? x.media : [], i = m.find(i => i.role === 'cover' && i.file) || m.find(i => i.role === 'image' && i.file), t = x.title || W('未命名', 'Untitled');
  const v = m.find(i => i.role === 'video' && i.file), src = f => `/api/pieces/media?id=${x.id}&amp;file=${esc(encodeURIComponent(f.file))}`;
  // 视频没传封面：取第 1 秒那一帧，滚到眼前才读
  const face = (i ? `<img loading="lazy" alt="" src="${src(i)}">` : v ? `<video loading="lazy" preload="metadata" muted playsinline tabindex="-1" src="${src(v)}#t=1"></video>` : lkSheet(pcText(x) || t)) + (v ? `<i class="lk-play">${ndsIcon('tri')}</i>` : '');
  return lkTile(go, t, face, `${ndsIcon(PC_ICON[x.kind] || 'doc')}${L(PC_KIND[x.kind] || PC_KIND.other)}<span>${fmtAgo(x.updated)}</span>${pcReady(x) ? `<em><i class="sq wait"></i>${L(PC_ST.ready)}</em>` : ''}`, o);
}
function pcFilterStatus(value){
  Object.assign(pcG,{kind:'',st:value,pj:''});
  pcRender();
}
function pcPick(on) { pcG.pick = on; pcG.sel.clear(); pcRender(); }
function pcToggleOne(id) {
  pcG.sel.has(id) ? pcG.sel.delete(id) : pcG.sel.add(id);
  pcRender(); $('piece-' + id)?.focus({ preventScroll: true });
}
async function pcBack() {
  pcWebClose();
  if (!await pcFlush(true)) return;
  pcReturning = pcOrigin; pcOrigin = null;
  pc.solo = false; pc.cur = null;
  ++pcPreviewRequest;
  await pcLoad();
  if (pcReturning && !pc.cur && view === 'pc') pcRender();
}
function pcGSet(o) { Object.assign(pcG, o); pcRender(); $('pcGBody').scrollTop = 0; }
// 筛选里单列最多的四类，其余的归「其他」；待发只算能发的（报告、评估、案例不发）
const pcKinds = () => { const n = {}; for (const x of pc.items) if (PC_KIND[x.kind] && x.kind !== 'other') n[x.kind] = (n[x.kind] || 0) + 1; return Object.keys(n).sort((a, b) => n[b] - n[a]).slice(0, 4); };
function pcGList() {
  const top = pcKinds();
  return pc.items.filter(x => (!pcG.kind || (pcG.kind === 'other' ? !top.includes(x.kind) : x.kind === pcG.kind)) && (!pcG.st || (!PC_DOC.has(x.kind) && (x.status || 'draft') === pcG.st)) && (!pcG.pj || String(x.project_id ?? '') === pcG.pj))
    .sort((a, b) => b.id - a.id);
}
