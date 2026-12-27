// ── 拆镜头队列──
// 底稿 = 切镜头 + 关键帧 + 转写 + 定类型；切镜头要在这个页面里解码视频，所以执行者在这里：有活就领（同时几个由后端按设置卡住），做完交回再领。
// 翻拍表（看图模型、花钱）不在队列里做，仍在详情里点
const sq = { busy: new Map(), wait: new Map(), refs: new Map() };   // busy：在拆的 → 进度；wait：详情里点了、在等它做完的；refs：在拆的 → 引用
let sqData = null;
// 页面刷新（如切换语言）或关掉时，手上在拆的交回排队；不交回就一直占着「在拆」，队列停到重启
addEventListener('pagehide', () => {
  if (sq.refs.size) navigator.sendBeacon('/api/shotq', new Blob([JSON.stringify({ release: [...sq.refs.values()] })], { type: 'application/json' }));
});
async function sqTick() {
  for (;;) {
    const x = await postJ('/api/shotq', { take: true }).catch(() => null);
    if (!x?.item) return;
    const { file_url, ...ref } = x.item;
    sqDo(ref, file_url);
  }
}
async function sqDo(ref, url) {
  const k = tpKey(ref);
  const prog = t => { sq.busy.set(k, t); sqShow(k); };
  sq.refs.set(k, ref);
  prog(L(['准备中…', 'Starting…']));
  let err = '';
  try { await baseMake(ref, prog, url); } catch (e) { err = e.message || String(e); }
  sq.busy.delete(k); sq.refs.delete(k);
  await postJ('/api/shotq', { done: ref, err }).catch(() => {});
  sq.wait.get(k)?.(err); sq.wait.delete(k);
  sqShow(k);
  sqTick();
}
// 进度显示到正开着的详情拆解栏和抽屉
function sqShow(k) {
  if (th && tpKey(th) === k && tpBusy === k) { tpProg = sq.busy.get(k) || ''; tpRender(); }
  if ($('drSq').open) sqLoad();
}
// 对话与转写的配置：没读到就抛出原因，不当成「没设置」；没带这个功能的版本（404）才算没有
const asrCfg = () => Promise.all([['/api/llm', {}], ['/api/asr/local', null]].map(([u, none]) => req(u).catch(e => { if (e.status === 404) return none; throw e; })));
async function asrReady(realtime = false) {
  const [c, a] = await asrCfg();
  if (realtime && a?.live_model) return !!a.models?.find(m => m.id === a.live_model)?.ready;
  return a?.mode === 'local' ? !!a.models?.find(m => m.id === a.model)?.ready : !!c.asr_model;
}
// 用到语音转写却没设置：不硬拦，问一次——下载本机模型（开模型抽屉看进度）或 skip 指定的做法。
// 返回 'ready'（设好了）/ 'dl'（开始下载，这次仍没有转写）/ 'skip' / null（关掉 = 取消）
let asrTold = false;
async function asrGate(skip, realtime = false) {
  let c, a;
  try { [c, a] = await Promise.all([req('/api/llm'), req('/api/asr/local')]); }
  catch (e) { toast(L(['无法读取语音转写设置，稍后重试', 'Could not load speech-to-text settings; try again'])); return null; }
  if (!c || !Array.isArray(a?.models) || c.error || a.error) { toast(L(['无法读取语音转写设置，稍后重试', 'Could not load speech-to-text settings; try again'])); return null; }
  const streamModel = realtime && a.live_model;
  if (streamModel ? !!a.models.find(m => m.id === streamModel)?.ready : a.mode === 'local' ? !!a.models.find(m => m.id === a.model)?.ready : !!c.asr_model) return 'ready';
  const m = streamModel ? a.models.find(x => x.id === streamModel) : a.models.find(x => x.id === a.model && x.ready) || a.models.find(x => x.ready) || a.models.find(x => x.id === 'sensevoice') || a.models[0];
  const v = await askPop(null, { title: L(['未设置语音转写', 'Speech-to-text not set up']),
    msg: m?.ready ? L([`${m.name} 已安装，可以直接在本机转写`, `${m.name} is installed and ready to transcribe locally`]) : L(['下载本地模型后在本机转写，不联网、不花钱', 'Download a local model to transcribe on this computer: offline and free']),
    actions: [['skip', skip], ...(m ? [[m.ready ? 'use' : 'dl', m.ready ? L([`使用 ${m.name}`, `Use ${m.name}`]) : L([`下载模型（${m.mb} MB）`, `Download (${m.mb} MB)`]), 'pri']] : [])] });
  if (v === 'use') {
    try { await postJ('/api/asr/local', { mode: 'local', model: m.id }); return 'ready'; }
    catch (e) { toast(e.message); return null; }
  }
  if (v === 'dl') {
    const busy = a.models.some(x => x.downloading);
    if (!busy) await postJ('/api/asr/local/download', { id: m.id }).catch(e => toast(e.message));
    if (!streamModel) await postJ('/api/asr/local', { mode: 'local', model: m.id }).catch(() => {});
    llmOpen('asr');
  }
  return v;
}
async function baseMake(ref, prog, file) {
  const q = new URLSearchParams(ref);
  const [t, v] = await Promise.all([req('/api/thread?' + q), req('/api/parts?' + q)]);
  const url = file || t.resource?.file_url;
  if (!url) throw new Error(L(['视频文件已删除，需重新下载', 'Video file gone; download it again']));
  let shots = v.shots || [];
  if (!shots.length) {
    const it = t.item || {};
    const cm = (t.children || []).flatMap(c => c.items || []).sort((a, b) => (+b.like_count || 0) - (+a.like_count || 0)).map(c => c.content || c.text || '').filter(Boolean);
    const cut = await shotCut(url, p => prog(L([`切镜头 ${Math.round(p * 100)}%`, `Cutting ${Math.round(p * 100)}%`])));
    await postJ('/api/parts/scan', { ...ref, dur: cut.dur, shots: cut.list, title: it.title || '', desc: it.desc || it.content || '', comments: cm.slice(0, 3000) });
    shots = cut.list;
  }
  let err = '';
  const asrOk = await asrReady();
  // 后台队列不弹窗（批量时会连着弹）：没设转写就提示一次，提示条带「设置转写」
  if (!asrOk && !shots.some(s => s.speech != null) && !asrTold) { asrTold = true; toast(L(['未设置语音转写，拆镜头不含台词', 'Speech-to-text not set up; breakdowns have no speech']), { label: L(['设置转写', 'Set up']), run: () => asrGate(L(['取消', 'Cancel'])) }); }
  if (!shots.some(s => s.speech != null) && asrOk) {
    prog(L(['转写台词…', 'Transcribing…']));
    // 没有声音（实况图、纯画面的视频）就没有台词，不算失败
    const wav = await tpWav(url).catch(() => null);
    if (wav) try {
      const x = await req('/api/parts/speech?' + q, { method: 'POST', headers: { 'content-type': 'audio/wav' }, body: wav });
      if (x.rows) await shotRows(ref, url, x.rows, p => prog(L([`按句取画面 ${Math.round(p * 100)}%`, `Frames ${Math.round(p * 100)}%`])));
    } catch (e) { err = L(['转写失败：', 'Transcription failed: ']) + e.message; }
  }
  prog(L(['判断类型…', 'Finding the kind…']));
  // 没登录、没配模型或没同意过就跳过，点「拆镜头」时再定
  await postJ('/api/parts/kind', ref).catch(e => { err = err || L(['类型判断失败：', 'Couldn’t tell the type: ']) + e.message; });
  if (err) throw new Error(err);
}
// 详情里点「拆镜头」：排最前，等它做完；返回失败原因（空 = 做好了）
function sqWait(ref, rid, title) {
  const k = tpKey(ref);
  return new Promise(async ok => {
    sq.wait.set(k, ok);
    try { await postJ('/api/shotq', { add: [{ platform: ref.platform, kind: ref.kind, id: ref.id, rid, title }], front: true }); }
    catch (e) { sq.wait.delete(k); return ok(e.message); }
    if (!sq.busy.has(k)) { tpProg = L(['排队中…', 'Queued…']); tpRender(); }
    sqTick();
  });
}
// 数据页勾选的加入队列（没下载的先下载，下好了再拆）
async function sqSelected() {
  try {
    const r = await postJ('/api/shotq', { resource_ids: prMediaIds() });
    toast(L([`已加入队列 ${r.added} 条${r.downloading ? `（${r.downloading} 条先下载）` : ''}${r.skipped ? `，${r.skipped} 条非视频` : ''}`,
      `${r.added} added to the queue${r.downloading ? ` (${r.downloading} downloading first)` : ''}${r.skipped ? `, ${r.skipped} not videos` : ''}`]), { label: L(['查看', 'View']), run: sqOpen });
    prSel.clear(); render(); prSelLabel(); sqTick();
  } catch (e) { toast(e.message); }
}
// 读取：失败不再当成空队列——保留上次读到的并标「未能更新」；从没读到过写原因 + 重试，并发 / 自动 / 清除不画成可用
let sqErr = '', sqSeq = 0;
async function sqLoad() {
  const seq = ++sqSeq;
  let r, e = '';
  try { r = await req('/api/shotq'); if (!r?.items) throw new Error(r?.error || L(['读取失败', 'Failed to load'])); } catch (x) { e = x.message || String(x); }
  if (seq !== sqSeq) return;
  if (e) sqErr = e; else { sqData = r; sqErr = ''; }
  sqRender();
}
async function sqOpen() { await sqLoad(); drOpen('drSq'); }
async function sqSet(b) { try { sqData = await postJ('/api/shotq', b); } catch (e) { return toast(e.message); } sqRender(); sqTick(); }
async function sqRetry(i) { const x = sqData.items[i]; await sqSet({ add: [x] }); }
function sqRender() {
  const retry = `<a class="olink" role="button" tabindex="0" onclick="sqLoad()" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a>`;
  ['sqPar', 'sqAuto'].forEach(id => { $(id).closest('.set-row').hidden = !sqData; });
  if (!sqData) {
    $('sqClr').hidden = true;
    if (sqErr) { $('sqSum').innerHTML = `<span class="sub">${errTiny(sqErr, 'sqLoad()')}</span>`; put($('sqList'), errBar(L(['无法读取拆镜头队列', 'Couldn’t load the shot queue']), sqErr, 'sqLoad()')); }
    return;
  }
  const n = st => sqData.items.filter(x => x.state === st).length, run = n('run'), wait = n('wait');
  const sum = $('sqSum');
  if (sum) sum.textContent = (run || wait ? L([`${run} 条处理中、${wait} 条排队`, `${run} running, ${wait} queued`]) : L(['队列为空', 'Queue empty']))
    + L([` · 同时 ${sqData.par} 个${sqData.auto ? ' · 自动' : ''}`, ` · ${sqData.par} at once${sqData.auto ? ' · auto' : ''}`]) + (sqErr ? L(['（未更新）', ' (not refreshed)']) : '');
  $('sqPar').querySelectorAll('button').forEach(b => b.classList.toggle('act', +b.dataset.n === sqData.par));
  $('sqAuto').classList.toggle('on', sqData.auto); $('sqAuto').setAttribute('aria-checked', String(sqData.auto));
  $('sqClr').hidden = !sqData.items.some(x => x.state === 'done' || x.state === 'fail');
  const ref = x => esc(JSON.stringify({ platform: x.platform, kind: x.kind, id: x.id }));
  const stTxt = x => x.state === 'run' ? esc(sq.busy.get(tpKey(x)) || L(['处理中', 'Running']))
    : x.state === 'wait' ? (x.dl === 'done' ? L(['排队中', 'Queued']) : x.dl === 'failed' ? L(['视频下载失败', 'Download failed']) : L(['等待下载', 'Waiting for download']))
    : x.state === 'fail' ? `<span style="color:var(--danger)">${esc(oneLang(x.err))}</span>` : L([`已完成 · ${fmtAgo(x.updated)}`, `Done · ${fmtAgo(x.updated)}`]);
  const act = (x, i) => x.state === 'fail' ? `<button class="mini" onclick="sqRetry(${i})">${L(['重试', 'Retry'])}</button>`
    : x.state === 'done' ? `<button class="mini" onclick="drClose('drSq');sbOpen(${ref(x)})">${L(['看分镜', 'Storyboard'])}</button>`
    : x.state === 'wait' ? `<button class="mini" onclick="sqSet({cancel:${ref(x)}})">${L(['取消', 'Cancel'])}</button>` : '';
  put($('sqList'), (sqErr ? `<div class="wk-err" role="alert">${L(['未能更新：', 'Couldn’t update: '])}${esc(sqErr)}${L(['，以下是上次读到的', ' — showing the last copy'])} · ${retry}</div>` : '') + (sqData.items.map((x, i) => `<div class="ml-row"><div class="ml-main"><b translate="no" class="ell">${esc(x.title || x.id)}</b><span class="sub">${esc(platName(x.platform))} · ${stTxt(x)}</span></div>${act(x, i)}</div>`).join('')
    || `<p class="sub" style="margin:0">${L(['队列为空', 'Queue is empty'])}</p>`));
}
$('fcBody').addEventListener('click', e => {
  const o = e.target.closest('.fc-ib [data-o]');
  if (o) { const v = JSON.parse(o.dataset.o); homeOpen('entity', v.platform, v.kind, v.id); }
});
$('demoHome').addEventListener('click', e => {
  const g = e.target.closest('[data-g]');
  if (g) return indCell(+g.dataset.g);
  const sbr = e.target.closest('[data-sb]');
  if (sbr) return sbOpen(JSON.parse(sbr.dataset.sb));
  const o = e.target.closest('[data-o]');
  if (o) { const v = JSON.parse(o.dataset.o); homeOpen('entity', v.platform, v.kind, v.id); }
});
