// ── Bot 技能：页头「技能」抽屉——按分类列已装的、开关、点开看来源 / 原文 / 检查更新 / 卸载；装新的在对话里跟 Bot 说 ──
const SK_TOOLS = ['nuttle__use_skill', 'nuttle__read_skill_file', 'nuttle__find_skills', 'nuttle__install_skills', 'nuttle__enable_skill'];
let sk = null, skCat = '', skCur = '', skSrc = null, skErr = '', skSeq = 0;
// 读取失败（SK87-02）：原来吞掉，第一次就失败时显示「启用 0 / 0」「还没装别的技能」。现在记下原因：没有旧数据就说原因 + 重试，有旧数据就留着标「未能更新」；
// 只认最后一次读取（关了再开、连点重试，旧请求晚回来不覆盖）
async function skLoad() {
  const seq = ++skSeq;
  try { const r = await req(`/api/bot/skills?lang=${LANG}`); if (seq === skSeq) { sk = r; skErr = ''; } }
  catch (e) { if (seq === skSeq) skErr = e.message || String(e); }
}
async function skRetry(btn) { if (btn) btn.disabled = true; await skLoad(); skRender(); }
const skNum = n => +n >= 1000 ? `${(+n / 1000).toFixed(1).replace(/\.0$/, '')}k` : String(n);
// 命令 → 名字（标签、卡片用）；没装的照原样
function skName(n) {
  const x = (sk?.items || []).find(i => i.cmd === n || i.id === n || i.name === n);
  return x?.name || n || '';
}
let pmPrompt=false;
async function pmAsk(options){pmPrompt=true;try{return await askPop(null,options)}finally{pmPrompt=false}}
let ppData=null,ppMarket=null,ppView='installed',ppQ='',ppSource='',ppPage=1,ppError='',ppBusy=false,ppSeq=0,ppTimer=0;
let mmData=null,mmDetail=null,mmError='',mmBusy=false,mmSeq=0,mmPage=1,mmQ='',mmDraft=null,skMode='skills';
function pmIdentityChanged(){if(pmPrompt){if($('popAsk').open)$('popAsk').close();put($('paTitle'),'');put($('paMsg'),'');}++ppSeq;++mmSeq;clearTimeout(ppTimer);ppData=ppMarket=mmData=mmDetail=mmDraft=null;ppQ=ppSource=mmQ=ppError=mmError='';ppBusy=mmBusy=false;skMode='skills';if($('drPiPackages')?.open)$('drPiPackages').close();if($('drSkill')?.open)$('drSkill').close();put($('ppBody'),'');put($('skBody'),'');}
async function ppOpen(){drOpen('drPiPackages');await ppLoad();}
async function ppLoad(){const seq=++ppSeq,g=teamPageGeneration;clearTimeout(ppTimer);ppError='';ppRender();try{const v=await req('/api/bot/packages?page='+ppPage+'&size=20');if(seq!==ppSeq||g!==teamPageGeneration)return;ppData=v;if(ppView==='discover'){const m=await req('/api/bot/packages?discover=1&page='+ppPage+'&size=20&q='+encodeURIComponent(ppQ));if(seq!==ppSeq||g!==teamPageGeneration)return;ppMarket=m;}}catch(e){if(seq!==ppSeq||g!==teamPageGeneration)return;ppError=e.message;}ppRender();if(ppData?.job?.state==='running'&&$('drPiPackages').open)ppTimer=setTimeout(ppLoad,1800);}
function ppSwitch(v){ppView=v;ppPage=1;ppMarket=null;ppLoad();}
function ppRender(){if(!$('drPiPackages').open)return;const active=document.activeElement,focus=['ppQ','ppSource'].includes(active?.id)?[active.id,active.selectionStart,active.selectionEnd]:null;
 const d=ppView==='discover'?ppMarket:ppData,j=ppData?.job,busy=ppBusy||j?.state==='running'||!ppData;
 put($('ppBody'),`<div class="pp-top"><div class="seg"><button class="${ppView==='installed'?'act':''}" onclick="ppSwitch('installed')">${L(['已安装','Installed'])}</button><button class="${ppView==='discover'?'act':''}" onclick="ppSwitch('discover')">${L(['发现','Discover'])}</button></div><span class="pp-cat">${extLink('https://pi.dev/packages',L(['官方目录 ↗','Official catalog ↗']))}</span></div>
 ${ppView==='discover'?`<div class="actions"><input id="ppQ" class="grow" style="min-width:0" aria-label="${L(['搜索Pi插件','Search Pi packages'])}" maxlength="100" value="${esc(ppQ)}" oninput="ppQ=this.value" onkeydown="if(event.key==='Enter'){ppPage=1;ppLoad()}"><button class="mini" onclick="ppPage=1;ppLoad()">${L(['搜索','Search'])}</button></div>`:''}
 <div class="actions"><input id="ppSource" class="grow" style="min-width:0" aria-label="${L(['包来源','Package source'])}" placeholder="npm:name@1.2.3 / git:https://… / ${L(['本机目录','local folder'])}" value="${esc(ppSource)}" oninput="ppSource=this.value"><button class="mini" onclick="ppInstall()" ${busy?'disabled':''}>${L(['安装','Install'])}</button></div>
 ${j?`<div class="${j.state==='failed'?'side-alert':'sub'}" role="status"><b>${esc(j.state==='running'?L(['正在处理','Working']):j.state==='failed'?L(['操作失败','Failed']):L(['已完成','Completed']))}</b> · ${esc(j.message||'')}${j.error?`<p>${esc(j.error)}</p>`:''}${j.state==='running'?` <button class="mini" onclick="ppAct('cancel',null)">${L(['取消','Cancel'])}</button>`:''}<details><summary>${L(['日志','Log'])}</summary><pre style="white-space:pre-wrap;overflow-wrap:anywhere">${esc((j.log||[]).join('\n'))}</pre></details></div>`:''}
 ${ppError?`<div class="side-alert" role="alert">${esc(ppError)} <button class="mini" onclick="ppLoad()">${L(['重试','Retry'])}</button></div>`:''}
 ${!d?`<p class="sub" aria-busy="true">${L(['正在读取…','Loading…'])}</p>`:!d.list.length?dsNone(ppView==='discover'?'search':'layers',ppView==='discover'?L(['没有匹配的包','No matching Pi packages']):L(['暂无已安装的插件','No Pi packages installed'])):d.list.map((p,i)=>{const m=p.manifest||p;return `<div class="sk-row" style="display:block"><b translate="no">${m.url||p.url?extLink(m.url||p.url,esc(m.name||p.source)):esc(m.name||p.source)}</b><span class="sub"> · ${esc(m.version||'')}</span><p class="sub" style="overflow-wrap:anywhere">${esc(m.description||p.source)}${p.manifest?' · '+['extensions','skills','prompts','themes'].filter(k=>m[k]?.length).map(k=>L({extensions:['扩展','Extensions'],skills:['技能','Skills'],prompts:['提示模板','Prompts'],themes:['终端主题','Terminal themes']}[k])+': '+m[k].length).join(' · '):''}</p><div class="actions">${ppView==='discover'?`<button class="mini pri" onclick="ppInstall(${i})" ${busy?'disabled':''}>${L(['安装','Install'])}</button>`:`<button class="mini" onclick="ppAct('enable',${i})" ${busy?'disabled':''}>${p.enabled?L(['停用','Disable']):L(['启用','Enable'])}</button><button class="mini" onclick="ppAct('update',${i})" ${busy?'disabled':''}>${L(['更新','Update'])}</button><button class="mini danger" onclick="ppAct('remove',${i})" ${busy?'disabled':''}>${L(['卸载','Remove'])}</button>`}</div></div>`}).join('')}
 ${d&&d.total>20?`<div class="actions"><button class="mini" ${ppPage===1?'disabled':''} onclick="ppPage--;ppLoad()">‹</button><span class="sub">${ppPage} / ${Math.ceil(d.total/20)}</span><button class="mini" ${ppPage*20>=d.total?'disabled':''} onclick="ppPage++;ppLoad()">›</button></div>`:''}`);
 if(focus){const el=$(focus[0]);el?.focus();el?.setSelectionRange(focus[1],focus[2]);}
}
async function ppInstall(i){if(ppBusy||ppData?.job?.state==='running')return;const source=typeof i==='number'?ppMarket?.list[i]?.source:ppSource.trim();if(!source)return toast(L(['尚未填写包来源与准确版本','Enter a package source and exact version']));await ppAct('install',null,source);}
async function ppAct(action,index,source){if(ppBusy)return;const p=index==null?null:ppData?.list[index],snapshot=ppData,g=teamPageGeneration;if(!snapshot)return;++ppSeq;clearTimeout(ppTimer);ppBusy=true;ppRender();try{
 if(['install','update','remove'].includes(action)){const agreed=await pmAsk({title:L([action==='remove'?'卸载Pi插件？':'信任并'+(action==='update'?'更新':'安装')+' Pi 插件？',action==='remove'?'Remove Pi package?':'Trust this Pi package?']),msg:(source||p?.manifest?.installedSource||p?.source||'')+'\n'+L([action==='remove'?'停止后续加载；保留安装缓存和原始来源文件。':'包及其依赖可执行本机代码，拥有你的用户权限。仅安装你信任的来源；后续新任务加载。','Packages and dependencies can execute local code with your user permissions. Install trusted sources only; new runs load the package.']),input:false,ok:L([action==='remove'?'卸载':'信任并继续',action==='remove'?'Remove':'Trust and continue']),danger:action==='remove'});if(agreed===null)return;}
 if(g!==teamPageGeneration||snapshot!==ppData&&snapshot.namespace!==ppData?.namespace)return;
 const body={action,source:source||p?.source,revision:p?.revision,enabled:p?!p.enabled:undefined,trust:true,job_id:snapshot.job?.id,namespace:snapshot.namespace,epoch:snapshot.epoch};
 const v=await postJ('/api/bot/packages',body);if(g!==teamPageGeneration)return;ppData=v;ppError='';
 }catch(e){if(g===teamPageGeneration)ppError=e.message;}finally{if(g===teamPageGeneration){ppBusy=false;ppRender();if(ppData?.job?.state==='running')ppTimer=setTimeout(ppLoad,500);}}
}
async function mmOpen(){skMode='methods';mmDetail=null;mmDraft=null;mmError='';drOpen('drSkill');await mmLoad();}
async function mmLoad(id){const seq=++mmSeq,g=teamPageGeneration;mmError='';mmRender();try{const v=await req('/api/bot/methods?'+new URLSearchParams(id?{id}:{page:mmPage,size:20,q:mmQ}));if(seq!==mmSeq||g!==teamPageGeneration)return;if(id)mmDetail=v.item;else{mmData=v;mmDetail=null;}}catch(e){if(seq!==mmSeq||g!==teamPageGeneration)return;mmError=e.message;}mmRender();}
function mmRequirements(m){
  const r=m.recipe||{},conditions=Array.isArray(r.preconditions)?r.preconditions:[];
  const names={'User requested a table report':L(['已明确要求生成表格报告','Table report requested']),
    'Exactly one CSV/XLSX input':L(['本轮只附一份 CSV 或 XLSX','Attach exactly one CSV or XLSX']),
    'Python 3 available':L(['执行环境可使用 Python 3','Python 3 available'])};
  return `<section class="ability-steps"><b>${L(['运行前核对','Before running'])}</b>
    <ul>${conditions.map(t=>`<li>${esc(Object.hasOwn(names,t)?names[t]:t)}</li>`).join('')}</ul>
    ${r.template==='builtin:table_report'?L(['每次运行脚本仍需单独审批，验证结果不代表当前文件已授权','Each script run needs separate approval. Validation does not grant file access.']):''}</section>`;
}
function mmRender(){if(skMode!=='methods'||!$('drSkill').open)return;put($('skHd'),`<button class="back-btn" onclick="${mmDetail||mmDraft?'mmDetail=mmDraft=null;mmLoad()':'skOpen()'}">‹ ${L(['返回','Back'])}</button><b class="grow">${L(['我的方法','My methods'])}</b><button class="mini" onclick="mmDraft={name:L(['表格报告','Table report'])};mmDetail=null;mmRender()" ${mmBusy||!mmData?'disabled':''}>${L(['新方法','New method'])}</button><button class="ghost-pill dr-x" aria-label="${L(['关闭', 'Close'])}" title="${L(['关闭', 'Close'])}" onclick="drClose('drSkill')">✕</button>`);
 let body=!mmDetail&&!mmDraft&&resumeAllowed()&&teamPageScope?`<p class="sub"><button class="mini" onclick="methodPrompts()">${L(['常用提问','Saved prompts'])}</button></p>`:'';
 if(mmError)body+=`<div class="side-alert" role="alert">${esc(mmError)} <button class="mini" onclick="mmLoad(mmDetail?.id)">${L(['重试','Retry'])}</button></div>`;
 if(mmBusy)body+=`<p class="sub" role="status" aria-busy="true">${L(['正在处理…','Working…'])}</p>`;
 if(mmDraft){body+=`<label>${L(['方法名称','Method name'])}<input id="mmName" maxlength="80" style="width:100%" value="${esc(mmDraft.name||'')}" oninput="mmDraft.name=this.value"></label><p class="sub">${L(['表格报告：CSV / XLSX → 检查 → 运行 → 核对产物','Table report: one CSV/XLSX → inspect input → approve the built-in script → check four artifacts. Prior inputs, paths and approvals are not copied.'])}</p><div class="actions end"><button class="mini" onclick="mmDraft=null;mmRender()" ${mmBusy?'disabled':''}>${L(['取消','Cancel'])}</button><button class="mini pri" onclick="mmAct('create')" ${mmBusy||!mmData?'disabled':''}>${L(['保存候选','Save candidate'])}</button></div>`;}
 else if(mmDetail){const m=mmDetail;body+=`<h3 translate="no">${esc(m.name)}</h3><p class="sub">v${m.version} · ${esc(mmStatus(m))} · ${esc(/^task:/.test(m.source)?L(['由任务保存','Saved from a task']):L(['你新建的','Created by you']))}</p>${mmRequirements(m)}<ol>${(m.recipe.steps||[]).map(t=>`<li translate="no">${esc(t)}</li>`).join('')}</ol><p class="sub">${esc(m.recipe.permissions)}</p><details><summary>${L(['条件、依赖与版本','Conditions and dependencies'])}</summary><pre style="white-space:pre-wrap;overflow-wrap:anywhere">${esc(JSON.stringify(m.recipe,null,2))}</pre></details><div class="tk-sec2">${L(['验证结果','Validation'])}</div>${m.validation?.cases?.map(c=>`<p class="sub">${esc(c.name)} · ${c.passed?'✓':'✗'}</p>`).join('')||`<p class="sub">${esc(m.validation?.error||(m.validation?.passed===true?L(['验证已通过，未返回用例明细','Passed without case details']):m.validation?.passed===false?L(['验证未通过','Validation failed']):L(['尚未验证','Not validated'])))}</p>`}<details><summary>${L(['版本与使用记录','Versions and usage'])}</summary><p class="sub">${L(['只计真实执行回执', 'Counts real run receipts only'])}</p>${(m.versions||[]).map(v=>`<p class="sub">v${v.version} · ${esc(v.state)} · ${esc(v.digest)}</p>`).join('')}${(m.uses||[]).map(v=>`<p class="sub">v${v.version} · ${esc(v.status)} · ${esc(v.run_id)}</p>`).join('')}</details><div class="actions end">${m.validation?.passed!==true?`<button class="mini pri" onclick="mmAct('validate')" ${mmBusy?'disabled':''}>${L(['验证','Validate'])}</button>`:!m.enabled||m.active_version!==m.version?`<button class="mini pri" onclick="mmAct('publish')" ${mmBusy?'disabled':''}>${L(['启用此版本','Enable this version'])}</button>`:''}${m.enabled?`<button class="mini" onclick="mmAct('disable')" ${mmBusy?'disabled':''}>${L(['停用','Disable'])}</button>`:''}${wkMore(`<button class="ghost" onclick="mmAct('validate')" ${mmBusy?'disabled':''}>${L(['重新验证','Revalidate'])}</button><button class="ghost" onclick="mmAct('revise')" ${mmBusy?'disabled':''}>${L(['新版本','New version'])}</button><button class="ghost danger" onclick="mmAct('delete')" ${mmBusy?'disabled':''}>${L(['删除','Delete'])}</button>`)}</div>`;}
 else{if(mmQ||mmData?.list.length)body+=`<div class="actions"><input class="grow" style="min-width:0" id="mmQ" data-nodirty aria-label="${L(['搜索方法','Search methods'])}" placeholder="${L(['搜索方法','Search methods'])}" value="${esc(mmQ)}" oninput="mmQ=this.value" onkeydown="if(event.key==='Enter'){mmPage=1;mmLoad()}"><button class="mini" onclick="mmPage=1;mmLoad()">${L(['搜索','Search'])}</button></div>`;body+=!mmData?`<p class="sub">${L(['正在读取…','Loading…'])}</p>`:!mmData.list.length?dsNone(mmQ?'search':'book',mmQ?L(['没有匹配的方法','No matching methods']):L(['暂无方法', 'No methods yet'])):mmData.list.map(m=>`<div class="sk-row"><button class="ghost grow" style="text-align:left;min-width:0" onclick="mmLoad(${m.id})"><b translate="no">${esc(m.name)}</b><span class="sub"> v${m.version} · ${esc(mmStatus(m))}</span></button></div>`).join('');if(mmData?.total>20)body+=`<div class="actions"><button class="mini" ${mmPage===1?'disabled':''} onclick="mmPage--;mmLoad()">‹</button><span>${mmPage}</span><button class="mini" ${mmPage*20>=mmData.total?'disabled':''} onclick="mmPage++;mmLoad()">›</button></div>`;}
 if(!mmDraft&&!mmDetail&&resumeAllowed()&&teamPageScope&&abilityRead(resumeKey('practice:keyword-method'))?.prompts&&(!mmQ||W('选词复盘','Keyword review').toLowerCase().includes(mmQ.toLowerCase()))){
   body+=`<div class="sk-row"><button type="button" class="ghost grow" onclick="caseFromMethod()"><b>${W('选词复盘','Keyword review')}</b><span class="sub">${W('本机练习方法 · 仅复用三个步骤的提示词','Local practice · Reuse the three prompts only')}</span></button></div>`;
 }
 put($('skBody'),body);
}
function caseFromMethod(){
  const k=ndsManaged?.d?.k||(view==='bot'?'bc':view==='as'?'as':'');
  if(!ndsLeaveManaged())return;
  if($('drSkill').open)$('drSkill').close();
  caseOpen(k,true);
}
function mmStatus(m){if(m.enabled&&m.active_version!==m.version)return L([`v${m.active_version}已启用 · 新版本${m.validation?.passed?'待启用':'待验证'}`,`v${m.active_version} active · new version pending`]);return m.enabled?L(['已启用','Enabled']):m.state==='paused'?L(['执行失败 · 已暂停','Execution failed · paused']):m.state==='verified'?L(['已验证 · 未启用','Verified · disabled']):L(['候选 · 未验证','Candidate · unverified']);}
async function mmFromTask(id){const g=teamPageGeneration;await mmOpen();if(g!==teamPageGeneration)return;mmDraft={name:L(['表格报告','Table report']),task_id:id};mmRender();}
async function mmAct(action){if(mmBusy||!mmData)return;const g=teamPageGeneration,snapshot=mmData,m=mmDetail,draft=mmDraft&&{...mmDraft};if(action==='delete'&&await pmAsk({title:L(['删除此方法？','Delete this method?']),msg:L(['停止后续匹配，已有执行记录保留','Stops future matching; execution history is retained.']),input:false,danger:true,ok:L(['删除','Delete'])})===null)return;if(g!==teamPageGeneration)return;
 const mutationSeq=++mmSeq;mmBusy=true;mmError='';mmRender();try{const v=await postJ('/api/bot/methods',{action,id:m?.id,revision:m?.revision,...(action==='create'?draft:{}),namespace:snapshot.namespace,epoch:snapshot.epoch});if(g!==teamPageGeneration||mutationSeq!==mmSeq)return;mmDraft=null;drDirtySet.delete('drSkill');if(action==='delete')await mmLoad();else await mmLoad(v.id);}
 catch(e){if(g===teamPageGeneration)mmError=e.message;}finally{if(g===teamPageGeneration){mmBusy=false;mmRender();}}
}
async function skOpen() {
  btSkHome();
  skMode='skills';
  skCur = ''; skSrc = null;
  drOpen('drSkill');
  skRender();   // 先出「正在读取」，不拿空清单冒充
  await skLoad();
  skRender();
}
function skRender() {
  if (view === 'bot' && btTab === 'caps') { $('btPane')._h = null; btPaneRender(); btSkSrc = btSkSrc && skSrc?.id === btSkSrc.id && skSrc.text != null ? { ...btSkSrc, text: skSrc.text } : btSkSrc; if (!$('drSkill').open) return; }
  if(skMode==='methods')return mmRender();
  const close = (skSrc?.edit ? '' : `<button class="mini" onclick="mmOpen()">${L(['我的方法','My methods'])}</button>`) + `<button class="ghost-pill dr-x" aria-label="${L(['关闭', 'Close'])}" title="${L(['关闭', 'Close'])}" onclick="drClose('drSkill')">✕</button>`;
  if (!sk) {
    put($('skHd'), `<b style="flex:1">${L(['技能', 'Skills'])}</b>${close}`);
    return put($('skBody'), skErr ? dsNone('alert', L(['技能清单读取失败', 'Could not load skills']), skErr, `<button class="ghost-pill" onclick="skRetry(this)">${L(['重试', 'Retry'])}</button>`)
      : `<p class="sub" aria-busy="true">${L(['正在读取…', 'Loading…'])}</p>`);
  }
  const items = sk?.items || [], on = items.filter(i => i.on).length, mine = items.filter(i => !i.builtin);
  const cur = skSrc && items.find(x => x.id === skSrc.id) || {};
  put($('skHd'), skSrc ? `<button class="mini" onclick="skBack()">← ${esc(L(['技能', 'Skills']))}</button><b style="flex:1" translate="no">${esc(skSrc.name)}${skSrc.edit ? L([' · 编辑', ' · Edit']) : ''}</b>`
      + (skSrc.edit ? '' : `${cur.custom ? `<button class="mini" onclick="skReset()">${L(['恢复默认', 'Restore default'])}</button>` : ''}<button class="mini" onclick="skEditOpen()">${L(['编辑', 'Edit'])}</button>`) + close
    : `<b style="flex:1">${L(['技能', 'Skills'])} <span class="sub num">${L([`启用 ${on} / ${items.length}`, `${on} of ${items.length} on`])}</span>${skErr ? ` <span class="chip a" title="${esc(skErr)}">${L(['未能更新', 'Not updated'])}</span> <button class="mini" onclick="skRetry(this)">${L(['重试', 'Retry'])}</button>` : ''}</b>${mine.length ? `<button class="ghost" onclick="skAskBot()">${L(['让 Bot 装', 'Ask Bot to install'])}</button>` : ''}`
      + wkMore(`<button class="ghost" onclick="skPickDir()">${L(['从文件夹装…', 'Install from a folder…'])}</button>`) + close);
  if (skSrc) {
    // 文件切换：主 SKILL.md 在前；子技能的 SKILL.md 用目录名，其余用文件名；放不下就换行
    const main = sk.items.find(x => x.id === skSrc.id)?.main, md = skSrc.files.filter(f => /\.md$/i.test(f)).sort((a, b) => (b === main) - (a === main));
    const nm = f => /(^|\/)SKILL\.md$/i.test(f) && f !== main ? f.split('/').slice(-2, -1)[0] : f.split('/').pop();
    const files = !skSrc.edit && md.length > 1 ? `<div class="seg sk-seg sk-files">${md.slice(0, 24).map(f => `<button class="${f === skSrc.path ? 'act' : ''}" title="${esc(f)}" onclick="skSource('${skSrc.id}',${esc(JSON.stringify(f))})" translate="no">${esc(nm(f))}</button>`).join('')}</div>` : '';
    if (skSrc.edit) {
      const prof = skSrc.id === 'builtin:profile', s = cur.src || {};
      const note = prof ? `<span id="skEdN">${[...skSrc.text].length}</span> / 2000`
        : cur.builtin ? L(['修改仅作用于本机副本，可随时恢复默认', 'Edits this computer’s copy; you can restore the default anytime'])
        : s.kind === 'github' ? L(['修改仅作用于本机副本；检测到新版时会先询问是否覆盖', 'Edits the local copy; a later update asks before overwriting it'])
        : L(['修改仅作用于本机副本', 'Edits the local copy']);
      return put($('skBody'), `<textarea id="skEd" class="sk-ed" translate="no"${prof ? ' maxlength="2000"' : ''} oninput="drDirty('drSkill')${prof ? ";$('skEdN').textContent=[...this.value].length" : ''}">${esc(skSrc.text)}</textarea>`
        + `<div class="sk-ft"><span class="grow">${note}</span><button class="mini" onclick="skEditCancel()">${L(['取消', 'Cancel'])}</button><button class="mini pri" onclick="skEditSave(this)">${L(['保存', 'Save'])}</button></div>`);
    }
    const body = skMd(skSrc.text), s = cur.src || {};
    const from = cur.builtin || s.kind === 'bundled' ? (skSrc.id === 'builtin:profile' ? L(['自带 · 自行编写', 'Built-in · written by you']) : L(['自带', 'Built-in'])) : s.kind === 'github' ? s.repo : s.kind === 'public-zip' ? s.url : L(['本机文件夹', 'A local folder']);
    const lead = [skSrc.id !== 'builtin:profile' && cur.desc, from, (cur.edited || cur.custom) && L(['本机改过', 'Edited here']), L([`${[...skSrc.text].length} 字`, `${[...skSrc.text].length} chars`])].filter(Boolean).map(esc).join(' · ');
    // 依赖清单（NDS 29）：requires 列出要用的命令，缺的标红，缺依赖时 Bot 用不了这个技能
    const deps = skSrc.requires?.length ? `<div class="sk-deps">${W('依赖','Requires')} · ${skSrc.requires.map(r => `<span class="${skSrc.missing?.includes(r) ? 'sk-dep-miss' : ''}" translate="no">${esc(r)}${skSrc.missing?.includes(r) ? W(' · 缺少',' · missing') : ''}</span>`).join(' ')}${skSrc.missing?.length ? `<p class="sub">${W('缺少依赖时无法使用，安装后重新打开本页核对','Unavailable until the missing tools are installed; reopen to recheck')}</p>` : ''}</div>` : '';
    return put($('skBody'), `${files}${deps}<div class="sk-md" translate="no"><div class="lead">${lead}</div>${body || `<p class="sub">${L(['暂无内容，点击右上「编辑」填写', 'Nothing yet. Click Edit to write some'])}</p>`}</div>`);
  }
  const cats = [...new Set(items.map(i => i.cat))], shown = items.filter(i => !skCat || i.cat === skCat);
  const seg = cats.length > 1 ? `<div class="seg sk-seg"><button class="${skCat ? '' : 'act'}" onclick="skCat='';skRender()">${L(['全部', 'All'])}<small>${items.length}</small></button>${cats.map(c => `<button class="${c === skCat ? 'act' : ''}" onclick="skCat=${esc(JSON.stringify(c))};skRender()" translate="no">${esc(c)}<small>${items.filter(i => i.cat === c).length}</small></button>`).join('')}</div>` : '';
  const groups = [...new Set(shown.map(i => i.cat))].map(c => `<div class="sk-sec" translate="no">${esc(c)}</div>${shown.filter(i => i.cat === c).map(skRow).join('')}`).join('');
  // Bot 的三种扩展从这一个入口进：技能在这里，外部服务与插件点了去各自原有的抽屉。原来三个入口分在 Bot 页头、Bot ⋯、设置
  const caps = `<div class="seg sk-caps" style="margin-bottom:12px"><button class="act">${L(['技能', 'Skills'])}</button><button onclick="drClose('drSkill');extOpen()">${L(['外部服务', 'Services'])}${bcExt?.items?.length ? ' ' + bcExt.items.length : ''}</button><button onclick="drClose('drSkill');ppOpen()">${L(['插件', 'Plugins'])}</button></div>`;
  put($('skBody'), caps + seg + groups + (mine.length ? '' : dsNone('boxes', L(['暂无其他技能', 'No other skills yet']), '', `<button class="btn-ok" onclick="skAskBot()">${L(['由 Bot 安装', 'Ask Bot to install'])}</button>`)));
}
function skRow(i) {
  const tags = [i.note && `<span class="chip a">${esc(i.note)}</span>`, i.scripts && `<span class="chip n">${L(['Python运行须审批', 'Python requires approval'])}</span>`, (i.edited || i.custom) && `<span class="chip n">${L(['本机改过', 'Edited here'])}</span>`].filter(Boolean).join('');
  const sw = `<span class="track${i.on ? ' on' : ''}" role="switch" aria-checked="${!!i.on}" aria-label="${esc(i.name)}" tabindex="0" onclick="event.stopPropagation();skSet('${i.id}',${!i.on})" onkeydown="if(event.key===' '||event.key==='Enter'){event.preventDefault();this.click()}"><span class="knob"></span></span>`;
  const open = skCur === i.id, s = i.src || {}, prof = i.id === 'builtin:profile';
  const day = x => x ? fuRel(typeof x === 'number' ? x : Date.parse(x) / 1000, false) : '';
  // 自带的（我的设定、评估、案例）展开也一样：信息 + 「打开」
  const bx = open && i.builtin ? `<div class="sk-x" onclick="event.stopPropagation()"><dl class="sk-kv">
      <dt>${L(['来自', 'From'])}</dt><dd>${prof ? L(['自带 · 自行编写', 'Built-in · written by you']) : L(['自带', 'Built-in'])}</dd>
      ${prof ? `<dt>${L(['字数', 'Length'])}</dt><dd class="num">${[...(i.text || '')].length} / 2000</dd><dt>${L(['用过', 'Used'])}</dt><dd>${i.on && i.text ? L(['用到时读', 'Read when needed']) : L(['关着，不带', 'Off, not sent'])}</dd>`
        : `<dt>${L(['用法', 'How'])}</dt><dd><code>/${esc(i.cmd)}</code>${L(['后面接你的内容', 'followed by your request'])}</dd>`}</dl>
      <div class="acts"><button class="mini" onclick="skSource('${i.id}')">${L(['打开', 'Open'])}</button></div></div>` : '';
  const x = bx || (open ? `<div class="sk-x" onclick="event.stopPropagation()"><dl class="sk-kv">
      <dt>${L(['来自', 'From'])}</dt><dd>${s.kind === 'github' ? `<code>${esc(s.repo)}</code>${[s.stars != null && `★${skNum(s.stars)}`, s.license && s.license !== 'NOASSERTION' && s.license].filter(Boolean).join(' · ')}` : s.kind === 'bundled' ? L(['自带', 'Built-in']) : L(['本机文件夹', 'A local folder'])}</dd>
      <dt>${L(['版本', 'Version'])}</dt><dd>${[s.version, s.pushed && L([`仓库 ${day(s.pushed)} 更新`, `repo updated ${day(s.pushed)}`]), i.upd && L([`${day(i.upd)} 装`, `installed ${day(i.upd)}`])].filter(Boolean).map(esc).join(' · ')}</dd>
      ${i.subs?.length ? `<dt>${L(['包含', 'Includes'])}</dt><dd>${i.subs.map(n => `<code>${esc(n)}</code>`).join('')}</dd>` : ''}
      <dt>${L(['用过', 'Used'])}</dt><dd>${i.used?.n ? L([`${i.used.n} 次 · 最近 ${fuRel(i.used.at, true)}`, `${i.used.n} times · last ${fuRel(i.used.at, true)}`]) : L(['尚未使用', 'Not yet'])}</dd></dl>
      <div class="acts"><button class="mini" onclick="skSource('${i.id}')">${L(['打开', 'Open'])}</button>${s.kind === 'github' ? `<button class="mini" onclick="skUpdate('${i.id}',this)">${L(['检查更新', 'Check for update'])}</button>` : ''}${s.kind === 'bundled' || String(i.id).startsWith('builtin:') ? '' : `<button class="mini" onclick="skVersions('${i.id}')">${L(['版本记录', 'Versions'])}</button>`}${s.kind === 'bundled' ? '' : `<span class="grow"></span><button class="mini danger" onclick="skRemove('${i.id}')">${L(['卸载', 'Uninstall'])}</button>`}</div></div>` : '');
  const d = prof && !i.text ? L(['尚未填写', 'Not written yet']) : i.desc;
  return `<div class="sk-row${i.on ? '' : ' off'}${open ? ' open' : ''}${prof && !i.text ? ' empty' : ''}" data-sk="${esc(i.id)}" onclick="skToggle('${i.id}')"><div class="t" role="button" tabindex="0" aria-expanded="${open}" onkeydown="keyAct(event,this)"><b translate="no">${esc(i.name)}</b><code translate="no">/${esc(i.cmd)}</code>${tags}</div><div class="d" translate="no" title="${esc(d)}">${esc(d)}</div>${sw}${x}</div>`;
}
// 键盘可达（SK87-01）：标题区是展开控件（Enter / 空格），重画后焦点回到这一行，不丢到页首
const skFocusRow = id => $('skBody').querySelector(`[data-sk="${CSS.escape(id)}"] .t`)?.focus();
function skToggle(id) { skCur = skCur === id ? '' : id; skRender(); skFocusRow(id); }
async function skBack() {
  if (skSrc?.edit && drDirtySet.has('drSkill') && await askPop(null, { title: L(['修改尚未保存，放弃？', 'Discard unsaved edits?']), input: false, danger: true, ok: L(['放弃', 'Discard']) }) === null) return;
  drDirtySet.delete('drSkill');
  const id = skSrc?.id; skSrc = null; skCur = id || ''; skRender(); if (id) skFocusRow(id);
}
// 打开后的编辑：同一页换成文本框；保存回到阅读页；自带的评估 / 案例改过可恢复默认
function skEditOpen() { skSrc.edit = true; skRender(); $('skEd')?.focus(); }
function skEditCancel() { drDirtySet.delete('drSkill'); skSrc.edit = false; skRender(); }
async function skEditSave(btn) {
  btn.disabled = true;
  try { sk = await postJ('/api/bot/skills/save', { id: skSrc.id, path: skSrc.path || '', text: $('skEd').value, lang: LANG }); } catch (e) { btn.disabled = false; return toast(e.message); }
  drDirtySet.delete('drSkill'); await skSource(skSrc.id, skSrc.path || undefined); toast(L(['已保存', 'Saved']));
}
async function skReset() {
  if (await askPop(null, { title: L(['恢复默认做法？', 'Restore the default?']), msg: L(['已修改的内容将丢失', 'Your edits will be lost']), input: false, ok: L(['恢复默认', 'Restore']) }) === null) return;
  try { sk = await postJ('/api/bot/skills/save', { id: skSrc.id, reset: true, lang: LANG }); } catch (e) { return toast(e.message); }
  await skSource(skSrc.id); toast(L(['已恢复默认', 'Default restored']));
}
// 技能正文渲染：去掉开头的 name / description；标题、有序 / 无序列表（按缩进分层，编号照原文）、引用、分隔线、代码块、表格；行内写法和代码块的开合用 briefs.js 那一份
function skMd(src) {
  const lines = String(src || '').replace(/^\uFEFF?---\r?\n[\s\S]*?\r?\n---[ \t]*\r?\n?/, '').split(/\r?\n/);
  const inl = t => mdInl(esc(t)).replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, '$1'), fen = mdFence();
  const isLi = l => /^(\s*)([-*+]|\d+[.)])\s+/.test(l || ''), isRow = l => /^\s*\|.*\|\s*$/.test(l || '');
  const out = [], stack = [];
  const close = (n = 0) => { while (stack.length > n) out.push(`</${stack.pop()}>`); };
  for (let i = 0; i < lines.length;) {
    const ln = lines[i];
    if (fen(ln)) { close(); const b = []; i++; while (i < lines.length && fen(lines[i]) === 2) b.push(lines[i++]); i++; out.push(`<pre><code>${esc(b.join('\n'))}</code></pre>`); continue; }
    if (isRow(ln) && /^\s*\|?\s*:?-{2,}/.test(lines[i + 1] || '')) {
      close(); const cells = r => r.trim().replace(/^\||\|$/g, '').split('|').map(c => c.trim()), h = cells(ln), rows = []; i += 2;
      while (i < lines.length && isRow(lines[i])) rows.push(cells(lines[i++]));
      out.push(`<table><thead><tr>${h.map(c => `<th>${inl(c)}</th>`).join('')}</tr></thead><tbody>${rows.map(r => `<tr>${r.map(c => `<td>${inl(c)}</td>`).join('')}</tr>`).join('')}</tbody></table>`); continue;
    }
    const h = ln.match(/^(#{1,6})\s+(.*)$/);
    if (h) { close(); const n = Math.min(h[1].length + 2, 6); out.push(`<h${n}>${inl(h[2])}</h${n}>`); i++; continue; }
    if (/^\s*>/.test(ln)) { close(); const b = []; while (i < lines.length && /^\s*>/.test(lines[i])) b.push(lines[i++].replace(/^\s*>\s?/, '')); out.push(`<blockquote>${skMd(b.join('\n'))}</blockquote>`); continue; }
    if (/^\s*([-*_])(\s*\1){2,}\s*$/.test(ln)) { close(); out.push('<hr>'); i++; continue; }
    const li = ln.match(/^(\s*)([-*+]|\d+[.)])\s+(.*)$/);
    if (li) {
      const lv = Math.floor(li[1].replace(/\t/g, '  ').length / 2) + 1, t = /\d/.test(li[2]) ? 'ol' : 'ul';
      close(Math.min(stack.length, lv));
      if (stack.length === lv && stack[lv - 1] !== t) close(lv - 1);
      while (stack.length < lv) { stack.push(stack.length === lv - 1 ? t : 'ul'); out.push(`<${stack[stack.length - 1]}>`); }
      const box = mdTick(li[3]);
      out.push(`<li${t === 'ol' ? ` value="${parseInt(li[2])}"` : ''}${box ? ' class="ck"' : ''}>${box ? box[0] : ''}${inl(box ? box[1] : li[3])}`); i++; continue;
    }
    if (!ln.trim()) { i++; if (!isLi(lines[i])) close(); continue; }
    if (stack.length && /^\s{2,}\S/.test(ln)) { out.push(' ' + inl(ln.trim())); i++; continue; }
    close();
    const b = [ln]; i++;
    while (i < lines.length && lines[i].trim() && !/^(#{1,6}\s|\s*>|\s*```|\s*~~~)/.test(lines[i]) && !isLi(lines[i]) && !isRow(lines[i])) b.push(lines[i++]);
    out.push(`<p>${b.map(inl).join('<br>')}</p>`);
  }
  close(); return out.join('');
}
async function skSet(id, on) {
  try { sk = await postJ('/api/bot/skills/set', { id, on, lang: LANG }); } catch (e) { return toast(e.message); }
  skRender();
}
async function skRemove(id) {
  const i = sk.items.find(x => x.id === id);
  if (await askPop(null, { title: L([`卸载「${i.name}」？`, `Uninstall “${i.name}”?`]), input: false, danger: true, ok: L(['卸载', 'Uninstall']) }) === null) return;
  try { sk = await postJ('/api/bot/skills/remove', { id, lang: LANG }); } catch (e) { return toast(e.message); }
  skCur = ''; skRender();
}
async function skSource(id, path) {
  const r = await req(`/api/bot/skills/source?id=${encodeURIComponent(id)}${path ? `&path=${encodeURIComponent(path)}` : ''}`).catch(e => ({ error: e.message }));
  if (r.error) return toast(r.error);
  skSrc = { ...r, id, name: sk.items.find(x => x.id === id)?.name || id };
  skRender();
  if (!path) $('skHd').querySelector('button')?.focus();   // 从行里点进来：焦点落到「← 技能」，回去时回到那一行
}
// 版本记录（NDS 29 skill）：每次改正文或更新都留一份；退回只影响以后启动的工作，工作组固定的版本和历史交付不变
async function skVersions(id) {
  const r = await req('/api/bot/skills/versions?id=' + encodeURIComponent(id)).catch(e => ({ error: e.message }));
  if (r.error) return toast(r.error);
  const list = [...r.versions].reverse(), cur = list[0];
  const v = await askPop(null, { title: L([`版本记录 · ${list.length} 版`, `Versions · ${list.length}`]), msg: L(['退回只影响以后启动的工作；工作组已固定的版本和历史交付不变', 'Restoring only affects future work; pinned group versions and past deliveries stay as they were']),
    options: list.map(x => [x.id, `v${x.version} · ${new Date(x.at * 1000).toLocaleString()}${x === cur ? L([' · 当前', ' · current']) : ''}${x.note ? ' · ' + x.note : ''}`]), value: cur?.id, ok: L(['退回到所选版本', 'Restore selected']) });
  if (v == null || +v === cur?.id) return;
  const u = await postJ('/api/bot/skills/versions', { id, version: +v }).catch(e => ({ error: e.message }));
  if (u.error) return toast(u.error);
  await skLoad(); skRender(); toast(L(['已退回，之后的新版本也会留在记录里', 'Restored. The record keeps every version.']));
}
// 检查更新：只在点的时候查；有新版先问再换（开关、分类、说明不变）
async function skUpdate(id, btn) {
  btn.disabled = true;
  const r = await postJ('/api/bot/skills/update', { id, lang: LANG }).catch(e => ({ error: e.message }));
  btn.disabled = false;
  if (r.error) return toast(r.error);
  if (!r.changed) return toast(L(['已是最新', 'Up to date']));
  const ed = sk.items.find(x => x.id === id)?.edited;
  if (await askPop(null, { title: L([`有新版本${r.version ? ` ${r.version}` : ''}，更新至新版？`, `A newer version${r.version ? ` ${r.version}` : ''} is available. Update?`]), msg: ed ? L(['该技能在本机修改过，更新将覆盖修改', 'You edited this skill here; updating overwrites your edits']) : undefined, input: false, danger: !!ed, ok: L([ed ? '覆盖并更新' : '更新', ed ? 'Overwrite and update' : 'Update']) }) === null) return;
  btn.disabled = true;
  const u = await postJ('/api/bot/skills/update', { id, apply: true, lang: LANG }).catch(e => ({ error: e.message }));
  if (u.error) { btn.disabled = false; return toast(u.error); }
  await skLoad(); skRender(); toast(L(['已更新', 'Updated']));
}
// 「让 Bot 装」：关抽屉，输入框填好开头，光标停在后面
function skAskBot() {
  if(!ndsLeaveManaged())return;
  if($('drSkill').open)drClose('drSkill');
  if($('abilityPanel').open)$('abilityPanel').close();
  if(view!=='bot')tab('bot');
  if(view!=='bot')return;
  if(btTab!=='chat')btTabSet('chat');
  ndsInsertPrompt('bc',W('帮我装技能：','Install a skill: '));
}
// 从文件夹装 / 拖进来：文字文件交给本机暂存，拿令牌让 Bot 找、出确认卡
async function skStaged(r) {
  if (!r?.token) return 0;
  if(!ndsLeaveManaged())return 0;
  if($('drSkill').open)drClose('drSkill');
  if($('abilityPanel').open)$('abilityPanel').close();
  tab('bot');
  await bcAsk(L([`帮我装这个文件夹里的技能（${r.token}）`, `Install the skills in this folder (${r.token})`]));
  return 1;
}
async function skPickDir() {
  const r = await postJ('/api/bot/skills/stage', { pick: true }).catch(e => ({ error: e.message }));
  if (r.error) return toast(r.error);
  skStaged(r);
}
// 拖进输入栏的是文件夹，或 SKILL.md：读出文字文件（保留Python源码，其他脚本只记名字）；不是技能就回 0，照旧当图片 / 视频处理
const SK_TEXT = /\.(md|markdown|txt|ya?ml|json|csv|tsv|toml|py)$/i, SK_SCRIPT = /\.(py|sh|bash|zsh|m?js|cjs|ts|rb|ps1|bat|cmd|go|rs|pl|php|lua)$/i;
async function skDrop(dt) {
  const ents = [...dt.items || []].map(i => i.webkitGetAsEntry?.()).filter(Boolean);
  if (!ents.some(e => e.isDirectory || /^skill\.md$/i.test(e.name))) return 0;
  const files = {};
  const file = e => new Promise(ok => e.file(ok, () => ok(null)));
  const kids = d => new Promise(ok => { const r = d.createReader(), all = []; const next = () => r.readEntries(b => b.length ? (all.push(...b), next()) : ok(all), () => ok(all)); next(); });
  const walk = async (e, depth) => {
    if (depth > 6 || /^(\.|node_modules$|tests?$|evals$|__pycache__$)/.test(e.name)) return;
    if (e.isDirectory) { for (const k of await kids(e)) await walk(k, depth + 1); return; }
    const p = e.fullPath.replace(/^\//, '');
    if (SK_SCRIPT.test(e.name) && !/\.py$/i.test(e.name)) { files[p] = ''; return; }
    if (!SK_TEXT.test(e.name) || Object.keys(files).length > 600) return;
    const f = await file(e);
    if (f && f.size < 400000) files[p] = await f.text();
  };
  for (const e of ents) await walk(e, 0);
  const r = await postJ('/api/bot/skills/stage', { files }).catch(e => ({ error: e.message }));
  if (r.error) { toast(r.error); return 1; }
  return skStaged(r);
}
// 装技能确认卡：每项名字 · 分类 · 标签，一句说明，来源一行；默认全勾，主按钮「装这 N 个」跟着勾选数变
function skAskHtml(p) {
  const list = p.skills || [], day = x => x ? fuRel(Date.parse(x) / 1000, false) : '';
  const rows = list.map((s, i) => `<label><input type="checkbox" checked onchange="skAskN(this)" data-i="${i}"><span><b translate="no">${esc(s.name || s.path)}</b>${s.cat ? `<span class="chip n" translate="no">${esc(s.cat)}</span>` : ''}${s.note ? `<span class="chip a">${esc(s.note)}</span>` : ''}${s.scripts ? `<span class="chip n">${L(['Python运行须审批', 'Python requires approval'])}</span>` : ''}
    <div class="d" translate="no">${esc(s.desc_zh || s.desc || '')}</div><div class="m" translate="no">${s.zip_source?.kind === 'public-zip' ? esc(s.zip_source.url) : String(s.repo || '').startsWith('local:') ? L(['本机文件夹', 'A local folder']) : [s.repo, s.stars != null && `★${skNum(s.stars)}`, s.license && s.license !== 'NOASSERTION' && s.license, s.version && `v${s.version}`, s.pushed && L([`${day(s.pushed)} 更新`, `updated ${day(s.pushed)}`])].filter(Boolean).map(esc).join(' · ')}</div></span></label>`).join('');
  return `<section class="as-ask bc-ask sk-ask">${rows}<footer><button class="bt pri" onclick="skAskGo(this)">${L([`装这 ${list.length} 个`, `Install ${list.length}`])}</button><button class="bt" onclick="bcDecide(false,this)">${L(['不装', 'Don’t install'])}</button></footer></section>`;
}
function skAskN(cb) {
  const box = cb.closest('.sk-ask'), n = box.querySelectorAll('input:checked').length, b = box.querySelector('.pri');
  b.textContent = L([`装这 ${n} 个`, `Install ${n}`]); b.disabled = !n;
}
async function skAskGo(btn) {
  const pick = [...btn.closest('.sk-ask').querySelectorAll('input')].flatMap(c => c.checked ? [+c.dataset.i] : []);
  btn.closest('.sk-ask').querySelectorAll('button,input').forEach(b => b.disabled = true);
  bcBusy = true; renderBots();
  const r = await postJ('/api/bot/chat/decide', { ok: true, pick, lang: LANG }).catch(e => ({ error: e.message }));
  bcBusy = false;
  await Promise.all([bcLoad(), skLoad()]); renderBots();
  if (r.error) toast(r.error);
}
// 输入框以「/」开头、还没打空格：弹出启用的技能（含自带的 /评估、/案例），按分类，跟着输入过滤；↑↓ 选，回车 / Tab 填进去
// Bot 与项目会话同一个菜单（2026-12-20 用户：两边是同一套对话框，功能要对齐）：选中就是「技能」按钮里的「用于本轮」
let skSel = 0;
const skTx = k => $(k === 'as' ? 'asTx' : 'bcIn'), skBox = k => $(k + 'Slash');
function skSlashList(k = 'bc') {
  if (k === 'as' && ses.crew) return [];
  const v = skTx(k)?.value || '';
  if (!/^\/\S*$/.test(v)) return [];
  const q = v.slice(1).toLowerCase();
  return (sk?.items || []).filter(i => i.on && (i.cmd.toLowerCase().includes(q) || i.name.toLowerCase().includes(q)));
}
function skSlash(k = 'bc') {
  const box = skBox(k);
  if (!box) return;
  if (!sk && /^\//.test(skTx(k)?.value || '')) { skLoad().then(() => skSlash(k)); return; }
  const l = skSlashList(k);
  box.hidden = !l.length;
  if (!l.length) return;
  skSel = Math.min(skSel, l.length - 1);
  put(box, [...new Set(l.map(i => i.cat))].map(c => `<div class="g" translate="no">${esc(c)}</div>${l.filter(i => i.cat === c).map(i => `<button class="${l.indexOf(i) === skSel ? 'act' : ''}" onmousedown="event.preventDefault();skSlashPick('${esc(i.cmd)}','${k}')" translate="no"><b>/${esc(i.cmd)}</b><span>${esc(i.desc)}</span></button>`).join('')}`).join(''));
}
function skSlashPick(cmd, k = 'bc') {
  const i = skTx(k);
  skBox(k).hidden = true; skSel = 0;
  // 两边都成技能标签（2026-12-20 用户定）。Bot 带着文档 / 视频时技能标签走不了（只收图文），照旧把 /命令 填进输入框交给 Bot
  if (k === 'as' || !bcAtt.some(a => a.kind !== 'img')) { i.value = ''; chatInput(k, i); skUseFor(k, cmd).then(ok => ok || (i.value = `/${cmd} `)); i.focus(); return; }
  i.value = `/${cmd} `; i.focus(); i.setSelectionRange(i.value.length, i.value.length);
}
// /命令 → 选为本轮技能（与「技能」按钮「用于本轮」同一份记录，发送时照常核对版本与执行者）
async function skUseFor(k, cmd) {
  try {
    if (!sk) await skLoad();
    const x = (sk?.items || []).find(i => i.on && i.cmd === cmd);
    if (!x) return false;
    const src = await abilitySource(x);
    if (src.missing.length) { toast(L([`「${x.name}」缺少依赖：${src.missing.join('、')}`, `“${x.name}” is missing ${src.missing.join(', ')}`])); return false; }
    localStorage[CHAT[k].dk() + ':skill'] = JSON.stringify({ id: x.id, cmd: x.cmd, name: x.name, executor: abilityExecutor(k), digest: src.digest });
    abilityRefresh(k);
    return true;
  } catch (e) { toast(e.message); return false; }
}
function skSlashKey(e, k = 'bc') {
  const box = skBox(k);
  if (!box || box.hidden) return false;
  const l = skSlashList(k);
  if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); skSel = (skSel + (e.key === 'ArrowDown' ? 1 : l.length - 1)) % l.length; skSlash(k); return true; }
  if ((e.key === 'Enter' || e.key === 'Tab') && !e.isComposing && l[skSel]) { e.preventDefault(); skSlashPick(l[skSel].cmd, k); return true; }
  if (e.key === 'Escape') { e.preventDefault(); box.hidden = true; return true; }
  return false;
}
// Ctrl+K 里问囤囤鼠：切到 Bot 页、选中囤囤鼠 Bot 再发
async function botAskFromK(q) {
  tab('bot');
  await bcAsk(q);
}
// 按钮没说清要 Bot 做什么的：只把开头或引用放进输入框，由人写完再发
async function botFill(q) {
  tab('bot');
  for (let i = 0; i < 20 && !$('bcIn'); i++) await new Promise(r => setTimeout(r, 100));
  ndsInsertPrompt('bc', q);
}
// 原文详情「发给 Bot」。另一台电脑上的原文没有本机编号，给标题和网址
const thAskBot = () => botFill(($('thRef').querySelector('[data-ref]')?.dataset.ref || [$('thTitle').textContent, thUrl(th)].filter(Boolean).join(' ')) + ' ');
