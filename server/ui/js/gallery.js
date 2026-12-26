function pcGallery(el) {
  if (!pj && !pcG.pjAsk) { pcG.pjAsk = 1; req('/api/projects').then(x => { pj = x; pcRender(); }).catch(() => { }); }
  const all = pcGList(), top = pcKinds(), ids = new Set(pc.items.map(x => x.id)), at = pcReturning ? 0 : $('pcGBody')?.scrollTop || 0;
  for (const id of [...pcG.sel]) if (!ids.has(id)) pcG.sel.delete(id);
  const n = pcG.sel.size, it = (go, t) => `<button type="button" class="ghost" onclick="${go}">${t}</button>`, act = (go, t, c = '') => `<button type="button" class="${c}" ${n ? '' : 'disabled'} onclick="${go}">${t}</button>`;
  const chip = (o, t) => `<button type="button" aria-pressed="${pcG.kind === (o.kind || '') && pcG.st === (o.st || '')}" onclick="pcGSet({kind:'${o.kind || ''}',st:'${o.st || ''}'})">${t}</button>`;
  const pjs = [...new Set(pc.items.map(x => x.project_id).filter(id => pcPjName(id)))];
  put(el, `<div class="sub-hd" data-bar>${pcG.pick
    ? `<div class="sub-hd-l"><h2 class="sub-title">${W(`已选 ${n} 份`, `${n} selected`)}</h2></div><div class="sub-hd-r"><button type="button" onclick="pcGAll()">${W('全选', 'Select all')}</button>${act('pcGCopy(this)', L(['批量导出', 'Export']))}${act('pcGroupProject()', L(['归入项目', 'Add to project']))}${act('pcGDel(this)', L(['删除', 'Delete']), 'danger-t')}<button type="button" class="btn-ok" onclick="pcPick(false)">${W('完成', 'Done')}</button></div>`
    : `<div class="sub-hd-l">${pcTabs('pc')}</div><div class="sub-hd-r">${pcMore(pc.items.length ? it('pcPick(true)', W('多选', 'Select')) : '')}<button type="button" class="btn-ok" id="pcCreate" onclick="pcNew(this)">${W('新建', 'New')}</button></div>`}</div>
    <div class="lk-pg" id="pcGBody">${!pc.items.length
    ? dsNone('book', L(['暂无成品', 'No pieces yet']), smp ? '' : L(['在项目中写出的文章、简报和图片会显示在此', 'Articles, briefs and images from your projects appear here']), smp ? '' : `<button class="btn-ok" onclick="pcNew(this)">${L(['新建成品', 'Create a piece'])}</button><button class="ghost-pill" onclick="gpStart('g4')">${L(['体验示例', 'Try the sample'])}</button>`)
    : `<div class="lk-flt">${chip({}, W('全部', 'All'))}${pc.items.some(pcReady) ? chip({ st: 'ready' }, L(PC_ST.ready)) : ''}${top.map(k => chip({ kind: k }, L(PC_KIND[k]))).join('')}${pc.items.some(x => !top.includes(x.kind)) ? chip({ kind: 'other' }, L(PC_KIND.other)) : ''}${pjs.length ? `<nt-select id="pcFilter-pj" aria-label="${W('项目', 'Project')}" onchange="pcGSet({pj:this.value})"><option value="">${W('全部项目', 'All projects')}</option>${pjs.map(id => `<option value="${id}"${String(id) === pcG.pj ? ' selected' : ''}>${esc(pcPjName(id))}</option>`).join('')}</nt-select>` : ''}</div>
      ${all.length ? `<div class="lk-gal${pcG.pick ? ' pick' : ''}">${all.map(x => pcTile(x, pcG.pick ? `pcToggleOne(${x.id})` : `pcOpen(${x.id})`, `id="piece-${x.id}"${pcG.pick ? ` aria-pressed="${pcG.sel.has(x.id)}"` : ''}`)).join('')}</div>` : dsMiss(W('没有匹配的成品', 'No matching pieces'), "pcFilterStatus('')")}`}</div>`);
  if (at) $('pcGBody').scrollTop = at;
  pcRestoreRow();
}
function pcGAll() { const l = pcGList(), on = l.some(x => !pcG.sel.has(x.id)); for (const x of l) on ? pcG.sel.add(x.id) : pcG.sel.delete(x.id); pcRender(); }
// 批量：复制选中的几份的 Markdown（一份接一份）；删除要确认，历史版本一并删
async function pcGCopy(btn) {
  btn.setAttribute('aria-busy', 'true');
  const out = [];
  for (const id of pcG.sel) { const r = await req(`/api/pieces/export?id=${id}&fmt=md`).catch(() => null); if (r?.text) out.push(r.text); }
  btn.removeAttribute('aria-busy');
  if (!out.length) return toast(L(['复制失败', 'Copy failed']));
  // 导出前预览（NDS 21）：跨页和筛选外的也列出来，核对后再复制
  const text = out.join('\n\n---\n\n');
  if (await askPop(btn, { title: L([`批量导出 · ${out.length} 份`, `Export · ${out.length}`]), html: `<p class="sub">${W('含跨页及筛选范围外的选择，需核对后复制','Includes selections from other pages and filters. Check before copying.')}</p><div class="ask-pre" translate="no">${longText(esc(text))}</div>`, input: false, ok: L(['复制 Markdown', 'Copy Markdown']) }) === null) return;
  await navigator.clipboard.writeText(text);
  toast(out.length < pcG.sel.size ? L([`已复制 ${out.length} 份，${pcG.sel.size - out.length} 份失败`, `Copied ${out.length}, ${pcG.sel.size - out.length} failed`]) : L([`已复制 ${out.length} 份的 Markdown`, `Copied Markdown of ${out.length}`]));
}
// 删除（NDS 21）：列出全部所选；被交付引用的受保护，要先取消选择；删除先从列表拿掉，6 秒内可撤销，过了才真删
async function pcGDel(btn) {
  const picked = pc.items.filter(x => pcG.sel.has(x.id)), n = picked.length, blocked = picked.filter(x => x.protected);
  const lines = picked.map(x => `<li>#${x.id}　${esc(x.title || W('未命名', 'Untitled'))}${x.protected ? W(' · 受保护', ' · protected') : ''}</li>`).join('');
  if (blocked.length) return askPop(btn, { title: L([`${blocked.length} 份受保护`, `${blocked.length} protected`]), html: `<ul class="ask-list">${lines}</ul><p class="sub">${W('已被交付版本引用的成品受保护，取消选择这些成品后重试', 'Pieces referenced by a delivery are protected; deselect them and try again')}</p>`, input: false, ok: L(['知道了', 'OK']) });
  if (await askPop(btn, { title: L([`删除这 ${n} 份成品？`, `Delete these ${n} pieces?`]), html: `<ul class="ask-list">${lines}</ul><p class="sub">${W('历史版本一并删除。删除后可从提示中撤销。', 'Versions go too. You can undo from the notice.')}</p>`, input: false, danger: true, ok: L(['删除', 'Delete']) }) === null) return;
  const ids = picked.map(x => x.id), keep = pc.items;
  pc.items = pc.items.filter(x => !ids.includes(x.id)); pcG.sel.clear(); pcRender();
  let undone = false;
  const commit = setTimeout(async () => {
    if (undone) return;
    let bad = 0;
    for (const id of ids) await postJ('/api/pieces/delete', { id }).catch(() => bad++);
    if (bad) toast(L([`${bad} 份删除失败`, `${bad} could not be deleted`]));
    pcLoad();
  }, 6500);
  toast(L([`已删除 ${n} 份`, `Deleted ${n}`]), { label: L(['撤销', 'Undo']), run: () => { undone = true; clearTimeout(commit); pc.items = keep; pcRender(); } });
}
async function pcOpen(id) {
  if (!await pcFlush(true)) return;
  if(pubDesk)pubClose(false);
  pcRemember(id);
  pc.solo = true;
  if (id !== pc.cur?.id) { pc.mode = 'view'; pc.sec = null; }   // 换一篇先看；已发且有数据的先看「发布跟踪」
  await pcLoad(id);
}
// 从别的页打开一篇：tab 自己会 pcLoad()，带上要的那篇，不再另起一次读取（原来列表取两遍）
async function pcGo(id) {
  if (await pcFlush(true)) { pc.mode = 'view'; pc.sec = null; pc.want = id; }
  tab('pc');
}
// 从别处「在成品里编辑」：直接进编辑态
async function pcEdit(id) {
  if (!await pcFlush(true)) return tab('pc');   // 另一篇还有没存上的，先回去处理
  pc.mode = 'edit'; pc.sec = null; pc.want = id; tab('pc');   // tab 自己会 pcLoad()，带上要的那篇，不再另起一次读取（两次读取先后不定）
}
// 编辑与预览一次只显示一个；切走前先存
async function pcMode(m) {
  if (!await pcFlush(true)) return;
  if (m === 'edit' && pc.ver && pc.cur) {
    const r = await req(`/api/pieces/export?id=${pc.cur.id}&fmt=md&version=${pc.ver}`).catch(e => void toast(e.message));
    if (!r) return;   // 没读到旧版本就不进编辑，免得改到的是最新版
    pc.cur.body = r.text; toast(L([`在 v${pc.ver} 上编辑，保存后成为最新版本`, `Editing v${pc.ver}; saving makes it the latest`]));
  }
  pc.mode = m; pc.ver = null;
  pcRender();
}
async function pcNew(btn) {
  const t = await askPop(btn, { title: L(['标题', 'Title']), ok: L(['新建', 'Create']) });
  if (t == null) return;
  const r = await postJ('/api/pieces', { title: t.trim() || L(['未命名', 'Untitled']), kind: 'article' }).catch(e => { toast(e.message); return null; });
  if (r) { pc.solo = true; pc.mode = 'edit'; await pcLoad(r.id); }
}
async function pcStatus(sel) {
  const b = { status: sel.value };
  if (sel.value === 'published') {
    const u = await askPop(sel, { title: L(['发布链接（选填）', 'Post link (optional)']), placeholder: 'https://', ok: L(['保存', 'Save']) });
    if (u == null) { sel.value = pc.cur.status; return; }
    if (u.trim()) b.url = u.trim();
  }
  pcSave(b);
}
// 分享链接：本机加密后上传，钥匙只在链接 # 后面；要登录（401 由 req 接住弹登录）
const pcShOf = id => pc.shares.find(x => x.piece === id);
function pcShLine(c) {
  const sh = pcShOf(c.id);
  if (!sh) return '';
  if (sh.expired) return `<span>${L(['分享已过期', 'Share expired'])} · <a class="olink" onclick="pcShareGo(${sh.ttl || 30})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['重新分享', 'Share again'])}</a></span>`;
  const until = sh.expires ? L([`${fmtDate(new Date(sh.expires * 1000)).slice(0, 10)} 到期`, `expires ${fmtDate(new Date(sh.expires * 1000)).slice(0, 10)}`]) : L(['不过期', 'no expiry']);
  return `<span>${L(['已分享', 'Shared'])} · ${until} · <a class="olink" onclick="pcShareCopy()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['复制链接', 'Copy link'])}</a> · <a class="olink" onclick="pcShareGo(${sh.ttl ?? 30})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['更新内容', 'Update'])}</a> · <a class="olink" onclick="pcShareStop(this)" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['停止分享', 'Stop sharing'])}</a></span>`;
}
// 分享页的评论（匿名、不用登录）：打开成品时后台取，有才在右栏露出「评论」
const pcCmHtml = () => (pc.cm || []).map(x => `<div class="ob-cmi"><b translate="no">${esc(x.name || L(['匿名', 'Anonymous']))}</b><span class="sub">${fmtAgo(x.at)}</span><p translate="no">${esc(x.text || '')}</p></div>`).join('');
async function pcCmLoad() {
  const id = pc.cur?.id, sh = id && pcShOf(id);
  if (!sh?.comments || sh.expired) return;
  const items = (await req('/api/share-links/comments?id=' + sh.id).catch(() => null))?.items || [];
  if (pc.cur?.id !== id || !items.length) return;
  pc.cm = items;
  const f = $('pcCmF');
  if (f) { put($('pcCm'), pcCmHtml()); pcPart('pcCmF', items.length); }
}
// 案例 / 评估找不到「## 内部依据」这一节时（标题被改掉、删掉），整篇都会出去：先问一句（M107）
async function pcWholeOk(btn) {
  if (!['case', 'assess'].includes(pc.cur?.kind) || /^#+[ 	]*内部依据/m.test(pc.cur.body || '')) return true;
  return await askPop(btn, { title: L(['将发送整篇内容', 'The whole piece will be sent']), msg: L(['正文未包含「## 内部依据」一节，客户名、仓库与内部路径将一并发出', 'No “## 内部依据” section found, so customer names, repos and internal paths go out too']), input: false, danger: true, ok: L(['仍然发送', 'Send anyway']) }) !== null;
}
// 需求评估发给伙伴：并进伙伴页（「## 内部依据」之后的不发），链接不变
async function pcPartner(btn) {
  const ps = (await req('/api/partners').catch(() => ({ items: [] }))).items || [];
  if (!ps.length) { toast(L(['先添加伙伴', 'Add a partner first'])); return ptOpen(); }
  const id = ps.length === 1 ? ps[0].id : await askPop(btn, { title: L(['发给伙伴', 'Send to partner']), options: ps.map(x => [x.id, x.name, { icon: ndsIcon('person') }]), pick: true });
  if (id == null) return;
  if (!await pcFlush()) return;
  if (!await pcWholeOk(btn)) return;
  const r = await postJ('/api/partners/send', { id, piece: pc.cur.id }).catch(e => { toast(e.message); return null; });
  if (r) toast(L([`已发给「${ps.find(x => x.id === id)?.name || ''}」`, `Sent to “${ps.find(x => x.id === id)?.name || ''}”`]));
}
async function pcShare(btn) {
  const sh = pcShOf(pc.cur.id);
  if (sh && !sh.expired) return pcShareCopy();
  const id=pc.cur.id,gen=teamPageGeneration;
  if(!await pcFlush()||id!==pc.cur?.id||gen!==teamPageGeneration)return;
  // Match pieces::public_part. The attachment list includes private and unused files.
  const cut=(pc.cur.body||'').split('\n').some(line=>/^#+\p{White_Space}*内部依据/u.test(line));
  const scope=cut?L(['「内部依据」标题前的正文','the text before the “内部依据” heading']):L(['全文','the full text']);
  const msg=L([`持有链接的人可查看《${pc.cur.title}》当前保存版的${scope}`,`Anyone with the link can read ${scope} of the saved version of “${pc.cur.title}”`])
    +(pc.cur.media?.length?L(['公开正文引用的图片、视频及视频封面也会分享',' This includes images and videos used in that text, plus video covers']):'');
  const ttl = await askPop(btn, { title: L(['分享链接', 'Share link']), msg, options: [[30, L(['30 天后失效', 'Expires in 30 days'])], [7, L(['7 天后失效', 'Expires in 7 days'])], [0, L(['不过期', 'Never expires'])]], value: 30, ok: L(['生成链接', 'Create link']) });
  if (ttl != null&&id===pc.cur?.id&&gen===teamPageGeneration) pcShareGo(+ttl);
}
async function pcShareGo(ttl) {
  const id=pc.cur?.id,gen=teamPageGeneration;
  const current=()=>!!id&&id===pc.cur?.id&&gen===teamPageGeneration;
  if (!await pcFlush()||!current())return;
  if (!await pcWholeOk(null)||!current())return;
  if ((pc.cur.media || []).length) toast(L(['正在上传图片和视频…', 'Uploading images and video…']));
  const r = await postJ('/api/share-links', { piece: pc.cur.id, ttl }).catch(e => { toast(e.message); return null; });
  if (!r||!current()) return;
  await navigator.clipboard.writeText(r.url).catch(() => {});
  toast(L(['链接已复制', 'Link copied']));
  pcLoad();
}
async function pcShareCopy() {
  await navigator.clipboard.writeText(pcShOf(pc.cur.id).url).catch(() => {});
  toast(L(['链接已复制', 'Link copied']));
}
async function pcShareStop(btn) {
  if (await askPop(btn, { title: L(['停止分享？', 'Stop sharing?']), msg: L(['链接立即失效，评论一并删除', 'The link stops working and its comments are deleted']), input: false, danger: true, ok: L(['停止分享', 'Stop sharing']) }) === null) return;
  const r = await postJ('/api/share-links/stop', { id: pcShOf(pc.cur.id).id }).catch(e => { toast(e.message); return null; });
  if (!r) return;
  toast(L(['已停止分享', 'Sharing stopped']));
  pcLoad();
}
// 图表卡片复制到公众号：公众号编辑器不收 SVG，每张图画成 2 倍 PNG 换进去；画不了的保留原样
async function pcChartsPng(html) {
  const box = new DOMParser().parseFromString(`<div>${html}</div>`, 'text/html').body.firstElementChild;
  for (const s of box.querySelectorAll('svg.nt-chart')) {
    try {
      const w = +s.getAttribute('width'), h = +s.getAttribute('height'), im = new Image();
      im.src = 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(s.outerHTML);
      await im.decode();
      const c = document.createElement('canvas');
      c.width = w * 2; c.height = h * 2;
      const g = c.getContext('2d');
      g.fillStyle = '#fff'; g.fillRect(0, 0, c.width, c.height); g.drawImage(im, 0, 0, c.width, c.height);
      const img = document.createElement('img');
      img.src = c.toDataURL('image/png'); img.alt = s.getAttribute('aria-label') || ''; img.style.cssText = 'display:block;width:100%;height:auto';
      s.replaceWith(img);
    } catch { }
  }
  return box.innerHTML;
}
async function pcExport(fmt) {
  if (!await pcFlush()) return;
  const r = await req(`/api/pieces/export?id=${pc.cur.id}&fmt=${fmt}`).catch(e => { toast(e.message); return null; });
  if (!r) return;
  if (fmt === 'wechat' && window.ClipboardItem) {
    const html = r.text.includes('nt-chart') ? await pcChartsPng(r.text) : r.text;
    await navigator.clipboard.write([new ClipboardItem({ 'text/html': new Blob([html], { type: 'text/html' }), 'text/plain': new Blob([$('pcBody').value], { type: 'text/plain' }) })]);
  } else await navigator.clipboard.writeText(r.text);
  toast({ wechat: L(['已复制公众号格式', 'Copied for WeChat']), xhs: L(['已复制小红书文案', 'Copied for RedNote']), md: L(['已复制 Markdown', 'Copied Markdown']) }[fmt]);
}
async function pcAgent() {
  await navigator.clipboard.writeText(L([`用囤囤鼠的 get_piece(id=${pc.cur.id}) 读这篇成品，按我的要求改写后用 write_piece(id=${pc.cur.id}) 交回；引用的内容在 refs 里带上 nuttle: 出处。`, `Read piece ${pc.cur.id} with Nuttle's get_piece, rewrite it as I ask, and save it back with write_piece(id=${pc.cur.id}), citing sources in refs with nuttle: references.`]));
  toast(L(['已复制，可发送给你的 AI', 'Copied — paste it to your AI']));
}
async function pcDel(btn) {
  if (await askPop(btn, { title: L(['删除该成品？', 'Delete this piece?']), msg: L(['历史版本一并删除', 'Its versions go too']), input: false, danger: true, ok: L(['删除', 'Delete']) }) === null) return;
  try { await postJ('/api/pieces/delete', { id: pc.cur.id }); } catch (e) { return toast(e.message); }
  pc.cur = null; pc.solo = false; pcLoad();
}
// nuttle@<设备>:… = 原文在另一台（同步来的成品），去那台读（双机实测）
// 首日漏斗「点过出处」：Bot 回答、成品引用、知识原话点回原文时记一次；演示空间不记
function citeOpen() { if (!smp && !state?.demo) post('/api/usage', { funnel: 'cite_open' }); }
function pcRef(ref) {
  const m = ref?.match(/^nuttle(?:@([^:]+))?:([^/]+)\/([^/]+)\/(.+)$/);
  if (!m) return toast(L(['原文链接不可用','Source unavailable']));
  const page = view, id = pc.cur?.id, version = pc.ver, generation = teamPageGeneration;
  citeOpen();
  return openThread({platform:m[2],kind:m[3],id:m[4],...(m[1] ? {device:m[1]} : {})}, null,
    () => page === view && generation === teamPageGeneration && (page !== 'pc' || (id === pc.cur?.id && version === pc.ver)));
}
// 详情 ⋯「引用到成品…」：选中的那段（没选就用标题）带着出处插进所选成品的末尾
async function pcQuoteFromThread(btn) {
  const r = th, sel = String(window.getSelection?.() || '').trim();
  const l = await req('/api/pieces').catch(() => ({ items: [] }));
  const open = l.items.filter(x => x.status !== 'published');
  const v = await askPop(btn, { title: L(['引用到哪篇成品', 'Quote into which piece']), msg: sel ? L([`引用选中的 ${sel.length} 字`, `Quote the ${sel.length} selected characters`]) : L(['未选文字，将引用标题', 'No text selected; the title is quoted']),
    options: [['new', L(['新建一篇', 'A new piece']), { icon: ndsIcon('add') }], ...open.map(x => [String(x.id), x.title || L(['未命名', 'Untitled']), { icon: ndsIcon(PC_ICON[x.kind] || 'doc'), sub: `${L(PC_KIND[x.kind] || PC_KIND.other)} · ${fmtAgo(x.updated)}` }])], pick: true });
  if (v == null) return;
  let id = +v;
  if (v === 'new') { const p = await postJ('/api/pieces', { title: (r.item?.title || L(['未命名', 'Untitled'])).slice(0, 60), kind: 'article' }).catch(() => null); id = p?.id; }
  if (!id) return;
  const it = r.item || {}, label = [platName(r.platform), it.author || it.nickname, it.title].filter(Boolean).join(' · ');
  const x = await postJ('/api/pieces/quote', { id, ref: `nuttle:${r.platform}/${r.kind}/${r.id}`, quote: sel || it.title || '', label }).catch(e => { toast(e.message); return null; });
  if (x) toast(L([`已引用到「${x.title}」`, `Quoted into “${x.title}”`]));
}
