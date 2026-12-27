function wfDraw(d){
  if(!wfLive(d))return;
  const {book:b,page:p,sel:i}=d,f=b.draft,r=b.runs[d.run],btn=wfButton;
  ndsWorkflowNav(d);
  let a='',z='';
  if(p==='overview')[a,z]=ndsWorkflowOverview(d);
  else if(p==='groups')[a,z]=wfGroupPane(d);
  else if(p==='copy')[a,z]=wfCopyPane(d);
  else if(p==='rule')[a,z]=wfRulePane(d);
  else if(p==='updates')[a,z]=wfVersionPane(d);
  else if(p==='market')[a,z]=wfShelfParts(d);
  else if(p==='paper')[a,z]=wfPaperPane(d);
  else if(p==='improve')[a,z]=wfImprovePane(d,r);
  else if(p==='import')[a,z]=ndsFlowImport(d);
  else if(p==='edit')[a,z]=ndsFlowEditor(d);
  else if(p==='confirm')[a,z]=ndsFlowCheck(d);
  else if(p==='reading')[a,z]=ndsFlowReading(d);
  else [a,z]=wfRunView(d);
  const main=$('wfMain');
  const same=main.dataset.page===p, scroll=main.querySelector('.wf-scroll')?.scrollTop||0;
  const prev=main.dataset.cursor;
  main.dataset.page=p;main.dataset.cursor=String(i);
  if(!same)main.scrollTop=0;
  main.innerHTML=a+z;
  if(p==='import')ndsFlowFiles(d);
  if(same){
    const left=main.querySelector('.wf-scroll');
    if(left)left.scrollTop=scroll;
    if(['edit','reading','run'].includes(p)&&prev!==String(i)){
      if(innerWidth<=840)main.lastElementChild?.scrollIntoView({block:'start'});
      else main.querySelector('.wf-item.act')?.scrollIntoView({block:'nearest'});
    }
  }
}

