async function dsTaskRead(d,p){
  const model=await dsApi(d,'task.model').catch(()=>null);
  if(!dsLive(d))return;
  if(p.model!==model?.model)p.checked='';
  p.model=model?.model||'';
  p.modelMissing=!model;
  if(p.chat){
    const rows=(await req('/api/bot/chat?limit=200'))?.items||[];
    const last=rows.filter(m=>m.role==='user').at(-1);
    const row=rows.find(m=>m.id===p.id&&m.role==='user');
    if(!row)throw Error(W('原提问已不可用','The original question is unavailable'));
    p.card={title:W('原问题','Original question'),status:row.pending?.kind==='chat_error'?'failed':'changed',summary:dsSafeTip(row.pending?.message)};
    p.prompt=typeof row.msg?.content==='string'&&!wfSecret(row.msg.content)?row.msg.content:'';
    p.retry=p.card.status==='failed'&&last?.id===row.id;
    p.tools=[];
  }else{
    const card=await dsApi(d,'task.inspect',{id:p.id});
    if(!dsLive(d))return;
    p.card=card;
    p.prompt=Object.hasOwn(card,"original")?(card.original||""):tkPrompt(card);
    if(wfSecret(p.prompt))p.prompt='';
    const entries=await req('/api/bot/runs?task_id='+encodeURIComponent(p.id)).catch(()=>null);
    p.tools=Array.isArray(entries?.list)?entries.list.map(t=>({id:t.run_id,state:t.status,model:t.model})):null;
  }
  p.form??={answer:''};
}
const dsRuns={completed:['已完成','Completed'],failed:['失败','Failed'],running:['执行中','Running'],queued:['排队中','Queued'],cancelled:['已取消','Cancelled'],waiting:['待答复','Waiting']};
function dsRecover(d,p){
  const c=p.card;
  const done=c.status==='done',failed=c.status==='failed';
  const state=done?W('完成','Done'):failed?W('未完成','Failed'):c.status==='waiting'?W('待答复','Waiting'):c.status==='changed'?W('已更新','Updated'):c.status==='dropped'?W('已取消','Cancelled'):W('处理中','In progress');
  let body=dsTitle((c.title||'')+' · #'+p.id,dsFlat(W('查最新状态','Check status'),'diag-refresh'))+dsNote(state+' · '+(p.chat?c.summary:failed?dsSafeTip(c.summary):W('不会自动重发','No automatic retry')));
  if(p.prompt)body+=`<details open><summary>${W('原提问','Original prompt')}</summary>${dsLong(p.prompt)}</details>`;
  if(c.result_ref){
    const t=c.result_ref.text;
    body+=dsTitle(W('已有结果','Recorded result'))+(t&&!wfSecret(t)?dsLong(t):dsNote(W('已记录结果引用，回到原任务查看','A result is linked. View it in the original task.')));
  }
  if(!p.chat){
    body+=dsTitle(W('执行回执','Execution receipts'))+(p.tools?.length?`<div class="ds-list">${p.tools.map(t=>`<div class="ds-cell"><span class="ds-grow">${esc(t.model||'—')}</span><span class="ds-mark">${esc(L(dsRuns[t.state]||['状态未知','Unknown']))}</span></div>`).join('')}</div>`:dsNote(p.tools?W('未找到 Pi 记录，需核对原任务的其他产物','No Pi receipt found. Check other outputs first.'):W('执行回执暂时无法读取','Receipts are unavailable')));
  }
  body+=dsTitle(W('当前模型','Current model'))+dsNote((p.model||(p.modelMissing?W('暂时无法读取模型，刷新状态后重试','Model unavailable. Refresh the status.'):W('尚未配置','Not configured')))+'\n'+W('测试仅发送一条连接检查，服务商可能收费','A connection check sends a test request. Charges may apply.'))+
    `<div class="ds-row">${dsBtn(W('配置模型','Model settings'),'diag-model')}${dsBtn(W('测试连接','Test connection'),'diag-test',false,!p.model)}${dsBtn(W('权限与审批','Permissions'),'diag-policy')}</div>`;
  if(p.checked)body+=dsNote(p.checked);
  if(!p.chat&&c.status==='waiting'&&c.kind==='custom'){
    body+=dsLong(c.question)+dsField(W('答复原任务','Answer this task'),'answer',p.form.answer,'area')+dsBtn(W('继续原任务','Continue this task'),'diag-continue',true);
  }
  if(failed&&p.chat&&!p.retry)body+=dsNote(W('已有后续对话，不能直接重试旧消息','There are newer messages. The earlier request cannot be retried directly.'));
  if(failed&&p.prompt&&!p.chat)body+=dsNote(W('可将原提问放回输入框，核对后手动发送。已有草稿会保留。','Restore the prompt for review. Existing drafts stay intact. Send manually.'));
  return [W('排查与接续','Diagnose and resume'),body,
    dsFlat(W('返回原处','Return'),'close')+(failed&&p.prompt?dsBtn(W('另开对话','New chat'),'diag-new'):'')+
    (p.retry?dsBtn(W('重试原消息','Retry message'),'diag-retry',true):failed&&p.prompt?dsBtn(W('恢复提问','Restore prompt'),'diag-restore',true):'')];
}
async function dsTaskCmd(d,p,cmd){
  const id=p.id;
  if(cmd==='diag-model'||cmd==='diag-policy'){
    const dlg=$(cmd==='diag-model'?'drLlm':'drPolicy');
    dlg.addEventListener('close',async()=>{
      if(!dsLive(d)||d.page!==p)return;
      try{p.checked='';await dsTaskRead(d,p);if(dsLive(d)&&p===d.page)dsDraw(d)}
      catch(e){dsFail(d,e)}
    },{once:true});
    if(cmd==='diag-model')return llmOpen();
    return drOpen('drPolicy');
  }
  if(cmd==='diag-test'){
    try{
      const v=await dsApi(d,'task.test',{model:p.model,approved:true});
      p.checked=W('连接正常 · ','Connected · ')+(v.model||p.model);
    }catch(e){
      p.checked=/已改变|已变化|已更改|已更新|有变化|不一致|changed/i.test(rawErr(e))?W('身份或模型已更改，需刷新状态','Identity or model changed. Refresh the status.'):dsSafeTip(rawErr(e));
    }
    if(dsLive(d))dsDraw(d,$('dsBody').scrollTop);return;
  }
  const from=p.prompt;
  await dsTaskRead(d,p);
  if(!dsLive(d))return;
  if(cmd==='diag-refresh')return dsDraw(d);
  if(cmd==='diag-continue'){
    const text=p.form.answer.trim();
    if(!text||wfSecret(text)||p.card.kind!=='custom'||p.card.status!=='waiting')throw Error(W('核对回复与最新任务状态','Check your reply and the latest status'));
    await postJ('/api/tasks/answer',{id,text});
    if(!dsLive(d))return;
    dsClose();return tkRefresh();
  }
  if(from!==p.prompt||p.card.status!=='failed'||bcBusy){dsDraw(d);throw Error(W('原内容或状态已变化，需重新核对','Content or state changed. Review it again.'))}
  if(cmd==='diag-retry'&&p.retry){
    dsClose();return bcRetry(id);
  }
  if(cmd==='diag-new'||cmd==='diag-restore'){
    if(!p.prompt||chatDraft(CHAT.bc.dk())||bcAtt.length||localStorage[CHAT.bc.dk()+':media']||localStorage[CHAT.bc.dk()+':skill'])throw Error(W('先留存现有草稿、技能或附件，再清空','Keep and clear the existing draft, skill or attachments first'));
    if(cmd==='diag-new')await postJ('/api/bot/chat/new',{});
    if(!dsLive(d))return;
    dsClose();if($('drTask').open)$('drTask').close();
    tab('bot');btTabSet('chat');
    if(cmd==='diag-new'){bcOlder=false;bcLimit=200;await bcLoad();if(!dsValid(d)||view!=='bot')return;renderBots()}
    const t=$('bcIn');
    if(!t||t.value||chatDraft(CHAT.bc.dk()))return toast(W('输入框已有内容或暂不可用，未覆盖','Composer unavailable or occupied. No draft overwritten.'));
    t.value=p.prompt;chatInput('bc',t);t.focus();
  }
}


