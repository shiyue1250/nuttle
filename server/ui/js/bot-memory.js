async function bmOpen(){bcPref=undefined;pjRule=null;$('bmTitle').textContent=L(['长期记忆','Long-term memory']);bm=null;bmEdit=null;bmError='';bmPage=1;bmKind=bmQ=bmProject='';drOpen('drBotMemory');await bmLoad();}
// 项目规则 = 这个项目自己的长期记忆（换 AI、开新会话都读得到）+ 工作目录里各家 AI 自己读的规则文件（CLAUDE.md / AGENTS.md，只读）
let pjRule=null;
async function pjRuleOpen(pid){
  const name=(pj?.projects||[]).find(x=>x.id===pid)?.name||bdPg[pid]?.project?.name||'';
  // pid 0 = 通用规则（新项目自带的那份，入口在项目列表页页头）
  pjRule={pid,files:pid?null:[],st:'candidate'};$('bmTitle').textContent=pid?L(['项目规则','Project rules'])+(name?' · '+name:''):L(['通用规则 · 新项目自带','Shared rules · for new projects']);
  bm=null;bmEdit=null;bmError='';bmPage=1;bmKind=bmQ='';bmProject='work:'+pid;drOpen('drBotMemory');
  if(pid)req('/api/work/rules?id='+pid).then(x=>{if(pjRule?.pid===pid){pjRule.files=x.files||[];bmRender();}}).catch(()=>{});
  await bmLoad();
}
async function pjRuleTake(i,k){
  const f=pjRule.files[i],pid=pjRule.pid;
  try{await postJ('/api/work/rules/take',{id:pid,path:f.path,index:k,text:f.parts[k].text});toast(L(['已收进规则','Moved to rules']));}catch(e){toast(e.message);}
  const x=await req('/api/work/rules?id='+pid).catch(()=>null);if(x&&pjRule?.pid===pid)pjRule.files=x.files||[];
  await bmLoad();
}
// 一条规则 / 记忆：正文（点开看依据与版本）、一行出处；要人定的两个按钮摆在行里，其余进 ⋯
function bmRow(v,i,ns='bm',lead='',on=false){
  const cand=v.state==='candidate',off=v.state==='off',rule=ns==='bm'&&pjRule,shr=!!rule&&v.source==='default_rules',parts=rule?String(v.content||'').split(/[；;]\s*/).filter(Boolean):[];
  const b=(t,f,c='mini')=>`<button type="button" class="${c}" onclick="${ns+f}(${i})">${t}</button>`,edit=b(L(['修改','Edit']),'EditAt','ghost'),del=b(L(['删除','Delete']),'Delete','ghost danger-t');
  const tag=rule?(shr&&rule.pid?['n',L(['通用','Shared'])]:null):off?['n',L(['已停用','Off'])]:null;
  const meta=esc([`#${v.id}`,rule?'':bmScopeName(v.scope),rule?'':v.project_name||v.project_id,shr?'':bmSource(v.source),v.updated?fmtAgo(v.updated):''].filter(Boolean).join(' · '));
  // 等人定的：一条一行，点开才看关系、出处和按钮
  if(cand)return `<li${on?' class="sel"':''}>${lead}${lkFold('m'+v.id,esc(v.content),`${bmRel(v)}<div class="rl-m"><span title="${meta}">${meta}</span></div><div class="rl-a">${b(L(['不采用','Reject']),'Delete')+b(L(['采用','Adopt']),'Adopt')+wkMore(edit+b(L(['依据与版本','Basis and versions']),'Detail','ghost'))}</div>`,{by:ns+'Cand',end:rule?'':`<small translate="no">${esc(v.project_name||bmScopeName(v.scope))}</small>`})}</li>`;
  return `<li${on?' class="sel"':''}>${lead}<div class="rl-b"><div class="rl-t" translate="no" role="button" tabindex="0" title="${L(['查看依据与版本','View basis and versions'])}" onclick="${ns}Detail(${i})" onkeydown="keyAct(event,this)">${parts.length>1?parts.map(x=>`<p>${esc(x)}</p>`).join(''):esc(v.content)}</div><div class="rl-m">${tag?`<span class="tg ${tag[0]}">${tag[1]}</span>`:''}<span title="${meta}">${meta}</span></div></div><div class="rl-a">${off?b(L(['重新启用','Turn on']),'State')+wkMore(edit+del):wkMore(edit+b(L(['停用','Turn off']),'State','ghost')+del)}</div></li>`;
}
// 定完一条接着开下一条，不用再点一次
const bmNext=(box,i)=>lkOpen(box?.querySelectorAll('.rl-list>li')[i]?.querySelector(':scope>.lk-fd'));
function bmList(none){
  return (bm.list?.length?`<ol class="rl-list">${bm.list.map((v,i)=>bmRow(v,i)).join('')}</ol>`:`<p class="sub">${none}</p>`)
    +(bm.total>bm.size?`<div class="pager">${pagerHtml({total:bm.total,page:bm.page,per:bm.size,go:'bmPage=__P__;bmLoad()'})}</div>`:'');
}
function pjRuleHtml(){
  const n=bm.states||{},fs=pjRule.files||[],ho=bm.handoff?.body||'',more=(t,f)=>`<button type="button" class="ghost" onclick="${f}()">${t}</button>`;
  const tabs=[['candidate',L(['待确认','To confirm'])],['active',L(['生效','Active'])],['off',L(['已停用','Off'])]].filter(([k])=>k==='active'||n[k]);
  // 交接在最上：新会话最先读的就是它。摘要取第一句正文，跳过标题行
  const head=(ho.split('\n').map(x=>x.trim()).find(x=>x&&!x.startsWith('#'))||'').replace(/^[-*]\s+/,'').replace(/!?\[([^\]]*)\]\([^)]*\)/g,'$1').replace(/[*`]/g,'');
  return (ho?`<details class="dr-fold rl-ho"><summary><b>${L(['交接','Handoff'])}</b><span translate="no">${esc(head)}</span><small>${esc([fmtAgo(bm.handoff.at),bm.handoff.agent&&agName(bm.handoff.agent)].filter(Boolean).join(' · '))}</small></summary><div class="sk-md" translate="no">${skMd(ho)}</div></details>`:'')
    +`<div class="rl-bar">${tabs.length>1?`<div class="seg">${tabs.map(([k,t])=>`<button type="button" class="${pjRule.st===k?'act':''}" aria-pressed="${pjRule.st===k}" onclick="pjRuleTab('${k}')">${t} ${n[k]||0}</button>`).join('')}</div>`:`<span class="sub">${L([`${n.active||0} 条生效`,`${n.active||0} active`])}</span>`}${bmQ||(n.active||0)+(n.candidate||0)+(n.off||0)>8?`<input id="bmQuery" type="search" class="grow" value="${esc(bmQ)}" placeholder="${L(['搜索规则','Search rules'])}" aria-label="${L(['搜索规则','Search rules'])}" onkeydown="if(event.key==='Enter'&&!event.isComposing){event.preventDefault();pjRuleTab(pjRule.st)}">`:'<span class="grow"></span>'}${pjRule.tidy?`<span class="sub" role="status">${L(['整理中','Cleaning up'])}</span>`:''}<button type="button" class="mini" onclick="bmEditStart()">${L(['＋ 添加规则','+ Add rule'])}</button>${pjRule.pid?wkMore(more(L(['整理规则','Clean up rules']),'bmReview')+more(L(['补入通用规则','Add shared rules']),'pjRuleFill')):''}</div>`
    +bmList(bmQ?L(['没有匹配的规则','No matching rules']):L(['暂无规则','No rules yet']))
    +(fs.length?`<div class="pr-hd"><b>${L(['项目资料','Project docs'])}</b><span class="lvl-badge num">${fs.length}</span></div><div class="pj-rule-files">${fs.map((f,i)=>`<details class="dr-fold"><summary translate="no">${esc(f.name)} · ${esc(pjShort(f.dir))}${f.updated?' · '+fmtAgo(f.updated):''}</summary>${f.parts?f.parts.map((x,k)=>x.item?`<div class="pj-rf-it"><pre>${esc(x.text.trimEnd())}</pre><a class="f-go" role="button" tabindex="0" onclick="pjRuleTake(${i},${k})" onkeydown="keyAct(event,this)">${L(['收进规则','Move to rules'])}</a></div>`:x.text.trim()?`<pre>${esc(x.text.trim())}</pre>`:'').join(''):`<pre>${esc(f.text)}${f.clipped?'\n…':''}</pre>`}<button class="mini" onclick="postJ('/api/open',{path:pjRule.files[${i}].path}).catch(e=>toast(e.message))">${L(['打开文件','Open file'])}</button></details>`).join('')}</div>`:'');
}
// 候选和现有规则的关系（采用后停用哪几条；模型核对出的重复 / 更新 / 矛盾）：确认前看清楚
function bmRel(v){
  const rel={dup:L(['重复','Duplicate']),update:L(['更新','Updates']),conflict:L(['矛盾','Conflicts'])},off=new Set((v.replaces_rules||[]).map(r=>r.id));
  const rows=[...(v.replaces_rules||[]).map(r=>`<p class="pr-rel"><span class="tg g">${L(['采用后停用','Turns off'])}</span><s translate="no">#${r.id} ${esc(r.content)}</s></p>`),
    ...(v.hints||[]).filter(h=>!off.has(h.id)).map(h=>`<p class="pr-rel"><span class="tg ${h.rel==='conflict'?'w':'n'}">${rel[h.rel]||esc(h.rel)}</span><span translate="no">#${h.id} ${esc(h.content)}</span></p>`)];
  return rows.length?`<div class="pr-rels">${rows.join('')}</div>`:'';
}
// 一键采用候选（不改字）：它要替换的旧条随之停用
async function bmTake(v,at){const r=await postJ('/api/bot/memory',{id:v.id,revision:v.revision,content:v.content,scope:v.scope,project_id:v.project_id,source:v.source,priority:50,...at});const n=(r.retired||v.replaces||[]).length;if(n)toast(L([`已采用，停用了 ${n} 条旧规则`,`Adopted; ${n} old rules turned off`]));}
async function bmAdopt(i){const v=bm?.list[i];if(!v||bmBusy)return;const seq=bmSeq,ticket=bmBusy={};try{await bmTake(v,{namespace:bm.namespace,epoch:bm.epoch});if(seq===bmSeq){await bmLoad();bmNext($('bmBody'),i);}}catch(e){if(seq===bmSeq)toast(e.message);}finally{if(bmBusy===ticket){bmBusy=false;bmRender();}}}
// 现在就整理这个项目的规则：合并、矛盾、过期的建议进「待确认」
async function bmReview(){const own=pjRule;if(own.tidy)return;own.tidy=true;bmRender();try{const r=await postJ('/api/bot/memory/review',{project_id:'work:'+own.pid});if(r.added&&pjRule===own){own.st='candidate';bmPage=1;}toast(r.added?L([`${r.added} 条整理建议待确认`,`${r.added} suggestions to confirm`]):L(['规则不需要整理','Nothing to clean up']));}catch(e){toast(e.message);}finally{own.tidy=false;if(pjRule===own&&!bmEdit)bmLoad();}}
async function pjRuleFill(){const r=await postJ('/api/bot/memory/template',{project_id:pjRule.pid}).catch(e=>{toast('✗ '+e.message);return null});if(!r)return;toast(r.added?L([`已补入 ${r.added} 条`,`Added ${r.added}`]):L(['通用规则已都在','Already all here']));if(r.added)pjRule.st='active';bmLoad();}
function pjRuleTab(k){pjRule.st=k;bmQ=$('bmQuery')?.value.trim()||'';bmPage=1;bmLoad();}
async function bmLoad(){const seq=++bmSeq;bmError='';bmRender();try{const q=new URLSearchParams({page:bmPage,size:30,q:bmQ,project_id:bmProject,scope:bmKind==='candidate'?'':bmKind,state:pjRule?pjRule.st:bmKind==='candidate'?'candidate':''});const v=await req('/api/bot/memory?'+q);if(seq!==bmSeq)return;
  // 这一页处理完了退到有内容的一页；待确认、已停用空了回到「生效」
  if(bmPage>1&&!v.list.length){bmPage=Math.max(1,Math.ceil(v.total/v.size));return bmLoad();}
  if(pjRule&&pjRule.st!=='active'&&!v.total&&!bmQ){pjRule.st='active';return bmLoad();}
  bm=v;}catch(e){if(seq!==bmSeq)return;bm=null;bmError=e.message;}bmRender();}