function wfSteps(r){
  const steps=r.plan.steps;
  if(r.mode==='A')return [{id:'all',name:r.plan.name,role:W('囤囤鼠','Nuttle'),deps:[],output:r.plan.goal}];
  if(r.mode==='B')return steps.map((s,i)=>({...s,role:W('囤囤鼠','Nuttle'),deps:Array.from(new Set([...s.deps,...(i?[steps[i-1].id]:[])]))}));
  return steps.map(s=>({...s,role:r.members?.[s.role]||s.role}));
}
const wfLast=(r,id)=>r.attempts.filter(a=>a.step===id).at(-1);
const wfReady=(r,s)=>s.deps.every(id=>wfLast(r,id)?.state==='accepted');
function wfResumeIndex(r){
  const steps=wfSteps(r);
  const waiting=steps.findIndex(x=>['review','pending','unknown'].includes(wfLast(r,x.id)?.state));
  if(waiting>=0)return waiting;
  return Math.max(0,steps.findIndex(x=>wfReady(r,x)&&wfLast(r,x.id)?.state!=='accepted'));
}
function wfRunLimit(r){
  if(r.tokens){
    const {total,known}=dsUsageTotals(r.attempts);
    if(known!==null&&known>=r.tokens)return {
      label:W('用量已达上限','Token limit reached'),
      message:W('本轮已到用量阈值，已记录 '+dsTokenText(known)+' Token。可核对已有回执或结束本轮。',
        'Run token threshold reached. '+dsTokenText(known)+' tokens recorded. Check existing receipts or end this run.')
    };
    if(total===null)return {
      label:W('用量待核对','Usage pending'),
      message:W('用量未核对，暂停新增请求。先核对已有回执。','Missing usage. New requests paused. Check existing receipts first.')
    };
  }
  if(r.limit&&r.attempts.length>=r.limit)return {
    label:W('批准次数已用完','Approval limit reached'),
    message:W('本轮已达批准次数上限。可核对已有回执或结束本轮。','Approval limit reached. Check existing receipts or end this run.')
  };
  return null;
}
function wfState(r,s,limit=wfRunLimit(r)){
  const a=wfLast(r,s.id);
  if(!a&&r.ended)return W('本轮已结束','Run ended');
  if(!wfReady(r,s))return W('等待上游验收','Waiting for inputs');
  return ({pending:W('待核对回执','Check receipt'),unknown:W('结果不明','Unknown'),review:W('待验收','In review'),accepted:W('已验收','Accepted'),returned:W('已退回','Returned'),stale:W('需复核','Recheck'),failed:W('未执行','Not started')})[a?.state]||limit?.label||W('可执行','Ready');
}
function wfReceiptStats(ended){
  const attempts=ended.flatMap(r=>r.attempts),reviews=ended.map(r=>{const a=r.attempts[0];return Array.isArray(a?.check?.missing)?a.check:null}).filter(Boolean);   // 首检只认第一次交回；它没有检查回执就算未核实，不拿后来的补位
  const usage=dsUsageTotals(attempts);
  const missing=reviews.length?reviews.reduce((n,r)=>n+r.missing.length,0):W('未知','Unknown');
  const complete=usage.complete;
  const versions=[...new Set(attempts.map(x=>x.executed?.version).filter(Boolean))];
  return `<small>${W('结构化首检漏项','First check gaps')} ${missing} · ${W('有检查回执','Reviewed runs')} ${reviews.length}/${ended.length}</small>
    <small>${attempts.length?dsUsageDetail(usage):'—'} · ${W('用量回执','Receipts')} ${complete}/${attempts.length}</small>
    <small>${W('模型版本','Model version')} ${versions.length&&attempts.every(a=>a.executed?.version)?esc(versions.join(' · ')):W('未知','Unknown')} · ${W('账单未知','Bill unknown')}</small>`;
}
function wfReviewInfo(a){
  return (a.check?`<div class="wf-note"><b>${W('本版模型自检','Model self-check')}</b>
    <p>${W('未交必需项','Missing requirements')} · ${esc(a.check.missing.join(' · ')||W('未列出','None reported'))}</p>
    <p>${W('提供的依据','Evidence given')} · ${esc(a.check.evidence.join(' · ')||W('未列出','None reported'))}</p></div>`:'')
    +(a.executed?.member?`<small>${W('执行成员','Executor')} · ${esc(a.executed.member.name)} · V${Number(a.executed.member.rev)}</small>`:'')
    +(a.reviewedBy?`<small>${W('本机验收署名','Local reviewer')} · ${esc(a.reviewedBy)}</small>`:'');
}
function wfRunView(d){
  const b=d.book,btn=wfButton,unknown=W('未知','Unknown'),modes=wfModes();
  if(d.page==='plan'){
    const v=b.versions[d.v],rules=wfRules(wfGroup(b),v),tip=W('逐步核对，批准后文字将交给本机配置的所选模型。不读取会话历史、不调用工具、不外发文件。费用以账单为准。','Review each step. Only approved text goes to the selected model. No chat history, tools or files are included. Check your provider’s bill for charges.');
    return [wfPane(`<small>${esc(ndsGroupName(wfGroup(b)))} · V${d.v+1}</small><h2>${esc(v.name)}</h2><p>${esc(v.goal)}</p><p class="sub">${esc(v.criteria)}</p>
      <label>${W('本轮资料 · 仅粘贴脱敏文本','Run input · redacted text only')}<textarea id="wfInput" rows="8">${esc(d.input)}</textarea></label>
      <label>${W('执行方式','Mode')}<nt-select id="wfMode">${Object.entries(modes).map(([k,t])=>`<option value="${k}" ${d.mode===k?'selected':''}>${k} · ${t}</option>`).join('')}</nt-select></label>
      <label>${W('本轮最多批准几次请求 · 含重试，留空不限次数','Maximum approved requests including retries · blank for unlimited')}<input id="wfLimit" inputmode="numeric" value="${esc(d.limit)}"></label>
      <label>${W('累计 Token 阈值（含缓存），留空不限','Total token threshold including cache, optional')}<input id="wfTokens" inputmode="numeric" value="${esc(d.tokens||'')}"></label>
      <label>${W('本机验收署名，留空记为本人','Local reviewer name, defaults to self')}<input id="wfReviewer" maxlength="80" value="${esc(d.reviewer||'')}"></label>
      <label class="wf-check"><input type="checkbox" id="wfReview" ${d.review===false?'':'checked'}>${W('要求模型随交付列出依据和缺口','Ask the model for evidence and missing requirements')}</label>
      <p class="wf-note">${tip} ${W('设限后，用量未知或达标即暂停后续批准。单次调用可能超出阈值。','If usage is unknown or reaches the threshold, new approvals stop. A call may exceed it.')}</p>`,btn(W('建立试跑记录','Create run'),'begin',true)),
      wfPane(`<h3>${W('本机分工','Local roles')} ${tmTip(['未指定成员的角色使用个人模型，署名不授予权限。每个角色都指定成员后，可把这一版交给工作组：建成一个委托，组内对话、退回、转组与验收都在委托里进行。','Unassigned roles use the personal model; names do not grant access. With a member for every role, hand this version to a group as a job; chat, returns, transfers and acceptance happen there.'])}</h3><b id="wfModel">${esc(d.model||unknown)}</b>
      <div id="wfRoster">${wfRoster(d)}</div>
      ${dsContext(d.k)?btn(W('交给工作组','Hand to a group'),'handoff',false,d.mode!=='C'):''}
      <h3>${W('本轮角色与署名','Role assignments')}</h3>
      ${Array.from(new Set(v.steps.map(x=>x.role))).map(role=>`<label>${esc(role)}<input data-role="${esc(role)}" value="${esc(d.assignments.get(role)??wfOwner(wfGroup(b),role))}"></label>`).join('')}
      ${wfMaterials(wfGroup(b),v).map(t=>`<details><summary${wfSha(t)}>${esc(t.id)} · ${W('本组固定','Pinned')}</summary><pre>${esc(t.text)}</pre>${t.steps.map(x=>`<p>${esc(x.label)}</p><pre>${esc(x.after)}</pre>`).join('')}</details>`).join('')}
      <h3>${W('各步交付','Step outputs')}</h3>
      ${v.steps.map((s,i)=>`<article><b>${i+1}. ${esc(s.name)}</b> · ${esc(s.role)}<p>${esc(s.output)}</p>${rules[i].length?`<pre>${esc(wfRulesText(rules[i]))}</pre>`:''}<small>${esc(s.skill?.name||W('本步要求','Instructions'))} · ${esc(s.deps.map(id=>v.steps.find(x=>x.id===id)?.name).join(' + ')||W('原始资料','Run input'))}</small></article>`).join('')}`)];
  }
  if(d.page==='compare'){
    if(!b.runs[d.run])return [
      wfPane(`<div class="nds-empty">${ndsIcon('sliders')}<strong>${W('暂无可对比的试跑','No runs to compare')}</strong><span>${W('先用同一份资料试跑，结果会按版本和条件分组','Run a workflow with the same input. Results are grouped by version and criteria.')}</span></div>`,btn(W('查看工作流程','View workflows'),'tab:overview',true)),
      wfPane(`<h2>${W('执行方式','Modes')}</h2>${Object.entries(modes).map(([k,t])=>`<article><b>${k} · ${t}</b></article>`).join('')}`)];
    const rows=b.runs.filter(r=>r.batch===b.runs[d.run].batch);
    const cols=Object.keys(modes).map(k=>{
      const ended=rows.filter(r=>r.mode===k&&r.ended),passed=ended.filter(r=>r.accepted&&r.attempts.length&&r.attempts.every(a=>!a.note&&!a.interrupted&&a.state==='accepted'&&Array.isArray(a.check?.missing)&&!a.check.missing.length));   // 缺检查回执不算一次通过
      const attempts=ended.flatMap(x=>x.attempts);
      const retries=ended.reduce((n,x)=>n+x.attempts.length-new Set(x.attempts.map(a=>a.step)).size,0);
      const denied=ended.reduce((n,x)=>n+(x.denials?.length||0),0);
      const interrupted=attempts.filter(x=>x.interrupted||x.state==='failed');
      const recovered=ended.reduce((n,x)=>n+x.attempts.filter((a,i,list)=>a.recovered||
        (a.state==='failed'&&list.slice(i+1).some(next=>next.step===a.step&&next.text))).length,0);
      const elapsed=ended.length?fmtTook(ended.reduce((n,x)=>n+Math.max(0,x.ended-x.at),0)/1000):'—';
      // NDS 28 compare：三列卡片，大数字是一次独立通过；首检「未核实」（没有结构化检查回执）与「不通过」分开算；提前结束、在途、介入单列
      const firsts=ended.map(r=>r.attempts[0]).filter(Boolean),unverified=firsts.filter(a=>!Array.isArray(a.check?.missing)).length,failed=firsts.filter(a=>Array.isArray(a.check?.missing)&&a.check.missing.length).length;
      const early=ended.filter(r=>!r.accepted).length,live=rows.filter(r=>r.mode===k&&!r.ended).length,usage=dsUsageTotals(attempts);
      return {k,ended,cells:[ended.length?`${passed.length} / ${ended.length}`:'—',ended.length?unverified:'—',ended.length?failed:'—',early,live,`${attempts.filter(x=>x.note).length+denied} / ${attempts.length}`,
        `${retries} · ${interrupted.length?recovered+' / '+interrupted.length:'—'}`,elapsed,attempts.length?dsTokenText(usage.total):'—']};
    });
    const names=[W('一次独立通过 / 已结束','First independent pass / ended')+' '+tmTip(['每一步第一次交回就有独立检查回执且无漏项、没被退回或中断。缺少结构化首检或账单时，漏项和费用均未知，不会推算。','Every step\'s first return has an independent check with no gaps, and nothing was returned or interrupted. Without structured checks or bills, gaps and cost stay unknown.']),
      W('首检未核实','First check unverified'),W('首检不通过','First check failed'),W('提前结束','Ended early'),W('在途','In progress'),W('主动介入 / 批准','Interventions / approvals'),
      W('重试 · 恢复 / 中断','Retries · recovered / interrupted'),W('耗时合计（含等待）','Total time incl. wait'),'Token'];
    const metrics=`<div class="wf-cmp"><table><thead><tr><th></th>${cols.map(c=>`<th scope="col">${c.k}<small>${esc(modes[c.k])}</small></th>`).join('')}</tr></thead>
      <tbody>${names.map((t,i)=>`<tr><th scope="row">${t}</th>${cols.map(c=>`<td>${c.cells[i]}</td>`).join('')}</tr>`).join('')}</tbody></table></div>
      ${cols.filter(c=>c.ended.length).map(c=>`<details><summary>${c.k} · ${W('回执明细','Receipt details')}</summary>${wfReceiptStats(c.ended)}</details>`).join('')}`;
    return [wfPane(`<h3>${W('同批对比','Matching runs')} ${tmTip(['按版本、输入、模型标识、角色、批准上限和验收标准归组。选择右侧轮次切换批次。','Runs in this chat are grouped by version, input, model ID, roles, approval limit and criteria. Select a run on the right to switch batches.'])}</h3>${metrics}
      ${rows.filter(r=>r.ended).length<3?`<p class="sub">${W('样本很少，结果只作参考，暂不推荐默认执行方式','Few samples. Treat as reference only; no default mode is recommended yet.')}</p>`:''}${wfModelTable(b)}`),
      wfPane(`<h3>${W('我的试跑','My runs')}</h3>`+b.runs.map((r,n)=>{
        if(!wfIn(r,wfGroup(b)))return '';
        const total=r.attempts.length?dsTokenText(dsUsageTotals(r.attempts).total):'—';
        return `<button class="wf-item ${n===d.run?'act':''}" data-w="batch:${n}"><i>${r.mode}</i><span>${esc(r.plan.name)} · V${r.v+1} · #${n+1}<small>${esc(wfRunModels(r))} · ${r.accepted?W('已验收','Accepted'):r.ended?W('已结束','Ended'):W('进行中','Active')}</small><small>${W('合计','Total')} ${total} Token　·　${W('尝试','Attempts')} ${r.attempts.length}${r.limit?' / '+r.limit:''}</small></span></button>`;
      }).reverse().join(''),btn(W('查本轮回执','Inspect run'),'tab:run',true))];
  }
  const r=b.runs[d.run],steps=wfSteps(r),s=steps[d.sel],a=wfLast(r,s.id);
  const locked=a&&['pending','unknown'].includes(a.state),review=a?.state==='review';
  const limit=wfRunLimit(r),request=!r.ended&&wfReady(r,s)&&!locked&&!review&&a?.state!=='accepted';
  const history=r.attempts.filter(x=>x.step===s.id).map((x,n)=>`<details ${x===a?'open':''}><summary>V${n+1} · ${esc(x.role)} · ${fmtAt(x.at/1000)}</summary>
    <small title="${esc(x.op)}">${esc(x.model||r.model)}</small>${x.inputs.length?`<p class="sub">${W('上游版本','Inputs')} · ${esc(wfInputs(r,steps,x.inputs))}</p>`:''}
    <pre>${esc(x.text||x.error||wfState(r,s))}</pre>
    <small>${dsUsage(x.usage)}</small>
    ${wfReviewInfo(x)}${x.note?`<p class="wf-note">${esc(x.note)}</p>`:''}</details>`).reverse().join('');
  return [wfPane(`<small>${esc(modes[r.mode])} · #${d.run+1}</small>
    <details><summary>${esc(r.groupName||W('默认组','Default'))} · ${W('本轮分工与规则','Run assignments and rules')}</summary>
    ${(r.staff||[]).map(m=>`<details><summary>${esc(m.role)} · ${esc(m.name)} · ${esc(m.model)}</summary><pre>${esc(m.instructions)}</pre></details>`).join('')}
    ${(r.originals||[]).map(x=>`<details><summary${wfSha(x)}>${esc(x.id)}</summary><pre>${esc(x.text)}</pre></details>`).join('')}
    ${r.plan.steps.map((x,i)=>`<p>${esc(x.name)} · ${esc(x.role)} → ${esc(r.members?.[x.role]||x.role)}</p><pre>${esc(wfStepBody(x,r.originals)+'\n'+x.output+'\n'+wfRulesText(r.rules?.[i]))}</pre>`).join('')}</details>
    <p>${esc(r.plan.goal)}</p><p class="sub">${esc(r.plan.criteria)}</p>
    ${steps.map((x,n)=>`<button class="wf-item ${n===d.sel?'act':''}" data-w="select:${n}"><i>${n+1}</i><span>${esc(x.name)}<small>${esc(x.role)} · ${esc(x.output)}</small></span>${wfState(r,x,limit)}</button>`).join('')}`,
    (r.accepted?(r.piece?btn(W('打开成品','Open piece'),'piece'):btn(W('存为成品','Save as piece'),'piece',true)):'')+
    (r.ended?btn(W('改进为新草案','Improve draft'),'revise')+btn(W('按反馈改进','Revise with feedback'),'improve'):btn(W('结束本轮','End run'),'end'))
    // 方案对比入口（NDS 30 compare）：同一套流程有别的试跑时，从结果页直接去比
    +(d.book.runs.length>1?btn(W('与其他试跑对比','Compare runs'),'tab:compare'):'')),
    wfPane(`<h3>${esc(s.name)} · ${wfState(r,s,limit)}</h3><p>${esc(s.output)}</p>
      <small>${W('本机','Local')} · ${esc(wfWorker(r,s)?.name||s.role)} · ${esc(wfWorker(r,s)?.model||r.model)} · ${W('验收','Review')} ${esc(r.reviewerName||W('本人','Self'))}${r.tokens?' · '+r.tokens+' Token':''}</small>
      ${request&&limit?`<p class="wf-note" role="status">${esc(limit.message)}</p>`:''}${history}
      ${locked?`<p class="wf-note">${W('仅核对原操作，不重复调用。查明结果前切勿另行提交。','Check the original operation only. Do not resubmit until resolved.')}</p>`:''}
      ${!r.ended&&(review||a?.state==='accepted')?`<label>${W('退回理由','Reason for return')}<textarea id="wfNote">${esc(d.returnNotes?.get(a)||'')}</textarea></label>`:''}
      ${request?`<div id="wfRequest"></div>`:''}`,
      locked?btn(W('核对回执','Check receipt'),'check',true):r.ended?'':!wfReady(r,s)?'':review||a?.state==='accepted'?
        btn(W('退回本步','Return step'),'return')+(review?btn(W('验收此版','Accept version'),'accept',true):''):
        btn(W('核对发送范围','Review request'),'preview',true,!!limit))];
}
async function wfPrompt(d,r,s){
  const lines=[W('交付目标','Goal'),r.plan.goal,W('验收标准','Criteria'),r.plan.criteria,W('原始资料','Material'),r.input];
  const person=wfWorker(r,s);
  if(person){
    const m=await wfApi(d,{action:'member',room:dsLocation(d.k),member:{id:person.id,rev:person.rev}});
    if(!wfLive(d)||m.approval!==person.approval||m.instructions!==person.instructions||m.model!==person.model)
      throw Error(W('成员已改变，需新建轮次','Member changed. Start a new run.'));
    lines.unshift(m.instructions);
  }
  const selected=r.mode==='A'?r.plan.steps:[s];
  for(const x of selected){
    lines.push(x.role+' · '+x.name,wfStepBody(x,r.originals),W('交回','Deliver')+' · '+x.output);
    for(const origin of wfSources(x)){
      const list=await req('/api/bot/skills?lang='+LANG);
      if(!list.items?.some(t=>t.id===origin.id&&t.on)||(!r.originals?.some(t=>t.id===origin.id)&&(await abilitySource(origin)).digest!==origin.digest))
        throw Error(W('导入的技能已改变或停用，需重新核对原文','Imported skill changed or disabled. Review source again.'));
    }
    if(x.skill){
      const list=await req('/api/bot/skills?lang='+LANG);
      if(!list.items?.some(t=>t.id===x.skill.id&&t.on))throw Error(W('依赖技能已停用','Required skill disabled'));
      const pin=r.originals?.find(t=>t.id===x.skill.id);
      const src=pin||await abilitySource(x.skill);
      if(!pin&&src.digest!==x.skill.digest)throw Error(W('技能版本已变化，需重新选择并保存版本','Skill changed. Select it again and save a new version.'));
      lines.push(x.skill.name,src.text);
    }
    const adjusted=wfRulesText(r.rules?.[r.plan.steps.findIndex(t=>t.id===x.id)]);
    if(adjusted)lines.push(W('本组要求（本步交付物优先）','Group settings (step deliverable takes priority)'),adjusted);
  }
  for(const id of s.deps)lines.push(W('前置交付','Upstream')+' · '+r.plan.steps.find(x=>x.id===id).name,wfLast(r,id).text);
  const a=wfLast(r,s.id);
  if(a?.note)lines.push(W('修改要求','Revision request'),a.note);
  const text=lines.join('\n\n');
  if(wfSecret(text))throw Error(W('先移除疑似凭据','Remove possible credentials first'));
  if(new TextEncoder().encode(text).length>65536)throw Error(W('本步文本过长，需精简至 64 KiB 内','Reduce the request to 64 KiB.'));
  return text;
}
async function wfReceipt(d,r,a,body){
  let v;
  try{v=await wfApi(d,body);}
  catch(e){
    if(!wfLive(d)||a.state!=='pending')return;
    if(body.action==='start'&&e.status===400){a.state='failed';a.error=W('模型或输入不可用，核对后重试','Check model and input before retrying');}
    else {a.interrupted??=Date.now();a.error=W('回执未确认，需核对原操作','Receipt not confirmed. Check this operation.');}
  }
  if(!wfLive(d))return;
  if(v&&!['pending','unknown'].includes(a.state))return;
  const previous=wfRunLimit(r)?.message;
  if(v?.op===a.op&&v.model===(a.model||r.model)&&(!a.member||v.status!=='done'||v.executed?.member?.approval===a.member.approval)){
    a.state=v.status==='done'&&v.text?'review':v.status==='unknown'?'unknown':'pending';
    if(a.state==='review'&&a.interrupted)a.recovered=Date.now();
    if(a.state==='unknown')a.interrupted??=Date.now();
    Object.assign(a,{text:v.text,usage:v.usage,check:v.check,executed:v.executed,started:v.started,ended:v.ended,error:''});
  }
  wfSave(d);
  if(d.page==='compare')wfDraw(d);
  if(d.page==='run'&&d.book.runs[d.run]===r){
    const steps=wfSteps(r),idx=steps.findIndex(x=>x.id===a.step);
    const limit=wfRunLimit(r),changed=previous!==limit?.message;
    // A receipt can unlock another step. Keep an open review and its focused note intact.
    if(d.sel===idx||(changed&&$('wfRequest'))){
      d.preview=null;wfDraw(d);
    }else steps.forEach((step,n)=>{
      if(n!==idx&&!changed)return;
      const row=$('wfMain').querySelector('[data-w="select:'+n+'"]');
      if(row)row.lastChild.textContent=wfState(r,step,limit);
    });
  }
}

