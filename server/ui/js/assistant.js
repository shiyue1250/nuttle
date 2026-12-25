function ndsAssistant(k,inner,id=null,o={}){
  const canUse=id!=null&&(typeof id==='string'||Number.isSafeInteger(id));
  const tool=(action,icon,label)=>`<button type="button" class="nds-icon" title="${label}" aria-label="${label}" onclick="ndsReplyAction('${k}',this,'${action}')">${ndsIcon(icon)}</button>`;
  const foot=(o.foot||'')+(canUse?`<span class="nds-answer-tools">${tool('reply','reply',W('引用回复','Quote reply'))}${resumeAllowed()&&teamPageScope?tool('save','keep',W('存为成品草稿','Save as draft')):''}${tool('copy','copy',W('复制原文','Copy text'))}</span>`:'');
  return `<div class="bt-bm nds-answer${o.same?' same':''}"${canUse?` data-message="${esc(String(id))}"`:''}><span class="bt-av">${o.same?'':k==='bc'?nutMark(21):agMark(o.agent,21)}</span><div class="bt-bd">${inner}${foot?`<footer class="nds-answer-foot">${foot}</footer>`:''}</div></div>`;
}
async function ndsReplyAction(k,btn,act){
  const line=btn.closest('.nds-answer'),id=line?.dataset.message;
  if(!id||!line.isConnected||view!==dsPage(k))return;
  const msg=k==='as'?ses.hist?.events?.find(e=>String(e.id)===id&&e.kind==='text')?.text:bc?.items?.find(m=>String(m.id)===id&&m.role==='assistant')?.msg?.content;
  if(typeof msg!=='string'||!msg.trim())return toast(W('未读到原回复，需刷新','Refresh to load the reply'));
  if(act==='reply')return ndsInsertPrompt(k,msg.split('\n').map(s=>'> '+s).join('\n')+'\n\n');
  if(act==='copy'){
    try{await navigator.clipboard.writeText(msg);okMark(btn,W('已复制','Copied'))}catch(e){toast(e.message)}
    return;
  }
  const ctx=dsContext(k),pid=k==='as'?ses.pid:null;
  if(!ctx||btn.disabled||act!=='save')return;
  const title=await askPop(btn,{title:W('存为成品草稿','Save as draft'),value:msg.trim().split('\n')[0].replace(/^#+ */,'').slice(0,48),ok:W('保存','Save')});
  if(title==null)return;
  if(!dsValid(ctx)||view!==dsPage(k)||!btn.isConnected)return toast(W('会话已切换，未保存','Chat changed. Draft was not saved.'));
  btn.disabled=true;
  try{
    const saved=await postJ('/api/pieces',{kind:'article',title:title.trim()||W('对话摘录','Chat excerpt'),body:msg,project_id:pid||undefined});
    if(dsValid(ctx)&&view===dsPage(k))toast(W('已存入成品 · 草稿','Saved to drafts')+' #'+saved.id);
  }catch(e){if(dsValid(ctx))toast(e.message)}finally{btn.disabled=false}
}
function ndsChatPresets(k){
  return k==='bc'?[W('今天有哪些事等我决定？','What needs my decision today?'),W('整理最近一次讨论的结论','Summarize the last discussion'),W('帮我起草一份工作简报','Help me draft a work brief')]:
    [W('总结这个项目的最新进展，列出待确认的事项','Summarize progress and list open questions'),W('核对交付内容和验收条件，指出缺失的依据','Check deliverables against the acceptance criteria and flag any missing evidence'),W('按优先级列出下一步和负责人','List next steps and owners in priority order')];
}
// 回复里两处可以直接操作（Bot 与项目 AI 共用）：
// ① 你回话之前，这一轮里以「问句 + 2～6 个短选项」收尾的回复：选项可点，点了就发；末尾加「都不选」，回输入框自己写
// ② 提到 secrets/<名字>.key 的路径：旁边给「填写密钥」，人在弹窗里填，密钥不进对话
function ndsEnhance(){
  for(const feed of document.querySelectorAll('#asFeed,#bcFeed')){
    const k=feed.id==='asFeed'?'as':'bc';
    feed.querySelectorAll('.bc-a code:not([data-sk])').forEach(c=>{
      const m=c.textContent.trim().match(/secrets[\\/]([a-z0-9][a-z0-9_-]{0,40})\.key$/i);
      c.dataset.sk=m?m[1].toLowerCase():'';
      if(m)c.insertAdjacentHTML('afterend',`<button type="button" class="nds-link nds-key" onclick="ndsKeyFill(this,'${c.dataset.sk}')">${W('填写密钥','Enter key')}</button>`);
    });
    // 最后一句人话之后的每段回复都看：AI 问完常接着干活、又说一段（2026-12-22 用户：提问后面跟了一段话就点不了），没回话之前提问一直能点
    const all=[...feed.querySelectorAll('.nds-answer,.bc-u')];
    for(const a of all.slice(all.findLastIndex(e=>e.matches('.bc-u'))+1).flatMap(e=>[...e.querySelectorAll('.bc-a')])){
      const ul=a.lastElementChild;
      if(ul?.tagName!=='UL'||ul.classList.contains('nds-pick'))continue;
      const lis=[...ul.children],q=ul.previousElementSibling?.textContent.trim()||'';
      if(lis.length<2||lis.length>6||!/[?？]$/.test(q)||!lis.every(li=>li.tagName==='LI'&&!li.classList.contains('l2')&&li.textContent.trim().length<=80))continue;
      ul.classList.add('nds-pick');ul.dataset.k=k;
      lis.forEach(li=>{li.tabIndex=0;li.setAttribute('role','button')});
      ul.insertAdjacentHTML('beforeend',`<li class="none" tabindex="0" role="button">${W('都不选','None of these')}</li>`);
    }
  }
}
function ndsChoose(li){
  const k=li.parentNode.dataset.k,input=dsInput(k);
  if(view!==dsPage(k)||!input||input.disabled)return;
  if(li.classList.contains('none'))return input.focus();
  const text=li.textContent.trim();
  const from=k==='as'&&ses.crew&&li.closest('[data-from]')?.dataset.from;
  if(from){crew.to=new Set([from]);asRender();}   // 小组里：点谁的选项就是回谁
  if(input.value.trim())return ndsInsertPrompt(k,text);   // 输入框里已有草稿：不替人发，只填进去
  if(k==='bc')return bcAsk(text);
  input.value=text;input.dispatchEvent(new Event('input',{bubbles:true}));asSend();
}
async function ndsKeyFill(btn,name){
  const v=await askPop(btn,{title:W('填写密钥','Enter key')+' · '+name,placeholder:W('粘贴密钥原文','Paste the key'),password:true,ok:W('保存','Save')});
  if(v==null||!v.trim())return;
  try{await postJ('/api/secrets',{name,value:v.trim()});okMark(btn,W('已保存','Saved'))}catch(e){toast(e.message)}
}
document.addEventListener('click',e=>{const li=e.target.closest?.('ul.nds-pick>li');if(li&&!e.target.closest('a'))ndsChoose(li)});
document.addEventListener('keydown',e=>{if((e.key==='Enter'||e.key===' ')&&e.target.matches?.('ul.nds-pick>li')){e.preventDefault();ndsChoose(e.target)}});
new MutationObserver(ms=>{if(ndsEnhance.q||!ms.some(m=>m.target.closest?.('#asMain,#botPane')))return;ndsEnhance.q=1;requestAnimationFrame(()=>{ndsEnhance.q=0;ndsEnhance()})}).observe(document.documentElement,{childList:true,subtree:true});
function ndsInsertPrompt(k,text){
  const input=dsInput(k);
  if(!input||input.disabled||view!==dsPage(k))return;
  const start=input.value.length;
  input.setRangeText((start?'\n':'')+text,start,start,'end');
  input.dispatchEvent(new Event('input',{bubbles:true}));input.focus();
}
function ndsChatMore(k){
  if(!resumeAllowed()||!teamPageScope)return '';
  return `<button type="button" class="ghost" onclick="caseOpen('${k}')">${W('实操案例','Cases')}</button>`+
    (dsContext(k)?`<button type="button" class="ghost" onclick="dsOpen('${k}','history')">${W('协作记录','Activity')}</button>
      <button type="button" class="ghost" onclick="dsOpen('${k}','devices')">${W('设备与接单','Devices and requests')}</button>`:'');
}
// 点名清单：项目会话里的 @ 留给会话之间接力；只出文字的协作成员在 Bot 对话和工作流程里点名
const dsMentions=k=>k==='bc'&&dsContext(k)?`<div role="listbox" aria-label="${W('点名','Mention')}" class="ds-chooser" id="${k}DsAt" hidden></div>`:'';


function ndsJobIndex(job){
  const index=(job.participants||[]).findIndex(m=>['review','decision','offered','unconfirmed','unknown','returned','stale'].includes(m.state));
  return Math.max(0,index);
}
function dsCards(k,data){
  const jobs=data.jobs.filter(j=>!j.probe);
  if(!jobs.length)return '';
  const job=jobs[0],i=ndsJobIndex(job),members=job.participants||[],focus=members[i];
  const view=`dsOpen('${k}','job',{id:${jsq(job.id)},i:${i}})`;
  const people=members.map((m,n)=>`<button type="button" class="ds-who${m.state==='accepted'?' delivered':''}" onclick="dsOpen('${k}','job',{id:${jsq(job.id)},i:${n}})" title="${esc(m.name)} · ${esc(dsWord(m.state))}">
    <span class="nds-face">${dsFace(m.member,42)}${m.state==='accepted'?ndsIcon('check'):''}</span>
    <b class="ds-cut">${esc(m.name)}</b><span>${esc(dsWord(m.state))}</span></button>`).join('');
  const summaries=members.map((m,n)=>m.summary?`<button type="button" class="ds-answer" onclick="dsOpen('${k}','job',{id:${jsq(job.id)},i:${n}})"><strong>${esc(m.name)}</strong> ${esc(m.summary)}</button>`:'').join('');
  const label=focus?.state==='decision'?W('查看选择','Decide'):focus?.state==='review'?W('查看交付','Review'):W('查看任务','View task');
  return `<article class="ds-job">
    <div class="ds-row">${ndsIcon('fork')}<h3 class="ds-grow">${esc(job.title)}</h3>${dsBadge(job.state)}</div>
    <div class="ds-lineup">${people}</div>
    <div class="ds-row nds-job-foot">
      <button type="button" class="ds-flat" onclick="dsOpen('${k}','history')" title="${W('全部委托','All jobs')} · ${jobs.length}">${ndsIcon('list')}${W('协作过程','Activity')} ${ndsIcon('next')}</button>
      <span class="ds-grow ds-muted">${W('已验收 ','Accepted ')}${job.accepted}/${job.total}</span>
      ${summaries?`<button type="button" class="ds-flat" aria-expanded="false" onclick="ndsJobSources(this)">${W('查看依据','Evidence')}</button>`:''}
      <button type="button" class="btn-ok" onclick="${view}">${label} ${ndsIcon('arrow')}</button>
    </div>
    ${summaries?`<div class="ds-stack ds-answers" hidden>${summaries}</div>`:''}
  </article>`;
}
function ndsJobSources(btn){
  const box=btn.closest('.ds-job').querySelector('.ds-answers');
  if(!box)return;
  box.hidden=!box.hidden;
  btn.setAttribute('aria-expanded',String(!box.hidden));
  btn.textContent=box.hidden?W('查看依据','Evidence'):W('收起依据','Hide evidence');
  if(!box.hidden)box.scrollIntoView({block:'nearest'});
}
function ndsJobTask(k,rail,data){
  const box=rail?.querySelector('.tr-body:not(.bt-tkd)');
  if(!box)return;
  const job=data?.jobs?.find(j=>!j.probe&&!['accepted','ended'].includes(j.state));
  let card=box.querySelector('.nds-job-task');
  if(!job){card?.remove();return;}
  if(!card){
    card=document.createElement('button');card.type='button';card.className='tr-row nds-job-task';box.prepend(card);
  }
  const crew=data.crews.find(c=>c.id===job.crew);
  put(card,`<b class="ds-cut">${esc(job.title)}</b>${ndsIcon('next')}<span>${ndsIcon('timer')}${esc(dsWord(job.state))}${crew?' · '+esc(crew.name):''}</span>`);
  card.onclick=()=>dsOpen(k,'job',{id:job.id,i:ndsJobIndex(job)});
}
function dsMini(k,d){
  const {members,crews,policies,inbox}=d.data;
  const group=dsRoomActive(dsRoom)&&dsRoom.k===k?dsRoomGroup(dsRoom):null;
  const featured=group||crews[0];
  const rows=group?group.members.map(id=>dsMember(d,id)).filter(Boolean):members.filter(m=>m.enabled);
  const pending=inbox.filter(x=>['waiting','review','unknown'].includes(x.state)).length+policies.filter(x=>x.pending).length;
  const head=`<div class="ds-row"><b class="ds-grow">${W('协作成员','Collaborators')}</b><button type="button" class="ds-quick" onclick="dsOpen('${k}','member')" aria-label="${W('新建成员','New member')}">＋</button></div>`;
  return head+(featured?`<button type="button" class="ds-cell ds-neutral" aria-current="${!!group}" onclick="dsRoomOpen('${k}',${jsq(featured.id)})">${ndsIcon('users')}<b class="ds-grow ds-cut">${esc(featured.name)}</b> ${ndsIcon('next')}</button>`:'')+
    rows.slice(0,4).map(m=>`<div class="ds-row"><button type="button" class="ds-cell ds-grow" onclick="dsOpen('${k}','member',{id:'${m.id}'})">${dsFace(m.id,36)}<span class="ds-grow"><b class="ds-cut">${esc(m.name)}</b><span class="ds-meta ds-cut" title="${esc(m.role)}">${W('本机','Local')}</span></span></button>
    <button type="button" class="ds-mention" onclick="dsQuickAsk('${k}','${m.id}')" aria-label="${esc(W('点名','Mention')+' '+m.name)}">@</button></div>`).join('')
    +`<div class="ds-row"><button type="button" class="ds-flat" onclick="dsOpen('${k}')">${W('管理成员与工作组','Manage members')} ›</button><button type="button" class="ds-flat" onclick="dsOpen('${k}','devices')">${W('接单','Requests')}${pending?' · '+pending:''}</button></div>`;
}
