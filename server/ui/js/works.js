// ── 作品档案（21c）：视频成品 = 对标 + 镜头表 + 剪辑文件夹里的片段（按文件名序号挂到镜头、标「采用」）+ 成片 ──
function ndsWorkSession(){
  const id=pc.cur?.id,gen=teamPageGeneration,scope=teamPageScope?.namespace,example=smp;
  return ()=>view==='pc'&&id&&pc.cur?.id===id&&gen===teamPageGeneration&&teamPageScope?.namespace===scope&&example===smp&&!teamNeedsReopen;
}
function pcWorkView(c, opt) {
  const row = (t, m, v, go) => `<label>${t}<nt-select class="mini" onchange="${go}">${opt(m, v)}</nt-select></label>`;
  return `<div class="sub-hd pc-shd" data-bar><div class="sub-hd-l"><h2>${L(PC_KIND[c.kind] || PC_KIND.other)}</h2><span class="num">#${c.id}</span><span class="sub" id="pcSaved" role="status" aria-live="polite"></span></div>
    <div class="sub-hd-r">${wkMore(`<div class="pc-mrow">${row(L(['类型', 'Type']), PC_KIND, c.kind, 'pcSave({kind:this.value})')}${row(L(['状态', 'Status']), PC_ST, c.status, 'pcStatus(this)')}</div><hr class="wk-hr"><button class="ghost" onclick="pcAgent()">${L(['交给我的 AI', 'Hand to my AI'])}</button><button class="ghost danger-t" onclick="pcDel(this.closest('details'))">${L(['删除…', 'Delete…'])}</button>`)}
      <button type="button" class="pri" ${c.work.shots?.length ? '' : 'disabled'} onclick="pcGenPropose(this)">${W('查看生成报价', 'Get estimate')}</button></div></div>
    <div class="lk-pg pc-vp"><textarea class="pc-title" id="pcTitle" rows="1" aria-label="${esc(L(['标题', 'Title']))}" oninput="pc.dirtyT=true;pcGrow(this)" onchange="pcSaveTitle(this)" onkeydown="if(event.key==='Enter'){event.preventDefault();this.blur()}" translate="no">${esc(c.title)}</textarea>
    ${pcWork(c)}${c.after ? pcAfter(c) : ''}<div class="pc-side">${pcSide(c, true)}</div></div>`;
}
function pcWork(c){
  const w=c.work,b=w.bench||{},shots=w.shots||[],q=b.id?new URLSearchParams({platform:b.platform,kind:b.kind,id:b.id}):null;
  const original=q?`sbOpen(JSON.parse(${jsq(JSON.stringify({platform:b.platform,kind:b.kind,id:b.id}))}))`:'';
  const short=file=>file.split(/[\\/]/).pop();
  const play=file=>`<button type="button" class="nds-link" onclick="pcPlay(${jsq(file)})" title="${esc(file)}" translate="no">${ndsIcon('play')}${esc(short(file))}</button>`;
  const cell=(s,col,label)=>`<div><small>${label}</small><button type="button" class="nds-line-edit" data-col="${col}" aria-label="${label} · ${s.n}"
    onclick="pcShot(this,${s.n},'${col}')" title="${W('点击修改','Click to edit')}">
    <span translate="no">${esc(s[col]||'')}</span>${ndsIcon('edit')}</button></div>`;
  const clips=s=>(s.clips||[]).map(x=>`<div class="pc-clip${x.used?' on':''}">
    <input type="checkbox" aria-label="${esc(W('采用片段','Include clip')+' '+short(x.file))}" ${x.used?'checked':''} onchange="pcClip(${s.n},${jsq(x.file)},this.checked,this)">${play(x.file)}</div>`).join('');
  const title=W('分镜清单','Shots');
  const rows=shots.map(s=>{
    const source=s.bench_shot&&q;
    const ref=L([`原镜头 ${s.bench_shot}`,`Source shot ${s.bench_shot}`]);
    const time=Number.isFinite(s.t0)&&Number.isFinite(s.t1)?`<time>${fmtDur(s.t0)} – ${fmtDur(s.t1)}</time>`:'';
    return `<article class="nds-video-shot" data-shot-no="${s.n}">
      <header><b>${W('镜头','Shot')} ${String(s.n).padStart(2,'0')}</b>${time}
        ${source?`<button type="button" class="nds-shot-source" onclick="${original}">
        <img src="/api/parts/frame?${esc(String(q))}&amp;n=${+s.bench_shot}" alt="" loading="lazy"><span>${ref} ${ndsIcon('next')}</span></button>`:`<small>${W('新增镜头','Added shot')}</small>`}</header>
      <section>${cell(s,'visual',W('画面','Visual'))}${cell(s,'line',W('台词','Line'))}
        ${cell(s,'role',W('作用','Role'))}
        <div class="pc-clips"><small>${W('片段','Clips')} · ${s.clips?.length||0}</small>${clips(s)}</div>
      </section>
    </article>`;
  }).join('');
  return `<div class="pc-wk nds-video" data-work="${+c.id}">
    <section class="nds-video-files">
      <div><small>${W('参考原片','Source video')}</small>${q?`<button type="button" class="nds-link" onclick="${original}" translate="no">${esc(b.title||b.ref||b.id)} ${ndsIcon('next')}</button>`:'—'}</div>
      <div><small>${W('剪辑文件夹','Editing folder')} <button type="button" class="qm" data-tip="文件名需标记镜号，如 03.mp4 或 S03_2.mp4。勾选要采用的片段。" data-tip-en="Include the shot number in the file name, e.g. 03.mp4. Tick the clips to use.">?</button></small>
        <span>${w.folder?`<b translate="no" title="${esc(w.folder)}">${esc(short(w.folder))}</b>`:''}
        <button type="button" class="nds-link" onclick="pcFolder(this)">${ndsIcon('folder')}${w.folder?W('更换','Change'):W('绑定文件夹','Link folder')}</button>
        ${w.folder?`<button type="button" class="nds-link" onclick="pcScan(this)">${W('重新扫描','Rescan')}</button>`:''}</span></div>
      <div><small>${W('成片','Final cut')}</small>${w.final?play(w.final):`<span>${W('文件名含“成片”或 final 的视频','A video named with “final”')}</span>`}</div>
    </section>
    ${w.folder&&w.unmatched?.length?`<small class="sub">${W('未识别镜号','No shot number')} · ${w.unmatched.map(esc).join(' · ')}</small>`:''}
    <video id="pcVid" controls playsinline hidden></video>
    <div class="nds-video-tools"><b>${title}</b><span class="num">${shots.length}</span><span class="grow"></span>
      <button type="button" class="ghost-pill" onclick="pcProduct(this)" title="${esc(w.product||'')}">${w.product?W('商品图 ✓','Product ✓'):W('商品图','Product image')}</button>
      <button type="button" class="ghost-pill" onclick="pcGenCfg(this)">${W('生成设置','Generation settings')}</button>
    </div>
    <div class="nds-video-list">${rows}</div>
    ${pcGenList(c)}
    <details class="pc-note"${shots.length?'':' open'}><summary>${W('备注与脚本','Notes and script')}</summary><textarea id="pcBody" aria-label="${W('备注与脚本','Notes and script')}" spellcheck="false" oninput="pc.dirty=true;pcAutosave()" translate="no">${esc(c.body)}</textarea></details>
  </div>`;
}
async function pcWorkCall(path,body){
  const live=ndsWorkSession(),id=pc.cur.id;
  if(!live())return null;
  const run=async()=>{
    if(!live())return null;
    let next;
    try{next=await postJ(path,{id,...body});}
    catch(err){if(live())toast(err.message);return null;}
    if(!live()||next?.id!==id)return null;
    pc.cur=next;pcRender();
    return next;
  };
  return (pcSaveQ=pcSaveQ.then(run,run));
}
async function pcShot(button,n,col){
  const names={visual:['画面','Visual'],line:['台词','Line'],role:['作用','Role']};
  const live=ndsWorkSession(),value=button.querySelector('span').textContent;
  const v=await askPop(button,{title:L(names[col]),value,area:col!=='role',ok:L(['保存','Save'])});
  if(v==null||v===value||!live())return;
  if(!button.isConnected)return toast(W('作品已更新，需重新选择镜头','The draft changed. Choose the shot again.'));
  if(await pcWorkCall('/api/works/shots',{shots:[{n,[col]:v}]})&&live()){
    const focus=document.querySelector(`.nds-video-shot[data-shot-no="${n}"] [data-col="${col}"]`);
    focus?.focus({preventScroll:true});focus?.scrollIntoView({block:'nearest'});
  }
}
async function pcClip(n,file,used,input){
  const changed=await pcWorkCall('/api/works/clip',{n,file,used});
  if(!changed&&input?.isConnected)input.checked=!used;
}
async function pcFolder(btn) {
  btn.disabled=true;
  const live=ndsWorkSession();
  const r=await post('/api/files/pick',{});
  btn.disabled=false;
  if(!live())return;
  let path=r.path;
  if (r.error) path = (await askPop(btn, { title: L(['剪辑文件夹路径', 'Editing folder path']), msg: r.error, ok: L(['绑定', 'Link']) }))?.trim();
  if (!path||!live()) return;
  let s;
  try { s = await postJ('/api/works/folder', { id: pc.cur.id, folder: path }); } catch (e) { return toast(e.message); }
  if(!live())return;
  toast(L([`已关联 ${s.matched} 个片段${s.final ? '，已找到成片' : ''}`, `${s.matched} clips attached${s.final ? ', final cut found' : ''}`]));
  pcLoad(pc.cur.id);
}
async function pcScan(btn) {
  const live=ndsWorkSession();
  btn.disabled = true;
  let s;
  try { s = await postJ('/api/works/scan', { id: pc.cur.id }); } catch (e) { btn.disabled = false; return toast(e.message); }
  if(!live())return;
  toast(L([`已关联 ${s.matched} 个片段${s.final ? '，已找到成片' : ''}`, `${s.matched} clips attached${s.final ? ', final cut found' : ''}`]));
  pcLoad(pc.cur.id);
}
function pcPlay(file) {
  const v = $('pcVid');
  if (!v) return;
  v.src = `/api/works/file?id=${pc.cur.id}&file=${encodeURIComponent(file)}`;
  v.hidden=false;v.scrollIntoView({block:'nearest'});v.play().catch(()=>{});
}
// ── 生成提交（21e）：提议报价 → 先生成第 1 段 → 采用后批量；结果不明不自动重提；生成完抽 4 帧质检 ──
const GEN_ST = { proposed: ['待提交', 'proposed'], sending: ['发送中', 'sending'], submitted: ['已提交', 'submitted'], running: ['生成中', 'running'], unknown: ['结果不明', 'unknown'],
  failed: ['失败', 'failed'], done: ['已生成', 'done'], qc_fail: ['废片', 'rejected by QC'], accepted: ['已采用', 'accepted'], dropped: ['已废弃', 'dropped'] };