function wfCommit(d,redraw=true){
  wfSave(d);
  if(redraw)wfDraw(d);
}
function wfNewDraft(d,plan){
  d.book.draft=wfClone(plan);d.undo=null;d.sel=0;d.page='edit';wfCommit(d);
}
function wfInvalidate(r,id){
  const dirty=new Set([id]);
  for(const x of wfSteps(r)){
    if(!x.deps.some(dep=>dirty.has(dep)))continue;
    const a=wfLast(r,x.id);
    if(a)a.state='stale';
    dirty.add(x.id);
  }
}
async function wfAction(d,key){
  const [cmd,num]=key.split(':'),n=Number(num),b=d.book,f=b.draft,i=d.sel,r=b.runs[d.run],s=r&&wfSteps(r)[i],a=s&&wfLast(r,s.id);
  // 试跑从当前轮次选择，不能依赖仍有草案或与草案的步骤序号相同。
  if(cmd==='select'&&d.page==='run'){
    if(!r||!wfIn(r,wfGroup(b))||!Number.isInteger(n)||!wfSteps(r)[n])return;
    if(d.writeFailed)throw Error(W('更改未保存，关闭后重新打开','Changes not saved. Close and reopen.'));
    if(i===n){
      if(innerWidth<=840)$('wfMain').lastElementChild?.scrollIntoView({block:'start'});
      return;
    }
    d.preview=null;d.sel=n;wfNotify(d,'');
    return wfDraw(d);
  }
  d.preview=['submit','deny'].includes(cmd)?d.preview:null;
  wfNotify(d,'');
  if(cmd==='close')return wfClose();
  if(d.writeFailed)throw Error(W('更改未保存，关闭后重新打开','Changes not saved. Close and reopen.'));
  if(f&&wfSecret(JSON.stringify(f)))throw Error(W('先移除草案中的疑似凭据','Remove possible credentials from the draft first'));
  if((cmd==='tab'&&num==='market')||cmd==='shelfReload')return wfShelfLoad(d);
  if(cmd.startsWith('shelf'))return wfShelfAction(d,cmd,num);
  if(['improve','feedback','applyFeedback'].includes(cmd))return wfImproveAction(d,r,cmd,n);
  if(cmd==='standalone'&&f?.steps[i]){
    const step=f.steps[i];
    return dsOpen(d.k,'skill',{name:step.name,description:step.output,text:step.body});
  }
  if(cmd==='reuseDesk'&&f){
    const text=f.steps.map(x=>'## '+x.name+'\n'+x.body).join('\n\n');
    return dsOpen(d.k,'copy',{name:f.name,text,flow:true});
  }
  if(['updates','backRule','pin','previewUpgrade','testUpgrade','checkUpgrade','endUpgrade','confirmUpgrade','rollback'].includes(cmd))return wfVersionAction(d,cmd,n);
  if(['group','createGroup','owners','dropRole','use','copy','duplicate','rule','adapt','unadapt','restore'].includes(cmd))return wfGroupAction(d,cmd,n);
  if(['sourceShow','sourceReset','fileDrop','fileUp'].includes(cmd)){
    if(d.page!=='import'||d.upload)return;
    const file=d.files[d.sourceIndex];
    if(cmd==='sourceShow'){
      d.sourceIndex=d.files[n]?n:-1;
    }else if(cmd==='sourceReset'){
      if(file?.initial!==undefined)file.text=file.initial;
    }else if(cmd==='fileDrop'){
      if(n===-1)d.paste='';
      else if(d.files[n])d.files.splice(n,1);
      d.sourceIndex=file&&d.files.includes(file)?d.files.indexOf(file):file||n<0?Math.min(n<0?0:n,d.files.length-1):-1;
    }else if(n>0&&d.files[n]){
      [d.files[n-1],d.files[n]]=[d.files[n],d.files[n-1]];
      d.sourceIndex=d.files.indexOf(file);
    }
    ndsFlowFiles(d);
    if(cmd==='sourceShow')$('wfPaste').focus();
    return;
  }
  if(cmd==='backToEdit'&&f?.steps[n]){
    d.page='edit';d.sel=n;wfDraw(d);
    if(innerWidth<=840)$('wfMain').lastElementChild?.scrollIntoView({block:'start'});
    else $('wfMain').querySelector('.wf-item.act')?.scrollIntoView({block:'nearest'});
    return;
  }
  if(cmd==='readVersion'&&b.versions[n]&&wfIn(b.versions[n],wfGroup(b))){
    d.versionFrom=d.page;d.reading=n;d.sel=0;d.page='reading';return wfDraw(d);
  }
  if(cmd==='readStep'&&d.page==='reading'&&b.versions[d.reading]?.steps[n]){
    d.sel=n;return wfDraw(d);
  }
  if(cmd==='ndsResume'){
    if(!b.runs[n]||!wfRunsForGroup(d).includes(n))return;
    d.run=n;d.page='run';d.sel=wfResumeIndex(b.runs[n]);return wfDraw(d);
  }
  if(cmd==='ndsTools')return ndsBrowseSkills(d);
  if(cmd==='tab'){
    if(['edit','confirm'].includes(num)&&!f||num==='plan'&&!(d.v>=0)||num==='run'&&!r)throw Error(W('先完成前一环节','Complete the preceding step first'));
    if(num==='groups')d.rule=d.copy=null;
    const from=d.page;
    d.page=num;d.sel=num==='run'?wfResumeIndex(r):['edit','confirm'].includes(num)&&['edit','confirm'].includes(from)&&f?.steps[i]?i:0;
    if(['reading','confirm'].includes(from)||num==='confirm')return wfDraw(d);
    if(num==='compare')return wfDraw(d);
  }else if(cmd==='split'){
    if(d.upload)throw Error(W('文件读取中，稍候','Wait for the files to load'));
    const files=ndsFlowInputs(d);
    const steps=wfSplit(files,d.whole);
    if(f&&!(await askOk(W('替换当前草案？已保存版本保留。','Replace this draft? Saved versions remain.'),W('替换','Replace'))))return;
    const h=steps.head;
    return wfNewDraft(d,{name:h?.name||(d.files.length?files[0].name.replace(/\.(md|txt|markdown)$/i,''):steps[0].name),goal:h?.goal||'',criteria:h?.criteria||'',head:h?[{slot:0,from:1,to:h.to}]:[],sourceLines:files.map(x=>x.text.replace(/\r\n?/g,'\n').split('\n').length),steps});
  }else if(cmd==='select'){
    if(d.page!=='edit'||!f?.steps[n])return;
    d.sel=n;d.stepEdit=false;
    if(i===n&&innerWidth<=840){$('wfMain').lastElementChild?.scrollIntoView({block:'start'});return;}
  }else if(cmd==='version'||cmd==='revise'){
    if(f&&!(await askOk(W('用此版本替换当前草案？','Use this version as the draft?'),W('替换','Replace'))))return;
    return wfNewDraft(d,cmd==='version'?b.versions[n]:r.plan);
  }else if(cmd==='save'){
    if(d.page!=='confirm'||!f)return;
    wfValidate(f);
    const before=JSON.stringify(f),pins=await wfLockSources(d,wfGroup(b),f);
    if(!wfLive(d))return;
    if(d.page!=='confirm'||b.draft!==f||before!==JSON.stringify(f))throw Error(W('草案已变化，需重新保存','Draft changed. Save again.'));
    for(const {id,...pin} of pins)wfPinText(wfGroup(b),id,pin);
    f.group=b.group;for(const x of f.steps)x.role=x.role.trim();
    for(const role of wfRoles(f))if(!wfGroup(b).roles.some(t=>t.role===role))wfGroup(b).roles.push({role,owner:role});
    d.assignments.clear();d.input=d.limit='';
    b.versions.push(wfClone(f));d.v=b.versions.length-1;d.page='plan';d.sel=0;
  }else if(cmd==='undo'){
    if(d.undo){b.draft=d.undo;d.undo=null;d.sel=0;}
  }else if(cmd==='up'||cmd==='down'){
    const j=i+(cmd==='up'?-1:1),copy=f.steps.slice();
    if(!copy[j])return;
    [copy[i],copy[j]]=[copy[j],copy[i]];
    if(copy.some((x,n)=>x.deps.some(dep=>copy.findIndex(t=>t.id===dep)>=n)))throw Error(W('无法越过前置步骤，需先修改依赖','Adjust dependencies before moving past an input'));
    d.undo=wfClone(f);f.steps=copy;d.sel=j;
  }else if(cmd==='stepEdit'){
    d.stepEdit=!d.stepEdit;
  }else if(cmd==='append'){
    // 补入本步（NDS 30 flow）：同一位助理、沿用本步检查单，只把补充要求接在本步要求后面
    const x=f.steps[i],t=await askPop(null,{title:W(`补入「${x.name||'本步'}」`,`Add to “${x.name||'this step'}”`),msg:W('同一位助理，沿用本步的检查单','Same assistant and checklist as this step'),placeholder:W('补充要求，最多 400 字','Extra instruction, up to 400 characters'),area:true,ok:W('补入本步','Add')});
    if(!wfLive(d)||!t?.trim())return;
    d.undo=wfClone(f);x.body=(x.body?x.body+'\n\n':'')+t.trim().slice(0,400);
  }else if(['merge','add','parallel','remove'].includes(cmd)){
    const all=f.steps,x=all[i],prev=all[i-1];
    if((cmd==='add'||cmd==='parallel')&&all.length>=100)throw Error(W('最多 100 步','Limit is 100 steps'));
    if(cmd==='remove'&&!(await askOk(W('移除本步并让后续步骤连接它的前置步骤？需重新核对输入。','Remove and reconnect to its dependencies? Review inputs again.'),W('移除','Remove'))))return;
    // 合并到上一步（NDS 30 split）：说清合并后交给谁、最后交回什么
    if(cmd==='merge'&&(!prev||!(await askOk(W(`合并后由「${prev.role||'上一步'}」一起完成，最后交回「${x.output||prev.output||'—'}」。${x.skill&&x.skill!==prev.skill?'本步的技能不再单独使用，需重新核对。':''}`,`After merging, “${prev.role||'the previous step'}” does both and returns “${x.output||prev.output||'—'}”.${x.skill&&x.skill!==prev.skill?' This step’s skill is dropped; review again.':''}`),W('合并','Merge')))))return;
    d.undo=wfClone(f);
    const rewire=(id,ids)=>{for(const t of all)if(t.deps.includes(id))t.deps=[...new Set(t.deps.flatMap(dep=>dep===id?ids:[dep]))];};
    if(cmd==='merge'&&prev){
      prev.body+='\n\n'+x.body;prev.source.push(...x.source);prev.output=x.output||prev.output;
      prev.deps=[...new Set([...prev.deps,...x.deps.filter(dep=>dep!==prev.id)])];
      all.splice(i,1);rewire(x.id,[prev.id]);d.sel=i-1;
    }else if(cmd==='remove'&&all.length>1){
      all.splice(i,1);rewire(x.id,x.deps);d.sel=Math.min(i,all.length-1);
    }else if(cmd==='parallel'){
      const id=wfId();rewire(x.id,[x.id,id]);
      all.splice(i+1,0,{id,name:'',role:x.role,output:'',body:'',source:[],skill:null,deps:x.deps.slice()});d.sel++;
    }else if(cmd==='add'){
      const id=wfId();rewire(x.id,[id]);
      all.splice(i+1,0,{id,name:'',role:x.role,output:'',body:'',source:[],skill:null,deps:[x.id]});d.sel++;
    }
  }else if(cmd==='handoff'){
    // 固定的这一版 → 委托：每步一个分工，负责人取本轮指定的成员，前置步骤按 deps 换成序号；材料仍按委托里的规则逐项确认
    const plan=b.versions[d.v],missing=wfRoles(plan).filter(role=>!d.bots.get(role));
    if(missing.length)throw Error(W('先为以下角色指定成员：','Assign members to: ')+missing.join('、'));
    wfReviewClash(d,plan);
    const order=plan.steps.map(x=>x.id);
    const steps=plan.steps.map(x=>({work:[x.name,x.body].filter(Boolean).join('\n').slice(0,4000),output:(x.output||'').slice(0,2000),needs:x.deps.map(id=>order.indexOf(id)).filter(j=>j>=0)}));
    wfClose();
    return dsOpen(d.k,'brief',{text:[plan.name,plan.goal].filter(Boolean).join('\n'),criteria:plan.criteria,ids:plan.steps.map(x=>d.bots.get(x.role)),steps,flowVersion:d.v+1});
  }else if(cmd==='begin'){
    const plan=b.versions[d.v],input=d.input.trim(),limit=d.limit.trim()?Number(d.limit):null;
    const tokens=d.tokens?.trim()?Number(d.tokens):null,reviewerName=d.reviewer?.trim()||'',review=d.review!==false;
    if(tokens!==null&&(!Number.isSafeInteger(tokens)||tokens<1))throw Error(W('Token 阈值须为正整数','Enter a positive token threshold'));
    if(wfSecret(reviewerName))throw Error(W('署名中疑似有凭据','Possible credentials in reviewer name'));
    if(limit!==null&&(!Number.isSafeInteger(limit)||limit<1))throw Error(W('次数上限须为正整数','Enter a positive whole number'));
    if(!input)throw Error(W('填写本轮资料','Enter run input'));
    if(wfSecret(input))throw Error(W('先移除疑似凭据','Remove possible credentials first'));
    const staff=await wfFreezeStaff(d,plan);
    if(!wfLive(d))return;
    const primary=(await wfApi(d,{action:'model'}))?.model;
    if(!primary&&staff.length!==wfRoles(plan).length)throw Error(W('先在设置中配置个人模型','Configure a personal model in settings first'));
    const model=primary||staff[0]?.model;
    const members=Object.fromEntries(plan.steps.map(x=>[x.role,(d.assignments.get(x.role)??wfOwner(wfGroup(b),x.role)).trim()]));
    if(wfSecret(JSON.stringify(members)))throw Error(W('先移除疑似凭据','Remove possible credentials first'));
    if(Object.values(members).some(x=>!x))throw Error(W('补全角色署名','Provide all role names'));
    const rules=wfRules(wfGroup(b),plan),originals=wfMaterials(wfGroup(b),plan);
    if(rules.flat().some(x=>x.stale))throw Error(W('组内适配与技能版本不符，需先核对','Check group settings against the skill version'));
    const hash=await crypto.subtle.digest('SHA-256',new TextEncoder().encode(JSON.stringify([d.v,input,model,plan,members,limit,d.ns,b.group,rules,originals,tokens,reviewerName,review,...(staff.length?[staff.map(m=>[m.role,m.approval])]:[])])));
    if(!wfLive(d))return;
    const batch=Array.from(new Uint8Array(hash),x=>x.toString(16).padStart(2,'0')).join('');
    const active=b.runs.filter(t=>!t.ended&&wfIn(t,wfGroup(b)));
    if(active.some(t=>t.attempts.some(x=>['pending','unknown'].includes(x.state))))throw Error(W('先核对未确认的回执','Resolve outstanding receipts first'));
    if(active.length&&!(await askOk(W('提前结束未完成轮次并保留记录？','End the unfinished run and keep its record?'),W('结束','End'))))return;
    for(const t of active)t.ended=Date.now();
    b.runs.push({id:wfId(),group:b.group,groupName:wfGroup(b).name,originals:wfClone(originals),rules:wfClone(rules),plan:wfClone(plan),v:d.v,input,model,batch,members,staff,limit,tokens,reviewerName,review,reviewer:d.ns,denials:[],mode:d.mode,at:Date.now(),attempts:[]});
    d.run=b.runs.length-1;d.sel=0;d.page='run';
  }else if(cmd==='batch'){d.run=n;d.sel=0;}
  else if(cmd==='check'){return wfReceipt(d,r,a,{action:'check',op:a.op});}
  // 全部验收后存为成品（NDS 30 proof）：取没有下游的那几步的验收版本，存一篇成品草稿；存过就直接打开
  else if(cmd==='piece'&&r.accepted){
    if(r.piece){wfClose();return pcGo(r.piece);}
    const all=wfSteps(r),last=all.filter(x=>!all.some(y=>y.deps.includes(x.id)));
    const body=last.map(x=>(last.length>1?`## ${x.name}\n\n`:'')+(wfLast(r,x.id)?.text||'')).join('\n\n');
    const piece=await postJ('/api/pieces',{kind:'other',title:r.plan.name.slice(0,120),body,source:'workflow'});
    r.piece=piece.id;
  }
  else if(cmd==='end'){
    if(!(await askOk(W('结束本轮？不会撤销已发出的请求。','End run? Submitted requests cannot be cancelled.'),W('结束','End'))))return;
    r.ended=Date.now();
  }else if(cmd==='accept'&&a?.state==='review'&&!r.ended){
    d.returnNotes?.delete(a);
    a.state='accepted';a.accepted=Date.now();a.reviewedBy=r.reviewerName||W('本人','Self');
    const all=wfSteps(r);
    if(all.every(x=>wfLast(r,x.id)?.state==='accepted')){r.accepted=true;r.ended=a.accepted;}
    else d.sel=all.findIndex(x=>wfReady(r,x)&&wfLast(r,x.id)?.state!=='accepted');
  }else if(cmd==='return'&&a&&!r.ended){
    const note=$('wfNote').value.trim();
    if(wfSecret(note))throw Error(W('先移除疑似凭据','Remove possible credentials first'));
    if(!note)throw Error(W('填写退回理由','Enter a return reason'));
    if(r.attempts.some(x=>['pending','unknown'].includes(x.state)))throw Error(W('先核对待定回执','Check outstanding receipts first'));
    d.returnNotes?.delete(a);
    a.note=note;a.state='returned';a.returned=Date.now();a.reviewedBy=r.reviewerName||W('本人','Self');wfInvalidate(r,s.id);
  }else if(cmd==='deny'&&d.preview&&!r.ended){
    (r.denials??=[]).push({at:Date.now(),step:s.id});d.preview=null;
  }else if((cmd==='preview'||cmd==='submit')&&!r.ended&&wfReady(r,s)&&(!a||['returned','stale','failed'].includes(a.state))){
    const limit=wfRunLimit(r);
    if(limit)throw Error(limit.message);
    const text=await wfPrompt(d,r,s);
    if(!wfLive(d)||b.runs[d.run]!==r||d.page!=='run'||i!==d.sel)return;
    if(r.ended||wfLast(r,s.id)!==a||!wfReady(r,s))return;
    const current=wfRunLimit(r);
    if(current)throw Error(current.message);
    if(cmd==='preview'){
      d.preview=text;
      $('wfRequest').innerHTML=`<p class="wf-note">${W('仅向上述模型提交下列文本一次。先移除凭据，不执行外部动作。','Send only the following text once. Remove credentials. No external actions.')}</p>
        <p>${r.review?W('含模型自检，不代替人工验收','Includes a model self-check. Review the output yourself.'):''} ${esc(wfRisks(text).join(' · '))}</p><pre>${esc(text)}</pre>${wfButton(W('拒绝本次','Decline'),'deny')}${wfButton(W('批准本次文本推理','Approve this text request'),'submit',true)}`;
      $('wfRequest').scrollIntoView({block:'nearest'});return;
    }
    if(text!==d.preview)throw Error(W('输入已变化，需重新核对','Input changed. Review again.'));
    const worker=wfWorker(r,s),model=worker?.model||r.model;
    const member=worker?{id:worker.id,rev:worker.rev,approval:worker.approval}:undefined;
    const attempt={op:wfId(),step:s.id,role:s.role,model,member,inputs:s.deps.map(id=>wfLast(r,id).op),at:Date.now(),state:'pending'};
    r.attempts.push(attempt);wfCommit(d);
    wfReceipt(d,r,attempt,{action:'start',op:attempt.op,approved:true,model,member,room:worker?.room,text,review:r.review===true}).catch(err=>wfNotify(d,err.message));
    return;
  }
  wfCommit(d);
}
$('wfPanel').addEventListener('cancel',e=>{e.preventDefault();wfClose();});
$('wfPanel').addEventListener('click',async e=>{
  const d=wf,btn=e.target.closest('[data-w]');
  if(!btn||!d||!wfLive(d))return;
  if(btn.dataset.w==='close')return wfClose();
  if(d.busy)return;
  d.busy=true;btn.disabled=true;
  try{await wfAction(d,btn.dataset.w);}
  catch(err){wfNotify(d,err.message||String(err));}
  finally{d.busy=false;btn.disabled=false;}
});
$('wfPanel').addEventListener('input',e=>{
  const d=wf,x=e.target;
  if(!d||!wfLive(d))return;
  if(d.page==='run'&&x.id==='wfNote'){
    // 未提交的输入只随本次交付暂存。关闭面板或切换身份时随工作区释放。
    const run=d.book.runs[d.run],step=run&&wfSteps(run)[d.sel];
    const attempt=step&&wfLast(run,step.id);
    if(attempt)(d.returnNotes??=new WeakMap()).set(attempt,x.value);
    return;
  }
  if(d.page==='market'&&x.id==='wfShelfQuery'){wfShelf(d).q=x.value;return wfShelfRefresh(d)}
  if(d.page==='paper'&&(x.dataset.paper||x.id==='wfPaperOK'))return wfPaperInput(d,x);
  if(x.dataset.choice!==undefined){
    const t=wfGroup(d.book).tests?.findLast(t=>t.id===d.rule.ref.id&&!t.closed);
    d.edits=(d.edits||0)+1;
    d.update[x.dataset.choice]=x.value;d.update.valid=false;d.update.preview=null;
    const panel=$('wfMain'),confirmBtn=panel.querySelector('[data-w=confirmUpgrade]');
    if(confirmBtn)confirmBtn.disabled=true;
    const preview=panel.querySelector('[data-w=testUpgrade]');
    if(preview){preview.dataset.w='previewUpgrade';preview.textContent=W('重新预览','Preview again');panel.querySelector('#wfTestPreview')?.remove();}
    if(t&&!t.invalid){t.invalid=true;try{wfSave(d);}catch(err){wfNotify(d,err.message);}}
    return;
  }
  if(x.dataset.role!==undefined)d.assignments.set(x.dataset.role,x.value);
  if(x.id==='wfPaste'){
    const file=d.files[d.sourceIndex];
    if(file){file.initial??=file.text;file.text=x.value;}
    else d.paste=x.value;
    clearTimeout(d.estimate);
    d.estimate=setTimeout(()=>{if(wfLive(d))ndsFlowFiles(d,false);},150);
    return;
  }
  if(x.id==='wfWhole'||x.id==='wfAuto'){d.whole=$('wfWhole').checked;ndsFlowEstimate(d);return;}
  if(x.dataset.wfBot!==undefined){
    if(x.value)d.bots.set(x.dataset.wfBot,x.value);else d.bots.delete(x.dataset.wfBot);
    const scroll=x.closest('.wf-pane')?.scrollTop;
    $('wfRoster').innerHTML=wfRoster(d);
    const next=[...$('wfRoster').querySelectorAll('[data-wf-bot]')].find(q=>q.dataset.wfBot===x.dataset.wfBot);
    next?.focus({preventScroll:true});if(next&&scroll)next.closest('.wf-pane').scrollTop=scroll;
  }
  if(x.id==='wfMode'){d.mode=x.value;if($('wfRoster'))$('wfRoster').innerHTML=wfRoster(d)}
  if(x.id==='wfInput')d.input=x.value;
  if(x.id==='wfLimit')d.limit=x.value;
  if(x.id==='wfTokens')d.tokens=x.value;
  if(x.id==='wfReviewer')d.reviewer=x.value;
  if(x.id==='wfReview')d.review=x.checked;
  if(!x.dataset.f&&x.dataset.dep===undefined)return;
  const f=d.book.draft,s=f.steps[d.sel];
  if(x.dataset.f){
    const [a,b]=x.dataset.f.split('.');
    if(a==='s'){
      s[b]=x.value;
      ndsFlowUpdate(d);
      if(b==='body')$('wfRisk').textContent=wfRisks(x.value).join(' · ');
    }else f[a]=x.value;
  }else{
    s.deps=[...$('wfMain').querySelectorAll('[data-dep]:checked')].map(el=>f.steps[+el.dataset.dep].id);
    ndsFlowUpdate(d);
  }
  try{wfSave(d);}catch(err){wfNotify(d,err.message);}
});
$('wfPanel').addEventListener('change',async e=>{
  const d=wf,x=e.target;
  if(!d||!wfLive(d))return;
  try{
    if(x.id==='wfTarget'){d.copy.to=+x.value;wfDraw(d);}
    else if(x.id==='wfFiles'){
      const list=Array.from(x.files);
      if(!list.length||d.upload)return;
      const upload=d.upload={},files=[];
      clearTimeout(d.estimate);
      $('wfNames').textContent=W('读取文件…','Reading files…');
      try{
        if(d.files.length+list.length+(d.paste.trim()?1:0)>8)throw Error(W('最多导入 8 份原文，包含粘贴内容','Up to 8 sources, including pasted text'));
        for(const file of list){
          if(!/\.(md|markdown|txt)$/i.test(file.name)||file.size>262144)throw Error(W('仅接受 256 KiB 内的 Markdown 或文本','Markdown or text up to 256 KiB only'));
          const text=new TextDecoder('utf-8',{fatal:true}).decode(await file.arrayBuffer());
          if(!text.trim()||text.includes('\0'))throw Error(W('文件为空或非纯文本','Empty or non-text file'));
          files.push({name:file.name,text});
        }
        if(wfLive(d)&&d.upload===upload&&x.isConnected){d.sourceIndex=d.files.length;d.files.push(...files);wfNotify(d,'');}
      }finally{
        if(d.upload===upload){
          d.upload=null;
          if(wfLive(d)&&x.isConnected){x.value='';ndsFlowFiles(d);}
        }
      }
    }else if(x.id==='wfSkills'){
      const s=d.book.draft.steps[d.sel],skill=x.value===''?null:d.skillList[+x.value];
      const ref=skill?{id:skill.id,name:skill.name,digest:(await abilitySource(skill)).digest}:null;
      if(wfLive(d)&&x.isConnected){s.skill=ref;wfCommit(d);}
    }
  }catch(err){wfNotify(d,err.message||String(err));}
});

