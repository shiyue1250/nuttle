// merge：走视频下载组件（YouTube），处理那一步是合成画面和声音，不是解密
// 下载失败：地址过期的直接说「地址过期」，悬停看怎么办（回原平台刷新后重试）；其余照旧
// 失败原因「结论：处理办法」拆两段：行里只写结论，办法点开看（CLARITY-R2）
const dlErrParts = e => { const s = String(e || ''), i = s.search(/[：:]/); return i > 0 ? [s.slice(0, i), s.slice(i + 1).trim()] : [s, '']; };
const dlFailText = d => (d.error || '').startsWith('下载地址已过期') ? L(['地址过期，需刷新', 'Link expired']) : L(['下载失败', 'Download failed']);
function thDl(res, merge) {
  // 另一台电脑上的原文（XDEV01）：资源编号、下载任务、文件都是那台的，不按编号动本机；照实说在哪台，能下的走原网页地址新建本机任务
  if (th?.device) {
    const u = thUrl(th), st = res.remote_state === 'done' ? L(['已下载在另一台电脑上', 'Downloaded on the other computer']) : L(['媒体在另一台电脑上', 'Media is on the other computer']);
    return `<span class="chip n">${st}</span>${u ? ` <button class="mini" data-url="${esc(u)}" onclick="thSaveLocal(this)">${L(['下载到本机', 'Download here'])}</button>` : ''}`;
  }
  const d = res.download;
  if (d && (d.state === 'downloading' || d.state === 'queued')) return `<span class="chip">下载中 ${d.total ? Math.floor(100 * d.bytes / d.total) + '%' : ''}</span>`;
  if (d && d.state === 'processing') return `<span class="chip">${merge ? L(['合成中…', 'Merging…']) : '解密中…'}</span>`;
  if (d && d.state === 'failed') return `<span class="chip b" title="${esc(d.error || '')}">${dlFailText(d)}</span> <button class="mini" onclick="thDownload(${res.id})">重试</button>`;
  if (/image/.test(res.kind || '')) return res.file_url ? '<span class="chip m">已下载</span>' : `<button class="mini pri" onclick="thDownload(${res.id})">下载原图</button>`;
  return `<button class="mini pri" onclick="thDownload(${res.id})">下载后播放</button>`;
}
// 另一台的媒体存到本机：按原网页地址新建本机下载（视频下载组件），跟那台的任务、本机同号的资源都不相干
async function thSaveLocal(btn) {
  btn.disabled = true;
  const r = await post('/api/downloads/link', { url: btn.dataset.url });
  btn.disabled = false;
  if (r.error) return toast('✗ ' + r.error);
  toast(L(['已加入本机下载，在「下载」里看进度', 'Added to downloads on this computer']));
}
async function thDownload(id) {
  const r = await post('/api/downloads', { resource_id: id });
  if (r.error) return toast(r.error);
  toast('开始下载');
  // 下载进行时刷新弹窗（弹窗开着才刷新）
  const tick = async () => {
    if (!dlgThread.open || !th) return;
    const r2 = await fetch('/api/thread?' + new URLSearchParams({ platform: th.platform, kind: th.kind, id: th.id })).then(r => r.json());
    if (r2.error) return;
    th = r2; renderThread();
    const st = r2.resource?.download?.state;
    if (st && st !== 'done' && st !== 'failed') setTimeout(tick, 1500);
  };
  setTimeout(tick, 800);
}
// 下载：按插件的下载计划下载，需要时跑插件自带的解密；进度随轮询刷新
function dlCell(x) {
  const d = x.download;
  if (!d || !d.state || (d.state === 'done' && !d.exists)) return `<button class="mini row-act" onclick="dlResource(${x.id})">下载</button>`;
  if (d.state === 'done') return `<button class="mini row-act" onclick="dlOpen(${d.id})" title="${esc(d.path)}">打开</button>`;
  if (d.state === 'failed') return `<span class="stt bad" title="${esc(d.error || '')}">${dlFailText(d)}</span> <button class="mini" onclick="dlResource(${x.id})">重试</button>`;
  if (d.state === 'processing') return `<span class="stt warn busy">${/youtube|^link$/.test(d.plugin || x.platform || '') ? L(['合成中', 'Merging']) : L(['解密中', 'Decrypting'])}</span>`;
  return `<span class="stt on busy">下载中 ${d.total ? Math.floor(100 * d.bytes / d.total) + '%' : fmtBytes(d.bytes || 0)}</span>`;
}
async function dlResource(id) {
  const r = await post('/api/downloads', { resource_id: id });
  if (r.error) return toast(r.error);
  toast(L(['已加入下载', 'Added to downloads']), { label: L(['查看', 'View']), run: () => tab('dl') });
  poll();
}
// 数据页勾选与批量下载：选中的、或当前筛选结果全部；同时最多 3 个在下，其余排队
// 分析数据页筛出的内容（接替「新建分析」里挑内容）：按现在的筛选、排序取前 500 条（评论、楼中楼一起带上），
// 选需求发现 / 痛点归类 / 评论总结 / 常见问题；模型配好且同意过就直接处理，否则在简报视图里选交给你的 AI / 用我的模型
const AN_KIND = { demand: ['需求发现', 'Demand discovery'], pain: ['痛点归类', 'Pain points'], summary: ['评论总结', 'Comment summary'], faq: ['常见问题', 'FAQ'] };
async function prAnalyze() {
  const c = prOk;   // 同 dlAll：按点下去时屏幕上这批的条件取
  if (!c || prStale) return;
  const src = $('src').selectedOptions[0]?.textContent || '', n = prTotal;
  const sc = await askPop($('prMore'), { title: L(['分析筛选结果', 'Analyze selection']), value: 'demand', ok: L(['开始分析', 'Analyze']),
    msg: L([`${n.toLocaleString()} 条${n > 500 ? '，取前 500 条' : ''}，含评论`, `${n.toLocaleString()} items${n > 500 ? ' (first 500)' : ''}, with comments`]),
    options: Object.entries(AN_KIND).map(([k, v]) => [k, L(v)]) });
  if (sc !== null) await anStart(sc, c, n, src + (c.kw || c.filters.length || c.fav ? L([' · 筛选后', ' · filtered']) : ''));
}
// 简报与分析页的「新建分析」：就地选做法、来源、时间，按钮上的条数跟着变。要按关键词、项目挑，在「刚记下」筛好再分析
let anNew = null;
async function inNew() {
  const r = await req('/api/products?size=1').catch(e => { toast(e.message); });
  if (!r) return;
  const ss = platLabels(r.sources.filter(s => s.kind === 'record' && s.n && s.platform !== 'local'));
  const row = (t, id, opts) => `<label>${t} <nt-select id="${id}" aria-label="${t}"${id === 'anKind' ? '' : ' onchange="inNewN()"'}>${opts.map(([v, n]) => `<option value="${esc(v)}">${esc(n)}</option>`).join('')}</nt-select></label>`;
  const ask = askPop(null, { title: L(['新建分析', 'New analysis']), input: false, ok: L(['开始分析', 'Analyze']),
    html: row(L(['做法', 'Type']), 'anKind', Object.entries(AN_KIND).map(([k, v]) => [k, L(v)]))
      + row(L(['来源', 'Source']), 'anSrc', [['*', L(['全部来源', 'All sources'])], ...ss.map(s => [s.name, srcLabel(s)])])
      + row(L(['时间', 'Time']), 'anTime', [['week', L(['近 7 天', 'Last 7 days'])], ['today', L(['今天', 'Today'])], ['yday', L(['昨天', 'Yesterday'])], ['', L(['全部时间', 'All time'])]]) });
  inNewN();
  if (await ask === null || !anNew) return;
  await anStart($('anKind').value, anNew.c, anNew.n, $('anSrc').selectedOptions[0].textContent + ' · ' + $('anTime').selectedOptions[0].textContent);
}
async function inNewN() {
  const c = { src: $('anSrc').value, kw: '', filters: prTimeF($('anTime').value), fav: false, pj: '', sort: null }, ok = $('paOk'), me = anNew = { c, n: 0 };
  ok.disabled = true;
  const r = await req(prQuery(1, 1, c)).catch(e => ({ error: e.message }));
  if (me !== anNew) return;   // 又改了选择：只认最后一次
  me.n = r.thread ? r.total || 0 : 0; ok.disabled = !me.n;
  ok.textContent = r.error || L([`分析${me.n > 500 ? '最近 500' : ' ' + me.n} 条`, `Analyze ${me.n > 500 ? 'the latest 500' : me.n}`]);
}
async function anStart(sc, c, total, what) {
  const n = Math.min(total, 500), items = [];
  try {
    for (let page = 1; items.length < n; page++) {
      const r = await req(prQuery(page, 200, c));
      if (!r.list?.length) break;
      items.push(...r.list.filter(x => x.__platform && x.__id).map(x => ({ platform: x.__platform, kind: x.__kind, id: x.__id })));
    }
    const r = await postJ('/api/insights', { scenario: sc, scope: { items: items.slice(0, 500) }, title: `${L(AN_KIND[sc])} · ${what}` });
    const llm = await req('/api/llm').catch(() => null);
    if (inCanRun(llm) && llm?.consented) await postJ('/api/insights/run', { id: r.id }).catch(() => {});
    inSel = r.id;
    briefShowArchive();
  } catch (e) { toast(e.message); }
}
function prPick(id,on) {
  const row = products.find(r => String(prKey(r)) === String(id));
  if (!row || !prKey(row)) return;
  const key = prKey(row);
  if (on) { prSel.add(key); prChosen.set(key,row); }
  else { prSel.delete(key); prChosen.delete(key); }
  prSelLabel();
}
function prPickPage(on) {
  for (const row of products) {
    const key = prKey(row);
    if (!key) continue;
    if (on) { prSel.add(key); prChosen.set(key,row); }
    else { prSel.delete(key); prChosen.delete(key); }
  }
  render(); prSelLabel();
}
// Windows WebView2 可能取消 blob 下载。打开系统选择器后再次核对身份和页面，再写入文件。
async function saveReviewFile(name,type,current,contents) {
  const handle=window.__TAURI_INTERNALS__ && typeof showSaveFilePicker==='function'
    ? await showSaveFilePicker({suggestedName:name}) : null;
  if(!current())return false;
  const blob=new Blob([await contents()],{type});
  if(!current())return false;
  if(handle){
    const stream=await handle.createWritable();
    try{
      if(!current()){await stream.abort();return false;}
      await stream.write(blob);
      if(!current()){await stream.abort();return false;}
      await stream.close();
    }catch(err){await stream.abort().catch(()=>{});throw err;}
  }else{
    const a=document.createElement('a');
    a.href=URL.createObjectURL(blob);a.download=name;a.click();
    setTimeout(()=>URL.revokeObjectURL(a.href),30000);
  }
  return true;
}
async function prReview(action) {
  const seq = ++prReviewSeq, generation = teamPageGeneration;
  const rows = [...prSel].map(k=>prChosen.get(k)).filter(Boolean);
  if (!rows.length) return;
  const exporting = action === 'export', linking = ['link','unlink'].includes(action);
  const dialog = $('prReview'), submit = $('prApply'), select = $('prTarget');
  const current = () => generation === teamPageGeneration && seq === prReviewSeq && dialog.open;
  $('prReviewTitle').textContent = $('pr'+action[0].toUpperCase()+action.slice(1)).textContent + ' · ' + rows.length;
  $('prReviewHint').textContent = exporting ? L(['导出选中记录的数据字段，需先核对内容','Review the selected fields before export']) :
    linking ? L(['仅更改个人项目引用。保留原文、成品引用与事项，不分享给团队。','Only personal links change. Originals, pieces and tasks stay private.']) :
    L(['已符合条件的记录将跳过','Records already in this state are skipped']);
  $('prResult').textContent = '';
  select.disabled = false; select.hidden = !linking; select.replaceChildren();
  select.setAttribute('aria-label',L(['目标项目','Target project']));
  $('prReviewClose').setAttribute('aria-label',L(['关闭','Close']));
  $('prReviewCancel').textContent = L(['取消','Cancel']);
  submit.textContent = exporting ? L(['导出 JSON','Export JSON']) : L(['确认','Confirm']);
  submit.disabled = linking;
  put($('prPreview'),rows.map(r=>`<div><small>${esc(platName(r.__platform || '') || r.__platform || '')} · ${esc(kindName(r.__kind || ''))}</small><b translate="no">${esc(String(r.title || r.content || r.text || r.__id || r.__rid).slice(0,120))}</b></div>`).join(''));
  dialog.showModal();
  if (linking) {
    try {
      const result = await req('/api/projects');
      if (!current()) return;
      select.add(new Option(L(['选择项目','Choose project']),''));
      for (const project of result.projects) select.add(new Option(project.name,project.id));
      select.value = prPj || '';
      select.onchange = () => submit.disabled = !select.value;
      select.onchange();
      if (!result.projects.length) $('prResult').textContent = L(['暂无个人项目','No personal projects']);
    } catch (err) { if (current()) $('prResult').textContent = err.message; return; }
  }
  submit.onclick = async () => {
    if (!current() || submit.disabled) return;
    if (exporting) {
      const records = rows.map(r => ({platform:r.__platform,kind:r.__kind,id:r.__id,data:Object.fromEntries(Object.entries(r).filter(([k])=>!k.startsWith('__')))}));
      submit.disabled=true;
      try{
        if(await saveReviewFile('nuttle-records.json','application/json',current,()=>JSON.stringify(records,null,2)) && current())dialog.close();
      }catch(err){if(current() && err.name!=='AbortError')$('prResult').textContent=err.message;}
      finally{if(current())submit.disabled=false;}
      return;
    }
    submit.disabled = select.disabled = true;
    try {
      let changed=0, skipped=0;
      for (let start=0;start<rows.length;start+=500) {
        if (!current()) return;
        const part=rows.slice(start,start+500);
        const result=await postJ('/api/projects/records',{action,project_id:+select.value,items:part.map(r=>({platform:r.__platform,kind:r.__kind,id:String(r.__id)}))});
        if (!current()) return;
        if (!Number.isInteger(result.changed) || result.changed + result.skipped !== part.length) throw Error(L(['结果未确认，需刷新核对','Unconfirmed result. Refresh to check.']));
        changed+=result.changed; skipped+=result.skipped;
      }
      dialog.close(); prResetSelection(); prSelLabel();
      toast(L([`已处理 ${changed} 条，跳过 ${skipped} 条`,`${changed} changed, ${skipped} skipped`]));
      if(view==='pr') loadPr();
    } catch(err) { if(current()) $('prResult').textContent = err.message; }
    finally { if(seq===prReviewSeq || !dialog.open) submit.disabled = select.disabled = false; }
  };
}
// 按下去之前先说结果（参照 Kanban 拖动时先预演合计）：选中的里有几个已经下载过、会跳过
// ponytail: 只认得当前页的行，翻页前勾的按「要下载」算
// 选中里当前页已知「已下载」的：直接跳过不再发（ponytail: 只认得已加载的这一页，翻页前勾的照常发，后端对已下载的也不会重下）
const prDoneSel = () => new Set([...prChosen.values()].filter(r => r.__rid && r.__download?.state === 'done').map(r => r.__rid));
function prSelLabel() {
  for(const key of prChosen.keys()) if(!prSel.has(key)) prChosen.delete(key);
  for(const row of products || []) if(prSel.has(prKey(row))) prChosen.set(prKey(row),row);
  const selected = [...prChosen.values()], allMedia = selected.length && selected.every(r=>r.__rid);
  $('btnDlSel').hidden = $('btnSqSel').hidden = !allMedia;
  const records = selected.every(r=>r.__platform && r.__kind && r.__id!=null) && !smp;
  for(const [id,labels] of Object.entries({prStar:['收藏','Star'],prUnstar:['取消收藏','Unstar'],prLink:['加入项目','Link project'],prUnlink:['移除引用','Unlink'],prExport:['批量导出','Export']})) {
    $(id).textContent=L(labels);
    $(id).hidden = id!=='prExport' && (!records || id==='prUnlink' && !prPj || id==='prUnstar' && !selected.some(r=>isFav(r.__tags)) || id==='prStar' && selected.every(r=>isFav(r.__tags)));
  }
  $('prMulti').hidden=$('prPagePick').hidden=kind==='product'||!products?.length;
  if($('prMulti').hidden)prMultiple=false;
  $('prMulti').setAttribute('aria-pressed',String(prMultiple||!!prSel.size));
  $('ndsRecords').classList.toggle('selecting',prMultiple||!!prSel.size);
  $('prSelBar').hidden = !prSel.size;   // 没勾选时整条不出现
  $('prSelN').textContent = L([`已选 ${prSel.size} 项`, `${prSel.size} selected`]);   // 跨页也按实际勾选数
  const done = prDoneSel().size;
  $('btnDlSel').title = done ? L([`${done} 条已下载，会跳过`, `${done} already downloaded, skipped`]) : '';
}
// 下载选中：亲手勾的几条直接下，不弹确认；按点下去时的选择提交、提交中不重复；
// 提示条报实际「加入 / 跳过 / 失败」数；整次失败保留选择可重试，部分失败只留失败的那几条
async function dlSelected(btn) {
  if (!prSel.size || btn?.getAttribute('aria-busy')) return;
  const done = prDoneSel(), send = prMediaIds().filter(i => !done.has(i));
  if (!send.length) { toast(L([`${done.size} 条已下载，已跳过`, `${done.size} already downloaded, skipped`])); prSel.clear(); render(); prSelLabel(); return; }
  btn?.setAttribute('aria-busy', 'true');
  await dlIds(send, done.size, prSelSig());
  btn?.removeAttribute('aria-busy');
}
const idsSig = ids => [...ids].sort((a, b) => a - b).join(','), prSelSig = () => JSON.stringify([...prSel].sort());
// 按一份固定的资源编号快照下载（下载选中与「重试」共用）：提示只报这一次请求；
// 请求期间选择没变（sig 对得上）才回写成「只留失败项」，变了就不碰新的选择、也不把旧失败塞进去；重试绑定这次失败的编号，不读当前勾选
async function dlIds(ids, doneN, sig) {
  let r;
  try { r = await post('/api/downloads', { resource_ids: ids }); } catch (e) { r = { error: e.message }; }
  const same = sig != null && prSelSig() === sig;
  const retry = (l, n) => ({ label: same ? L(['重试', 'Retry']) : L([`重试上次失败的 ${n} 条`, `Retry the ${n} that failed`]), run: () => { const s = idsSig(l); dlIds(l, 0, idsSig(prMediaIds()) === s ? prSelSig() : null); } });
  if (r.error) { toast(L([`下载没有开始：${r.error}${same ? '。选择已保留' : ''}`, `Download didn’t start: ${r.error}${same ? '. Selection kept' : ''}`]), retry(ids, ids.length)); return; }
  // 后端按编号分开（78C）：added 新加入、existing 本来就有的（done = 已下载；其余是已在下载中）、failed；旧后端没有 added 时退回 started
  const failed = (r.failed || []).map(x => x.id).filter(Boolean), ex = r.existing || [];
  const exDone = ex.filter(x => x.state === 'done').length, inQ = ex.length - exDone, addN = r.added ? r.added.length : r.started;
  if (same) { for(const [key,row] of prChosen) if(!failed.includes(row.__rid)) prSel.delete(key); }   // 只留失败的那几条
  const parts = [addN && L([`已加入下载 ${addN} 条`, `${addN} added to downloads`]), doneN + exDone && L([`已下载跳过 ${doneN + exDone} 条`, `${doneN + exDone} already downloaded, skipped`]),
    inQ && L([`${inQ} 条已在下载中`, `${inQ} already downloading`]), failed.length && L([`${failed.length} 条失败${same ? '，已保留选中' : ''}`, `${failed.length} failed${same ? ', still selected' : ''}`])].filter(Boolean);
  toast(parts.join(' · ') || L(['没有需要下载的', 'Nothing to download']), failed.length ? retry(failed, failed.length) : undefined);
  render(); prSelLabel(); poll();
}
async function dlAll() {
  const c = prOk, n = prTotal;   // 点下去这一刻屏幕上的那批：确认框开着时改条件也不扩大范围（R76-02）
  if (!c || prStale) return;
  const cond = [c.kw && `搜索「${c.kw}」`, ...c.filters.map(f => f.text)].filter(Boolean).join(W('、', ', '));
  if (await ask({ title: `下载全部 ${n} 条？`, msg: (cond ? `筛选：${cond}\n` : '') + '已下载的跳过，同时最多 3 个', input: false, ok: '全部下载' }) === null) return;
  const r = await post('/api/downloads', { source: c.src, filters: c.filters.map(({ field, op, value }) => ({ field, op, value })), keyword: c.kw });   // 和列表同一个结果集
  if (r.error) return toast(r.error);
  toast(L([`已加入下载 ${r.started} 条${r.failed.length ? `，${r.failed.length} 条无法下载` : ''}`, `Added ${r.started} downloads${r.failed.length ? `; ${r.failed.length} cannot be downloaded` : ''}`]));
  poll();
}