function bmFilter(kind=bmKind){bmKind=kind;bmQ=$('bmQuery')?.value.trim()||'';bmProject=$('bmProjectFilter')?.value||'';bmPage=1;bm=null;bmLoad();}
const bmEditAt=i=>bmEditStart(bm.list[i]);
function bmEditStart(v){bmEdit=v?{...v}:{scope:pjRule?'project':['user','project','experience'].includes(bmKind)?bmKind:'user',project_id:bmProject};bmRender();}
function bmProjectOptions(value='',empty=true){let items=bm?.projects||[];if(value&&!items.some(p=>p.id===value))items=[...items,{id:value,name:bmEdit?.project_name||value}];return `${empty?`<option value="">${L(['不限定项目','Any project'])}</option>`:''}`+items.map(p=>`<option value="${esc(p.id)}" ${p.id===value?'selected':''}>${esc(p.name)}</option>`).join('');}
function bmRender(){if(view==='bot'&&btTab==='mem'&&!$('drBotMemory').open){$('btPane')._h=null;btPaneRender();return;}if(!$('drBotMemory').open)return;const body=$('bmBody');if(bmError){put(body,errBar(pjRule?L(['无法读取规则','Couldn’t load rules']):L(['无法读取长期记忆','Couldn’t load memories']),bmError,'bmLoad()'));return;}if(!bm){put(body,`<p class="sub">${L(['正在读取记忆…','Loading memories…'])}</p>`);return;}
 put($('bmUse'),bmEdit||pjRule?'':`<span class="sub">${bm.paused?L(['已停用记忆','Memory off']):L(['使用记忆','Memory on'])}</span> <span class="track${bm.paused?'':' on'}" role="switch" aria-checked="${!bm.paused}" tabindex="0" aria-label="${L(['使用长期记忆','Use long-term memory'])}" onclick="bmPause(!bm.paused)" onkeydown="keyAct(event,this)"><span class="knob"></span></span>`);
 if(bmEdit&&pjRule){put(body,`<textarea id="bmContent" rows="6" maxlength="2000" aria-label="${L(['规则内容','Rule'])}">${esc(bmEdit.content||'')}</textarea><div class="actions" style="justify-content:flex-end"><button class="mini" onclick="bmCancelEdit()">${L(['取消','Cancel'])}</button><button class="pri" onclick="bmSave()">${bmEdit.state==='candidate'?L(['保存并采用','Save and adopt']):L(['保存','Save'])}</button></div>`);return;}
 if(bmEdit){put(body,`<div class="actions" style="flex-wrap:wrap"><label class="grow">${L(['类别','Category'])} <nt-select id="bmScope" style="max-width:100%">${['user','project','experience'].map(k=>`<option value="${k}" ${k===(bmEdit.scope||'user')?'selected':''}>${bmScopeName(k)}</option>`).join('')}</nt-select></label><label class="grow" style="min-width:0">${L(['关联项目','Project'])} <nt-select id="bmProjectEdit" style="max-width:100%">${bmProjectOptions(bmEdit.project_id||'')}</nt-select></label></div><textarea id="bmContent" rows="6" maxlength="2000" aria-label="${L(['记忆内容','Memory content'])}">${esc(bmEdit.content||'')}</textarea><label><input id="bmAlways" type="checkbox" ${bmEdit.priority===100||!bmEdit.id?'checked':''}> ${L(['每次相关任务都使用','Always use for relevant tasks'])}</label><div class="actions"><button class="mini" onclick="bmCancelEdit()" ${bmBusy?'disabled':''}>${L(['取消','Cancel'])}</button><button class="pri" onclick="bmSave()" ${bmBusy?'disabled':''}>${L(['保存记忆','Save memory'])}</button></div>`);return;}
 const counts=bm.counts||{},tabs=[['',L(['全部','All'])],['user',bmScopeName('user')],['project',bmScopeName('project')],['experience',bmScopeName('experience')],['candidate',L(['待确认','To confirm'])]];
 if(pjRule){putKeep(body,pjRuleHtml(),'bmQuery');return;}
 put(body,`<div class="seg" style="flex-wrap:wrap;margin-bottom:var(--sp-2)">${tabs.map(([k,t])=>`<button class="${bmKind===k?'act':''}" onclick="bmFilter('${k}')">${t}${typeof counts[k||'all']==='number'?' '+counts[k||'all']:''}</button>`).join('')}</div><div class="actions"><input id="bmQuery" type="search" class="grow" style="min-width:0" value="${esc(bmQ)}" placeholder="${L(['搜索记忆','Search memories'])}" onchange="bmFilter()"><nt-select id="bmProjectFilter" style="min-width:0;max-width:38%" onchange="bmFilter()">${bmProjectOptions(bmProject)}</nt-select><button class="pri" onclick="bmEditStart()">${L(['添加记忆','Add memory'])}</button></div>${bmList(bmKind||bmQ||bmProject?L(['没有符合筛选的记忆','No memories match']):L(['暂无长期记忆','No memories yet']))}`);
}
function bmCancelEdit(){
  if (bmInline) return drClose('drBotMemory');
  drBack('drBotMemory', () => { bmEdit = null; bmRender(); });
}
$('drBotMemory').addEventListener('close', () => {
  if ($('drBotMemory').open) return;
  const panel = bmInline;
  bmInline = null;
  if (panel) {
    ++bmSeq; bmEdit = bm = null; bmBusy = false;
    put($('bmBody'), ''); $('bmBody').inert = false;
    if (btMemCurrent(panel)) btMemLoad(panel.page, true);
  }
});
async function bmSave() {
  if (bmBusy || !bm || !bmEdit) return;
  const value = $('bmContent').value.trim();
  if (!value) return toast(pjRule ? L(['规则内容不能为空', 'Enter the rule']) : L(['记忆内容不能为空','Enter a memory']));
  const [priority, scope, project_id] = pjRule ? [bmEdit.priority || 50, 'project', bmEdit.project_id || bmProject] : [$('bmAlways').checked ? 100 : 50, $('bmScope').value, $('bmProjectEdit').value];
  if (scope === 'project' && !project_id) return toast(L(['尚未选择关联项目','Choose a project']));
  const seq = bmSeq, panel = bmInline, work = bmBusy = {};
  const entry = { ...bmEdit, content: value, priority, scope, project_id, namespace: bm.namespace, epoch: bm.epoch, source: bmEdit.source || 'user:memory-editor' };
  const button = $('bmBody').querySelector('[onclick="bmSave()"]');
  if (button) button.disabled = true;
  $('bmBody').inert = true;
  try {
    await postJ('/api/bot/memory', entry);
    if (seq !== bmSeq || bmBusy !== work || (panel && !btMemCurrent(panel))) return;
    drDirtySet.delete('drBotMemory');
    bmEdit = null;
    if (pjRule && !entry.id) pjRule.st = 'active';
    if (panel) { $('drBotMemory').close(); return; }
    await bmLoad();
  } catch (e) { if (seq === bmSeq && bmBusy === work) toast(e.message); }
  finally {
    if (bmBusy === work) {
      bmBusy = false;
      $('bmBody').inert = false;
      if (button?.isConnected) button.disabled = false;
    }
  }
}
// 一条原则的详情（NDS 28 rules）：内容、项目 · 类别、判断依据（原话）、什么时候生效、适用范围、历次版本
async function bmDetail(i,src=bm){
  const v=src?.list[i],rule=src===bm&&pjRule;if(!v)return;
  let bad='';const h=await req('/api/bot/memory/history?id='+v.id).catch(e=>{bad=e.message;});
  const ev=(h?.events||[]).filter(e=>e.content||['off','on','restore'].includes(e.action));
  const when=fmtAt;
  const act={update:L(['改前','Before edit']),off:L(['停用','Turned off']),on:L(['重新启用','Turned on']),restore:L(['撤销删除','Restored']),delete:L(['删除','Deleted'])};
  const scope=v.scope==='project'?'':v.scope==='user'?L(['所有个人对话可用，不含工作组和团队','All personal chats, not groups or teams']):L(['相关时参考','Used when relevant']);
  const live=v.scope==='project'?L(['本项目的每次对话都带上','Included in every chat of this project']):v.priority>=100?L(['每次对话都带上','Included in every chat']):L(['相关时才带上','Included when relevant']);
  askPop(null,{title:rule?L(['规则','Rule']):L(['工作原则','Working rule']),input:false,actions:[['',L(['关闭','Close'])]],html:`<p translate="no" style="font-size:16px;font-weight:600;margin:0 0 8px">${esc(v.content)}</p>
    <p class="sub">${esc([(src.projects||[]).find(x=>x.id===v.project_id)?.name||'',bmScopeName(v.scope),bad?'':L([`第 ${ev.filter(e=>e.action==='update').length+1} 版`,`Version ${ev.filter(e=>e.action==='update').length+1}`]),v.state==='off'?L(['已停用','Off']):v.state==='candidate'?L(['待确认','To confirm']):''].filter(Boolean).join(' · '))}</p>
    ${bmSource(v.source)||v.source_excerpt?`<div class="dc-sec"><small>${L(['判断依据','Basis'])}</small><p>${esc(bmSource(v.source))}</p>${v.source_excerpt?`<q translate="no">${esc(v.source_excerpt)}${v.source_truncated?'…':''}</q>`:''}</div>`:''}
    <div class="dc-sec"><small>${L(['什么时候生效','When it applies'])}</small><p>${live}</p></div>
    ${scope?`<div class="dv-note n">${ndsIcon('shield')}<span><small>${scope}</small></span></div>`:''}
    ${(h?.revised_by||[]).length?`<div class="dc-sec"><small>${L(['修订版','Revisions'])}</small>${h.revised_by.map(r=>`<div class="dc-item"><span class="grow" translate="no">${esc(r.content)}</span><span class="tg ${r.state==='candidate'?'w':'g'}">${r.state==='candidate'?L(['待确认','To confirm']):r.state==='active'?L(['已采用','Adopted']):L(['已停用','Off'])}</span></div>`).join('')}</div>`:''}
    ${ev.length?`<div class="dc-sec"><small>${L(['历次版本','History'])}</small>${ev.map(e=>`<div class="dc-item"><span class="sub">${when(e.at)} · ${act[e.action]||esc(e.action)}</span><span class="grow" translate="no">${esc(e.content||'')}</span></div>`).reverse().join('')}</div>`:''}${bad?errBar(L(['历次版本','History']),bad,src===bm?`bmDetail(${i})`:`btMemDetail(${i})`):''}`});
}
// 单条停用 / 重新启用、整个记忆的总开关（NDS 28 rules / 30 hub：从「管理记忆」进来也要能停用）
async function bmState(i){const v=bm?.list[i];if(!v||bmBusy)return;const seq=bmSeq,ticket=bmBusy={};try{await postJ('/api/bot/memory',{namespace:bm.namespace,epoch:bm.epoch,id:v.id,revision:v.revision,set_state:v.state==='off'?'active':'off'});if(seq===bmSeq)await bmLoad();}catch(e){if(seq===bmSeq)toast(e.message);}finally{if(bmBusy===ticket){bmBusy=false;bmRender();}}}
async function bmPause(off){if(!bm||bmBusy)return;const seq=bmSeq,ticket=bmBusy={};try{await postJ('/api/bot/memory',{namespace:bm.namespace,epoch:bm.epoch,paused:off});if(seq===bmSeq){bm.paused=off;bcPref=undefined;toast(off?L(['已停用记忆，之后的对话不再带上长期记忆','Memory off']):L(['已重新使用长期记忆','Memory on']));}}catch(e){if(seq===bmSeq)toast(e.message);}finally{if(bmBusy===ticket){bmBusy=false;bmRender();}}}
async function bmDelete(i){const v=bm?.list[i];if(!v||bmBusy)return;const at={namespace:bm.namespace,epoch:bm.epoch},seq=bmSeq,ticket=bmBusy={};try{await postJ('/api/bot/memory/delete',{...at,id:v.id,revision:v.revision});bmGone(v,at);if(seq===bmSeq){await bmLoad();if(v.state==='candidate')bmNext($('bmBody'),i);}}catch(e){if(seq===bmSeq)toast(e.message);}finally{if(bmBusy===ticket){bmBusy=false;bmRender();}}}
const bmGone=(v,at)=>toast(v.state==='candidate'?L(['没有采用','Rejected']):L(['已删除','Deleted']),{label:L(['撤销','Undo']),run:async()=>{try{await postJ('/api/bot/memory',{...at,id:v.id,restore:true});}catch(e){return toast(e.message);}if(pjRule)pjRule.st=v.state;if($('drBotMemory').open)bmLoad();if(btMemCurrent(btMem))btMemLoad(btMem.page,true);}});

