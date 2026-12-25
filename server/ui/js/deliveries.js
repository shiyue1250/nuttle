let dvCurrent=null;
function dvActive(d) {
  return dvCurrent===d && $('deliverySheet').open && d.generation===teamPageGeneration && d.scope===teamPageScope?.namespace;
}
async function dvOpen(id,pid,version=0,seed=null) {
  if(!resumeAllowed() || !(id>0 && pid>0)) return;
  const d=dvCurrent={id,pid,seed,generation:teamPageGeneration,scope:teamPageScope?.namespace,locked:!!version};
  $('dvTitle').textContent=L([`事项 #${id} · 交付与验收`,`Item #${id} · Deliveries & review`]);
  $('dvClose').setAttribute('aria-label',L(['关闭','Close']));
  put($('dvPanel'),L(['正在读取…','Loading…']));$('dvError').textContent='';
  $('deliverySheet').showModal();
  try {
    const [r,links,live]=await Promise.all([postJ('/api/work/item',{id,project_id:pid,delivery:'list'}),dvSources(d),dvItem(d)]);
    if(!dvActive(d)) return;
    d.rows=r.versions;d.requirement=r.requirement;d.links=links;d.liveItem=live;
    if(!Array.isArray(d.rows) || version && !d.rows.some(v=>v.version===version && v.decision==='accepted')) throw Error(L(['无法核对该版本','This version could not be verified']));
    dvRender(d,seed&&d.rows[0]?.decision!=='review'?0:version || d.rows[0]?.version || 0);
    if(seed&&d.rows[0]?.decision==='review')$('dvError').textContent=W('已有版本待验收，需先核对该版本','The previous version is still in review');
  } catch(err) {if(dvActive(d)) { put($('dvPanel'),''); $('dvError').textContent=err.message; }}
}
function dvRender(d,version) {
  if(!dvActive(d))return;
  const latest=d.rows[0], item=d.rows.find(v=>v.version===version);
  const state={review:L(['待验收','In review']),returned:L(['已退回','Returned']),accepted:L(['已验收','Accepted'])};
  const editing=!item, next=(latest?.version||0)+1;
  d.key=resumeKey(`delivery:${d.pid}:${d.id}:${editing?'draft':version}`);
  let draft={};try{draft=JSON.parse(localStorage[d.key]||'{}')}catch{}
  const canReview=!d.locked && item && item===latest && item.decision==='review';
  const open=(item?.checks||[]).filter(c=>c.state!=='pass').length;
  $('deliverySheet').classList.toggle('wide',!!item?.checks?.length);
  const button=(n,label)=>`<button type="button" class="${version===n?'act':''}" aria-pressed="${version===n}" onclick="dvRender(dvCurrent,${n})">${label}</button>`;
  const when=t=>esc(new Date(t*1000).toLocaleString());
  const tabs=d.locked?'':d.rows.map(v=>button(v.version,`V${v.version} · ${state[v.decision]}`)).join('')+
    (latest?.decision!=='review'?button(0,L([`撰写 V${next}`,`Write V${next}`])):'');
  $('dvError').textContent='';
  put($('dvPanel'),`<div class="dv-scroll">${tabs?`<div class="dv-tabs"><div class="seg-pill">${tabs}</div></div>`:''}`+
    dvFacts(d,item)+(editing ? dvDraft(d,draft,latest) :
    `<div class="sub">V${item.version} · ${state[item.decision]} · ${when(item.submitted_at)}${item.piece?` · ${W('成品','Piece')} <button type="button" class="nds-link" onclick="pcOpen(${item.piece.id})">${esc(item.piece.title)}${item.piece.version?' V'+item.piece.version:''}</button>`:''}</div><article class="dv-doc" translate="no">${esc(item.body)}</article>`+dvChecks(item,canReview)+
    (item.reviewed_at?`<b>${esc(item.reviewer)} · ${when(item.reviewed_at)}</b><p translate="no">${esc(item.comment)}</p>`:''))+
    `</div><div class="dv-ft">`+(canReview?`<div class="dv-by"><label>${L(['验收人署名（本机记录）','Reviewer name (local record)'])}<input id="dvName" maxlength="80" oninput="dvSave()" value="${esc(draft.name||'')}"></label>
       <label>${L(['验收意见，退回时必填','Comments, required for return'])}<textarea id="dvComment" rows="1" maxlength="2000" oninput="dvSave()">${esc(draft.comment||'')}</textarea></label></div>`:'')+
    `<footer>${editing?`<button id="dvSubmit" class="btn-ok" onclick="dvAct('submit')">${L([`提交 V${next}`,`Submit V${next}`])}</button>`:
      canReview?`<button id="dvReturn" class="ghost-pill" onclick="dvAct('return')">${L(['退回未通过项','Return unpassed items'])}</button><button id="dvAccept" class="btn-ok" onclick="dvAct('accept')" ${open?`disabled title="${L([`还有 ${open} 项检查未通过`,`${open} checks not passed yet`])}"`:''}>${L([`验收 V${version}`,`Accept V${version}`])}</button>`
      :item?.decision==='accepted'&&item.piece?.id?`<button class="btn-ok" onclick="pcOpen(${item.piece.id})">${L(['查看上线效果 →','View outcome →'])}</button>`:''}</footer></div>`);
}
// 逐项验收（NDS 28）：验收条件一行一项；只有执行方自检的算「未核实」；补检不升版本，首检保留；退回时只退勾选的失败项
const dvCheckName={pass:['已通过','Passed'],unknown:['未核实','Unverified'],fail:['需修正','Needs fix']};
function dvChecks(item,canReview){
  const cs=item.checks||[];
  if(!cs.length)return '';
  const d=dvCurrent, ok=cs.filter(c=>c.state==='pass').length, bad=cs.some(c=>c.state==='fail');
  if(d.sel==null||!cs[d.sel])d.sel=Math.max(0,cs.findIndex(c=>c.state!=='pass'));
  const tone=c=>c.state==='pass'?'n':c.state==='fail'?'f':'w', icon=c=>c.state==='pass'?'check':c.state==='fail'?'alert':'timer';
  const cell=(k,v,t,on='')=>`<button type="button" class="dv-cell"${on?` onclick="${on}"`:' disabled'}><span>${k}</span><b class="${t}">${v}</b></button>`;
  const eff=item.piece?.id?cell(L(['业务效果','Outcome']),L(['查看效果','View']),'',`pcOpen(${item.piece.id})`):cell(L(['业务效果','Outcome']),L(['尚未观察','Not observed']),'');
  const left=`<div class="dv-sum">${cell(L(['执行','Execution']),L(['已完成','Done']),'')}${cell(L(['独立验收','Independent check']),ok===cs.length?L(['已通过','Passed']):bad?L(['需修正','Needs fix']):L(['未核实','Unverified']),ok===cs.length?'':bad?'f':'w')}${eff}</div>
    <div class="dv-ck-hd"><b>${L(['交付检查','Checks'])}</b><span class="sub">${ok} / ${cs.length} ${L(['通过','passed'])}</span></div>
    ${cs.map((c,i)=>{const r=(c.receipts||[]).at(-1);
      const hint=c.carried?L(['沿用上一版的回执','Carried over from the previous version']):r?(r.by==='independent'?L(['独立检查','Independent']):L(['仅有执行方自检','Self-check only'])):L(['暂无回执','No receipt yet']);
      return `<button type="button" class="dv-ck${i===d.sel?' on':''}" onclick="dvCurrent.sel=${i};dvRender(dvCurrent,${item.version})">${ndsIcon(icon(c))}<span class="grow"><b translate="no">${esc(c.name)}</b><small>${hint}</small></span><span class="tg ${tone(c)}">${L(dvCheckName[c.state]||dvCheckName.unknown)}</span>${ndsIcon('next')}</button>`;}).join('')}`;
  const c=cs[d.sel], r=(c.receipts||[]).at(-1), ind=[...(c.receipts||[])].reverse().find(x=>x.by==='independent');
  const when=t=>t?esc(new Date(t*1000).toLocaleString(L(['zh-CN','en-US']),{month:'short',day:'numeric',hour:'2-digit',minute:'2-digit'})):'';
  const row=(k,v)=>`<div class="dv-kv"><span>${k}</span><b>${v}</b></div>`;
  const note=c.state==='pass'?['check',L(['已计入通过','Counted as passed']),c.carried?L(['上一版已验证，这一版未改动这一项','Verified in the previous version and unchanged here']):L(['独立检查已给出通过回执','An independent check has passed this item'])]
    :c.state==='fail'?['alert',L(['修正后须重新核对','Must be re-checked after the fix']),L(['只退回这一项，其余已通过的检查保留','Only this item goes back; passed checks are kept.'])]
    :['help',L(['暂不计入通过','Not counted yet']),r?L(['只有执行方自检，缺独立检查的回执','Only a self-check so far; an independent receipt is missing.']):L(['暂无检查回执','No receipt yet'])];
  const first=c.first&&c.first!==c.state?row(L(['首检','First check']),L(dvCheckName[c.first]||dvCheckName.unknown)):'';
  const acts=!canReview?'':c.state==='fail'?`<button class="ghost-pill" onclick="dvCheck(${d.sel})">${L(['记录检查','Record check'])}</button><button class="btn-ok" onclick="dvReturnOne(${d.sel})">${L([`只退回「${c.name}」`,`Return only "${c.name}"`])}</button>`
    :c.state==='unknown'?`<button class="btn-ok" onclick="dvCheck(${d.sel})">${L(['补做独立检查','Add an independent check'])}</button>`
    :`<button class="ghost-pill" onclick="dvCheck(${d.sel})">${L(['记录检查','Record check'])}</button>`;
  const right=`<div class="dv-ck-hd"><b>${L(['验收依据','Evidence'])}</b><span class="tg ${tone(c)}">${L(dvCheckName[c.state]||dvCheckName.unknown)}</span></div>
    <h3 translate="no">${esc(c.name)}</h3>
    ${r?.evidence?`<div class="dv-ex"><small>${L(['核对记录','Check record'])} · V${item.version}</small><p translate="no">${esc(r.evidence)}</p></div>`:''}
    ${row(L(['检查方','Checked by']),r?esc(r.checker||'—'):L(['尚未指定','Not assigned']))}
    ${row(L(['最近回执','Latest receipt']),r?`${r.by==='independent'?L(['独立','Independent']):L(['自检','Self'])} · ${L(dvCheckName[r.result==='pass'?'pass':'fail'])}${r.at?' · '+when(r.at):''}`:'—')}
    ${row(L(['独立回执','Independent receipt']),ind?`${esc(ind.checker||'')}${ind.at?' · '+when(ind.at):''}`:L(['尚未收到','Not received']))}${first}
    <div class="dv-note ${tone(c)}">${ndsIcon(note[0])}<span><b>${note[1]}</b><small>${note[2]}</small></span></div>
    <div class="dv-ck-act">${acts}</div>`;
  return `<div class="dv-split"><div>${left}</div><div class="dv-ev">${right}</div></div>`;
}
// 只退回选中的一项：理由在弹窗里写（预填），验收人沿用署名
async function dvReturnOne(i){
  const d=dvCurrent,c=d?.rows[0]?.checks?.[i];
  if(!c)return;
  const why=await askPop(null,{title:L([`只退回「${c.name}」`,`Return only "${c.name}"`]),msg:L(['已通过的检查保留，下一版只重新核对这一项','Passed checks are kept; the next version only re-checks this item.']),area:true,value:L([`「${c.name}」未通过，需修正后重新交回`,`"${c.name}" failed. Please fix and resubmit.`]),ok:L(['退回','Return'])});
  if(!why?.trim())return;
  dvAct('return',{failed:[i],comment:why.trim(),asked:true});
}
async function dvCheck(i){
  const d=dvCurrent;
  if(!dvActive(d)||d.busy)return;
  const item=d.rows[0],c=item?.checks?.[i];
  if(!c)return;
  // 一个弹窗：结论 + 检查方 + 依据
  const pick=await askPop(null,{title:c.name,html:`<p class="sub">${L(['只有独立检查能让此项通过；执行方自检单独留档','Only an independent check passes an item; self-checks are kept separately'])}</p>
    <input id="dvCkWho" maxlength="80" placeholder="${L(['检查方：姓名或助理名','Checked by: person or assistant'])}" value="${esc($('dvName')?.value.trim()||'')}">
    <textarea id="dvCkWhy" rows="3" maxlength="2000" placeholder="${L(['依据：核对了什么、对照的材料（可留空）','Evidence: what was checked, against what (optional)'])}"></textarea>`,
    options:[['independent:pass',L(['独立检查 · 通过','Independent · pass'])],['independent:fail',L(['独立检查 · 不通过','Independent · fail'])],['self:pass',L(['执行方自检 · 通过','Self-check · pass'])],['self:fail',L(['执行方自检 · 不通过','Self-check · fail'])]],ok:L(['记录','Record'])});
  const checker=$('dvCkWho')?.value.trim(),evidence=$('dvCkWhy')?.value.trim()||'';
  if(!pick)return;
  if(!checker)return toast(L(['尚未填写检查方','Enter who checked it']));
  const [how,result]=pick.split(':');
  d.busy=true;
  try{
    const r=await postJ('/api/work/item',{id:d.id,project_id:d.pid,delivery:'check',version:item.version,check:i,result,by:how,checker,evidence});
    if(!dvActive(d))return;
    d.rows=r.versions;dvRender(d,item.version);
  }catch(e){if(dvActive(d))$('dvError').textContent=e.message;}
  finally{d.busy=false;}
}
function dvSave() {
  const d=dvCurrent;
  if(!dvActive(d))return;
  try {
    const content=$('dvBody')?.value;
    if(content===''){localStorage.removeItem(d.key);return}
    const origin=content&&d.origin?{...d.origin,text:undefined}:undefined;
    localStorage[d.key]=JSON.stringify({body:content,name:$('dvName')?.value,comment:$('dvComment')?.value,origin});
  }
  catch {$('dvError').textContent=L(['无法保存草稿，需保留副本','Draft unavailable. Keep a copy.']);}
}
async function dvAct(action,opt={}) {
  const d=dvCurrent;
  if(!dvActive(d)||d.busy||d.locked)return;
  const version=d.rows[0]?.version||0, body=$('dvBody')?.value.trim(),reviewer=$('dvName')?.value.trim(),comment=opt.comment||$('dvComment')?.value.trim(),piece=+$('dvPiece')?.value||undefined;
  if(action==='submit'?!body:!reviewer||action==='return'&&!comment){
    $('dvError').textContent=L(['需填写交付内容或验收人，退回时需说明原因','Enter delivery text or a reviewer. A return requires a reason.']);return;
  }
  const n=action==='submit'?version+1:version;
  const label={submit:L(['提交','Submit']),return:L(['退回','Return']),accept:L(['验收','Accept'])}[action];
  if(!opt.asked&&!await askPop(null,{title:L([`确认${label}事项 #${d.id} 的 V${n}？`,`${label} V${n} of item #${d.id}?`]),input:false,ok:label}))return;
  d.busy=true;
  const controls=$('dvPanel').querySelectorAll('button,textarea,input');
  controls.forEach(x=>x.disabled=true);
  try {
    let r;
    if(action==='submit'&&d.origin){
      const src=d.origin,ctx=dsContext(src.k);
      if(!ctx||src.room!==ctx.room||!d.requirement)throw Error(W('返回原会话重新核对，或解除来源关联','Return to the original conversation to review, or unlink the source'));
      r=await dsApi(ctx,'delivery.submit',{id:src.id,op:src.op,index:src.index,item:d.id,project:d.pid,body,version,expected_requirement:d.requirement,approved:true,piece_id:piece});
    }else r=await postJ('/api/work/item',{id:d.id,project_id:d.pid,delivery:action,version,body,reviewer,comment,expected_requirement:action==='submit'?d.requirement:undefined,piece_id:action==='submit'?piece:undefined,
      failed:action==='return'?opt.failed:undefined});
    if(!dvActive(d))return;
    if(r.versions?.[0]?.version!==n) throw Error(L(['回执待核对，需重新打开','Reopen to verify the result']));
    localStorage.removeItem(d.key);
    d.rows=r.versions;d.requirement=r.requirement;d.seed=null;d.origin=null;
    d.links=await dvSources(d);if(!dvActive(d))return;
    dvRender(d,n);fuRefresh();
  } catch(err) {if(dvActive(d))$('dvError').textContent=err.message;}
  finally {d.busy=false;controls.forEach(x=>x.disabled=false);}
}
