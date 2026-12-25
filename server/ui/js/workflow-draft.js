// Draft review reads the actual steps and their original line ranges.
function ndsFlowCoverage(f){
  const refs=[...(f.head||[]),...f.steps.flatMap(x=>x.source)];
  if(!f.sourceLines?.length)return refs.length?W(`可追溯 ${refs.length} 段原文`,`${refs.length} source excerpts`):W('未附原文','No source excerpts');
  let missing=0;
  f.sourceLines.forEach((lines,index)=>{
    let last=0;
    for(const x of refs.filter(x=>x.slot===index).sort((a,b)=>a.from-b.from)){
      missing+=Math.max(0,x.from-last-1);last=Math.max(last,x.to);
    }
    missing+=Math.max(0,lines-last);
  });
  return missing?W(`${missing} 行原文未使用`,`${missing} unused source lines`):W('已覆盖全部原文','All source lines included');
}
function ndsFlowIssues(f,x,i){
  const empty=[['name',W('步骤名','Step name')],['role',W('角色','Role')],['output',W('交付物','Output')],['body',W('要求','Instructions')]].filter(([k])=>!x[k]?.trim()).map(([,v])=>v);
  const problems=[];
  if(empty.length)problems.push(W('待填','Missing')+' · '+empty.join(W('、',', ')));
  else if(f.steps.some(y=>y!==x&&y.name.trim()===x.name.trim()))problems.push(W('步骤名重复','Duplicate name'));
  if(x.deps.some(id=>!f.steps.slice(0,i).some(y=>id===y.id)))problems.push(W('检查前置步骤','Check inputs'));
  return problems;
}
function ndsFlowSteps(f,index,key){
  return f.steps.map((x,i)=>{
    const problems=ndsFlowIssues(f,x,i),risk=wfRisks(x.body).length;
    const detail=problems[0]||x.output||'…';
    return `<button type="button" class="wf-item nds-step-row${index===i?' act':''}" aria-current="${index===i}" data-w="${key}:${i}">
      <i>${String(i+1).padStart(2,'0')}</i><span><strong>${esc(x.name)||W('未命名步骤','Untitled step')}</strong>
      <small class="nds-step-out" data-missing="${!!problems.length}">${esc(detail)}</small></span>
      <em class="nds-step-role">${esc(x.role)||'…'}</em><em class="nds-step-risk" ${risk?'':'hidden'}>${W('待核对','Review')}</em>${ndsIcon('next')}
    </button>`;
  }).join('');
}
function ndsFlowSummary(f){
  const count=f.steps.length,bad=f.steps.filter((x,i)=>ndsFlowIssues(f,x,i).length).length;
  const roles=new Set(f.steps.map(x=>x.role.trim()).filter(Boolean));
  return W(`${count} 个步骤 · ${roles.size} 个角色 · ${bad} 步待补全`,`${count} steps · ${roles.size} roles · ${bad} incomplete`);
}
function ndsFlowUpdate(d){
  const f=d.book.draft;
  $('ndsStepSummary').textContent=ndsFlowSummary(f);
  $('wfMain').querySelectorAll('.nds-step-row').forEach((row,i)=>{
    const x=f.steps[i],problems=ndsFlowIssues(f,x,i),out=row.querySelector('small');
    row.querySelector('strong').textContent=x.name||W('未命名步骤','Untitled step');
    row.querySelector('.nds-step-role').textContent=x.role||'…';
    row.querySelector('.nds-step-risk').hidden=!wfRisks(x.body).length;
    out.dataset.missing=String(!!problems.length);
    out.textContent=problems[0]||x.output||'…';
  });
}
function ndsFlowMap(f,index,key){
  return `<div class="nds-flow-stat"><b>${W('工作步骤','Workflow steps')}</b><small>${ndsFlowCoverage(f)}</small></div>
    <p class="sub" id="ndsStepSummary">${ndsFlowSummary(f)}</p>
    <div class="nds-flow-list">${ndsFlowSteps(f,index,key)}</div>`;
}
function ndsFlowCheck(d){
  const f=d.book.draft,btn=wfButton;
  const issues=f.steps.findIndex((x,i)=>ndsFlowIssues(f,x,i).length);
  const flagged=f.steps.filter(x=>wfRisks(x.body).length).length;
  const left=wfPane(`<small>${esc(ndsGroupName(wfGroup(d.book)))}</small><h2>${W('这套流程要交付什么？','What will this workflow deliver?')}</h2>
    ${wfField(W('流程名称','Workflow name'),'name',f.name)}
    ${wfField(W('最终交付','Final deliverable'),'goal',f.goal,true)}
    ${wfField(W('验收标准','Acceptance criteria'),'criteria',f.criteria,true)}
    <p class="sub">${W('由同一角色负责的步骤会共用分工。保存后可以在试跑前指定成员。','Steps with the same role share an assignment. Choose members before starting a run.')}</p>`,
    btn(W('返回编辑','Back to editing'),'backToEdit:'+d.sel)),
    right=wfPane(ndsFlowMap(f,-1,'backToEdit')+`<p class="wf-note">${flagged?W(`有 ${flagged} 步需要核对外部影响或引用。`,`Review external effects or references in ${flagged} steps. `):''}${W('保存只建立本组版本。试跑和需要批准的操作需另行确认。','Saving creates a group version. Starting a run and approving actions are separate decisions.')}</p>`,
    issues>=0?btn(W(`补全第 ${issues+1} 步`,`Complete step ${issues+1}`),'backToEdit:'+issues,true):btn(W('保存版本，查看试跑计划','Save version and plan a run'),'save',true));
  return [left,right];
}
function ndsFlowReading(d){
  const v=d.book.versions[d.reading],btn=wfButton,x=v.steps[d.sel];
  const deps=x.deps.map(id=>v.steps.find(y=>y.id===id)?.name||W('缺少引用','Missing input'));
  return [wfPane(`<small>V${d.reading+1} · ${esc(ndsGroupName(wfGroup(d.book)))}</small>
    <h2>${esc(v.name)}</h2><p>${esc(v.goal)}</p><details><summary>${W('验收标准','Acceptance criteria')}</summary>
    <pre>${esc(v.criteria)}</pre></details>${ndsFlowMap(v,d.sel,'readStep')}`,
    btn(W('返回','Back'),'tab:'+d.versionFrom)+btn(W('编辑副本','Edit a copy'),'version:'+d.reading)),
    wfPane(`<small>${d.sel+1} / ${v.steps.length} · ${esc(x.role)}</small>
    <h2>${esc(x.name)}</h2><h3>${W('交回产物','Deliverable')}</h3><p>${esc(x.output)}</p>
    <h3>${W('前置步骤','Dependencies')}</h3><p>${esc(deps.join(' · ')||W('无','None'))}</p>
    <h3>${W('使用技能','Skill')}</h3><p${wfSha(x.skill)}>${esc(x.skill?.name||W('仅使用本步要求','Step instructions only'))}</p>
    <h3>${W('本步要求','Instructions')}</h3><pre>${esc(x.body)}</pre>
    ${wfRisks(x.body).length?`<p class="wf-note">${esc(wfRisks(x.body).join(' · '))}</p>`:''}
    ${x.source.length?`<details><summary>${W('对照原文','Check source')}</summary>${x.source.map(r=>`<b>${esc(r.file)} · L${r.from}–${r.to}</b><pre>${esc(r.text)}</pre>`).join('')}</details>`:''}`,
    btn(W('工作组','Workgroup'),'tab:groups')+btn(W('试跑计划','Plan a run'),'use:'+d.reading,true))];
}
function ndsFlowEditor(d){
  const f=d.book.draft,i=d.sel,x=f.steps[i],btn=wfButton;
  // 上移 / 下移 / 合并 / 删除在右侧步骤里（NDS 30 split），左侧只留撤销
  const more=`<div class="nds-step-tools">${btn(W('撤销调整','Undo change'),'undo',false,!d.undo)}</div>`;
  // 最终交付卡放在步骤上面（NDS 30 split / flow）：先看到要交什么，再看怎么拆
  const goal=f.goal?`<div class="wf-goal"><i>${ndsIcon('layers')}</i><div class="grow"><small>${W('最终交付','Final deliverable')}</small><b>${esc(f.name||f.goal)}</b>${f.criteria?`<p>${esc(f.criteria.split('\n')[0].replace(/^[-*]\s*/,''))}</p>`:''}</div><button type="button" class="nds-icon" data-w="tab:confirm" title="${W('修改交付','Edit deliverable')}" aria-label="${W('修改交付','Edit deliverable')}">${ndsIcon('edit')}</button></div>`:'';
  const left=wfPane(goal+ndsFlowMap(f,i,'select')+more+`<details><summary>${W('复用与分享','Reuse and share')}</summary>
    <div class="wf-row">${btn(W('跨项目复用','Reuse elsewhere'),'reuseDesk')}${btn(W('整理分享','Prepare example'),'shelfWrite')}</div></details>`,
    btn(W('选择来源','Sources'),'tab:import')+(()=>{const k=f.steps.findIndex((y,n)=>ndsFlowIssues(f,y,n).length);
      // 有缺项时主按钮直接带到那一步（NDS 30 split），不必先进「确认交付」才被拦
      return k>=0&&k!==i?btn(W(`补全第 ${k+1} 步`,`Complete step ${k+1}`),'select:'+k,true):btn(W('确认交付','Review delivery'),'tab:confirm',true);})());
  // 默认只读摘要（NDS 30 split）：交给 / 接收 / 交回 / 技能 + 拆分依据；「编辑步骤」才出表单
  if(!d.stepEdit){
    const recv=x.deps.map(id=>f.steps.find(y=>y.id===id)).filter(Boolean).map(y=>y.output||y.name);
    const kv=(k,v)=>`<div class="wf-kv"><span>${k}</span><b>${esc(v)}</b></div>`;
    return [left,wfPane(`<div class="nds-flow-stat"><b>${W(`步骤 ${i+1} / ${f.steps.length}`,`Step ${i+1} of ${f.steps.length}`)}</b>${btn(W('编辑步骤','Edit step'),'stepEdit')}</div>
      <h2>${esc(x.name||W('未命名步骤','Untitled step'))}</h2>
      ${kv(W('交给','Assigned to'),x.role||'—')}${kv(W('接收','Receives'),recv.length?recv.join('、'):W('本轮确认的材料','Inputs confirmed for the run'))}${kv(W('交回','Returns'),x.output||'—')}${kv(W('使用技能','Skill'),x.skill?.name||W('仅本步要求','Step instructions only'))}
      ${ndsFlowIssues(f,x,i).length?`<p class="wf-note">${esc(ndsFlowIssues(f,x,i).join(' · '))}</p>`:''}
      ${x.source.length?`<h3>${W('拆分依据','Split basis')}</h3>${x.source.map(r=>`<div class="wf-basis"><small>${esc(r.file)} · ${W(`第 ${r.from}–${r.to} 行`,`Lines ${r.from}–${r.to}`)}</small><pre>${esc(r.text)}</pre></div>`).join('')}`:''}
      <div class="wf-row">${btn(W('合并到上一步','Merge into previous'),'merge',false,i===0)}${btn(W('删除步骤','Delete step'),'remove',false,f.steps.length===1)}</div>`,
      btn(W('上移','Move up'),'up',false,!i)+btn(W('下移','Move down'),'down',false,i===f.steps.length-1)+btn(W('在此添加步骤','Add a step here'),'add'))];
  }
  const right=wfPane(`<div class="nds-flow-stat"><b>${W('步骤','Step')} ${String(i+1).padStart(2,'0')}</b>
      ${btn(W('完成编辑','Done'),'stepEdit')}${btn(W('下一步','Next step'),'select:'+(i+1),false,i===f.steps.length-1)}</div>
    <div class="nds-flow-fields">${wfField(W('步骤名','Step name'),'s.name',x.name)}
      ${wfField(W('负责角色','Role'),'s.role',x.role)}</div>
    ${wfField(W('交回产物','Deliverable'),'s.output',x.output)}
    <label>${W('使用技能','Skill')}<nt-select id="wfSkills">${wfSkillOptions(d,x)}</nt-select></label>
    ${x.skill&&!d.skillList.some(t=>t.id===x.skill.id)?`<small${wfSha(x.skill)}>${esc(x.skill.name)} · ${W('未安装','Not installed')}</small>`:''}
    ${wfField(W('本步要求','Instructions'),'s.body',x.body,true)}
    <div class="sub" id="wfRisk">${esc(wfRisks(x.body).join(' · '))}</div>
    ${x.source.length?`<details><summary>${W('对照原文','Check source')} · ${x.source.length}</summary>${x.source.map(r=>`<b>${esc(r.file)} · L${r.from}–${r.to}</b><pre>${esc(r.text)}</pre>`).join('')}</details>`:''}
    <h3>${W('前置步骤','Dependencies')}</h3>${i?'':W('无','None')}
    ${f.steps.slice(0,i).map((s,n)=>`<label class="wf-check"><input type="checkbox" data-dep="${n}" ${x.deps.includes(s.id)?'checked':''}>${esc(s.name)}</label>`).join('')}`,
    btn(W('补入本步','Add to this step'),'append')+btn(W('加一步','Insert step'),'add')+btn(W('并行一步','Add parallel step'),'parallel')+btn(W('另存独立技能','Save as skill'),'standalone'));
  return [left,right];
}
function ndsFlowInputs(d){
  const files=d.files.slice();
  if(d.paste.trim())files.push({name:W('粘贴文本','Pasted text'),text:d.paste});
  if(files.length>8)throw Error(W('最多导入 8 份原文，包含粘贴内容','Up to 8 sources, including pasted text'));
  if(files.some(f=>new TextEncoder().encode(f.text).byteLength>262144))throw Error(W('每份原文最多 256 KiB','Each source must fit within 256 KiB'));
  if(files.some(f=>wfSecret(f.text)))throw Error(W('疑似包含凭据，脱敏后再导入','Possible credentials. Redact before importing.'));
  return files;
}
function ndsFlowEstimate(d){
  const hint=$('wfEstimate'),btn=$('wfMain').querySelector('[data-w=split]');
  if(!hint||!btn||d.page!=='import'||!wfLive(d))return;
  let count=0,warning='';
  try{
    const files=ndsFlowInputs(d);
    if(files.length)count=wfSplit(files,d.whole,true).length;
  }catch(e){warning=e.message;}
  hint.textContent=warning||(count?L([`预计拆为 ${count} 步`,`${count} estimated steps`]):'');
  hint.classList.toggle('warn',!!warning);
  btn.disabled=!count||!!d.upload;
}
function ndsFlowFiles(d,reset=true){
  const slot=$('wfNames'),editor=$('wfPaste');
  if(!slot||!editor||d.page!=='import')return;
  const file=d.files[d.sourceIndex],paste=W('粘贴文本','Pasted text');
  const rows=d.files.map((x,i)=>({i,x}));
  if(d.paste.trim())rows.push({i:-1,x:{name:paste,text:d.paste}});
  $('wfSourceCount').textContent=rows.length+' / 8';
  const icon=(label,action,kind)=>`<button type="button" class="nds-icon" data-w="${action}" aria-label="${label}" title="${label}">${ndsIcon(kind)}</button>`;
  slot.innerHTML=rows.map(({x,i})=>`<div class="nds-import-row" data-current="${i===(file?d.sourceIndex:-1)}">
      <button type="button" class="nds-import-pick" data-w="sourceShow:${i}" aria-current="${i===(file?d.sourceIndex:-1)}">${ndsIcon('book')}<span title="${esc(x.name)}"><b>${esc(x.name)}</b><small>${x.text.length} ${W('字符','characters')}</small></span></button>
      ${i>0?icon(W('上移','Move up'),'fileUp:'+i,'up'):''}
      ${icon(W('移除','Remove'),'fileDrop:'+i,'close')}</div>`).join('');
  $('wfSourceName').textContent=file?.name||paste;
  $('wfSourceName').title=file?.name||paste;
  $('wfRestoreSource').hidden=file?.initial===undefined||file.initial===file.text;
  $('wfSourceKind').textContent=file?(file.origin?W('来自技能','From skill'):W('本机文本','Local text')):W('粘贴','Pasted');
  if(reset){editor.value=file?.text??d.paste;editor.scrollTop=0;}
  ndsFlowEstimate(d);
}
function ndsFlowImport(d){
  const b=d.book,f=b.draft,list=wfVersions(b,wfGroup(b)).reverse();
  if(!Number.isInteger(d.sourceIndex))d.sourceIndex=d.files.length?0:-1;
  const left=wfPane(`<div class="nds-import-heading"><h2>${W('原始技能','Source skills')}</h2><small id="wfSourceCount"></small></div>
      <label class="nds-flow-source">${ndsIcon('folder')}<b>${W('选择文件或拖放到此处','Choose or drop files here')}</b><small>Markdown · TXT · ≤ 256 KiB</small>
        <input type="file" id="wfFiles" accept=".md,.markdown,.txt" multiple aria-label="${W('选择技能文件','Choose files')}"></label>
      <div class="nds-import-actions"><button type="button" data-w="sourceShow:-1" class="nds-link">${ndsIcon('clip')}${W('粘贴正文','Paste text')}</button>
        <button type="button" data-w="tab:market" class="nds-link">${W('技能市场','Browse skills')}</button></div>
      <div id="wfNames"></div>
      ${list.length?`<details class="nds-import-versions"><summary>${W('本组版本','Group versions')} · ${list.length}</summary>${list.map(({v,n})=>`<button type="button" class="wf-item" data-w="readVersion:${n}"><i>V${n+1}</i><span>${esc(v.name)}<small>${esc(v.goal)}</small></span>${ndsIcon('next')}</button>`).join('')}</details>`:''}
      <div class="nds-import-note">${ndsIcon('check')}<small>${W('仅在本机解析。先移除凭据等敏感资料。','Processed on this device. Remove credentials and private data first.')}</small></div>`);
  const right=wfPane(`<div class="nds-import-heading"><h2>${W('核对正文','Review source text')}</h2><span id="wfSourceKind" class="nds-chip"></span></div>
    <div class="nds-import-title"><b id="wfSourceName" translate="no"></b><button type="button" id="wfRestoreSource" data-w="sourceReset" class="nds-link" hidden>${W('恢复原文','Restore original')}</button></div>
    <textarea id="wfPaste" aria-labelledby="wfSourceName" spellcheck="false" translate="no" placeholder="${W('粘贴技能正文，或从左侧选择文件','Paste instructions here or choose a file')}"></textarea>
    <div class="nds-import-mode" role="radiogroup" aria-label="${W('处理方式','Split mode')}"><b>${W('处理方式','Split mode')}</b>
      <label><input type="radio" name="wfGrouping" id="wfAuto" ${d.whole?'':'checked'}>${W('建议拆分步骤','Suggest steps')}</label>
      <label><input type="radio" name="wfGrouping" id="wfWhole" ${d.whole?'checked':''}>${W('每份保留为一步','One step per source')}</label></div>`);
  return [left,right+`<footer class="nds-import-foot">${wfButton(W('返回流程','Back to workflows'),'tab:overview')}
    ${f?wfButton(W('继续草案','Resume draft'),'tab:edit'):''}<span id="wfEstimate" role="status"></span>
    <button type="button" class="btn-ok" data-w="split">${W('查看拆分建议','Review steps')} ${ndsIcon('arrow')}</button></footer>`];
}