function dgTrial(enable=false){
  if(!resumeAllowed()||!teamPageScope)return;
  const spec=dgBody();
  if(!spec.freqs.length)return toast(W('至少选择一种频率','Choose at least one frequency'));
  return dsOpen('bc','digest',{spec,enable});
}
function dsDeliveryStatus(m){
  if(m.state==='sent')return W('已发送','Sent');
  if(m.state==='pending')return m.attempts>0
    ?W('收件未确认，等待重试','Receipt unconfirmed. Retry queued.')
    :W('排队中','Queued');
  return m.approval?W('已拒收','Rejected'):W('待核对，不重发','Unconfirmed. No manual retry.');
}
function inBriefEmpty(){
  return view==='in'&&ins?.jobs?.length===0&&!!$('inRes').querySelector('.nds-brief-start');
}
async function dsDigestPreview(d,p){
  const status=await dsApi(d,'digest.preview',p.spec);
  if(!dsLive(d)||d.page!==p)return;
  p.status=status;
  dsDraw(d);
  // 首份简报可能在设置抽屉打开期间到达。只刷新原来的空列表，保留正在阅读的选项。
  if(inBriefEmpty()&&status.ranges.some(r=>r.report?.job))loadInsights();
}
function dsBriefReport(r){
  if(!r?.until)return '';
  const states={model:W('已生成','Generated'),no_model:W('模型未就绪，保留计数摘要','Model unavailable. Count summary kept.'),model_failed:W('模型失败，保留计数摘要','Model failed. Count summary kept.'),empty_model:W('模型无内容，保留计数摘要','Empty model result. Count summary kept.'),no_content:W('无新内容，未生成','No changes. No brief created.')};
  return `<div class="ds-row"><div class="ds-grow ds-muted">${dsTime(r.until)} · ${states[r.lead]||W('待核对','Check')}</div>${r.job?dsFlat(W('读上一期','Read last brief'),'digest-view:'+r.job):''}</div>`;
}
function dsDigest(d,p){
  const data=p.status,allow=p.enable||!data.enabled;
  const mode=data.mode==='auto'?W('自动执行','Automatic'):data.mode==='off'?W('未开放自动执行','Automatic runs disabled'):W('须先确认','Approval required');
  const freqs={day:W('每天','Daily'),week:W('每周一','Mondays'),month:W('每月 1 日','First of month')};
  const title=W('定期简报','Scheduled briefs');
  if(p.receipt){
    const m=p.receipt;
    return [W('核对单个失败目标','Review one failed destination'),dsTitle(m.title)+dsNote([m.name,'HTTP '+m.code,'#'+m.id,W('已尝试 ','Attempts ')+m.attempts].join(' · '))+
      dsNote(W('仅将已明确拒收的消息重新排队一次，不重新生成简报。地址或内容变化时停止发送。','Queue this rejected message once more without rebuilding the report. Delivery stops if the address or content changes.')),dsBtn(W('返回','Back'),'dismiss-retry')+dsBtn(W('只重发给此目标','Retry only this target'),'digest-retry',true)];
  }
  let body=dsTitle(W('资料范围预览','Scope preview'),dsFlat(W('刷新','Refresh'),'diag-refresh'))
    +dsNote(W('预览只读本机可见的主题、项目、定期分析和其他变化。预览不调用模型、不更新知识、不发送。正式运行前会更新知识。','Preview reads visible topics, projects, scheduled analyses and other local changes. It skips knowledge updates, model calls and delivery. A full run updates knowledge first.'))
    +`<div class="ds-row"><b>${data.enabled?W('已开启','On'):W('已暂停','Paused')} · ${esc(mode)}</b><span class="ds-muted">${esc(Intl.DateTimeFormat().resolvedOptions().timeZone)} · UTC${esc(data.offset)}</span></div>`;
  if(data.sourceErrors>0)body+=dsTitle(W('上次读取失败的会话','Conversations with read failures')+' · '+Number(data.sourceErrors),dsFlat(W('检查来源','Check sources'),'digest-sources'))+
    dsNote(W('下方仍显示已存内容，来源恢复前可能不完整','Stored results may be incomplete until sources recover'));
  if(['failed','stopped','running'].includes(data.knowledge)){
    body+=dsTitle(data.knowledge==='running'?W('知识正在更新','Updating knowledge'):data.knowledge==='failed'?W('上次知识更新失败','Last knowledge update failed'):W('上次知识更新已停止','Last knowledge update stopped'),dsFlat(W('知识记录','Knowledge history'),'digest-knowledge'));
  }
  if(data.through)body+=dsNote(W('知识已更新至 ','Knowledge current through ')+dsTime(data.through));
  for(const r of data.ranges){
    const nxt=r.waiting?W('正在等待知识更新','Waiting for knowledge'):r.due?W('本期已到，等待调度','Due, waiting for scheduler'):W('下个时点 ','Next slot ')+dsTime(r.next);
    body+=`<section class="ds-box ds-stack">${dsTitle(freqs[r.freq]+' · '+data.time)}
      <div>${esc(nxt)}</div><div class="ds-muted">${W('现在运行预计范围','Range if run now')} · ${dsTime(r.since)} – ${dsTime(r.until)} · ${r.count} ${W('项','items')}</div>
      ${r.sample.length?`<details><summary>${W('查看前五项','First five items')}</summary>${r.sample.map(t=>`<p>${esc(t.tag||'')} · ${esc(t.title||'')}</p>`).join('')}</details>`:dsNote(W('当前没有新增内容','No new content now'))}
      ${dsBriefReport(r.report)}</section>`;
  }
  body+=dsTitle(W('简报去向','Delivery'),dsFlat(W('推送设置','Push settings'),'digest-targets'))+
    dsNote(data.targets.length?W('自动发给已勾选「简报与分析」的地址。确认收件人有权查看。','Reports go to addresses with “Briefs and analyses” on. Confirm that each recipient may read them.')+'\n'+data.targets.map(t=>t.name+' · '+t.format).join('\n'):W('目前仅在本机查看，未启用推送地址','Local only. No enabled push target.'));
  if(data.deliveries.length){
    body+=dsTitle(W('投递记录','Delivery receipts'));
    body+=data.deliveries.map(m=>`<div class="ds-cell"><div class="ds-grow"><b class="ds-cut">${esc(m.title)}</b><span class="ds-meta">${esc(m.name)} · ${dsTime(m.sent||m.created)} · ${dsDeliveryStatus(m)}</span></div>${m.approval?dsFlat(W('核对重发','Review retry'),'retry:'+m.id):''}</div>`).join('');
  }
  if(p.note)body+=dsNote(p.note);
  return [title,body,dsFlat(W('任务模式','Task policy'),'digest-mode')+dsBtn(allow?W('保存并开启','Save and enable'):W('暂停简报','Pause brief'),'digest-toggle',allow)];
}
async function dsDigestCmd(d,p,cmd,id){
  const m=p.receipt;
  if(cmd==='digest-targets'){return drOpen('drPush')}
  if(cmd==='digest-mode'){dsClose();return tkHow()}
  if(cmd==='digest-sources'){dsClose();srcOpen();return}
  if(cmd==='digest-knowledge'){dsClose();return tab('kb')}
  if(cmd==='digest-view'){dsClose();$('dlgIn')?.close();return inGo(Number(id))}
  if(cmd==='retry'){
    p.receipt=p.status.deliveries.find(x=>x.id===Number(id)&&x.approval);
    if(p.receipt)dsDraw(d);return;
  }
  if(cmd==='dismiss-retry'){p.receipt=null;return dsDraw(d)}
  if(cmd==='digest-retry'){
    await dsApi(d,'digest.retry',{id:m.id,target:m.target,approval:m.approval,approved:true});
    p.receipt=null;p.note=W('已重新排队一条消息，刷新后查看结果','One message queued again. Refresh for the result.');
  }
  if(cmd==='digest-toggle'){
    if(JSON.stringify(p.spec)!==JSON.stringify(dgBody()))throw Error(W('计划已改变，需重新预览','Plan changed. Preview again.'));
    const next=p.enable||!p.status.enabled;
    const latest=await dsApi(d,'digest.preview',p.spec);if(!dsLive(d))return;
    if(latest.revision!==p.status.revision||latest.approval!==p.status.approval){
      p.status=latest;p.enable=false;dsDraw(d);throw Error(W('时间或推送范围已变化，需重新核对','Schedule or targets changed. Check again.'));
    }
    await dsApi(d,'digest.configure',{...p.spec,enabled:next,approved:true,approval:latest.approval,revision:latest.revision});
    if(!dsLive(d))return;
    p.enable=false;p.note=next?W('保存成功。任务模式决定是否自动执行。','Saved. Task policy controls automatic runs.'):W('已暂停，原有简报仍可阅读','Paused. Previous briefs remain available.');
    await loadDigest();
    if(!next)p.spec=dgBody();
  }
  await dsDigestPreview(d,p);
}
