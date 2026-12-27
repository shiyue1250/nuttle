function dvReference(d,key){
  const it=d.liveItem;
  return it?.events?.find(row=>row.id===key.id&&row.ref_id===key.ref_id&&row.platform===key.platform&&row.msg_ts===key.msg_ts);
}
function dvQuoteList(d,req){
  if(!req.sources?.length)return '';
  const rows=req.sources.map(key=>{
    const row=dvReference(d,key);
    if(!row)return dsNote(W('原始记录已不可用','This source is no longer available.'));
    const jump=key.platform===WK_P&&d.liveItem.chat_id&&!['ai_start','ai_done'].includes(row.kind);
    return `<div class="ds-box"><small>${esc(dsTime(key.msg_ts))}</small>${dsLong(row.quote||W('未保存文字摘录','No text excerpt saved'))}${jump?`<button class="ghost-pill" type="button" onclick="dvSource(${Number(key.id)})">${W('查看群聊原话','Open message')} ›</button>`:''}</div>`;
  });
  return `<details><summary>${W('核对原话与依据','Check references')}</summary><div class="ds-stack">${rows.join('')}</div></details>`;
}
async function dvItem(d){
  const pg=await req('/api/work/project?id='+d.pid);
  if(pg?.project?.id===d.pid)d.pieces=pg.pieces||[];
  return pg?.project?.id===d.pid?pg.items?.find(it=>it.id===d.id&&it.project_id===d.pid&&!it.dismissed):null;
}
async function dvSource(id){
  const d=dvCurrent;if(!dvActive(d))return;
  let it;
  try{it=await dvItem(d);}catch(e){if(dvActive(d))$('dvError').textContent=e.message;return;}
  if(!dvActive(d))return;
  const old=d.liveItem?.events?.find(x=>x.id===id);
  const row=old&&dvReference({liveItem:it},old);
  if(!row||it.chat_id!==d.liveItem.chat_id||row.platform!==WK_P){
    $('dvError').textContent=W('原话已不可用','Source unavailable');return;
  }
  $('deliverySheet').close();dsClose();
  if($('drFuCard').open)drClose('drFuCard');
  if(wxShown()&&wxConvoU===it.chat_id){wxJumpTo={ts:row.msg_ts,text:row.quote||'',id:row.ref_id};wxJump(wxRecMsgs)}
  else wxGoto(it.chat_id,row.msg_ts,row.quote||'',row.ref_id);
}
async function dvFocusReceipt(k,t){
  await dsOpen(k,'job',{id:t.job,i:t.index});
  if(!ds||ds.page.doc?.id!==t.job)return;
  const node=$('dsBody').querySelector('[data-ds-result="'+Number(t.attempt)+'"]');
  if(!node||ds.page.doc.branches[t.index]?.attempts?.[t.attempt]?.op!==t.op){
    $('dsAlert').textContent=W('无法核对该版本','This version could not be verified');return;
  }
  const earlier=node.closest('details'),body=$('dsBody');
  if(earlier){earlier.classList.add('ds-jump');earlier.open=true}
  node.tabIndex=-1;
  body.scrollTop+=node.getBoundingClientRect().top-body.getBoundingClientRect().top-8;
  node.focus({preventScroll:true});
  earlier?.classList.remove('ds-jump');
}
function dvFacts(d,item){
  const r=item?item.requirement:d.requirement;
  if(!r?.title)return item?dsNote(W('历史版本未保留验收条件','No criteria snapshot was saved for this version')):'';
  const facts=[r.owner,r.due,r.sources?.length?W('原话与依据 ','References ')+r.sources.length:''].filter(Boolean);
  const link=item?d.links?.find(a=>a.version===item.version):null;
  let html=`<div class="dv-facts"><b>${esc(r.title)}</b><div class="sub">${esc(facts.join(' · '))}</div><div class="dv-crit"><span class="sub">${W('验收条件','Acceptance criteria')}</span><ul>${(r.criteria||W('尚未填写','Not specified')).split(/\n|；|;/).map(x=>x.trim()).filter(Boolean).map(x=>`<li>${esc(x)}</li>`).join('')}</ul></div>`;
  html+=dvQuoteList(d,r);
  if(item&&r.criteria!==d.requirement?.criteria)html+=dsNote(W('这是提交时的条件。当前事项的条件已有修改。','These were the submitted criteria. The current item has changed.'));
  if(link){
    html+=`<button class="ghost-pill" onclick="dvReceipt(${Number(item.version)})">${esc(link.member)} · V${Number(link.attempt)+1} · ${link.changed?W('编辑后交付','Edited'):W('原文交付','Original')} ›</button>`;
  }
  return html+'</div>';
}
async function dvReceipt(version){
  const d=dvCurrent;if(!dvActive(d))return;
  const t=d.links?.find(a=>a.version===version);
  if(!t)return;
  try{
    if($('dsPanel').open)dsClose();
    if(t.room==='personal')return dvFocusReceipt('bc',t);
    if(t.room===dsLocation('as'))return dvFocusReceipt('as',t);
    const info=await resumeRead();
    if(!dvActive(d))return;
    const row=info.rows.find(r=>r.page==='as'&&`project:${encodeURIComponent(r.pid)}:${encodeURIComponent(r.sid)}`===t.room);
    if(!row)throw Error(W('原会话不可用','Original conversation unavailable'));
    if(!(await askOk(W('返回该项目会话查看来源？','Go to the original project conversation?'),W('打开会话','Open the chat'))))return;
    $('deliverySheet').close();dsClose();if($('drFuCard').open)drClose('drFuCard');
    agData=ses.ag=info.ag;pj=info.projects;asOpen(row.pid,row.sid);
    if(dsLocation('as')===t.room)return dvFocusReceipt('as',t);
  }catch(e){if(dvActive(d))$('dvError').textContent=e.message}
}
async function dvSources(d){
  const ctx=dsContext('bc');if(!ctx)return [];
  const info=await dsApi(ctx,'delivery.sources',{item:d.id,project:d.pid}).catch(()=>null);
  return info?.versions||[];
}
function dvDraft(d,draft,latest){
  const request=d.seed,stored=draft.origin;
  const hasBody=typeof draft.body==='string'&&(!!draft.body||stored);
  const same=stored&&request&&stored.op===request.op&&stored.id===request.id;
  d.origin=(hasBody?stored:request)||null;
  const disabled=!!(hasBody&&request&&!same);
  const x=d.origin;
  const body=hasBody?draft.body:(request?.text??latest?.body??'');
  const hint=disabled?dsNote(W('已保留先前草稿。可先提交它，或清空后再选择协作结果。','An earlier draft was kept. Submit it or clear it before choosing a collaboration result.')):'';
  return hint+(x?`<div class="ds-row"><span class="ds-grow">${W('关联来源','Source')} · ${esc(x.name)} V${Number(x.n)+1}</span><button class="ghost-pill" onclick="dvDetach()">${W('解除关联','Unlink')}</button></div>`:'')+
    `<label>${W('本次交付内容','Delivery text')}<textarea id="dvBody" rows="10" maxlength="60000" oninput="dvSave()">${esc(body)}</textarea></label>`+
    (d.pieces?.length?`<label>${W('关联成品（记下提交时的版本）','Linked piece (records its current version)')}<nt-select id="dvPiece"><option value="">${W('不关联','None')}</option>${d.pieces.map(p=>`<option value="${p.id}">${esc(p.title||'#'+p.id)}</option>`).join('')}</nt-select></label>`:'');
}
function dvDetach(){
  const d=dvCurrent;
  if(!dvActive(d)||d.busy)return;
  d.seed=null;d.origin=null;dvSave();dvRender(d,0);
}
function dsInitSave(d,p){
  const a=p.doc.branches[p.i].attempts[p.n];
  p.form={op:a.op,text:a.text,title:p.doc.title+' · '+a.name+' V'+(p.n+1),piece:a.piece,project:''};
}
function dsSaveOutput(d,p){
  const f=p.form;
  if(p.compare){
    const attempts=p.doc.branches[p.i].attempts;
    const earlier=attempts.slice(0,p.n).map((a,i)=>({...a,n:i})).reverse().find(a=>a.text);
    return [W('对比交付','Compare deliveries'),(earlier?dsTitle('V'+(earlier.n+1))+dsLong(earlier.text):dsNote(W('此前没有已交付的版本','No previous delivery')))+dsTitle('V'+(p.n+1))+dsLong(f.text),dsBtn(W('返回','Back'),'back')];
  }
  const form=p.link?dsPick(W('关联到项目','Link to project'),'project',f.project,[['',W('选择项目','Select project')],...(p.projects||[]).map(q=>[q.id,q.name])]):dsField(W('成品标题','Draft title'),'title',f.title);
  const c=p.draft;
  if(p.link){
    const state=c.status==='published'?W('已发布','Published'):c.status==='ready'?W('待发','Ready'):W('草稿','Draft');
    const meta=[state,c.version?'V'+c.version:'',W('引用 ','References ')+c.refs].filter(Boolean).join(' · ');
    return [W('关联项目','Link project'),form+dsTitle(W('当前成品','Current piece')+' · '+c.title)+dsNote(meta)
      +dsLong(c.body||W('正文为空','Empty body'))+dsNote(W('仅关联这份成品，保留编辑和验收状态','Link this piece and keep its edits and review status')),
      dsBtn(W('确认关联','Link project'),'save-output',true)];
  }
  return [W('另存成品','Save as draft'),form+dsTitle(W('当前交付版本','Delivery version')+' V'+(p.n+1))+dsLong(f.text)
    +dsNote(W('只存成品草稿，不改变验收状态','Save a draft and leave acceptance unchanged')),dsBtn(W('存为草稿','Save draft'),'save-output',true)];
}
