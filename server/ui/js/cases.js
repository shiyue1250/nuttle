function caseOpen(k='',method=false){
  if(!resumeAllowed()||!teamPageScope||!ndsLeaveManaged())return;
  const d=abilityStart(k,W('实操案例','Practice'));
  d.caseKey=resumeKey('case:keywords:'+(d.key||'personal'));
  d.pid=k==='as'?ses.pid:null;
  d.practice=abilityRead(d.caseKey,{})||{};
  d.method=method?abilityRead(resumeKey('practice:keyword-method'),null):null;
  caseMode(!!method||!d.practice.input&&!d.practice.rows);
}
function caseDefaults(){
  return [
    W('把搜索词按两种意图分组，保留每个词的月搜索量','Group the search terms by intent. Keep the monthly volume for each term.'),
    W('比较两组的月搜索量，说明差距。一个人可能搜索多次。','Compare the totals and explain the difference. One person can search multiple times.'),
    W('选一个方向先做验证，说明限制和下一步如何核对','Choose one direction to test. Explain the limits and the next check.')
  ];
}
function caseMode(sample){
  const d=abilityCtx;
  if(!d||!abilityLive(d)||d.saving)return;
  ++d.seq;
  d.sample=sample;d.phase=0;d.done=0;d.choice=null;
  d.names=sample||!d.practice.names?[W('送礼物','Gifts'),W('自己制作','DIY')]:[...d.practice.names];
  d.rows=sample?[
    ['anniversary gift for husband',8100,0],['anniversary gift for wife',5400,0],['one year anniversary gifts',1300,0],
    ['anniversary video maker',1500,1],['wedding slideshow',610,1],['anniversary video template',390,1]
  ]:d.practice.rows?.map(r=>r.slice())||[['','',0],['','',1]];
  d.bulk=!sample&&!!d.practice.input&&!d.practice.rows;
  d.prompts=caseDefaults();
  const old=d.caseKey+(sample?':sample-prompt':':own-prompt');
  d.prompts=d.prompts.map((s,i)=>d.method?.prompts?.[i]??localStorage.getItem(old+':'+i)??(i===0?localStorage.getItem(old):null)??s);
  d.edited=null;d.methodSaved=false;d.grouped=null;
  caseDraw(d);
}
function caseFormat(n){return Number(n).toLocaleString(LANG==='en'?'en-US':'zh-CN');}
function caseTotals(d){
  const totals=[0,0];
  for(const [,n,index] of d.grouped||d.rows)totals[index]+=+n;
  return totals;
}
function caseBars(d){
  const sums=caseTotals(d),max=Math.max(...sums,1);
  return `<div class="nds-case-bars"><div class="nds-case-line"><strong>${W('两类搜索意图','Two search intents')}</strong><small>${W('月搜索量合计','Monthly searches')}</small></div>
    ${sums.map((n,i)=>`<div class="nds-case-bar"><span>${esc(d.names[i])}</span><i><b style="width:${100*n/max}%"></b></i><strong>${caseFormat(n)}</strong></div>`).join('')}
    <small>${W('按词合计，同一人可能搜索多次','Totals count searches, not unique visitors')}</small></div>`;
}
function caseRows(d){
  const rows=(d.grouped||d.rows).slice().sort((a,b)=>a[2]-b[2]);
  return `<div class="nds-case-data">${rows.map(([term,n,i])=>`<div><span translate="no">${esc(term)}</span><small>${esc(d.names[i])}</small><b>${caseFormat(n)}</b></div>`).join('')}</div>`;
}
function casePrepare(d){
  const map=new Map(),rows=[];
  if(d.bulk){
    const raw=$('caseInput')?.value??d.practice.input??'';
    for(const [i,line] of raw.split(/\r?\n/).entries()){
      if(!line.trim())continue;
      const [word,n,tag,...rest]=line.split(/[,，\t]/).map(x=>x.trim());
      const index=tag?d.names.indexOf(tag):-1;
      if(rest.length||tag&&index<0)throw Error(L([`第 ${i+1} 行分组有误，需使用上方的组名`,`Check the group on line ${i+1}. Use one of the group names above.`]));
      rows.push([word,n,index]);
    }
  }else rows.push(...d.rows);
  for(const [i,[raw,n,index]]of rows.entries()){
    const word=raw.trim(),key=word.toLocaleLowerCase();
    if(!word||!/^\d{1,10}$/.test(String(n)))throw Error(L([`第 ${i+1} 行需填写搜索词和非负整数`,`Enter a term and a non-negative whole number on line ${i+1}`]));
    const current=map.get(key);
    if(current&&index!==current[2])throw Error(W('同一个词的分组不一致，需先核对','Assign duplicate terms to the same group'));
    if(current)current[1]+=Number(n);else map.set(key,[word,+n,index]);
  }
  if(!map.size)throw Error(W('尚未填写资料','Enter your data'));
  return [...map.values()];
}
function caseAnalyze(rank=false){
  const d=abilityCtx;
  if(!d||!abilityLive(d)||d.saving)return;
  $('abilityAlert').textContent='';
  try{
    const rows=casePrepare(d);
    d.grouped=rows.slice().sort((a,b)=>b[1]-a[1]);
    if(rank){
      const total=rows.reduce((n,x)=>n+x[1],0);
      d.edited=L([`合计 ${total} 次，${rows.length} 个关键词`,`${total} searches across ${rows.length} terms`])+'\n\n'+d.grouped.slice(0,3).map(([t,n],i)=>`${i+1}. ${t} · ${n} (${total?Math.round(n*100/total):0}%)`).join('\n');
      d.choice=null;d.phase=4;d.done=0;return caseDraw(d);
    }
    if(rows.some(x=>x[2]===-1)){
      if(!d.bulk)throw Error(W('尚未选择每个词的意图','Choose an intent for each term'));
      d.rows=rows.map(row=>row.slice());d.bulk=false;
      d.grouped=null;caseDraw(d);
      $('abilityAlert').textContent=W('需逐行核对分组后再试跑','Verify each group before continuing');return;
    }
    if(d.names.some(s=>!s.trim())||d.names[0].trim()===d.names[1].trim())throw Error(W('填写两个不同的组名','Enter two different group names'));
    if([0,1].some(i=>!rows.some(x=>x[2]===i))||!rows.some(x=>x[1]>0))throw Error(W('两组都要有词，月搜索量不能全为零','Each group needs a term. At least one volume must be positive.'));
    d.phase=1;d.done=0;d.choice=null;d.edited=null;caseDraw(d);
  }catch(e){$('abilityAlert').textContent=e.message;}
}
function caseSuggestion(d){
  const [a,b]=caseTotals(d),choice=d.names[d.choice];
  return L([`${d.grouped.length} 个搜索词中，「${d.names[0]}」每月合计 ${caseFormat(a)} 次，「${d.names[1]}」合计 ${caseFormat(b)} 次。先试「${choice}」方向，用一个样片页观察咨询和完成情况。搜索量不代表付费意愿。`,`Across ${d.grouped.length} terms, “${d.names[0]}” has ${caseFormat(a)} monthly searches and “${d.names[1]}” has ${caseFormat(b)}. Start with “${choice}”. Test a single page and check inquiries and completions. Search volume does not establish purchase intent.`]);
}
function caseInputRows(d){
  const names=d.names.map((name,i)=>`<label>${W('组名','Group')} ${i+1}<input maxlength="40" value="${esc(name)}" data-group-name="${i}"></label>`).join('');
  const row=([term,n,group],i)=>`<div class="nds-case-input"><input type="text" aria-label="${W('搜索词','Search term')} ${i+1}" placeholder="${W('搜索词','Search term')}" value="${esc(term)}" maxlength="120" data-case-field="0" data-index="${i}">
    <input type="text" inputmode="numeric" aria-label="${W('月搜索量','Monthly searches')} ${i+1}" placeholder="${W('月搜索量','Searches')}" value="${esc(String(n))}" maxlength="10" data-case-field="1" data-index="${i}">
    <nt-select aria-label="${W('意图','Intent')} ${i+1}" data-case-field="2" data-index="${i}">${group<0?`<option value="-1">${W('选择','Select')}</option>`:''}${d.names.map((name,n)=>`<option value="${n}" ${n===group?'selected':''}>${esc(name)}</option>`).join('')}</nt-select>
    <button type="button" class="nds-icon" aria-label="${W('删除第','Remove row ')}${i+1}${zu('行')}" data-case-remove="${i}" ${d.rows.length<=2?'disabled':''}>${ndsIcon('close')}</button></div>`;
  return `<div class="nds-case-line"><b>${W('替换练习资料','Use your own data')}</b><button type="button" class="nds-link" id="caseBulk">${d.bulk?W('返回逐行填写','Edit rows'):W('批量粘贴','Paste rows')}</button></div>
  <div class="nds-case-names">${names}</div>
  ${d.bulk?`<label>${W('每行填写搜索词、月搜索量和可选的组名，用逗号或制表符分隔','One term, volume and optional group per line, separated by commas or tabs')}
  <textarea id="caseInput" rows="6" maxlength="30000">${esc(d.practice.input||'')}</textarea></label>`:
  `<div class="nds-case-rows">${d.rows.map(row).join('')}</div><button type="button" id="caseMore" class="nds-link">${ndsIcon('add')}${W('再加一个词','Add term')}</button>`}
  <div class="ability-actions"><button id="caseRun" type="button" class="btn-ok" onclick="caseAnalyze()">${W('开始试跑','Start practice')} ${ndsIcon('arrow')}</button>
  <button type="button" class="ghost-pill" onclick="caseAnalyze(true)">${W('仅合并排序','Rank only')}</button>
  <button type="button" class="nds-link" onclick="caseMode(true)">${W('查看示例','See sample')}</button></div>`;
}
function casePhaseBody(d){
  const phase=d.phase,done=d.done>=phase,step=phase-1,choice=d.choice;
  if(!phase)return d.sample?`${caseBars(d)}
    <p>${W('先比较送礼物和自己制作两种需求，再选一个方向，用一页样片做验证','Compare gifts with DIY, then pick one direction to test on a single page')}</p>
    <details><summary>${W('查看 6 条原始数据','View the six source rows')}</summary>${caseRows(d)}</details>
    <div class="ability-actions"><button type="button" class="btn-ok" id="caseSample" onclick="caseAnalyze()">${W('用示例试跑','Try sample')} ${ndsIcon('arrow')}</button>
      <button type="button" class="ghost-pill" id="caseOwn" onclick="caseMode(false)">${W('使用我的资料','Use my data')}</button></div>`:caseInputRows(d);
  if(phase===4){
    return `<div class="nds-case-line"><strong>${d.choice==null?W('关键词排序','Keyword ranking'):W('选词建议 · ','Keyword recommendation · ')+esc(d.names[d.choice])}</strong></div>
      ${d.sample?`<div class="nds-case-result">${esc(caseSuggestion(d))}</div><small>${W('示例仅供本机练习。换用自己的资料后可将汇总存入成品。','Samples stay in practice. Use your own data to save a piece.')}</small>`:`<label>${W('仅保存下方汇总，不包含原始资料和提示词','Only this summary will be saved. Source data and prompts stay here.')}
        <textarea id="caseSummary" rows="6">${esc(d.edited??caseSuggestion(d))}</textarea></label><div id="caseRelation"></div>`}
      <div class="ability-actions">${d.sample?`<button type="button" class="btn-ok" onclick="caseMode(false)">${W('换用我的资料','Use my data')}</button>`:`<button type="button" id="caseSave" class="btn-ok" onclick="caseCommit()">${W('确认存入成品','Save to pieces')}</button><span id="caseSaved"></span>`}
      ${d.done===3?`<button type="button" class="ghost-pill" id="caseMethod" ${d.methodSaved?'disabled':''}>${d.methodSaved?W('方法已保存','Method saved'):W('另存为方法','Save as method')}</button>`:''}
      ${d.k?`<button type="button" class="nds-link" onclick="abilityOpen('${d.k}')">${W('回到当前会话选技能','Choose a skill for this chat')} ${ndsIcon('arrow')}</button>`:''}</div>`;
  }
  const titles=[W('按搜索意图分组','Group by intent'),W('比较两类需求','Compare demand'),W('确定首版方向','Choose a direction')];
  const sums=caseTotals(d),hi=Number(sums[1]>sums[0]),delta=Math.abs(sums[0]-sums[1]);
  const choiceHint=!delta?W('两组的月搜索量相同','The totals are equal'):L([`「${esc(d.names[hi])}」的月搜索量多 ${caseFormat(delta)} 次`,`“${esc(d.names[hi])}” has ${caseFormat(delta)} more monthly searches`]);
  const output=phase===1?caseRows(d):phase===2?caseBars(d)+`<p>${choiceHint}</p>`:choice!=null?esc(caseSuggestion(d)):'';
  return `<div class="nds-case-line"><b>${L([`第 ${phase} 步`,`Step ${phase}`])} · ${titles[step]}</b><small>${done?W('已试跑','Checked'):W('待试跑','Ready to try')}</small></div>
    <label>${W('提示词','Prompt')}<textarea id="casePrompt" rows="3" maxlength="3000">${esc(d.prompts[step])}</textarea></label>
    <small>${W('按分组在本机试算。修改后的提示词可另存为方法，不会发送给模型。','The calculation uses local groups. Edited prompts can be saved as a method. No model is called.')}</small>
    ${phase===3?`<p>${choiceHint}${W(' 选一个先验证的方向。',' Choose a direction to test first.')}</p><div class="ability-actions">${d.names.map((t,i)=>`<button type="button" class="ghost-pill${i===choice?' act':''}" aria-pressed="${choice===i}" data-case-choice="${i}">${esc(t)}</button>`).join('')}</div>`:''}
    <div id="caseOutput" class="nds-case-result" ${done?'':'hidden'}>${done?output:''}</div>
    <div class="ability-actions">
    ${done?`<button type="button" class="btn-ok" id="caseNext" data-case-step="${phase+1}">${phase===3?W('核对汇总','Review summary'):W('下一步','Next')} ${ndsIcon('arrow')}</button>`:''}
    <button type="button" class="${done?'ghost-pill':'btn-ok'}" id="caseRun" ${!d.prompts[step].trim()||phase===3&&choice==null?'disabled':''}>${done?W('重新试跑','Recalculate'):W('试跑这一步','Try step')}</button></div>`;
}
function caseRememberInput(d){
  if(d.sample)return;
  d.practice={names:d.names.slice(),...(d.bulk?{input:$('caseInput').value}:{rows:d.rows.map(r=>r.slice())})};
  try{localStorage[d.caseKey]=JSON.stringify(d.practice);}
  catch{$('abilityAlert').textContent=W('资料未保存，需保留原件','The draft did not save. Keep the original.');}
}
function caseDraw(d){
  if(!abilityLive(d)||d.saving)return;
  const seq=++d.seq,root=$('abilityContent'),phase=d.phase;
  $('abilityAlert').textContent='';
  const target=d.k==='as'?pj?.projects?.find(p=>p.id===d.pid)?.name||W('项目会话','Project chat'):d.k==='bc'?W('囤囤鼠 Bot','Nuttle Bot'):W('个人成品','Personal pieces');
  const names=[W('资料','Data'),W('分组','Group'),W('比较','Compare'),W('选方向','Choose'),W('汇总','Summary')];
  root.innerHTML=`<article id="ndsPractice">
    <div class="nds-case-line"><small>${esc(target)} · ${W('本机练习','Local practice')}</small><button class="nds-link" id="caseReset" type="button">${W('重新开始','Restart')}</button></div>
    <h3>${d.sample?W('用 6 个搜索词，选出英文站的第一版方向','Choose a first direction from six search terms'):W('从搜索词里选出优先跟进的方向','Choose a direction using your keywords')}</h3>
    <div class="nds-case-line"><span class="nds-case-tag">${W('选词复盘','Keyword review')}</span>
      <small>${W('预期产出 · 一份选词建议','Expected result · one recommendation')}</small></div>
    <nav class="nds-case-steps" aria-label="${W('练习步骤','Practice steps')}">${names.map((s,i)=>`<button type="button" aria-current="${i===phase?'step':'false'}" data-case-step="${i}" ${i===phase||!i||d.grouped&&i<=d.done+1&&!(phase===4&&d.choice==null)?'':'disabled'}>${s}</button>`).join('')}</nav>
    ${casePhaseBody(d)}</article>`;
  root.scrollTop=0;
  const area=$('ndsPractice');
  $('caseReset').onclick=async()=>{
    if(phase&&!await askOk(W('重新开始这次练习？已保存的成品会保留。','Restart this practice? Saved pieces will be kept.'),W('重新开始','Restart')))return;
    caseMode(true);
  };
  const later=next=>{if(abilityLive(d)&&seq===d.seq){d.phase=next;caseDraw(d);}};
  area.querySelectorAll('[data-case-step]').forEach(b=>b.onclick=()=>later(+b.dataset.caseStep));
  if(!phase&&!d.sample){
    area.oninput=e=>{
      const el=e.target,a=el.dataset;
      if(a.groupName!=null){
        d.names[+a.groupName]=el.value;
        area.querySelectorAll('nt-select').forEach(s=>{const op=s.querySelector('option[value="'+a.groupName+'"]');if(op)op.textContent=el.value;});
      }else if(a.caseField!=null)d.rows[+a.index][+a.caseField]=a.caseField==='2'?+el.value:el.value;
      else if(el.id!=='caseInput')return;
      d.done=0;d.choice=null;d.grouped=null;d.edited=null;
      area.querySelectorAll('[data-case-step]:not([data-case-step="0"])').forEach(x=>x.disabled=true);
      caseRememberInput(d);
    };
    $('caseBulk').onclick=()=>{
      if(!d.bulk){d.practice.input=d.rows.filter(r=>r[0]||r[1]).map(([t,n,i])=>[t,n,d.names[i]].join('\t')).join('\n');}
      else if($('caseInput').value.trim()){
        try{d.rows=casePrepare(d);}catch(e){$('abilityAlert').textContent=e.message;return;}
      }
      d.bulk=!d.bulk;d.grouped=null;d.done=0;caseDraw(d);
    };
    if($('caseMore'))$('caseMore').onclick=()=>{d.rows.push(['','',0]);caseRememberInput(d);d.grouped=null;d.done=0;caseDraw(d);$('ndsPractice').querySelector('.nds-case-input:last-child input')?.focus();};
    area.querySelectorAll('[data-case-remove]').forEach(b=>b.onclick=()=>{
      if(d.rows.length<=2)return;
      d.rows.splice(+b.dataset.caseRemove,1);caseRememberInput(d);d.grouped=null;d.done=0;caseDraw(d);
    });
  }
  if(phase>0&&phase<4){
    $('casePrompt').oninput=e=>{
      const text=e.target.value;d.prompts[phase-1]=text;d.done=phase-1;d.choice=null;d.edited=null;d.methodSaved=false;
      area.querySelectorAll('[data-case-step]').forEach(b=>{if(+b.dataset.caseStep>phase)b.disabled=true;});
      area.querySelectorAll('[data-case-choice]').forEach(b=>{b.className='ghost-pill';b.setAttribute('aria-pressed','false');});
      $('caseOutput').hidden=true;if($('caseNext'))$('caseNext').hidden=true;
      $('caseRun').disabled=!text.trim()||phase===3;
      const key=d.caseKey+(d.sample?':sample-prompt':':own-prompt')+':'+(phase-1);
      try{localStorage.setItem(key,text);}catch{$('abilityAlert').textContent=W('练习提示词未保存','Practice prompt not saved');}
    };
    area.querySelectorAll('[data-case-choice]').forEach(b=>b.onclick=()=>{
      if(d.choice!==+b.dataset.caseChoice){d.choice=+b.dataset.caseChoice;d.done=2;d.edited=null;caseDraw(d);}
    });
    $('caseRun').onclick=()=>{if(phase===3&&d.choice===null)return;d.done=phase;if(phase<3)d.choice=null;d.edited=null;caseDraw(d);};
  }
  if(phase===4){
    if($('caseMethod'))$('caseMethod').onclick=()=>{
      try{
        localStorage.setItem(resumeKey('practice:keyword-method'),JSON.stringify({prompts:d.prompts.slice()}));
        d.methodSaved=true;$('caseMethod').disabled=true;$('caseMethod').textContent=W('方法已保存','Method saved');
      }catch{$('abilityAlert').textContent=W('无法保存方法','Could not save method');}
    };
    if(!d.sample){
      $('caseSummary').oninput=e=>{d.edited=e.target.value;};
      caseRelationLoad(d,seq);
    }
  }
}
async function caseRelationLoad(d,seq){
  const host=$('caseRelation');
  if(d.practice.id) caseSaved(d);
  if(!d.pid)return;
  try {
    const pg=await req('/api/work/project?id='+d.pid);
    if(!abilityLive(d)||seq!==d.seq||!host.isConnected||pg.project?.id!==d.pid)return;
    host.innerHTML=`<label>${esc(pg.project.name)}<nt-select id="caseTask"><option value="">${L(['不关联事项','No item'])}</option>${pg.items.filter(i=>i.project_id===d.pid&&!FU_DONE.includes(i.status)).map(i=>`<option value="${i.id}">#${i.id} ${esc(i.title)}</option>`).join('')}</nt-select></label>`;
    if(d.practice.id)caseSaved(d);
  }catch(err){if(abilityLive(d))$('abilityAlert').textContent=err.message;}
}
function caseSaved(d) {
  $('caseSummary').readOnly=true;$('caseSummary').value=d.practice.summary;
  $('caseSaved').innerHTML=`<button class="ghost-pill" onclick="casePiece(${+d.practice.id})">${L(['查看成品','Open piece'])} #${+d.practice.id} ›</button>`;
  $('caseSave').hidden=!$('caseTask')||!!d.practice.item;
  $('caseSave').textContent=L(['仅关联已有成品','Link saved piece']);
  if(d.practice.item && $('caseTask')){$('caseTask').value=d.practice.item;$('caseTask').disabled=true;}
}
async function caseCommit() {
  const d=abilityCtx,summary=$('caseSummary').value.trim(),task=+$('caseTask')?.value||0;
  if(!abilityLive(d)||d.sample||d.saving)return;
  if(!summary){$('abilityAlert').textContent=W('尚未填写汇总','Enter a summary');return;}
  if(d.k==='as' && !d.pid)return $('abilityAlert').textContent=L(['先选择项目会话','Choose a project conversation first']);
  if(d.practice.id && !task)return $('abilityAlert').textContent=L(['选择事项','Choose an item']);
  const dest=(d.pid?' #'+d.pid:L(['个人成品','Personal pieces']))+(task?L([` · 事项 #${task}`,` · item #${task}`]):'');
  if(!(await askOk(L(['确认保存到','Save to '])+dest+'?',W('保存','Save'))))return;
  d.saving=true;
  const controls=$('abilityContent').querySelectorAll('button:enabled,textarea:enabled,nt-select:enabled');controls.forEach(x=>x.disabled=true);
  try{
    if(d.pid){
      const pg=await req('/api/work/project?id='+d.pid);
      if(!abilityLive(d))return;
      if(pg.project?.id!==d.pid || task&&!pg.items.some(i=>i.id===task&&i.project_id===d.pid&&!FU_DONE.includes(i.status))) throw Error(L(['项目或事项已不可用','Project or item unavailable']));
    }
    if(!d.practice.id){
      if(d.practice.pending)throw Error(L(['上次写入结果未确认，先查看成品库','Check the previous save in Pieces first']));
      d.practice.pending=true;localStorage[d.caseKey]=JSON.stringify(d.practice);
      const result=await postJ('/api/pieces',{title:L(['选词复盘','Keyword review'])+' · NUT-0106',kind:'article',body:summary,project_id:d.pid||undefined});
      if(!result.id)throw Error(L(['未收到成品编号','Missing piece ID']));
      Object.assign(d.practice,{id:result.id,summary,pending:false});localStorage[d.caseKey]=JSON.stringify(d.practice);
    }
    if(!abilityLive(d))return;
    caseSaved(d);
    if(task){
      const id=d.practice.id;
      await postJ('/api/work/item',{id:task,quote:L([`选词复盘 · 成品 #${id}`,`Keyword review · Piece #${id}`]),platform:'nuttle-piece',ref_id:'piece:'+id});
      d.practice.item=task;localStorage[d.caseKey]=JSON.stringify(d.practice);
      if(abilityLive(d))caseSaved(d);
    }
  }catch(err){if(abilityLive(d))$('abilityAlert').textContent=err.message;}
  finally{
    d.saving=false;
    controls.forEach(x=>x.disabled=false);
    if(abilityLive(d)&&d.practice.item&&$('caseTask'))$('caseTask').disabled=true;
  }
}
function casePiece(id){
  $('abilityPanel').close();$('drFuCard').close();
  if(view!=='pc')tab('pc');
  pcOpen(id);
}
