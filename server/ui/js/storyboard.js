// ── 分镜页──
// 一条拆过镜头的视频：左边视频（点一镜跳到那一刻），右边分镜表一镜一行（就是从业者用的「分镜 Excel」），点格子就地改
let sb = null, sbFrom = 'ov';
// 剪辑顺序只引用原镜号，保留原分镜表、台词和对应的帧。
async function dlStoryboard(rid) {
  const generation=teamPageGeneration;
  const current=()=>view==='dl' && generation===teamPageGeneration && resumeAllowed();
  try {
    const data=await req('/api/thread?resource='+rid);
    if(!current())return;
    if(data.resource?.id!==rid || !data.resource.file_url) throw Error(L(['对应的原片已不存在','Original video unavailable']));
    const ref={platform:data.platform,kind:data.kind,id:data.id};
    const scan=await req('/api/parts?'+new URLSearchParams(ref));
    if(!current())return;
    if(scan.shots?.length) return sbOpen(ref);
    return openThread(ref,data,current);
  } catch(err) {
    if(current())toast(L(['暂无对应的分镜来源，可直接打开文件','No linked storyboard source. You can still open the file.']));
  }
}
let sbCutDraft=null;
function sbCutSignature(list) {
  return JSON.stringify(list.map(x=>[x.t0,x.t1]));
}
function sbCutOpen(picked) {
  if(!sb?.v?.shots?.length||!resumeAllowed()||!teamPageScope||view!=='sb'||!$('sbCut').hidden)return;
  const ref=sb.ref,list=sb.v.shots,revision=sb.v.shot_revision||'';
  if(!revision&&!sb.t?.resource?.file_url)return;
  const source=[ref.platform,ref.kind,ref.id,sb.t?.resource?.id??null];
  const chosen=Array.isArray(picked)?[...new Set(picked)].sort((a,b)=>a-b):null;
  if(chosen&&(!chosen.length||chosen.some(i=>!Number.isInteger(i)||i<0||i>=list.length)))return;
  const key=resumeKey('cut:'+JSON.stringify(chosen?[...source,chosen]:source));
  const signature=sbCutSignature(list),order=chosen||list.map((_,i)=>i);
  const d=sbCutDraft={key,signature,revision,order,included:new Set(order),initial:order.slice(),visuals:{},owner:sb,generation:teamPageGeneration};
  const video=$('sbVid');if(video)video.pause();
  let msg='';
  try {
    d.raw=localStorage.getItem(key);
    const saved=JSON.parse(d.raw);
    if(saved){
      if(saved.signature===signature&&(!saved.revision||saved.revision===revision)&&Array.isArray(saved.order)&&
        saved.order.length===order.length&&new Set(saved.order).size===order.length&&
        saved.order.every(n=>Number.isInteger(n)&&order.includes(n))){
        d.order=saved.order;
        if(saved.revision===revision&&Array.isArray(saved.included)&&saved.included.every(i=>order.includes(i)))d.included=new Set(saved.included);
        if(saved.revision===revision)for(const id of d.order){
          const s=saved.visuals?.[id];if(typeof s==='string'&&s.length<=1000)d.visuals[id]=s;
        }
      }else msg=W('分镜已变化，已恢复原片顺序','Shots changed. Original order restored.');
    }
  }catch{msg=W('无法读取草稿，使用原片顺序','Cannot read the draft. Using original order.');}
  $('sbCutTitle').textContent=W('分镜制作','Storyboard editor');
  $('sbCutStatus').textContent=msg||W('本地草稿 · 自动保存','Local draft · Auto-save');
  $('sbCutReset').textContent=W('恢复原顺序','Restore original order');
  $('sbCutExport').textContent=W('导出 EDL','Export EDL');
  $('sbCut').querySelector('.dr-x').textContent=W('调整镜头','Adjust shots');
  $('sbCutRate').setAttribute('aria-label',W('帧率','Frame rate'));
  d.opener=document.activeElement;
  $('sbCutExport').title=video?'':W('导出前需重新下载原片','Download the source video to export');
  $('ndsCutSettings').inert=false;
  $('sbCut').querySelector('.dr-x').disabled=false;
  $('ndsCutHint').textContent=W('创建草稿后，在成品中确认模型和费用','Review the model and cost in Pieces after creating the draft');
  $('ndsEdlHint').textContent=W('按原片帧率导出所选镜头，在剪辑软件中重新链接原片','Export selected shots at the source frame rate, then relink the original in your editor');
  $('sbView').hidden=true;$('sbCut').hidden=false;
  ndsTrailSync();
  sbCutRender();
  $('sbCutRows').scrollTop=0;
  $('sbCutRows').querySelector('.cut-ref')?.focus({preventScroll:true});
}
function sbCutClose(returning=false){
  const d=sbCutDraft;
  if(!d||returning&&d.busy)return;
  sbCutDraft=null;
  $('sbCut').hidden=true;$('sbView').hidden=false;
  ndsTrailSync();
  for(const id of ['sbCutRows','ndsCutEditor','sbCutStatus','ndsCutHint'])$(id).replaceChildren();
  if(returning&&d.opener?.isConnected)d.opener.focus({preventScroll:true});
}
function ndsCutSelected(d){return d.order.filter(i=>d.included.has(i));}
function ndsCutCount(d){
  const n=d.included.size,total=d.order.length;
  $('ndsCutCount').textContent=W('制作顺序','Sequence');
  $('ndsCutIncluded').textContent=L([`${total} 个分镜 · ${n} 个已选`,`${n} of ${total} selected`]);
  $('ndsCutCreate').textContent=L([`创建所选 ${n} 镜草稿`,`Create draft · ${n} selected`]);
  $('ndsCutCreate').disabled=!d.revision||!n||!!d.busy;
  $('sbCutExport').disabled=!$('sbVid')||!n||!!d.exporting;
}
function sbCutCurrent(d) {
  return !!d&&d===sbCutDraft&&!$('sbCut').hidden&&sb===d.owner&&view==='sb'&&
    teamPageGeneration===d.generation&&resumeAllowed()&&d.signature===sbCutSignature(sb.v.shots)&&
    d.revision===(sb.v.shot_revision||'')&&d.key.startsWith(resumeKey('cut:'));
}
function ndsCutSource(d,id){
  const x=d.owner.v.shots[id];
  const f=ndsShots?.owner===d.owner&&ndsShots.rows[id]?.fields;
  return {x,line:f?.line||x.speech||'',visual:f?.visual||'',role:f?.role||''};
}
function sbCutRender(focus) {
  const d=sbCutDraft,{order}=d,q=new URLSearchParams(sb.ref);
  ndsCutCount(d);
  $('sbCutRows').innerHTML=order.map((id,pos)=>{
    const {x,role}=ndsCutSource(d,id);
    const label=role||L([`原镜头 ${id+1}`,`Source shot ${id+1}`]);
    return `<div class="cut-line" data-source="${id}">
      <input type="checkbox" aria-label="${W('包含','Include')} ${esc(label)}" ${d.included.has(id)?'checked':''}>
      <button type="button" class="cut-ref" data-cut="select">
        <img loading="lazy" alt="" src="/api/parts/frame?${esc(String(q))}&amp;n=${id+1}">
        <span><b><span class="num">${String(pos+1).padStart(2,'0')}</span> ${esc(label)}</b><small>${fmtDur(x.t0)} · ${W('原片','Original')}</small></span>
        <span class="nds-cut-state">${W('未生成','Draft')}</span>
      </button></div>`;
  }).join('');
  ndsCutInspect(d,focus??order[0]);
  if(focus!=null)$('sbCutRows').querySelector('[aria-current="true"]')?.focus();
}
function ndsCutInspect(d,id){
  const pos=d.order.indexOf(id);
  if(pos<0)return;
  d.current=id;
  const {x,line,visual,role}=ndsCutSource(d,id);
  for(const row of $('sbCutRows').children)row.querySelector('.cut-ref').setAttribute('aria-current',String(+row.dataset.source===id));
  const label=esc(L([`镜头 ${pos+1} · ${role||'原镜头 '+(id+1)}`,`Shot ${pos+1} · ${role||'Source '+(id+1)}`]));
  const title=d.owner.v.video?.title||d.owner.t?.item?.title||'';
  const src='/api/parts/frame?'+new URLSearchParams(sb.ref)+'&n='+(id+1);
  $('ndsCutEditor').innerHTML=`<div class="nds-cut-nav"><b>${label}</b>
    <button type="button" class="ghost-pill" data-cut="up" aria-label="${W('上移','Move up')} ${label}" ${!pos?'disabled':''}>↑</button>
    <button type="button" class="ghost-pill" data-cut="down" aria-label="${W('下移','Move down')} ${label}" ${pos===d.order.length-1?'disabled':''}>↓</button></div>
    <div class="nds-cut-frame"><img src="${esc(src)}" alt=""><div><small>${W('参考原片','Source')} · <span translate="no" id="ndsCutName">${esc(title)}</span></small>
      <p translate="no">${esc(line||W('没有台词','No dialogue'))}</p>
      <button type="button" class="nds-link" data-cut="play" ${$('sbVid')?'':'disabled'}>${W('核对原片','Check original')} ${fmtDur(x.t0)} ↗</button></div></div>
    <label>${W('画面提示词','Visual prompt')}<textarea maxlength="1000" rows="3" id="ndsCutVisual" translate="no"
      placeholder="${W('为视频草稿补充镜头内容','Describe this shot for your video draft')}"></textarea></label>`;
  const input=$('ndsCutVisual');
  input.value=d.visuals[id]??visual;
  input.oninput=()=>{
    if(!sbCutCurrent(d)||d.current!==id||d.busy)return;
    if(input.value===visual)delete d.visuals[id];else d.visuals[id]=input.value;
    sbCutSave(d.order,null,true);
  };
}
function sbCutSave(order,id,typing=false) {
  const d=sbCutDraft;
  if(!sbCutCurrent(d)||d.busy)return;
  try {
    if(localStorage.getItem(d.key)!==d.raw)throw Error(W('其他窗口修改了草稿，需重新打开','Another window changed the draft. Reopen it.'));
    const raw=JSON.stringify({order,included:[...d.included],signature:d.signature,revision:d.revision,visuals:d.visuals});
    localStorage.setItem(d.key,raw);d.raw=raw;d.order=order;
    $('sbCutStatus').textContent=W('已保存在本机','Saved on this device');
    if(!typing)sbCutRender(id);
    return true;
  }catch(err){errIn($('sbCutStatus'),W('未保存 · ','Not saved · ')+err.message);}
}
$('ndsCutSettings').addEventListener('click',ev=>{
  const d=sbCutDraft,b=ev.target.closest('[data-cut]');
  if(!b||!sbCutCurrent(d)||d.busy)return;
  if(b.dataset.cut==='select')return ndsCutInspect(d,+b.closest('[data-source]').dataset.source);
  const id=d.current;
  if(b.dataset.cut==='play'){sbCutClose();ndsGoShot(id);return;}
  const order=d.order.slice(),i=order.indexOf(id),j=i+(b.dataset.cut==='up'?-1:1);
  if(i<0||j<0||j>=order.length)return;
  [order[i],order[j]]=[order[j],order[i]];
  sbCutSave(order,id);
});
$('sbCutReset').onclick=()=>{if(sbCutCurrent(sbCutDraft))sbCutSave(sbCutDraft.initial.slice(),sbCutDraft.current);};
$('sbCutRows').addEventListener('change',ev=>{
  const d=sbCutDraft,box=ev.target;
  if(!sbCutCurrent(d)||d.busy||box.type!=='checkbox')return;
  const id=+box.closest('[data-source]').dataset.source;
  if(!d.order.includes(id))return;
  const toggle=value=>value?d.included.add(id):d.included.delete(id);
  toggle(box.checked);
  if(!sbCutSave(d.order,null,true)){box.checked=!box.checked;toggle(box.checked);}
  ndsCutCount(d);
});
document.addEventListener('keydown',ev=>{
  if(ev.key!=='Escape'||ev.defaultPrevented||ev.isComposing||view!=='sb'||$('sbCut').hidden||document.querySelector('dialog[open],details.more[open]'))return;
  ev.preventDefault();sbCutClose(true);
});
$('ndsCutCreate').onclick=async()=>{
  const d=sbCutDraft;
  if(!sbCutCurrent(d)||!d.revision||d.busy||!d.included.size)return;
  const shots=ndsCutSelected(d).map(i=>({source:i+1,visual:d.visuals[i]}));
  const btn=$('ndsCutCreate'),close=$('sbCut').querySelector('.dr-x');
  try{
    if(localStorage.getItem(d.key)!==d.raw)throw Error(W('草稿已变化，需重新打开','Draft changed. Reopen it.'));
    d.busy=btn.disabled=close.disabled=$('ndsCutSettings').inert=true;
    const r=await postJ('/api/works/from_bench',{...d.owner.ref,selection:{revision:d.revision,shots}});
    if(!sbCutCurrent(d))return;
    if(!r?.id)throw Error(W('未能创建视频草稿','Video draft could not be created'));
    sbCutClose();pc.mode='view';pc.sec=null;pc.want=r.id;tab('pc');
  }catch(err){
    if(!sbCutCurrent(d))return;
    errIn($('sbCutStatus'),W('无法创建草稿，需核对当前分镜。','Check the current shots before creating a draft. ')+err.message);
  }finally{if(sbCutCurrent(d))d.busy=btn.disabled=close.disabled=$('ndsCutSettings').inert=false;}
};
function sbCutEDL(list,order,fps,name) {
  name=String(name||'').split(/[\\/]/).pop().trim();
  if(!name||/^\.{1,2}$|[:\x00-\x1f\x7f]/.test(name))throw Error(L(['需检查原片名称','Check the source filename']));
  const stamp=frames=>[Math.floor(frames/(fps*3600)),Math.floor(frames/(fps*60))%60,Math.floor(frames/fps)%60,frames%fps]
    .map(x=>String(x).padStart(2,'0')).join(':');
  let cursor=0;
  const lines=['TITLE: Nuttle','FCM: NON-DROP FRAME',''];
  const unavailable=L(['时间码超出范围，需核对原片及帧率','Check source timecodes and frame rate']);
  if(![24,25,30,50,60].includes(fps)||order.length>999)throw Error(unavailable);
  order.forEach((id,i)=>{
    const x=list[id],a=Math.round(x.t0*fps),b=Math.round(x.t1*fps),end=cursor+b-a;
    if(!Number.isSafeInteger(a)||!Number.isSafeInteger(b)||a<0||b<=a||Math.max(b,end)>=86400*fps)throw Error(unavailable);
    lines.push(String(i+1).padStart(3,'0')+'  AX       V     C        '+[a,b,cursor,end].map(stamp).join('  '),
      '* FROM CLIP NAME: '+name,'* FROM FILE: '+name,'');
    cursor=end;
  });
  return lines.join('\r\n');
}
$('sbCutExport').onclick=async()=>{
  const d=sbCutDraft;
  if(!sbCutCurrent(d)||d.exporting||!d.included.size||!$('sbVid'))return;
  d.exporting=$('sbCutExport').disabled=true;
  try{
    const q=new URLSearchParams(sb.ref),fps=+$('sbCutRate').value;
    const raw=d.raw,order=ndsCutSelected(d);
    const saved=await saveReviewFile('Nuttle-'+fps+'fps.edl','text/plain;charset=utf-8',()=>sbCutCurrent(d),async()=>{
      const [scan,thread,downloads]=await Promise.all([req('/api/parts?'+q),req('/api/thread?'+q),req('/api/downloads?state=')]);
      if(!sbCutCurrent(d))return;
      const r=thread.resource;
      const job=downloads.items.find(x=>x.resource_id===r?.id && x.exists && x.state==='done');
      if(!job?.path||!r?.file_url||r.id!==sb.t.resource.id||r.file_url!==sb.t.resource.file_url||sbCutSignature(scan.shots)!==d.signature||(d.revision&&scan.shot_revision!==d.revision))
        throw Error(L(['原片或分镜已变化，需重新打开','Video or shots changed. Reopen the storyboard.']));
      const name=job.path.split(/[\\/]/).pop().replace(/[\r\n]/g,' ');
      if(d.raw!==raw||localStorage.getItem(d.key)!==raw)throw Error(L(['制作顺序已变，需重新打开','Order changed. Reopen the draft.']));
      return sbCutEDL(scan.shots,order,fps,name);
    });
    if(saved && sbCutCurrent(d))$('sbCutStatus').textContent=L(['已导出剪辑清单','Edit list exported']);
  }catch(err){if(sbCutCurrent(d)&&err.name!=='AbortError')errIn($('sbCutStatus'),err.message);}
  finally{if(sbCutCurrent(d)){d.exporting=false;ndsCutCount(d);}}
};
async function sbOpen(r) {
  if (dlgThread.open) dlgThread.close();
  if (view !== 'sb') sbFrom = view;
  ndsReleaseShots();sbCutClose();
  put($('sbView'),ndsIcon('timer')+W('读取分镜…','Loading storyboard…'));
  sb = { ref: { platform: r.platform, kind: r.kind, id: r.id } };
  tab('sb');
  await sbLoad();
}
async function sbLoad() {
  const target=sb, generation=teamPageGeneration;
  const q = new URLSearchParams(sb.ref);
  const [v, t] = await Promise.all([req('/api/parts?' + q).catch(e => ({ error: e.message })), fetch('/api/thread?' + q).then(x => x.json()).catch(() => ({}))]);
  if(sb!==target||generation!==teamPageGeneration||view!=='sb')return;
  if (v.error) return put($('sbView'), `<div class="empty">${esc(v.error)}</div>`);
  Object.assign(sb, { v, t, rc: v.recipes.find(x => x.media === 'video') });
  sbRender();
}
function sbRender() {
  const { v, t, rc, ref } = sb, it = t.item || {}, res = t.resource;
  const q = new URLSearchParams(ref), cols = rc?.types.shot.cols || [];
  const shots = v.items.filter(x => x.recipe === 'shots' && x.type === 'shot'), hooks = v.items.filter(x => x.recipe === 'shots' && x.type === 'hook'), asks = v.items.filter(x => x.recipe === 'shots' && x.type === 'ask');
  const dur = +v.video?.dur || v.shots.at(-1)?.t1 || 0;
  // 节拍：模型把镜头按内容分段、每段一个作用，带依据与原话（原话已核对过在语音里）；没有节拍的旧结果仍按每镜的作用连
  const bts = v.items.filter(x => x.recipe === 'shots' && x.type === 'beat'), kind = v.items.find(x => x.recipe === 'shots' && x.type === 'kind')?.fields.what;
  const beatList = bts.map(b => `<p class="sb-bt${IND_BEAT.test(b.fields.role || '') ? '' : ' dim'}" onclick="sbSeek(${b.at.t0})" title="${L(['跳到这一段', 'Jump to this beat'])}"><b>${esc(b.fields.role)} <span>${fmtDur(b.at.t0)}</span></b><small>${esc(b.fields.why || '')}${b.quote ? ` · ${W('「', '“')}${esc(b.quote)}${W('」', '”')}` : ''}</small></p>`).join('');
  // 按句切行后连续几行常是同一个作用，只在作用变了的地方记一个节拍
  const beats = shots.filter((x, i) => IND_BEAT.test(x.fields.role || '') && x.fields.role !== shots[i - 1]?.fields.role).map(x => `<span>${esc(x.fields.role)} <b>${fmtDur(x.at.t0)}</b></span>`).join('<i>→</i>');
  const idx = x => v.items.indexOf(x);
  // 列按视频类型来（配方 2.0 kinds[].cols）：讲解类没有「必须出现」
  const kc = Object.values(rc?.kinds || {}).find(k => kind && [k.name.zh, k.name.en].includes(kind))?.cols;
  const order = shots.length ? ['size', 'role', 'line', 'visual', 'must'] : ['line'], col = id => (!kc || kc.includes(id)) && cols.find(c => c.id === id);
  // 同一画面组（按句切的行共用一个画面）的截图合成一格，显示这一组最后一刻（画得最全）；
  // 看图写的列（画面、必须出现）也只在组里第一行显示，其余行留空（只有一张图，逐行写的只是重复或台词换个说法）
  const rows = sbRows(shots, v.shots), gOf = i => rows.length === v.shots.length ? v.shots[i]?.grp : null;
  const span = i => { const g = gOf(i); if (g == null) return 1; if (i && gOf(i - 1) === g) return 0; let n = 1; while (gOf(i + n) === g) n++; return n; };
  // 「作用」一列按节拍合并成一格，点击改的是这个节拍
  const beatOf = x => bts.find(b => b.at.shot <= x.at.shot && x.at.shot <= b.at.to);
  const roleCell = (x, i) => {
    const b = rows.length === v.shots.length && beatOf(x);
    if (!b) return null;
    if (b.at.shot !== x.at.shot && i) return '';
    const n = rows.slice(i).filter(y => y.at.shot <= b.at.to).length;
    return `<td rowspan="${n}" class="c-role sb-rb" onclick="sbEdit(this, ${idx(b)}, 'role')" title="${esc(b.fields.why || L(['点击修改', 'Click to edit']))}">${esc(b.fields.role)}</td>`;
  };
  const nSb = Math.max(shots.length, v.shots.length);
  const title=v.video?.title||it.title||it.text||W('原视频','Source video');
  const more=wkMore(`${rows.length?`<button type="button" class="ghost" onclick="ndsShotView(true)">${W('编辑镜头表格','Edit shot table')}</button>`:''}
    ${v.shots.length&&(v.shot_revision||res?.file_url)&&resumeAllowed()&&teamPageScope?`<button class="ghost" id="sbCutOpen" onclick="sbCutOpen()">${W('全部带入分镜','Edit all shots')}</button>`:''}
    <button class="ghost" onclick="tab('dl')">${W('查看下载','Downloads')}</button><button class="ghost" onclick="sbExport()">${W('导出表格','Export table')}</button><button class="ghost" onclick="sbAgent()">${W('交给我的 AI','Hand to my AI')}</button>
    <button class="ghost" ${sb.busy?'disabled':''} onclick="sbRun()">${sb.busy?W('拆解中…','Working…'):W('重新拆解','Analyze again')}</button>
    ${v.shots.length?`<button class="ghost" onclick="sbWork(this)">${W('套用改写','Make one like it')}</button>`:''}`);
  put($('sbView'), `<div class="sub-hd sb-hd" data-bar><h2 class="sub-title">${W('挑选镜头','Choose shots')}</h2>
    <div class="sub-hd-r">${more}</div></div>
    <div class="sb pane-split sb-split" id="ndsStoryboard">
      <div class="sb-l pane-box"><div class="nds-source-head"><b translate="no" title="${esc(title)}">${esc(title)}</b><span>${W('原视频','Source')} · ${fmtDur(dur)}</span></div>${res?.file_url ? `<video id="sbVid" controls playsinline preload="metadata" ${v.shots.length?`poster="/api/parts/frame?${esc(String(q))}&amp;n=1"`:''} src="${esc(res.file_url)}"></video>` : `<div class="sb-novid">${demo?.on ? L(['演示：示例只有关键帧，没有视频文件', 'Demo: sample keyframes only, no video file']) : L(['视频文件已删除，关键帧仍可查看', 'Video file gone; keyframes are still here'])}</div>`}
        <div class="nds-shot-speech" hidden><small id="ndsShotStamp"></small><p id="ndsShotLine" translate="no"></p></div>
        <div class="nds-source-foot"><button class="nds-link" onclick="openThread(sb.ref,sb.t)">${W('核对原片','Check source')} ↗</button>
          ${bts.length||beats||hooks.length||asks.length||+v.video?.comments?`<button class="nds-link" aria-expanded="false" onclick="this.setAttribute('aria-expanded',this.getAttribute('aria-expanded')!=='true')">${W('节奏与分析','Beats and insights')}⌄</button>`:''}
          <span>${esc(platName(ref.platform))} · ${L([`${nSb} 镜`,`${nSb} shots`])}</span></div>
        <div class="sb-lb">
        ${bts.length ? `<div class="sb-box"><h3>${L(['节奏', 'Rhythm'])}<small class="sb-cn">${kind ? L([`${esc(kind)}类 · `, `${esc(kind)} · `]) : ''}${L([`${bts.length} 段`, `${bts.length} beats`])}</small></h3>${beatList}</div>`
          : beats ? `<div class="sb-box"><h3>${L(['节奏', 'Rhythm'])}</h3><div class="sb-beats">${beats}</div></div>` : ''}
        ${hooks.length ? `<div class="sb-box"><h3>${L(['前 30 秒的钩子', 'Hook in the first 30s'])}</h3>${hooks.map(h => `<p class="sb-bt" onclick="sbSeek(${h.at.t0 ?? 0})" title="${L(['跳到这一镜', 'Jump to this shot'])}"><b>${esc(h.fields.what)}</b>${h.fields.why || h.quote ? `<small>${esc(h.fields.why || '')}${h.quote ? ` · ${W('「', '“')}${esc(h.quote)}${W('」', '”')}` : ''}</small>` : ''}</p>`).join('')}</div>` : ''}
        ${asks.length || +v.video?.comments ? `<div class="sb-box"><h3>${L(['评论里的需求', 'Comment asks'])}<small class="sb-cn">${L([`${+v.video?.comments || 0} 条评论`, `${+v.video?.comments || 0} comments`])}</small></h3>${asks.length ? '' : `<p><small>${L(['无反复出现的需求', 'No recurring asks'])}</small></p>`}${asks.map(a => `<p><b>${esc(a.fields.what)}</b><small>${esc(a.fields.count || '')}${a.quote ? ` · ${W('「', '“')}${esc(a.quote)}${W('」', '”')}` : ''}</small></p>`).join('')}</div>` : ''}</div>
      </div>
      <div class="pane-box sb-rbox">${ndsShotPanel(rows,q,res)}<div class="sb-r"><table class="sb-tb"><thead><tr><th>#</th><th>${L(['截图', 'Frame'])}</th><th>${L(['时间', 'Time'])}</th>${order.map(id => col(id) ? `<th class="c-${id}">${esc(L([col(id).zh, col(id).en]))}</th>` : '').join('')}</tr></thead>
        <tbody>${rows.map((x, i) => `<tr class="${IND_BEAT.test(x.fields.role || '') ? 'beat' : ''}"><td class="n">${x.at.shot}</td>
          ${span(i) ? `<td rowspan="${span(i)}" class="sb-pic"><img src="/api/parts/frame?${q}&n=${rows[i + span(i) - 1].at.shot}" alt="" loading="lazy" onclick="sbSeek(${x.at.t0})" title="${L(['跳到这一镜', 'Jump to this shot'])}"></td>` : ''}
          <td class="t">${fmtDur(x.at.t0)}<small>${Math.max(0, x.at.t1 - x.at.t0).toFixed(1)}s</small>${col('size') && x.fields.size ? `<small class="sb-sz">${esc(x.fields.size)}</small>` : ''}</td>
          ${order.map(id => col(id) ? `${id === 'role' && roleCell(x, i) != null ? roleCell(x, i) : (id === 'visual' || id === 'must') && !span(i) ? `<td class="c-${id}"></td>` : x.cut ? `<td class="c-${id}">${esc(x.fields[id] || '')}</td>` : `<td class="c-${id}" onclick="sbEdit(this, ${idx(x)}, '${id}')" title="${L(['点击修改', 'Click to edit'])}">${esc(x.fields[id] || '')}</td>`}` : '').join('')}</tr>`).join('')}</tbody></table>
        ${shots.length ? '' : `<div class="empty">${v.shots.length ? L(['画面、景别、作用待补全', 'Frame, shot size and role to fill in'])
          : L(['暂无镜头表', 'No shot list yet'])}</div>`}</div></div></div>`);
  ndsMountShots(rows);
}
// 分镜表的行：以切好的镜头为准，模型 / 你的 AI 填过的那镜用它的列；没填的只有截图、时间和转写的台词（cut = 不能就地改）
function sbRows(shots, cut) {
  if (!cut?.length) return shots;
  // 台词：转写比这镜的模型结果 / 你改过的更新时用转写（只转写、没跑模型）；否则用模型的——它按常用语与字幕改过错字
  return cut.map((c, i) => { const x = shots.find(x => x.at.shot === i + 1 && Math.abs(x.at.t0 - c.t0) < 0.05); return x ? (c.speech && (c.speech_at || 0) > (x.updated || 0) ? { ...x, fields: { ...x.fields, line: c.speech } } : x) : { cut: true, at: { shot: i + 1, t0: c.t0, t1: c.t1 }, fields: { line: c.speech || '' } }; });
}
// 镜头截图悬停放大（分镜表、详情拆解栏），点一下照旧跳到这一镜
// 在工作台上打开详情、拆完关掉：没切页面也要重算（「最近拆过」等）
dlgThread.addEventListener('close', () => { prRestoreAnchor(); thCite = null; if (view === 'ov' && ind) indHome(); });
document.addEventListener('mouseover', e => {
  const img = e.target.closest?.('.sb-tb td img, .th-parts img.tp-f');
  let p = $('sbPeek');
  if (!img) { p?.classList.remove('on'); return; }
  if (!p) { p = Object.assign(document.createElement('img'), { id: 'sbPeek', className: 'sb-peek', alt: '' }); }
  const host = [...document.querySelectorAll('dialog[open]')].pop() || document.body;   // 详情弹窗里要放进弹窗才盖得住
  if (p.parentNode !== host) host.append(p);
  p.src = img.src;
  const r = img.getBoundingClientRect(), w = Math.min(420, innerWidth * 0.4);
  const h = w * (img.naturalHeight / img.naturalWidth || 16 / 9);
  const left = r.right + 12 + w < innerWidth ? r.right + 12 : Math.max(8, r.left - 12 - w);
  Object.assign(p.style, { left: left + 'px', top: Math.max(8, Math.min(innerHeight - h - 8, r.top + r.height / 2 - h / 2)) + 'px', width: w + 'px' });
  p.classList.add('on');
});
function sbSeek(t) {
  const v = $('sbVid');
  if (v) { v.currentTime = t; v.play?.().catch(() => {}); }
}
async function sbEdit(td, i, id) {
  const active=sb,generation=teamPageGeneration;const live=()=>active===sb&&generation===teamPageGeneration&&view==='sb'&&td.isConnected;
  const x = sb.v.items[i], c = sb.rc.types[x.type].cols.find(c => c.id === id);
  const val = await askPop(td, { title: L([c.zh, c.en]), value: x.fields[id] || '', area: ['visual', 'line'].includes(id), ok: L(['保存', 'Save']) });
  if (val == null) return;
  if(!live())return;
  const r = await post('/api/parts/edit', { id: x.id, fields: { [id]: val } });
  if(!live())return;
  if (r.error) return toast(r.error);
  sbLoad();
}
// 重拆：配了什么跑什么，不弹框、不跳设置。
// 台词 = 语音转写（本机或在线）；画面 / 景别 / 作用 = 对话模型。都没配只提示一句
async function sbRun() {
  const [c, a] = await Promise.all([req('/api/llm').catch(() => ({})), req('/api/asr/local').catch(() => null)]);
  const asr = a?.mode === 'local' ? !!a.models?.find(x => x.id === a.model)?.ready : !!c.asr_model;
  if (!asr && !(c.base_url && c.model)) return toast(L(['未配置转写或对话模型', 'No speech or chat model set up']));
  if (asr) await sbSpeech();
  if (!(c.base_url && c.model)) return;
  const m = await kbModel(L(['该视频每个镜头的关键帧、标题和评论', 'Each shot\'s keyframe, the title and comments of this video']));
  if (!m) return;
  sb.busy = true; sbRender();
  try {
    const x = await postJ('/api/parts/run', { ...sb.ref, recipe: 'shots', ...m });
    toast(L([`拆出 ${x.saved} 条` + (x.dropped ? `，${x.dropped} 条原话不符已丢弃` : ''), `${x.saved} parts` + (x.dropped ? `, ${x.dropped} dropped` : '')]));
  } catch (e) { toast(e.message); }
  sb.busy = false;
  sbLoad();
}
// 用当前的转写设置（本机或在线）重新转写这条视频的台词，写回每一镜
async function sbSpeech() {
  const url = $('sbVid')?.src;
  if (!url) return toast(L(['无视频文件，无法转写', 'No video file to transcribe']));
  if (await asrGate(L(['取消', 'Cancel'])) !== 'ready') return;
  sb.busy = true; sbRender();
  try {
    const x = await req('/api/parts/speech?' + new URLSearchParams(sb.ref), { method: 'POST', headers: { 'content-type': 'audio/wav' }, body: await tpWav(url) });
    if (x.rows) await shotRows(sb.ref, url, x.rows).catch(e => toast(e.message));
    toast(L([`已转写：${x.shots} 镜有台词`, `Transcribed: ${x.shots} shots have speech`]));
  } catch (e) { toast(L(['转写失败：', 'Transcription failed: ']) + e.message); }
  sb.busy = false;
  sbLoad();
}
async function sbAgent() {
  const ref = `nuttle:${sb.ref.platform}/${sb.ref.kind}/${sb.ref.id}`;
  await navigator.clipboard.writeText(L([`用囤囤鼠的 start_parts（recipe 填 shots）把 ${ref} 拆成镜头表，拆完用 submit_parts 交回`, `Use Nuttle's start_parts with recipe "shots" to turn ${ref} into a shot list, then hand it back with submit_parts`]));
  toast(L(['已复制，可发送给你的 AI', 'Copied — paste it to your AI']));
}
async function sbExport() {
  const r = await post('/api/parts/export', sb.ref);
  if (r.error) return toast(r.error);
  toast(L([`已导出 → ${r.file}`, `Exported → ${r.file}`]));
  openExports();
}