const bcWan = n => n >= 1e4 ? L([(n / 1e4).toFixed(n < 1e5 ? 1 : 0).replace(/\.0$/, '') + ' 万', n >= 1e6 ? (n / 1e6).toFixed(n < 1e7 ? 1 : 0).replace(/\.0$/, '') + 'M' : Math.round(n / 1e3) + 'k']) : String(n || 0);
// 模型右边的圆环：上下文用了自动压缩上限的多少，点一下改上限
const bcUse = () => bc?.compact_at ? inCtx(bc.ctx, bc.compact_at, bc.today, 'bcCtxEdit()') : '';
async function bcCtxEdit() {
  const v = await askPop(null, { title: L(['上下文超过多少万 tokens 时自动压缩', 'Compact when context exceeds (×10k tokens)']), value: String(bc.compact_at / 1e4), ok: L(['保存', 'Save']) });
  const n = Math.round(parseFloat(v) * 1e4); if (v === null || !(n > 0)) return;
  await postJ('/api/bot/chat/new', { compact_at: n }).catch(e => toast(e.message)); await bcLoad(); renderBots();
}
async function bcNew() { try { await postJ('/api/bot/chat/new', {}); } catch (e) { return toast(e.message); } bcOlder = false; bcLimit = 200; await bcLoad(); renderBots(); }
// 清空对话：2a4e6436 重构时函数被删、菜单里的按钮还在，点了只报 bcClear is not defined（全量审查找回）
async function bcClear() {
  if (await askPop(null, { title: L(['删除全部对话记录？', 'Delete all chat history?']), input: false, danger: true, ok: L(['删除', 'Delete']) }) === null) return;   // 不可恢复（原来点了就清）
  await postJ('/api/bot/chat/clear', {}).catch(e => toast(e.message));
  await bcLoad(); renderBots();
}