function pcGenList(c) {
  const js = c.gen || [];
  if (!js.length) return '';
  const groups = [...new Set(js.map(x => x.proposal))].reverse();
  return `<details class="pc-gen" open><summary>${L(['生成', 'Generation'])}</summary>${groups.map(g => {
    const xs = js.filter(x => x.proposal === g), todo = xs.filter(x => x.state === 'proposed'), started = xs.length - todo.length, ok = xs.some(x => x.state === 'accepted');
    const secs = xs.reduce((a, x) => a + x.seconds, 0);
    const btn = !todo.length ? '' : !started ? `<button class="mini pri" onclick="pcGenSubmit(this, ${jsq(g)})">${L(['生成第 1 段', 'Generate segment 1'])}</button>`
      : ok ? `<button class="mini pri" onclick="pcGenSubmit(this, ${jsq(g)})">${L([`批量生成其余 ${todo.length} 段`, `Generate the other ${todo.length}`])}</button>` : `<small class="sub">${L(['采用第 1 段后可批量', 'Accept segment 1 to continue'])}</small>`;
    return `<div class="pc-gg"><div class="pc-wk-hd"><span>${L([`提议 · ${xs.length} 段 · ${secs} 秒`, `Proposal · ${xs.length} · ${secs}s`])}</span>${btn}</div>
      ${xs.map(x => `<div class="pc-gj s-${x.state}"><b>${L([`第 ${x.shot} 镜`, `Shot ${x.shot}`])}</b><span>${L(GEN_ST[x.state] || [x.state, x.state])} · ${x.seconds}s</span>
        <small>${esc(oneLang(x.error) || (x.qc ? (x.qc.issues || []).join(W('；', '; ')) || L(['质检通过', 'QC passed']) : ''))}</small><span class="grow"></span>
        ${['submitted', 'running', 'unknown'].includes(x.state) && x.task_id ? `<button class="mini" onclick="pcGenPoll(${x.id})">${L(['查询', 'Check'])}</button>` : ''}
        ${x.file ? `<button class="mini" onclick="pcPlay(${jsq(x.file)})">${L(['播放', 'Play'])}</button>` : ''}
        ${x.state === 'done' ? `<button class="mini" onclick="pcGenQc(this, ${x.id})">${L(['质检', 'QC'])}</button>` : ''}
        ${['done', 'qc_fail'].includes(x.state) ? `<button class="mini" onclick="pcGenMark(${x.id}, 'accepted')">${L(['采用', 'Accept'])}</button><button class="mini ghost" onclick="pcGenMark(${x.id}, 'dropped')">${L(['废弃', 'Drop'])}</button>` : ''}
        ${['failed', 'qc_fail', 'dropped', 'accepted'].includes(x.state) ? `<button class="mini ghost" onclick="pcGenPropose(this, [${x.shot}])">${L(['重拍', 'Redo'])}</button>` : ''}</div>`).join('')}</div>`;
  }).join('')}</details>`;
}
// 生成设置：一个抽屉一次填完（原来连弹三个输入框）
let genCfg = null;
async function genLoad() {
  const live=ndsModelSession(),value=await req('/api/gen/config').catch(()=>null);
  if(!live())return;
  genCfg=value||genCfg;
  mdMoreRender();
}
const genOpen = () => llmOpen('vid');
async function genSave(btn) {
  btn.disabled = true;
  const sent = mdVals('gen');   // 80A
  try { await postJ('/api/gen/config', { base: sent.genBase.trim(), model: sent.genModel.trim(), price_per_sec: sent.genPrice.trim() === '' ? -1 : +sent.genPrice, key: sent.genKey }); }
  catch (e) { btn.disabled = false; return toast(e.message); }
  btn.disabled = false; genLoad();
  if (mdAck(sent)) return toast(L(['已保存', 'Saved']) + MD_LATER());   // 存的时候又改了：不关，新输入留着
  drClose('drLlm'); toast(L(['已保存', 'Saved']));
}
const pcGenCfg = () => genOpen();
async function pcProduct(btn) {
  const path = await askPop(btn, { title: L(['商品图路径（质检时比对，留空即移除）', 'Product image path (compared in checks; blank removes it)']), value: pc.cur.work.product || '', placeholder: '/Users/me/product.jpg', ok: L(['设定', 'Set']) });
  if (path != null) pcWorkCall('/api/works/product', { path });
}
async function pcGenPropose(btn, shots = []) {
  const live=ndsWorkSession();
  let q;
  try { q = await postJ('/api/gen/propose', { id: pc.cur.id, shots }); } catch (e) { return toast(e.message); }
  if(!live())return;
  pcLoad(pc.cur.id);
  const cost = q.cost == null ? L(['未设单价，费用未知', 'No price set; cost unknown']) : `${q.cost} ${q.currency}`;
  const ok = await ask({ title: L(['确认生成？将产生费用', 'Generate? This costs money']), input: false, ok: L(['先生成第 1 段', 'Generate segment 1 first']),
    msg: L([`${q.segments} 段 · ${q.seconds} 秒 · 预估 ${cost} · ${q.model}\n先生成第 1 段，采用后再批量`, `${q.segments} segments · ${q.seconds}s · est. ${cost} · ${q.model}\nSegment 1 first; the rest after you accept it`]) });
  // 取消就删掉这份提议，列表里不留一个点了就扣钱的按钮
  if(!live())return;
  if(ok===null){await postJ('/api/gen/cancel',{proposal:q.proposal}).catch(()=>{});if(live())return pcLoad(pc.cur.id);return;}
  pcGenSubmit(null, q.proposal, true);
}
// 从列表点「生成第 1 段 / 批量生成其余」：先按「生成设置」的单价再报一次价，确认了才交（原来列表按钮不报价直接扣钱）
async function pcGenSubmit(btn, proposal, confirmed) {
  if (!confirmed) {
    const xs = (pc.cur.gen || []).filter(x => x.proposal === proposal), todo = xs.filter(x => x.state === 'proposed');
    const first = todo.length === xs.length, go = first ? todo.slice(0, 1) : todo, secs = go.reduce((a, x) => a + x.seconds, 0);
    let cfg;
    try { cfg = await req('/api/gen/config'); } catch (e) { return toast(e.message); }   // 单价没读到就不问「确认生成」
    const cost = cfg.price_per_sec == null ? L(['未设单价，费用未知', 'No price set; cost unknown']) : `${Math.round(cfg.price_per_sec * secs * 100) / 100} ${cfg.currency || ''}`;
    const ok = await ask({ title: L(['确认生成？将产生费用', 'Generate? This costs money']), input: false, ok: first ? L(['生成第 1 段', 'Generate segment 1']) : L([`生成其余 ${go.length} 段`, `Generate ${go.length}`]),
      msg: L([`${go.length} 段 · ${secs} 秒 · 预估 ${cost}`, `${go.length} segments · ${secs}s · est. ${cost}`]) });
    if (ok === null) return;
  }
  if (btn) btn.disabled = true;
  try { const r = await postJ('/api/gen/submit', { proposal }); toast(L([`已提交 ${r.submitted.length} 段`, `${r.submitted.length} submitted`])); } catch (e) { toast(e.message); }
  pcLoad(pc.cur.id).then(pcGenWatch);
}
async function pcGenPoll(id) {
  try { const j = await postJ('/api/gen/poll', { id }); if (j.state === 'done') pcGenQc(null, id, j.file); } catch (e) { toast(e.message); }
  pcLoad(pc.cur.id);
}
async function pcGenMark(id, state) {
  try { await postJ('/api/gen/mark', { id, state }); } catch (e) { toast(e.message); }
  pcLoad(pc.cur.id);
}
// 质检：生成好的视频均匀抽 4 帧（应用里的浏览器解码），交看图模型
async function pcGenQc(btn, id, file) {
  file = file || pc.cur.gen.find(x => x.id === id)?.file;
  if (!file) return;
  if (btn) btn.disabled = true;
  try {
    const v = Object.assign(document.createElement('video'), { muted: true, preload: 'auto', src: `/api/works/file?id=${pc.cur.id}&file=${encodeURIComponent(file)}` });
    await new Promise((res, rej) => { v.onloadedmetadata = res; v.onerror = () => rej(new Error(L(['无法解码视频', 'Can’t decode the video']))); });
    const cv = document.createElement('canvas'), frames = [];
    cv.width = 480; cv.height = Math.round(480 * (v.videoHeight / v.videoWidth || 9 / 16));
    for (const k of [0.1, 0.35, 0.6, 0.85]) {
      v.currentTime = v.duration * k;
      await new Promise(res => v.onseeked = res);
      cv.getContext('2d').drawImage(v, 0, 0, cv.width, cv.height);
      frames.push(cv.toDataURL('image/jpeg', 0.8));
    }
    // 第一次把画面发给模型服务要你点头（和拆镜头同一道确认）
    let j;
    try { j = await postJ('/api/gen/qc', { id, frames }); }
    catch (e) {
      if (!rawErr(e).includes('需先确认') || await ask({ title: L(['发送 4 帧给模型质检？', 'Send 4 frames to your model for a check?']), msg: e.message, input: false, ok: L(['发送', 'Send']) }) === null) throw e;
      j = await postJ('/api/gen/qc', { id, frames, consent: true });
    }
    toast(j.state === 'qc_fail' ? L(['质检未通过，已标为废片', 'Failed the check; marked as rejected']) : L(['质检通过', 'QC passed']));
  } catch (e) { toast(e.message); }
  if (btn) btn.disabled = false;
  pcLoad(pc.cur.id);
}
// 有在生成的就每 20 秒问一次（只在成品页开着这件作品时）
let pcGenT = 0;
function pcGenWatch() {
  clearTimeout(pcGenT);
  const busy = (pc.cur?.gen || []).filter(x => ['submitted', 'running'].includes(x.state));
  if (!busy.length) return;
  pcGenT = setTimeout(async () => {
    if (view !== 'pc') return;
    for (const x of busy) await pcGenPoll(x.id);
    pcGenWatch();
  }, 20000);
}
