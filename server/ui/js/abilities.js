// 选中的技能：没选时是个空位，换技能只换这一处
function ndsChatSkill(k){
  if(k==='as'&&ses.crew||!resumeAllowed()||!teamPageScope)return '';
  const pick=abilityRead(CHAT[k].dk()+':skill');
  return `<span id="${k}Skill" class="nds-chat-skill">${pick?`<button type="button" onclick="abilityOpen('${k}')" title="${esc(pick.name)}">${ndsIcon('boxes')}<span>${esc(pick.name)}</span></button><button type="button" aria-label="${W('移除技能','Remove skill')}" onclick="abilityClear('${k}')">${ndsIcon('close')}</button>`:''}</span>`;
}
function abilityRefresh(k) {
  const skill=$(k+'Skill');if(skill)skill.outerHTML=ndsChatSkill(k);
}
function abilityClear(k) {
  localStorage.removeItem(CHAT[k].dk()+':skill');abilityRefresh(k);
}
function abilityStart(k,title,asPage=false) {
  ndsReleaseManaged();
  const d=abilityCtx={k,key:k?CHAT[k].dk():null,view,generation:teamPageGeneration,scope:teamPageScope?.namespace,seq:0};
  $('abilityTitle').textContent=title;
  if(!asPage)ndsLibraryReset();
  $('abilityClose').setAttribute('aria-label',L(['关闭','Close']));
  $('abilityAlert').textContent='';
  $('abilityContent').textContent=L(['正在读取…','Loading…']);
  if(asPage){
    $('abilityContent').innerHTML=`<div class="nds-skillspace"><div class="nds-empty" role="status">${W('正在读取技能…','Loading skills…')}</div></div>`;
    ndsLibraryTitle(d);
  }
  ndsShowTool($('abilityPanel'),asPage);
  return d;
}
function abilityLive(d) {
  return d===abilityCtx && $('abilityPanel').open && view===d.view && teamPageGeneration===d.generation && teamPageScope?.namespace===d.scope && (!d.k || CHAT[d.k].dk()===d.key);
}
async function abilitySource(skill) {
  const src=await req('/api/bot/skills/source?id='+encodeURIComponent(skill.id));
  if(!src.text?.trim())throw Error(L(['没有可用的技能说明','Skill instructions unavailable']));
  const hash=await crypto.subtle.digest('SHA-256',new TextEncoder().encode(src.text));
  const digest=Array.from(new Uint8Array(hash),n=>n.toString(16).padStart(2,'0')).join('');
  return {text:src.text,digest,requires:src.requires||[],missing:src.missing||[]};
}
function abilityExecutor(k) {
  return k==='bc'?'Bot':ses.ag?.sessions?.find(x=>x.id===ses.sid)?.agent || ses.agent;
}
async function abilityOpen(k,inspectId) {
  const d=abilityStart(k,L(['能力中心','Capabilities'])+' · '+abilityExecutor(k),true);
  try {
    const result=await req('/api/bot/skills?lang='+LANG);
    if(!abilityLive(d))return;
    d.items=result.items.filter(x=>x.id!=='builtin:profile');
    const last=abilityRead(d.key+':skill-log');
    $('abilityContent').innerHTML=ndsLibraryScreen(d,last);
    abilityList();$('abilityQ').focus();
    if(inspectId){
      const i=d.items.findIndex(x=>x.id===inspectId);
      if(i>=0)await abilityInspect(i);
      else $('abilityAlert').textContent=L(['原技能已移除，需重新选择','Skill removed. Choose again.']);
    }
  }catch(e){if(abilityLive(d)){
    $('abilityAlert').textContent=e.message;
    $('abilityContent').innerHTML=`<div class="nds-skillspace"><div class="nds-empty"><strong>${W('技能读取失败','Could not load skills')}</strong>
      <button class="btn-ok" onclick="abilityOpen('${k}')">${W('重试','Retry')}</button></div></div>`;
  }}
}
// Only link an explicit dispatch receipt to the original user turn. Never infer from the task title.
function tkPrompt(c){
  if(!resumeAllowed()||!teamPageScope||c?.origin!=='chat'||c.kind!=='custom'||c.target?.startsWith('sub:'))return '';
  const rows=bc?.items||[];
  const receipt=rows.find(m=>m.role==='assistant'&&Array.isArray(m.msg?.dispatch?.tasks)&&m.msg.dispatch.tasks.includes(c.id));
  const link=receipt?.msg.dispatch;
  if(!link||!Number.isSafeInteger(link.source)||link.source>=receipt.id)return '';
  const row=rows.find(m=>m.role==='user'&&m.id===link.source);
  if(!row||rows.some(m=>m.role==='user'&&m.id>row.id&&m.id<receipt.id))return '';
  const text=row.msg?.content;
  if(typeof text!=='string'||/^\s*\//.test(text))return '';
  if(link.length===undefined)return text.trim();
  if(!Number.isSafeInteger(link.length)||link.length<=0||!text.slice(link.length).startsWith('\n📎 '))return '';
  return text.slice(0,link.length).trim();
}
function methodPrompts(id){
  if(!id&&ndsManaged&&abilityLive(ndsManaged.d)){
    if(ndsLeaveManaged())abilityQuestions();
    return;
  }
  if(!resumeAllowed()||!teamPageScope)return;
  const text=id?tkPrompt((tk?.page||[]).find(t=>t.id===id)||(tk?.items||[]).find(t=>t.id===id)):'';
  if(id&&!text)return toast(L(['原提问已不可用','Original prompt unavailable']));
  abilityStart('bc',L(['我的方法 · 常用提问','My methods · Saved prompts']));
  abilityQuestions(text);
}
function abilityQuestions(seed){
  const d=abilityCtx;
  if(!abilityLive(d))return;
  ++d.seq;ndsLibraryReset();
  $('abilityClose').setAttribute('aria-label',W('关闭','Close'));
  $('abilityPanel').removeAttribute('data-workspace-page');
  if(!$('abilityPanel').matches(':modal')){
    $('abilityPanel').close();ndsShowTool($('abilityPanel'),false);
  }
  const key=resumeKey('saved-prompts'), prompts=abilityRead(key,[]);
  const input=$(d.k==='bc'?'bcIn':'asTx');
  const managed=seed!==undefined;
  if(!managed&&!input)return;
  $('abilityTitle').textContent=L(['常用提问','Saved prompts']);
  $('abilityContent').innerHTML=`${managed?'':`<div class="ability-actions"><button class="back-btn" onclick="abilityOpen('${d.k}')">‹ ${L(['返回','Back'])}</button></div>`}
    <label>${L(['提问（只存文字）','Prompt (text only)'])}<textarea id="abilityPrompt" rows="4" maxlength="5000">${esc(managed?seed:input.value)}</textarea></label>
    <div class="ability-actions go"><span id="abilitySaved" role="status"></span><button class="btn-ok" id="abilitySave">${L(['保存','Save'])}</button></div><div id="abilityPrompts"></div>`;
  const renderPrompts=()=>{
    $('abilityPrompts').innerHTML=prompts.map((v,i)=>`<div class="ability-actions"><button type="button" class="ghost-pill" data-use="${i}">${L(['填入','Insert'])}</button><span style="flex:1;overflow-wrap:anywhere">${esc(v)}</span><button type="button" class="sec-link" data-remove="${i}">${L(['移除','Remove'])}</button></div>`).join('');
  };
  renderPrompts();
  $('abilityPrompt').oninput=()=>{$('abilitySaved').textContent=$('abilityAlert').textContent='';};
  $('abilitySave').onclick=()=>{
    const text=$('abilityPrompt').value.trim();
    if(!abilityLive(d))return;
    $('abilitySaved').textContent='';
    if(!text||text.length>5000||prompts.includes(text)){
      $('abilityAlert').textContent=prompts.includes(text)?L(['已保存过','Already saved']):L(['输入 1–5000 字','Enter 1–5000 characters']);return;
    }
    try{localStorage[key]=JSON.stringify([text,...prompts]);prompts.unshift(text);renderPrompts();$('abilityAlert').textContent='';$('abilitySaved').textContent=L(['已保存','Saved']);}
    catch{$('abilityAlert').textContent=L(['保存失败','Save failed']);}
  };
  $('abilityPrompts').onclick=ev=>{
    if(!abilityLive(d))return;
    $('abilitySaved').textContent='';
    const {use,remove}=ev.target.dataset;
    if(remove!=null){const next=prompts.filter((v,i)=>i!==+remove);try{localStorage[key]=JSON.stringify(next);prompts.splice(+remove,1);renderPrompts();$('abilityAlert').textContent='';}
      catch{$('abilityAlert').textContent=L(['移除失败','Remove failed']);}return;}
    if(use==null)return;
    const tx=$(d.k==='bc'?'bcIn':'asTx');
    if((!managed&&!tx)||tx?.value.trim()||(managed&&localStorage[d.key]?.trim())||mediaBusy(d.k)||localStorage[d.key+':skill']||localStorage[d.key+':media']||(d.k==='bc'?bcAtt.length:ses.imgs.length)){
      $('abilityAlert').textContent=L(['已保留草稿、技能或附件。处理后再填入。','Your draft, skill or attachments are still here. Finish with them before inserting new text.']);return;
    }
    if(managed){
      if(!resumeAllowed()||bcBusy||bcRemote||drDirtySet.has('drSkill')){
        $('abilityAlert').textContent=L(['先完成当前操作','Finish the current action first']);return;
      }
      $('abilityPanel').close();
      for(const id of ['drTask','drSkill'])if($(id).open)drClose(id);
      if(view!=='bot')tab('bot');
      btTabSet('chat');
    }
    const dest=managed?$('bcIn'):tx;
    if(!dest||dest.value.trim()||d.generation!==teamPageGeneration||CHAT[d.k].dk()!==d.key)return toast(L(['无法填入，已保留原输入','Cannot insert. Existing input kept.']));
    dest.value=prompts[+use];chatInput(d.k,dest);$('abilityPanel').close();dest.focus();
  };
}
function abilityList() {
  const d=abilityCtx,q=$('abilityQ').value.trim().toLowerCase();++d.seq;
  if(abilityLive(d)&&$('ndsSkillView'))ndsLibraryList(d,q);
}
async function abilityInspect(i) {
  const d=abilityCtx,x=d.items[i],seq=++d.seq;
  $('abilityAlert').textContent='';
  if(!abilityLive(d)||!$('ndsSkillView')||!x)return;
  const list=$('abilityList');
  if(d.index==null)d.position=list.scrollTop;
  d.index=i;
  list.parentElement.classList.add('nds-reading-skill');
  $('ndsSkillView').hidden=false;
  $('ndsSkillView').textContent=W('正在读取技能说明…','Loading skill instructions…');
  $('abilityList').querySelectorAll('[data-skill-index]').forEach(el=>el.setAttribute('aria-current',String(+el.dataset.skillIndex===i)));
  try{
    const [src,vs]=await Promise.all([abilitySource(x),x.id.startsWith('builtin:')?null:req('/api/bot/skills/versions?id='+encodeURIComponent(x.id)).catch(()=>null)]);
    if(!abilityLive(d)||seq!==d.seq)return;
    if(!$('ndsSkillView'))return;
    // 版本号与技能抽屉一致（本机第 N 版）；依赖缺了就不让用于本轮 / 拆成流程（NDS 29 dependency）
    const ver=vs?.versions?.length?(vs.versions.find(v=>v.digest===src.digest)||vs.versions.at(-1)).version:0,lack=src.missing.length>0;
    $('ndsSkillView').scrollTop=0;
    $('ndsSkillView').innerHTML=`<div class="nds-library-top"><button type="button" class="sec-link" onclick="ndsLibraryReturn()">‹ ${W('全部技能','Skill list')}</button>
        <button type="button" class="nds-link" id="ndsSkillAdjust" ${x.on?'':'disabled'}>${ndsIcon('sliders')} ${W('工作组适配','Adapt for a group')}</button></div>
      <h3 translate="no">${esc(x.name)}</h3>
      <p class="sub"><span title="SHA-256 ${src.digest.slice(0,12)}">${esc(x.cat||'')}${ver?` · v${ver}`:''}</span>${ver?` · <button type="button" class="nds-link" onclick="skVersions(${jsq(x.id)})">${W('版本记录','Versions')}</button>`:``}</p>
      ${src.requires.length?`<div class="sk-deps"><span class="sub">${L(['依赖','Requires'])}</span>${src.requires.map(r=>`<span class="tg ${src.missing.includes(r)?'f':'g'}" translate="no">${esc(r)}${src.missing.includes(r)?' · '+L(['缺少','missing']):''}</span>`).join('')}</div>${lack?`<p class="sub">${L(['安装缺少的命令并加入 PATH 后，重新打开本页即可使用','Install the missing commands and add them to PATH, then reopen this page'])}</p>`:''}`:''}
      <div class="sk-md" translate="no" tabindex="0">${x.desc?`<div class="lead">${esc(x.desc)}</div>`:''}${skMd(src.text)}</div>
      <footer class="nds-use-skill"><button id="abilityWorkflow" class="ghost-pill" ${x.on&&!lack?'':'disabled'}>${W('拆成工作流程','Import as workflow')}</button>
      <button id="abilityChoose" class="btn-ok" title="${esc(d.k==='as'?L(['发送说明和输入，不会自动运行脚本或附加文件','Sends the instructions and your input; no scripts run and no files attach automatically']):L(['授权和审批仍会单独确认','Permissions and approvals are still confirmed separately']))}" ${x.on&&x.cmd&&!lack?'':'disabled'}>${!x.on?L(['已停用','Disabled']):lack?L(['缺少依赖','Missing requirements']):L(['用于本轮','Use this turn'])}</button></footer>`;
    if(innerWidth<=840)$('ndsSkillView').scrollIntoView({block:'start'});

    $('ndsSkillAdjust').onclick=()=>{
      if(abilityLive(d)&&seq===d.seq&&x.on)ndsLibraryRoute('rule',{id:x.id,name:x.name,digest:src.digest});
    };
    $('abilityWorkflow').onclick=()=>{
      if(abilityLive(d)&&seq===d.seq&&x.on&&!lack)ndsLibraryRoute('import',{name:x.name,text:src.text,origin:{id:x.id,digest:src.digest}});
    };
    $('abilityChoose').onclick=()=>{
      if(!abilityLive(d)||seq!==d.seq||lack)return;
      try{localStorage[d.key+':skill']=JSON.stringify({id:x.id,cmd:x.cmd,name:x.name,executor:abilityExecutor(d.k),digest:src.digest});}
      catch{$('abilityAlert').textContent=L(['无法保存选择','Could not save selection']);return;}
      $('abilityPanel').close();abilityRefresh(d.k);
    };
  }catch(e){if(abilityLive(d)&&seq===d.seq){
    $('abilityAlert').textContent=e.message;
    if($('ndsSkillView'))$('ndsSkillView').innerHTML=`<div class="nds-empty"><button type="button" class="nds-link" onclick="ndsLibraryReturn()">‹ ${W('全部技能','Skill list')}</button><strong>${W('说明读取失败','Could not read instructions')}</strong><button type="button" class="btn-ok" onclick="abilityInspect(${i})">${W('重试','Retry')}</button></div>`;
  }}
}
async function abilityPrepare(k,text) {
  const key=CHAT[k].dk(), generation=teamPageGeneration, value=localStorage[key+':skill'];
  if(abilityBusy.has(key))return;
  abilityBusy.add(key);
  try {
    const pick=JSON.parse(value), tx=$(k==='as'?'asTx':'bcIn'), attachments=[...(k==='as'?ses.imgs:bcAtt)];
    const list=await req('/api/bot/skills?lang='+LANG);
    const item=list.items.find(x=>x.id===pick.id && x.on && x.cmd===pick.cmd);
    if(!item)throw Error(L(['技能已停用或移除，需重新选择','Skill disabled or removed. Choose again.']));
    if(k==='as'){
      const ag=await req('/api/agent');
      const conn=ag.projects.find(x=>x.id===ses.conn && (ses.pid==null||x.project_id===ses.pid));
      if(!conn || (ses.sid?!ag.sessions.some(x=>x.id===ses.sid && x.project===conn.id && x.agent===pick.executor):!conn.agents.includes(pick.executor)))throw Error(L(['当前执行者不可用','Executor unavailable']));
    }
    const src=await abilitySource(item);
    if(src.digest!==pick.digest || pick.executor!==abilityExecutor(k))throw Error(L(['版本或执行者已变，需重新核对','Version or executor changed. Review again.']));
    const nowFiles=k==='as'?ses.imgs:bcAtt;
    if(generation!==teamPageGeneration||key!==CHAT[k].dk()||!tx?.isConnected||tx.value.trim()!==text||localStorage[key+':skill']!==value||attachments.length!==nowFiles.length||attachments.some((a,i)=>a!==nowFiles[i])||!resumeAllowed()||
       (k==='bc'?(bcBusy||view!=='bot'||btTab!=='chat'||bcAtt.some(a=>a.kind!=='img')):(ses.sending||view!=='as')))throw Error(L(['输入、附件或位置已变。核对后重试，Bot 技能仅支持图文。','The input, attachments or destination changed. Review and retry. Bot skills accept text and images only.']));
    if(!(await askOk(L([`将本轮输入、${attachments.length} 个附件和技能「${pick.name}」交给 ${pick.executor}？`,`Send this turn, ${attachments.length} attachments and “${pick.name}” to ${pick.executor}?`]))))return;
    const content=k==='bc'?`/${pick.cmd} ${text}`:`${text}\n\n${L(['本轮技能说明','Instructions for this turn'])} · ${item.name} · ${pick.digest.slice(0,12)}\n${src.text}`;
    return {content,finish:ok=>{
      try{
        localStorage[key+':skill-log']=JSON.stringify({...pick,ok,at:Date.now()});
        if(ok&&localStorage[key+':skill']===value)localStorage.removeItem(key+':skill');
        if(generation===teamPageGeneration&&CHAT[k].dk()===key)abilityRefresh(k);
      }catch{}
    }};
  }catch(e){if(generation===teamPageGeneration)toast(e.message);}
  finally{abilityBusy.delete(key);}
}
