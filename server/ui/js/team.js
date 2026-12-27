// ── 团队（第一期、第二期）：项目 / 团队资料 / 成员。内容在本机解开；同一页面规范：左列表右详情、拍板用按钮。
// 第二期：事项上改状态、派单、交回、验收、知悉、申请看原话都是一条改动，提出人那台确认前先显示「等确认」
let tm = null, tmCur = null, tmTab = 'pj', tmSel = null, tmBusy = false, tmObj = null;
const tmFetch = async () => (tm = await fetch('/api/teams').then(r => r.json()).catch(() => tm));
const tmTeam = () => (tm?.teams || []).find(t => t.id === tmCur) || (tm?.teams || [])[0] || null;
const tmWho = (nick, left) => (nick ? `<bdi translate="no">${esc(nick)}</bdi>` : '') + (left ? L(['（已离开）', ' (left)']) : '');
// 署名跟着最初分享的人（离开了也是他，标「已离开」）；负责人可能已移交给所有者
const tmFrom = o => o.sharer_nick ? tmWho(o.sharer_nick, o.sharer_left) : tmWho(o.owner_nick, o.owner_left);
async function tmLoad() {
  const generation = teamPageGeneration;
  await tmFetch();
  if (generation !== teamPageGeneration) return;
  tmRender();
  if (!tm?.signed_in || tmBusy) return;
  // 打开页面时向官网取一轮（邀请、新共享）；先画缓存，回来再重画
  tmBusy = true; $('tmBody').setAttribute('aria-busy', 'true');
  const r = await post('/api/teams', { refresh: true }).catch(e => ({ error: e.message }));
  if (generation !== teamPageGeneration) return;
  tmBusy = false; $('tmBody').removeAttribute('aria-busy');
  if (r.error) tm.err = r.error; else tm = r;
  tmRender();
}
const TM_CORP_ACTIONS = { create:['新建项目','Create project'], convert:['转为企业资产','Convert to corporate asset'], edit:['编辑项目','Edit project'], item_add:['新增事项','Add item'], status:['更改状态','Change status'], assign:['派单','Assign'], hand_back:['交回结果','Hand back'], accept:['验收','Accept'], ack:['知悉','Acknowledge'], members:['设置参与人','Set people'], handoff:['移交负责人','Hand off'], handoff_accept:['接收移交','Accept handoff'], handoff_cancel:['取消移交','Cancel handoff'], recover:['安排接管','Arrange recovery'], archive:['归档项目','Archive'] };
function tmCorpContext(team, obj = null) { return { team, obj, namespace:tm?.namespace, generation:teamPageGeneration }; }
function tmCorpLive(c) {
  if(c.generation!==teamPageGeneration||c.namespace!==tm?.namespace||teamNeedsReopen)return false;
  if(c.transferDialog)return tmTransferLive(c.transferDialog,c.transferSeq);
  return !!((view==='tm'&&$('page-tm')?.offsetParent&&tmTeam()?.id===c.team&&(!c.obj||tmSel===c.obj))||(view==='wk'&&$('page-wk')?.offsetParent&&wkTm===c.team+'/'+c.obj));
}
function tmCorpKey() { return [...crypto.getRandomValues(new Uint8Array(32))].map(n=>n.toString(16).padStart(2,'0')).join(''); }
function tmCorpRecords(){
  const rows=new Map((tm?.corporate_operations||tm?.corporate_pending||[]).map(r=>[r.request_id,{...r}]));
  for(const a of tmCorpAttempts.values())if(a.namespace===tm?.namespace){const previous=rows.get(a.request_id);rows.set(a.request_id,{...previous,request_id:a.request_id,team_id:a.team,object_id:previous?.object_id||a.obj,action:a.action,state:previous?.state||'unknown',created:a.created,client_unknown:true})}
  return [...rows.values()].sort((a,b)=>b.created-a.created);
}
async function tmCorpSend(c, body) {
  if (!tmCorpLive(c)) return null;
  const ledgerObj=c.ledgerObj||body.id||null;
  const slot=c.namespace+'/'+c.team+'/'+body.action+'/'+(body.id||'');
  if(body.action!=='retry'&&[...tmCorpAttempts.values()].some(a=>a.namespace===c.namespace&&a.team===c.team&&(a.obj||null)===ledgerObj)){toast(L(['该操作结果待核对，先在操作记录中核对原操作','Check the original outcome in Operations before submitting another command']));return null}
  const key = body.request_id || tmCorpKey();
  if(body.action!=='retry') {
    const bytes=await crypto.subtle.digest('SHA-256',new TextEncoder().encode(JSON.stringify(body)));if(!tmCorpLive(c))return null;
    const fingerprint=[...new Uint8Array(bytes)].map(n=>n.toString(16).padStart(2,'0')).join('');
    tmCorpAttempts.set(slot,{namespace:c.namespace,team:c.team,obj:ledgerObj,action:body.action,request_id:key,fingerprint,created:Math.floor(Date.now()/1000)});tmCorpSaveAttempts();
  }
  let r=null,status=0,error='';
  try {const response=await fetch('/api/teams',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({corporate:{...body,team:c.team,request_id:key,confirm:true}})});status=response.status;r=await response.json();if(!response.ok||r.error){error=r.error||L(['请求未完成','Request failed']);r=null}else if(!r.corporate_result?.ok){error=L(['未能确认操作结果','Could not confirm the outcome']);r=null}}
  catch(e){error=e.message}
  if (!tmCorpLive(c)) return null;
  if (!r) {
    if(status>=400&&status<500&&status!==429)tmCorpClearAttempt(key);
    toast('✗ '+error);
    const state = await fetch('/api/teams').then(r=>r.ok?r.json():null).catch(()=>null);
    if (!tmCorpLive(c))return null;if(state)tm=state;
    if(view==='tm')tmRender();else if(view==='wk')wkTmPage();
    return null;
  }
  tmCorpClearAttempt(key);tm=r;loadHome();
  if (r.corporate_result?.id && body.action === 'create') {tmSel=r.corporate_result.id;tmCur=c.team;}
  if (view==='tm')tmRender(); else if(view==='wk')wkRefresh();
  toast(r.refresh_error ? L(['操作已提交，刷新失败：','Submitted; refresh failed: '])+r.refresh_error : L(['已提交','Submitted']));
  return r;
}
async function tmCorpPending(anchor,team=tmTeam()?.id) {
  const t=(tm?.teams||[]).find(t=>t.id===team);if(!t)return;
  const objects=new Set([tmObj?.meta?.obj,...(tmObj?.meta?.parts||[]).map(p=>p.obj)]);
  const rows=tmCorpRecords().filter(x=>x.team_id===t.id&&(view!=='wk'||objects.has(x.object_id)));
  const html='<div class="tm-rows"><div class="mini-list">'+rows.map(x=>`<div class="set-row"><span><b>${L(TM_CORP_ACTIONS[x.action]||['原操作','Original action'])}</b><small class="sub">${esc(fmtAgo(x.created))} · ${esc(oneLang(x.error)||L(x.state==='done'?['已提交','Submitted']:x.state==='rejected'?['未生效','Not applied']:['结果待核对','Outcome unknown']))}</small></span>${x.client_unknown||x.state==='pending'?`<button class="mini" onclick="paDone(null);tmCorpRetry(${jsq(x.request_id)},${jsq(x.team_id)},${jsq(x.object_id||'')},this)">${L(['核对结果','Check outcome'])}</button>`:''}</div>`).join('')+'</div></div>';
  await askPop(anchor,{title:L(['项目操作记录','Project operations']),html:rows.length?html:L(['暂无待核对操作','No operations to check']),actions:[['close',L(['关闭','Close'])]]});
}
async function tmCorpRetry(key,team,obj,anchor,context=null) {
  const frame=tmObj?.team===team?tmObj.meta:null;
  if(!context&&view==='wk'&&(!frame||obj!==frame.obj&&!(frame.parts||[]).some(p=>p.obj===obj)))return;
  const c=context||tmCorpContext(team,view==='wk'?frame.obj:null);if(!tmCorpLive(c))return;
  const ok=await askPop(anchor,{title:L(['核对原操作？','Check the original operation?']),msg:L(['使用原编号和原内容，已完成的操作不会重复执行','Uses the original ID and content; completed operations are not repeated.']),actions:[['no',L(['取消','Cancel'])],['yes',L(['核对／重试','Check / retry']),'pri']]});
  if(ok!=='yes'||!tmCorpLive(c))return;
  const r=await post('/api/teams',{corporate:{action:'inspect',request_id:key}}).catch(e=>({error:e.message}));if(!tmCorpLive(c))return;if(r.error)return toast('✗ '+r.error);
  const found=r.corporate_inspection;tm=r;
  if(!found?.found){const clear=await askPop(anchor,{title:L(['没有本机结果记录','No local outcome record']),msg:L(['无法由本机确认是否提交。先核对项目列表，再决定是否重新操作。','This computer cannot confirm whether it was submitted. Check the project list before deciding to submit again.']),actions:[['no',L(['保留提示','Keep reminder'])],['yes',L(['已核对，清除此提示','Checked — clear reminder']),'pri']]});if(clear==='yes'&&tmCorpLive(c))tmCorpClearAttempt(key)}
  else if(found.state==='done'||found.state==='rejected'){tmCorpClearAttempt(key);if(found.state==='done'&&found.action==='create'&&view==='tm'&&(tm.teams||[]).some(t=>t.id===team&&(t.projects||[]).some(p=>p.obj===found.receipt?.id))){tmCur=team;tmSel=found.receipt.id}toast(found.state==='done'?L(['原操作已提交，不会再次执行','The original operation was submitted; it will not run again']):found.error||L(['原操作未生效','The original operation was not applied']))}
  else if(tm.corporate_writable)return tmCorpSend(c,{action:'retry',request_id:key});
  else toast(L(['当前只读，原操作保留待核对','Read-only now; the original operation remains pending']));
  if(tmCorpLive(c)){if(view==='tm')tmRender();else if(view==='wk')wkTmPage();}
}
let tmTransferState=null;
Object.assign(TM_CORP_ACTIONS,{transfer_start:['申请转为企业项目','Request corporate ownership'],transfer_approve:['确认本人贡献','Confirm my contribution'],transfer_reject:['拒绝归属申请','Decline ownership request'],transfer_cancel:['撤回归属申请','Withdraw ownership request'],transfer_commit:['确认企业归属','Confirm corporate ownership']});
const TM_TRANSFER_STATES={collecting:['等待来源人确认','Waiting for contributors'],ready:['全部同意 · 待最终确认','All agreed · final confirmation needed'],committed:['已转为企业项目','Converted to a corporate project'],rejected:['来源人已拒绝','Declined by a contributor'],cancelled:['已撤回','Withdrawn'],expired:['申请已过期','Request expired'],stale:['项目已变化 · 需重新申请','Project changed · start a new request']};
function tmTransferReset(){tmTransferState=null;const d=$('drTmTransfers');if(d?.open)d.close();}
$('drTmTransfers').addEventListener('close',()=>{tmTransferState=null;});
function tmTransferLive(s,seq=s?.seq){return !!s&&tmTransferState===s&&s.seq===seq&&$('drTmTransfers').open&&s.namespace===tm?.namespace&&s.generation===teamPageGeneration&&!teamNeedsReopen&&view===s.view&&(view==='tm'?tmTeam()?.id===s.team:wkTm===s.frame);}
function tmTransferContext(s){return {...tmCorpContext(s.team,view==='wk'?tmObj?.meta?.obj:null),transferDialog:s,transferSeq:s.seq,ledgerObj:s.row?.root||s.root};}
function tmTransferName(s,root){return tmObjectMeta(s.team,root)?.title||L(['项目 ', 'Project '])+root.slice(-6);}
async function tmTransferOpen(team,root=null,id=null){
  if(tm?.realm!=='enterprise')return;
  const s={team,root,id,page:1,activeOnly:true,namespace:tm.namespace,generation:teamPageGeneration,view,frame:wkTm,seq:0,row:null,list:[],busy:false,error:''};tmTransferState=s;
  $('tmTransferTitle').textContent=L(['项目归属确认','Project ownership']);drOpen('drTmTransfers');await tmTransferLoad(id);
}
async function tmTransferLoad(id=null,page=null){
  const s=tmTransferState;if(!s)return;if(page!==null)s.page=page;if(!id||s.row?.id!==id)s.row=null;s.id=id;s.seq++;s.busy=true;s.error='';tmTransferRender();const seq=s.seq;
  const body=id?{action:'transfer_get',team:s.team,id}:{action:'transfer_list',team:s.team,page:s.page,size:20,active_only:s.activeOnly};
  const r=await post('/api/teams',{corporate:body}).catch(e=>({error:e.message}));
  if(!tmTransferLive(s,seq))return;s.busy=false;
  if(r.error)s.error=r.error;else if(id)s.row=r;else{s.row=null;s.list=r.list||[];s.total=r.total||0;}
  tmTransferRender();
}
function tmTransferRender(){
  const s=tmTransferState;if(!s)return;const row=s.row,t=(tm?.teams||[]).find(t=>t.id===s.team),who=user=>tmWho(t?.members?.find(m=>m.user===user)?.nick||'#'+user);
  let html='';
  if(s.error)html+=`<p class="danger-t" role="alert">${esc(oneLang(s.error))}</p><button class="mini" onclick="tmTransferLoad(${s.id?jsq(s.id):'null'})">${L(['重新读取','Reload'])}</button>`;
  if(s.busy)html+=`<p class="sub" role="status">${L(['正在读取归属申请…','Loading ownership requests…'])}</p>`;
  if(!s.id){
    html+=`<div class="seg"><button class="${s.activeOnly?'act':''}" onclick="tmTransferState.activeOnly=true;tmTransferLoad(null,1)">${L(['待确认','Pending'])}</button><button class="${!s.activeOnly?'act':''}" onclick="tmTransferState.activeOnly=false;tmTransferLoad(null,1)">${L(['全部记录','All requests'])}</button></div>`;
    const rows=s.root?s.list.filter(r=>r.root===s.root):s.list;
    html+=rows.length?`<div class="mini-list">${rows.map(r=>`<div class="set-row"><span><b translate="no">${esc(tmTransferName(s,r.root))}</b><small class="sub">${L(TM_TRANSFER_STATES[r.state]||['状态未知','Unknown status'])} · ${who(r.initiator)}</small></span><button class="mini" onclick="tmTransferLoad(${jsq(r.id)})">${L(['查看申请','View request'])}</button></div>`).join('')}</div>`:s.error||s.busy?'':`<p class="sub">${L(['暂无符合条件的归属申请','No matching ownership requests'])}</p>`;
    html+=tmPager(s.page,s.total||0,n=>`tmTransferLoad(null,${n})`,s.busy);
  }else if(row){
    html+=`<button type="button" class="pf-back" onclick="tmTransferLoad()">‹ ${L(['申请列表','Requests'])}</button><h3 translate="no">${esc(tmTransferName(s,row.root))}</h3><p>${L(TM_TRANSFER_STATES[row.state]||['状态未知','Unknown status'])}</p>${['collecting','ready'].includes(row.state)?`<p class="sub">${L(['有效期至 ','Expires '])}${fmtAt(row.expires)}</p>`:''}`;
    html+=`<div class="mini-list">${(row.parts||[]).map(p=>`<div class="set-row"><span><b translate="no">${esc(tmObjectMeta(s.team,p.id)?.title||L(['贡献部分 ', 'Contribution '])+p.id.slice(-6))}</b><small class="sub">${who(p.owner)}${p.owner===tm.me?L([' · 我',' · me']):''}</small></span><span class="stt ${p.decision==='approved'?'on':''}">${L(p.decision==='approved'?['已同意','Agreed']:['待确认','Pending'])}</span></div>`).join('')}</div>`;
    if(row.preview_error)html+=`<p class="sub danger-t">${esc(row.preview_error)}</p>`;
    if(row.local_preview?.length){html+=`<h3>${L(['核对我贡献的内容','Review my contribution'])}${tmTip(['来源人确认后才转为企业资产，不带聊天原话', 'Becomes a company asset after the source confirms; no chat quotes'])}</h3>`+row.local_preview.map(p=>`<details><summary translate="no">${esc(p.data.name)} · ${L([`${p.data.items?.length||0} 项事项`,`${p.data.items?.length||0} items`])}</summary><p translate="no">${esc(p.data.goal||'')}</p><ul>${(p.data.items||[]).map(i=>`<li translate="no">${esc(i.title)} <span class="sub">${esc(L(WK_ST[i.status]||[i.status,i.status]))}</span></li>`).join('')}</ul><p class="sub">${L(['保留目标、事项和历史，不带聊天原话', 'Keeps goals, items and history; no chat quotes'])}</p></details>`).join('');}
  }
  put($('tmTransferBody'),html);
  const actions=[];const active=row&&['collecting','ready'].includes(row.state),mine=(row?.parts||[]).filter(p=>p.owner===tm.me),writable=tm.corporate_writable;
  if(!s.id&&s.root&&tmObjectMeta(s.team,s.root)?.mine&&writable&&!s.list.some(r=>r.root===s.root&&['collecting','ready'].includes(r.state)))actions.push(`<button class="pri" onclick="tmTransferWrite('transfer_start')">${L(['发起归属确认','Start ownership request'])}</button>`);
  if(active){
    if(row.initiator===tm.me||mine.some(p=>p.decision==='approved'))actions.push(`<button class="mini" onclick="tmTransferWrite('transfer_cancel')">${L(['撤回申请','Withdraw request'])}</button>`);
    if(mine.length)actions.push(`<button class="mini danger-t" onclick="tmTransferWrite('transfer_reject')">${L(['拒绝申请','Decline request'])}</button>`);
    if(mine.some(p=>p.decision==='pending')&&row.preview_hash&&writable)actions.push(`<button class="pri" onclick="tmTransferWrite('transfer_approve')">${L(['确认我贡献的内容','Confirm my contribution'])}</button>`);
    if(row.state==='ready'&&row.initiator===tm.me&&writable)actions.push(`<button class="pri" onclick="tmTransferWrite('transfer_commit')">${L(['确认转为企业项目','Confirm corporate ownership'])}</button>`);
  }
  if(row?.state==='committed')actions.push(`<button class="mini" onclick="tmTransferOpenProject()">${L(['打开企业项目','Open corporate project'])}</button>`);
  const pending=tmCorpRecords().find(r=>r.team_id===s.team&&r.object_id===(row?.root||s.root)&&(r.state==='pending'||r.client_unknown));
  if(pending)actions.push(`<button class="mini" onclick="tmTransferRetry(${jsq(pending.request_id)})">${L(['核对原操作','Check original operation'])}</button>`);
  put($('tmTransferFoot'),actions.join('').replaceAll('<button ',s.busy||s.error?'<button disabled ':'<button '));
}
async function tmTransferWrite(action){
  const s=tmTransferState;if(!tmTransferLive(s)||s.busy||s.error)return;const row=s.row,c=tmTransferContext(s);
  const body=action==='transfer_start'?{action,id:s.root,base:tmObjectMeta(s.team,s.root)?.ver}:{action,id:row.id,graph_hash:row.graph_hash,...(action==='transfer_approve'?{preview_hash:row.preview_hash}:{})};
  const descriptions={transfer_start:['各来源负责人需分别确认。全部同意后仍需最终确认，当前项目不会立即改变。','Each contributor must confirm. A final confirmation is required after everyone agrees; the project does not change yet.'],transfer_approve:['仅确认刚才预览的本人协作内容；个人原件、聊天原话和群聊授权保持独立。','Confirm only your reviewed collaboration content. Personal originals, chat quotes and chat permissions stay separate.'],transfer_commit:['全部来源已经同意。现在整体转为企业项目，保留编号、署名和协作历史。','All contributors agreed. Convert the whole project while retaining IDs, attribution and collaboration history.'],transfer_reject:['拒绝后本次申请结束，已暂存的内容清除；原项目不变。','Declining ends this request and clears staged content; the original project stays.'],transfer_cancel:['撤回后本次申请结束，已暂存的内容清除；原项目不变。','Withdrawal ends this request and clears staged content; the original project stays.']};
  s.busy=true;tmTransferRender();const yes=await askPop($('tmTransferFoot'),{title:L(TM_CORP_ACTIONS[action]),msg:L(descriptions[action]),actions:[['no',L(['取消','Cancel'])],['yes',L(TM_CORP_ACTIONS[action]),['transfer_cancel','transfer_reject'].includes(action)?'danger':'pri']]});
  if(!tmTransferLive(s,c.transferSeq))return;s.busy=false;if(yes!=='yes'){tmTransferRender();return;}
  s.busy=true;tmTransferRender();const result=await tmCorpSend(c,body);if(!tmTransferLive(s,c.transferSeq))return;s.busy=false;
  if(result?.corporate_result?.transfer)await tmTransferLoad(result.corporate_result.transfer);else{tmTransferRender();}
}
async function tmTransferRetry(key){const s=tmTransferState;if(!tmTransferLive(s))return;const id=s.id;await tmCorpRetry(key,s.team,s.row?.root||s.root,$('tmTransferFoot'),tmTransferContext(s));if(tmTransferLive(s))await tmTransferLoad(id);}
async function tmTransferOpenProject(){const s=tmTransferState;if(!tmTransferLive(s)||!s.row)return;const root=s.row.root,team=s.team,generation=teamPageGeneration,namespace=tm.namespace;tmTransferReset();const r=await tmAct({refresh:true});if(!r||generation!==teamPageGeneration||namespace!==tm?.namespace)return;tmCur=team;tmSel=root;tmTab='pj';tab('tm');}
