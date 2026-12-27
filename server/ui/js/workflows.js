const wfId=()=>crypto.randomUUID(), wfClone=v=>JSON.parse(JSON.stringify(v));
const wfButton=(label,action,pri=false,disabled=false)=>`<button type="button" class="${pri?'btn-ok':'ghost-pill'}" data-w="${action}" ${disabled?'disabled':''}>${esc(label)}</button>`;
const wfField=(label,key,value,area=false)=>`<label>${esc(label)}${area?`<textarea data-f="${key}">${esc(value)}</textarea>`:`<input data-f="${key}" value="${esc(value)}">`}</label>`;
const wfPane=(body,foot='')=>`<section class="wf-pane"><div class="wf-scroll">${body}</div>${foot?`<div class="wf-foot wf-row">${foot}</div>`:''}</section>`;
let wf=null;
function wfLive(d){return d===wf&&$('wfPanel').open&&teamPageGeneration===d.gen&&resumeAllowed()&&d.key===CHAT[d.k].dk()+':workflow:1';}
function wfClose(){
  $('wfPanel').removeAttribute('data-library');$('wfPanel').inert=false;
  $('wfPanel').close();wf=null;$('wfMain').inert=false;
  $('wfMain').replaceChildren();$('wfBar').replaceChildren();$('ndsFlowHead').replaceChildren();$('wfToast').textContent='';
}
function wfSave(d){
  if(!wfLive(d))throw Error(W('会话已切换','Conversation changed'));
  if(d.writeFailed||localStorage.getItem(d.key)!==d.raw){
    d.writeFailed=true;
    throw Error(W('本机记录已变化或写入失败，关闭后重新打开','Local record changed or write failed. Close and reopen.'));
  }
  if(d.book.draft&&wfSecret(JSON.stringify(d.book.draft)))throw Error(W('疑似包含凭据，草案未保存','Possible credentials. Draft not saved.'));
  const raw=JSON.stringify(d.book);
  try{localStorage.setItem(d.key,raw);d.raw=raw;}
  catch{d.writeFailed=true;throw Error(W('本机存储不足，更改未保存。腾出空间后重新打开','Storage full. Changes not saved. Free space and reopen.'));}
  wfPush(d,raw);
}
// 本机先写，再按顺序推到囤囤鼠库里（bot_desk · flowbook）；rev 对不上说明别处改过，停止写入、提示重新打开
function wfPush(d,raw){
  d.pushing=(d.pushing||Promise.resolve()).then(async()=>{
    if(d.writeFailed||d.raw!==raw)return;
    try{const r=await postJ('/api/bot/desk',{action:'flowbook.put',namespace:d.ns,epoch:d.epoch,key:d.key,rev:d.rev||0,book:JSON.parse(raw)});d.rev=r.rev;}
    catch(e){d.writeFailed=true;wfNotify(d,W('流程记录未能存入囤囤鼠：','Workflow record not saved: ')+e.message+W('。关闭后重新打开','. Close and reopen.'));}
  });
}
function wfNotify(d,msg){if(wfLive(d))$('wfToast').textContent=msg;}
function wfApi(d,body){return postJ('/api/bot/workflow',{namespace:d.ns,epoch:d.epoch,...body});}
async function wfOpen(k,seed){
  if(!resumeAllowed()||!teamPageScope||!CHAT[k])return;
  if(k==='as'&&!ses.sid&&!ses.conn)return toast(W('先选择项目会话','Choose a project conversation first'));
  const key=CHAT[k].dk()+':workflow:1',gen=teamPageGeneration,scope=teamPageScope;
  // 以囤囤鼠库里的为准；库里还没有、本机有（升级前存的）就用本机的，打开后推上去
  const srv=await postJ('/api/bot/desk',{action:'flowbook.get',namespace:scope.namespace,epoch:scope.epoch,key}).catch(e=>({error:e.message}));
  if(gen!==teamPageGeneration||key!==CHAT[k].dk()+':workflow:1')return;
  if(srv.error)return toast(W('流程记录读取失败：','Could not read workflow records: ')+srv.error);
  if(srv.book){try{localStorage.setItem(key,JSON.stringify(srv.book));}catch{}}
  const raw=localStorage.getItem(key);
  let book;
  try{book=srv.book?JSON.parse(JSON.stringify(srv.book)):raw?JSON.parse(raw):{versions:[],runs:[]};if(!Array.isArray(book.runs)||!Array.isArray(book.versions))throw Error();}
  catch{return toast(W('本机流程记录无法读取，未覆盖','Local records unreadable. No data overwritten.'));}
  if(!book.groups){book.groups=[{id:'local',name:W('默认组','Default'),roles:[],rules:[]}];book.group='local';
    for(const v of book.versions)for(const role of wfRoles(v))if(!book.groups[0].roles.some(t=>t.role===role))book.groups[0].roles.push({role,owner:role});
  }
  if(!Array.isArray(book.groups)||!wfGroup(book))return toast(W('工作组记录无法读取','Group records unavailable'));
  const d=wf={key,raw,book,k,rev:srv.rev||0,assignments:new Map(),gen:teamPageGeneration,ns:teamPageScope.namespace,epoch:teamPageScope.epoch,sel:0,skillList:[],model:null,
    page:book.runs.length?'run':book.draft?'edit':'import',run:book.runs.length-1,mode:'B',paste:'',files:[],input:'',limit:''};
  wfActivate(d,wfGroup(book));
  if(!srv.book&&raw)wfPush(d,raw);
  d.page=d.run>=0?'run':book.draft?'edit':'import';
  if(d.page==='run')d.sel=wfResumeIndex(book.runs[d.run]);
  if(seed){d.files=[{...seed}];d.sourceIndex=0;d.page='import';}
  else if(d.page==='import'&&wfVersions(book,wfGroup(book)).length)d.page='overview';
  if($('abilityPanel').open)$('abilityPanel').close();
  $('wfToast').textContent='';ndsShowTool($('wfPanel'),true);wfDraw(d);
  const ctx=dsContext(k);
  const [m,s,roster]=await Promise.all([wfApi(d,{action:'model'}).catch(()=>null),req('/api/bot/skills?lang='+LANG).catch(()=>null),ctx?dsApi(ctx,'load').catch(()=>null):null]);
  if(!wfLive(d))return;
  d.model=m?.model||null;d.loaded=true;d.people=(roster?.members||[]).filter(t=>t.enabled);
  if($('wfRoster'))$('wfRoster').innerHTML=wfRoster(d);
  d.skillList=(s?.items||[]).filter(x=>x.on&&x.id!=='builtin:profile');
  if($('wfModel'))$('wfModel').textContent=d.model||(m?W('未配置个人模型','No personal model'):W('无法读取模型','Couldn’t load the model'));
  if(d.page==='groups'&&$('wfRuleList'))$('wfRuleList').innerHTML=wfRuleList(d);
  if(d.page==='edit'&&$('wfSkills'))$('wfSkills').innerHTML=wfSkillOptions(d,d.book.draft.steps[d.sel]);
}
// 按模型汇总（NDS 29 models）：本组全部已结束轮次里，每个模型执行过的步骤数、首检通过（第一次交回就验收且有结构化首检、无漏项）、平均用时。
// 少于 3 个已核实步骤不给推荐；推荐只写「首检最高」，不替人选，本轮模型仍按每轮固定
function wfModelTable(b){
  const by=new Map();
  for(const r of b.runs.filter(r=>r.ended&&wfIn(r,wfGroup(b))))for(const id of new Set(r.attempts.map(a=>a.step))){
    const list=r.attempts.filter(a=>a.step===id),first=list[0],m=first?.model||r.model;if(!m)continue;
    const x=by.get(m)||{n:0,checked:0,pass:0,secs:0,timed:0};by.set(m,x);x.n++;
    const done=list.find(a=>a.state==='accepted');if(done?.ended&&done.started){x.secs+=done.ended-done.started;x.timed++;}
    if(Array.isArray(first.check?.missing)){x.checked++;if(first.state==='accepted'&&!first.check.missing.length&&!first.note)x.pass++;}
  }
  if(!by.size)return '';
  const rows=[...by].sort((a,b)=>b[1].pass/(b[1].checked||1)-a[1].pass/(a[1].checked||1));
  const best=rows.find(([,x])=>x.checked>=3);
  return `<h3>${W('按模型汇总','By model')}</h3>${rows.map(([m,x])=>`<p><b translate="no">${esc(m)}</b> · ${W('步骤','Steps')} ${x.n} · ${W('首检通过','First pass')} ${x.checked?x.pass+' / '+x.checked:W('未核实','Unverified')} · ${W('平均用时','Avg time')} ${x.timed?fmtTook(x.secs/x.timed):'—'}</p>`).join('')}
    <p class="sub">${best?W(`已核实样本中首检最高：${best[0]}。每轮仍固定开跑时的模型。`,`Highest verified first pass: ${best[0]}. Each run keeps the model it started with.`):W('已核实步骤不足 3 个，不做推荐','Fewer than 3 verified steps. No recommendation.')}</p>`;
}
// 拆分时按步骤内容猜角色（NDS 30 split）；认不出的标「执行」，交给人改，不全写成「研究」
function wfGuessRole(t){
  for(const [re,zh,en] of [[/校对|复核|核对|审核|审查|检查|验收|测试|review|check|verify|test|qa/i,'复核','Review'],[/开发|代码|实现|部署|页面|编码|develop|code|build|deploy|implement/i,'开发','Develop'],
    [/调研|研究|搜索|查找|找词|收集|分析|research|search|collect|analy/i,'研究','Research'],[/撰写|写作|文案|翻译|编辑|改写|润色|draft|write|translat|edit/i,'编辑','Editor']])if(re.test(t))return W(zh,en);
  return W('执行','Run');
}
// 正文里写好的就照抄：开头一级标题是流程名，它下面到第一步之前是目标与验收标准；步骤里「交付：」那行是本步交付物
const wfSaid=(text,re)=>(text.match(new RegExp('^[ \\t]*(?:[-*+][ \\t]*)?\\**(?:'+re+')\\**[ \\t]*[：:][ \\t]*(.+)$','im'))?.[1]||'').replace(/\*+/g,'').trim();
function wfHead(text){
  const lines=text.replace(/\r\n?/g,'\n').split('\n'),a=lines.findIndex(x=>x.trim()),b=lines.findIndex((x,i)=>i>a&&/^#{1,4}\s+\S/.test(x));
  if(b<0||!/^#\s/.test(lines[a])||/^#\s/.test(lines[b]))return null;
  const rule=/^\s*(?:[-*+]\s*)?\**(?:验收(?:条件|标准)?|criteria)\**\s*[：:]/i,body=lines.slice(a+1,b);
  return {to:b,name:lines[a].replace(/^#\s+/,'').trim().slice(0,70),criteria:wfSaid(body.join('\n'),'验收(?:条件|标准)?|criteria'),
    goal:body.filter(x=>!rule.test(x)).join('\n').replace(/^\s*(?:[-*+]\s*)?\**(?:目标|goal)\**\s*[：:]\s*/im,'').trim()};
}
console.assert(wfHead('# 周报\n目标：周五前发出\n验收标准：有数据\n## 收集\n交付：清单').goal==='周五前发出'&&wfHead('# 一\n# 二')===null&&wfSaid('做法\n- **交付**：清单','交付')==='清单','wfHead');
function wfSplit(files,whole,preview=false){
  const steps=[];steps.head=whole?null:wfHead(files[0]?.text||'');
  for(const [slot,f] of files.entries()){
    const lines=f.text.replace(/\r\n?/g,'\n').split('\n');
    if(!f.text.trim()||f.text.includes('\0'))throw Error(W('文件为空或非纯文本','Empty or non-text file')+' · '+f.name);
    const heads=lines.some(x=>/^#{1,4}\s+\S/.test(x));
    let start=slot?0:steps.head?.to||0;
    function part(end){
      const body=lines.slice(start,end).join('\n');
      if(!body.trim())return;
      // 标题下的序号、「第 N 步」一起去掉（NDS 30 flow）
      const name=body.trim().split('\n')[0].replace(/^(?:#{1,6}\s*|[-*+]\s*)?(?:\d+(?:[)、．]|\.(?!\d))\s*|第[一二三四五六七八九十\d]+步[：:、.\s]*)?/,'').trim().slice(0,70)||W('待命名步骤','Untitled step');
      if(steps.length>=100)throw Error(W('最多拆分 100 步，需调整处理方式','Up to 100 steps. Adjust how the text is split.'));
      steps.push({id:preview?'':wfId(),name,role:wfGuessRole(name+' '+body.slice(0,200)),output:wfSaid(body,'交付(?:物|内容)?|产出|输出|deliverables?|output'),body,source:[{slot,file:f.name,from:start+1,to:end,text:body,origin:f.origin}],skill:null,deps:steps.length?[steps.at(-1).id]:[]});
      start=end;
    }
    if(!whole)for(let i=start+1;i<lines.length;i++)if(heads?/^#{1,4}\s+\S/.test(lines[i]):/^\s*(?:\d+(?:[)、．]|\.(?!\d))|[-*+]|第[一二三四五六七八九十\d]+步)\s*\S/.test(lines[i]))part(i);
    part(lines.length);
  }
  if(!steps.length||steps.length>100)throw Error(W('需拆分为 1–100 步','Use 1–100 steps. Adjust splitting.'));
  return steps;
}
const wfSecret=text=>/(?:api[_ -]?key|(?:access[_ -]?|refresh[_ -]?)?token|(?:client[_ -]?)?secret|authorization|password|密码|密钥)["']?\s*[:=]\s*\S+|BEGIN .*PRIVATE KEY|sk-[a-z0-9-]{12}|\bbearer\s+\S+/i.test(text);
function wfRisks(body){
  const flags=[];
  if(/支付|删除|发送|部署|发布|转账|上传|\b(?:send|delete|deploy|publish|pay|upload)\b/i.test(body))flags.push(W('可能有外部影响','External effects'));
  if(/https?:|file:|!\[|```|\.exe\b|\.sh\b|\.py\b|\.ps1\b|@v?\d+\.|[A-Z]:\\|\.\.\//i.test(body))flags.push(W('脚本、路径、引用或版本约束','Script, path, reference or version constraint'));
  if(/(?:api[_ -]?key|token|secret|password|密码|密钥)\s*[:=]|BEGIN .*PRIVATE KEY|sk-[a-z0-9]{12}/i.test(body))flags.push(W('发现疑似凭据，需移除','Possible credentials. Remove first.'));
  return flags;
}
function wfValidate(f){
  const required=[f.name,f.goal,f.criteria,...f.steps.flatMap(s=>[s.name,s.role,s.body,s.output])];
  if(required.some(x=>!x.trim()))throw Error(W('补齐流程名、目标、标准和每步的名称、角色、要求、产物','Fill in the name, goal, criteria and each step’s name, role, instructions and output.'));
  const seen=new Set(),names=new Set();
  for(const s of f.steps){
    if(names.has(s.name.trim())||s.deps.some(id=>!seen.has(id)))throw Error(W('有同名步骤或无效依赖','Duplicate step names or invalid dependencies'));
    seen.add(s.id);names.add(s.name.trim());
  }
}
// 版本的校验值只在要核对时看：悬停出现，不印在界面上
const wfSha=x=>x?.digest?` title="SHA-256 ${esc(x.digest.slice(0,12))}"`:'';
// 上游版本：写步骤名和第几版，不写操作编号
const wfInputs=(r,steps,ops)=>ops.map(op=>{const a=r.attempts.find(t=>t.op===op);return a?`${steps.find(s=>s.id===a.step)?.name||''} V${r.attempts.filter(t=>t.step===a.step).indexOf(a)+1}`:'';}).filter(Boolean).join(W('、',', '));
function wfSkillOptions(d,s){
  return `<option value="">${W('仅使用本步要求','Use instructions only')}</option>`+d.skillList.map((x,i)=>`<option value="${i}" ${x.id===s.skill?.id?'selected':''}>${esc(x.name)}</option>`).join('');
}
const wfModes=()=>({A:W('长技能 · 一次处理','Single pass'),B:W('单助理 · 分阶段','One assistant · staged'),C:W('角色分工 · 独立上下文','Role-based · isolated contexts')});
const wfGroup=b=>b.groups.find(g=>g.id===b.group);
const wfIn=(v,g)=>(v.group||'local')===g.id;
const wfRoles=v=>[...new Set(v.steps.map(x=>x.role))];
const wfOwner=(g,role)=>g.roles.find(x=>x.role===role)?.owner||role;
const wfRefs=x=>[...new Map([x.skill,...(x.origins||[]),...x.source.map(s=>s.origin)].filter(Boolean).map(r=>[r.id,r])).values()];
const wfVersions=(b,g)=>b.versions.map((v,n)=>({v,n})).filter(({v})=>wfIn(v,g));

function wfRoster(d){
  const v=d.book.versions[d.v];
  if(!v||d.mode!=='C')return '';
  const people=d.people||[];
  const heading=`<h3>${W('指定协作成员','Assigned collaborators')}</h3>`;
  if(!d.loaded)return heading+tmLoadingState();
  const options=wfRoles(v).map(role=>{
    const picked=d.bots.get(role),m=people.find(x=>x.id===picked);
    return `<label>${esc(role)}
      <nt-select data-wf-bot="${esc(role)}">
        <option value="">${W('按角色使用个人模型','Role on personal model')}</option>
        ${people.map(x=>`<option value="${esc(x.id)}" ${x.id===picked?'selected':''}>${esc(x.name)} · ${esc(x.model)}</option>`).join('')}
      </nt-select></label>${m?`<small>${esc([m.role,m.skillName].filter(Boolean).join(' · '))}</small>`:''}`;
  }).join('');
  return heading+`<p class="sub">${W('选择已启用的本机成员。本轮固定其模型、职责与技能指令，每步单独核对。','Choose an enabled local member. Their model, role and skill instructions are frozen for this run. Check each step separately.')}</p>`+
    (people.length?options:`<small>${W('暂无可用成员，可继续使用个人模型按角色分工','No enabled members. You can continue with roles on your personal model.')}</small>`);
}
// 独立复核（NDS 27）：复核类步骤指定的成员不能和它所复核的上游步骤是同一位。
// 都用个人模型时不拦（旧流程照跑），那种复核只算自检，界面本来就标「本版模型自检」
function wfReviewClash(d,plan){
  const who=role=>d.bots.get(role)||null,byId=new Map(plan.steps.map(x=>[x.id,x]));
  const bad=plan.steps.filter(x=>/复核|校对|审核|验收|review|check|proofread/i.test(x.role+' '+x.name)).flatMap(x=>x.deps.map(id=>byId.get(id)).filter(up=>up&&who(x.role)&&who(up.role)===who(x.role)).map(up=>`${x.name||x.role} ← ${up.name||up.role}`));
  if(bad.length)throw Error(W('复核需要换一位执行者：','Reviews need a different worker: ')+bad.join('；'));
}
async function wfFreezeStaff(d,plan){
  if(d.mode!=='C')return [];
  wfReviewClash(d,plan);
  const room=dsLocation(d.k),result=[];
  for(const role of wfRoles(plan)){
    const id=d.bots.get(role);if(!id)continue;
    const person=d.people?.find(m=>m.id===id);
    if(!person||!room)throw Error(W('成员不可用，需重新选择','Member unavailable. Choose again.'));
    const current=await wfApi(d,{action:'member',member:{id,rev:person.rev},room});
    if(!wfLive(d)||current.id!==id||current.rev!==person.rev||current.room!==room||!current.approval||wfSecret(current.instructions))
      throw Error(W('重新核对成员、技能及范围','Recheck member, skill and scope.'));
    result.push({...current,role});
  }
  return result;
}
const wfWorker=(r,s)=>r.mode==='C'?r.staff?.find(m=>m.role===s.role):null;
const wfRunModels=r=>[...new Set(wfSteps(r).map(s=>wfWorker(r,s)?.model||r.model))].join(' · ');
function wfActivate(d,g){
  const b=d.book;
  if(!g)return;
  if(g.id!==b.group){
    wfGroup(b).draft=b.draft;b.draft=g.draft||null;delete g.draft;b.group=g.id;
  }
  d.run=b.runs.findLastIndex(r=>wfIn(r,g));d.v=b.versions.findLastIndex(v=>wfIn(v,g));
  d.assignments.clear();d.bots=new Map();d.tokens=d.reviewer='';d.input=d.paste=d.limit='';d.files=[];d.sourceIndex=-1;d.whole=false;d.sel=0;d.undo=d.rule=d.copy=null;
}
function wfRules(g,v){
  return v.steps.map(x=>wfRefs(x).map(ref=>{
    const entry=g.rules.find(t=>t.id===ref.id),current=entry?.history.at(-1);
    if(!current||current.removed)return null;
    return {name:ref.name||ref.id,...current,stale:current.digest!==(wfPin(g,ref.id)?.digest||ref.digest)};
  }).filter(Boolean));
}
function wfRulesText(rules){
  return (rules||[]).map(x=>[x.name,x.language,x.requirement,x.delivery,x.stale?W('版本不符，需复核','Version mismatch'):null].filter(Boolean).join(' · ')).join('\n');
}
function wfRuleList(d){
  if(!d.loaded)return W('正在读取技能…','Loading skills…');
  return d.skillList.map((x,n)=>{
    const current=wfGroup(d.book).rules.find(t=>t.id===x.id)?.history.at(-1);
    return wfButton(x.name+(current&&!current.removed?' · '+W('已适配','Adjusted'):''),'rule:'+n);
  }).join(' ')||W('暂无已启用技能','No enabled skills');
}
function wfGroupPane(d){
  const b=d.book,g=wfGroup(b),btn=wfButton,versions=wfVersions(b,g);
  const options=b.groups.map((t,i)=>`<button class="wf-item ${t===g?'act':''}" data-w="group:${i}"><i>${i+1}</i><span>${esc(ndsGroupName(t))}<small>${[[t.roles.length,W('个角色','roles')],[wfVersions(b,t).length,W('个版本','versions')]].filter(x=>x[0]).map(x=>x.join(' ')).join(' · ')}</small></span></button>`).join('');
  const left=wfPane(`<h2>${W('会话内的工作组','Groups in this chat')} ${tmTip(['切换工作组会保留各组的流程草案，清空未提交的资料和分工；工作组不授予访问权限','Switching keeps each group’s workflow drafts and clears unsubmitted inputs and assignments; groups grant no access'])}</h2>${options}
    <label>${W('新组名称','New group name')}<input id="wfGroupName" maxlength="60"></label>`,btn(W('新建工作组','Create group'),'createGroup',!b.draft));
  const right=wfPane(`<h2>${esc(ndsGroupName(g))}</h2><h3>${W('流程版本','Workflow versions')}</h3>
    ${versions.slice().reverse().map(({v,n})=>`<article><b>V${n+1} · ${esc(v.name)}</b><p class="sub">${esc(v.goal)}</p><div class="wf-row">${btn(W('查看步骤','View steps'),'readVersion:'+n)}${btn(W('试跑','Plan'),'use:'+n)}${btn(W('编辑副本','Edit copy'),'version:'+n)}${btn(W('换组复用','Reuse in group'),'copy:'+n,false,b.groups.length<2)}</div></article>`).join('')||`<p>${W('暂无已保存的版本','No saved versions')}</p>`}
    <h3>${W('角色与负责人','Roles and owners')}${g.roles.length?' · '+g.roles.length:''}</h3>
    ${g.roles.map((t,i)=>`<div class="nds-flow-owner"><label><b>${esc(t.role)}</b><input data-owner="${i}" maxlength="100" value="${esc(t.owner)}"></label>${btn(W('移除角色','Remove role'),'dropRole:'+i)}</div>`).join('')}
    <label>${W('添加角色','Add role')}<input id="wfRole" maxlength="80"></label><label>${W('负责人','Owner')}<input id="wfOwner" maxlength="100"></label>
    ${btn(W('保存分工','Save assignments'),'owners')}
    ${lkFold('wfRules',W('组内技能适配','Group skill settings'),`<div id="wfRuleList" class="wf-row">${wfRuleList(d)}</div>`,{open:d.rulesOpen,on:'if(wf)wf.rulesOpen=this.open',end:tmTip(['共用原版，调整只用于本组之后的试跑','Uses the original; changes only affect future runs in this group'])})}`,
    btn(W('导入技能','Import'),'tab:import')+(b.draft?btn(W('继续草案','Resume draft'),'tab:edit',true):''));
  return [left,right];
}
function wfCopyPane(d){
  const b=d.book,v=b.versions[d.copy.n],g=b.groups[d.copy.to],roles=wfRoles(v),btn=wfButton;
  return [wfPane(`<h2>${W('换组复用','Reuse in group')} · ${esc(v.name)}</h2>
    <label>${W('目标工作组','Destination')}<nt-select id="wfTarget">${b.groups.map((x,i)=>x===wfGroup(b)?'':`<option value="${i}" ${g===x?'selected':''}>${esc(x.name)}</option>`).join('')}</nt-select></label>
    <p class="wf-note">${W('仅复制流程结构、手填要求和技能引用。逐条核对业务信息，并在新组重选资料。原文摘录、原组适配、成员、试跑材料、结果及授权均不复制。','Copy only the structure, written instructions and skill references. Check for sensitive details. Excerpts, overrides, members, test data, results and approvals stay here. Select sources in the new group.')}</p>
    ${roles.map((role,i)=>`<label>${esc(role)} → ${W('目标角色','Target role')}<nt-select data-map="${i}"><option value="">${W('选择','Choose')}</option>${g.roles.map((x,n)=>`<option value="${n}">${esc(x.role)} · ${esc(x.owner)}</option>`).join('')}${g.roles.some(t=>t.role===role)?'':`<option value="new">${W('新建','Create')} · ${esc(role)}</option>`}</nt-select></label>`).join('')}`,btn(W('返回','Back'),'tab:groups')),
    wfPane(`<h3>${W('核对将复制的内容','Review copied content')}</h3><pre>${esc(v.goal+'\n'+v.criteria)}</pre>${v.steps.map(x=>`<article><b>${esc(x.role)} · ${esc(x.name)}</b><pre>${esc(x.body)}</pre><p>${esc(x.output)}</p><small>${esc(wfRefs(x).map(t=>t.name||t.id).join(' · '))}</small></article>`).join('')}`,btn(W('确认并生成独立草案','Confirm independent draft'),'duplicate',true))];
}
// Per-group text revisions. Never install, rewrite or execute a skill package.
const wfHistory=(g,id)=>g.rules.find(x=>x.id===id)?.history||[];
const wfPin=(g,id)=>g.originals?.find(x=>x.id===id)?.revisions.at(-1);
const wfSources=x=>[...(x.origins||[]),...x.source.map(o=>o.origin).filter(Boolean)];
const wfRevisionFields=['requirement','language','delivery'];
const wfRevisionLabels=()=>[W('处理要求','Instructions'),W('语言','Language'),W('默认交付','Default deliverable')];
function wfPinText(g,id,rev){
  g.originals??=[];
  let set=g.originals.find(t=>t.id===id);
  if(!set){set={id,revisions:[]};g.originals.push(set);}
  set.revisions.push({...rev,at:Date.now()});
}
async function wfCurrent(ref){
  const list=await req('/api/bot/skills?lang='+LANG);
  if(!list.items?.some(t=>t.id===ref.id&&t.on))throw Error(W('技能已停用或移除','Skill disabled or removed'));
  const src=await abilitySource(ref);
  if(wfSecret(src.text))throw Error(W('原版疑似包含凭据，未保存或发送','Possible credentials. Original not saved or sent.'));
  return src;
}
function wfBase(b,g,id){
  const pin=wfPin(g,id);
  if(pin)return pin;
  const v=wfVersions(b,g).flatMap(t=>t.v.steps.flatMap(wfRefs)).find(x=>x.id===id);
  return {digest:wfHistory(g,id).at(-1)?.digest||v?.digest};
}
async function wfLockSources(d,g,plan){
  const pins=[];
  for(const ref of new Map(plan.steps.flatMap(wfRefs).map(r=>[r.id,r])).values()){
    if(wfPin(g,ref.id))continue;
    const current=await wfCurrent(ref);
    if(!wfLive(d))return;
    const digest=wfBase(d.book,g,ref.id).digest||ref.digest;
    if(current.digest===digest&&ref.digest===digest)pins.push({id:ref.id,...current});
  }
  return pins;
}
function wfMaterials(g,v){
  const originals=[];
  for(const ref of v.steps.flatMap(wfRefs)){
    const pin=wfPin(g,ref.id);
    if(pin&&!originals.some(x=>x.id===ref.id))originals.push({id:ref.id,digest:pin.digest,text:pin.text,steps:pin.steps||[]});
  }
  return originals;
}
function wfStepBody(x,originals){
  const matches=(originals||[]).flatMap(t=>t.steps).filter(t=>t.id===x.id&&t.before===x.body&&t.after!==x.body);
  if(new Set(matches.map(t=>t.after)).size>1)throw Error(W('多个技能改写了同一步，需先拆分步骤','Split the step before combining conflicting skills'));
  return matches[0]?.after||x.body;
}
function wfUpdateState(d){
  const b=d.book,g=wfGroup(b),{ref,text}=d.rule,base=wfBase(b,g,ref.id);
  const last=wfHistory(g,ref.id).at(-1),settings=last&&!last.removed?last:{};
  const steps=[];
  for(const {v,n} of wfVersions(b,g))for(const x of v.steps){
    if(!wfSources(x).some(t=>t.id===ref.id)||steps.some(t=>t.id===x.id&&t.before===x.body))continue;
    steps.push({id:x.id,before:x.body,after:wfStepBody(x,[{steps:base.steps||[]}]),label:'V'+(n+1)+' · '+x.name});
  }
  return {base,settings,steps,text,ref};
}
function wfChanges(before,after){
  if(!before||before===after)return '';
  const lines=x=>x.replace(/\r\n?/g,'\n').split('\n');
  const missing=(a,b,prefix)=>{
    const counts=new Map();
    for(const l of b)counts.set(l,(counts.get(l)||0)+1);
    const out=[];
    for(const l of a){
      if(counts.get(l))counts.set(l,counts.get(l)-1);
      else if(l.trim())out.push(prefix+l);
    }
    return out;
  };
  const a=lines(before),b=lines(after),delta=[...missing(a,b,'− '),...missing(b,a,'+ ')];
  return `<details open><summary>${W('增删行 · 对照全文核对顺序','Line changes · check full text for order')}</summary><pre>${esc(delta.join('\n')||W('仅顺序或空白变化','Only order or spacing changed'))}</pre></details>`;
}
function wfVersionPane(d){
  const g=wfGroup(d.book),{base,settings,steps,text,ref}=wfUpdateState(d),btn=wfButton;
  const revs=g.originals?.find(t=>t.id===ref.id)?.revisions||[];
  const trial=g.tests?.findLast(t=>t.id===ref.id&&!t.closed);
  const past=(g.tests||[]).filter(t=>t.id===ref.id&&t.closed);
  const draft=d.update,lock=!!trial&&!['done','failed'].includes(trial.status);
  const changed=base.digest&&base.digest!==ref.digest;
  const old=base.text||(changed?W('旧记录没有正文，无法逐行比较','No text snapshot available for this revision'):text);
  const fields=wfRevisionFields.map((k,i)=>settings[k]?`<label>${wfRevisionLabels()[i]} · ${esc(settings[k])}
    <nt-select data-choice="${k}" ${lock?'disabled':''}><option value="">${W('选择','Choose')}</option>
    <option value="keep" ${draft[k]==='keep'?'selected':''}>${W('保留本组','Keep group setting')}</option>
    <option value="new" ${draft[k]==='new'?'selected':''}>${W('采用新版，移除本组覆盖','Use original without this override')}</option></nt-select></label>`:'').join('');
  const parts=steps.map((s,i)=>`<label>${esc(s.label)} · ${W('导入步骤，核对后可改写本组要求','Imported step · review group instructions')}
    <textarea data-choice="step${i}" ${lock?'disabled':''}>${esc(draft['step'+i]??s.after)}</textarea></label>`).join('');
  return [wfPane(`<h2>${esc(ndsGroupName(g))} · ${esc(ref.name)}</h2>
    ${wfChanges(base.text,text)}<small${wfSha(base)}>${W('本组固定','Pinned')}</small><pre>${esc(old)}</pre>
    ${changed?`<h3${wfSha(ref)}>${W('可用原版','Available original')}</h3><pre>${esc(text)}</pre>`:''}
    <h3>${W('本组原版历史','Group revision history')}</h3>
    ${past.length?`<details><summary>${W('查看试用记录','Test history')} · ${past.length}</summary>${past.slice().reverse().map(t=>`<p title="${esc(t.op)}">${fmtAt(t.at/1000)} · ${esc(t.model)}</p><small>${dsUsage(t.usage)}</small><pre>${esc(t.answer||W('无可用结果','No result'))}</pre>`).join('')}</details>`:''}
    ${revs.map((x,i)=>`<details><summary${wfSha(x)}>#${i+1} · ${fmtAt(x.at/1000)}</summary><pre>${esc(x.text)}</pre>
    <p>${esc(wfRulesText([x.settings||{}]))}</p>${(x.steps||[]).map(t=>`<pre>${esc(t.after)}</pre>`).join('')}
    ${btn(W('回滚到此版','Roll back'),'rollback:'+i,false,lock||i===revs.length-1)}</details>`).reverse().join('')}`,btn(W('返回技能','Back to skill'),'backRule')),
    wfPane(`<h3>${changed?W('核对原版更新','Review changes'):W('版本记录','Version record')}</h3>
      ${changed?`<p class="wf-note">${W('原版为纯文本，需逐项核对可能重叠的设置。导入步骤须手动核对新版内容。仅影响本组后续轮次。','Review overlaps in the original text. Check imported steps against the new version. Changes affect only future runs in this group.')}</p>
      ${fields}${parts}<label>${W('试用资料 · 仅用脱敏样例','Redacted test input')}<textarea data-choice="sample" ${lock?'disabled':''}>${esc(draft.sample||'')}</textarea></label>`:W('本组没有待采用的新原版','No new original for this group')}
      ${draft.preview?`<div id="wfTestPreview"><h3>${W('批准前核对','Review request')} · ${esc(draft.model)}</h3><pre>${esc(draft.preview)}</pre></div>`:''}
      ${trial?`<article><small title="${esc(trial.op)}">${fmtAt(trial.at/1000)} · ${esc(trial.model)}</small><p>${trial.status==='done'?W('试用结果待验收','Review the result'):trial.status==='failed'?W('未执行','Not started'):W('回执待核对，勿重复提交','Check receipt before retrying')}</p>
        <details><summary>${W('核对本次请求','Inspect request')}</summary><pre>${esc(trial.text)}</pre></details><pre>${esc(trial.answer||'')}</pre></article>`:''}`,
      lock?btn(W('核对回执','Check receipt'),'checkUpgrade',true)+btn(W('结束核对','End check'),'endUpgrade'):
      changed?(draft.preview?btn(W('批准本次试用','Approve test'),'testUpgrade',true):btn(W('预览试用','Preview test'),'previewUpgrade',trial?.status!=='done'))+
      (trial?.status==='done'?btn(W('验收并仅升级本组','Accept for this group'),'confirmUpgrade',true,!draft.valid):''):'')];
}
function wfUpgradeData(d){
  const {base,settings,steps,text,ref}=wfUpdateState(d),a=d.update;
  if(base.digest===ref.digest||!base.digest)throw Error(W('没有可用更新','No update available'));
  const next={};
  for(const key of wfRevisionFields)if(settings[key]){
    if(!['keep','new'].includes(a[key]))throw Error(W('逐项处理重叠设置','Resolve every overlap'));
    if(a[key]==='keep')next[key]=settings[key];
  }
  const parts=steps.map((t,i)=>({...t,after:a['step'+i]??t.after}));
  if(!a.sample?.trim()||parts.some(t=>!t.after.trim()))throw Error(W('补全步骤和试用资料','Complete the steps and test input'));
  const prompt=[W('仅试用以下文本要求，不执行外部动作','Test these instructions only. No external actions.'),text,
    W('本组覆盖项优先','Group settings take priority'),...wfRevisionFields.map((k,i)=>next[k]?wfRevisionLabels()[i]+' · '+next[k]:''),
    ...parts.map(x=>x.label+'\n'+x.after),W('试用资料','Test input'),a.sample].filter(Boolean).join('\n\n');
  if(wfSecret(prompt)||new TextEncoder().encode(prompt).length>65536)throw Error(W('移除疑似凭据，文本上限为 64 KiB','Remove possible credentials and keep within 64 KiB'));
  return {text:prompt,base:base.digest,target:ref.digest,settings:next,steps:parts};
}
async function wfTrialReceipt(d,t,start){
  let v;
  try{
    v=await wfApi(d,start?{action:'start',op:t.op,model:t.model,text:t.text,approved:true}:{action:'check',op:t.op});
  }catch(e){
    if(start&&e.status===400)t.status='failed';
  }
  if(!wfLive(d))return;
  if(v?.op===t.op&&v.model===t.model){
    t.status=v.status==='done'&&v.text?'done':'pending';
    t.answer=v.text;t.usage=v.usage;t.ended=v.ended;
  }
  d.update.valid=t.status==='done'&&!t.invalid;
  wfCommit(d);
}
async function wfVersionAction(d,cmd,n){
  const g=wfGroup(d.book),{ref,text}=d.rule;
  const t=g.tests?.findLast(x=>x.id===ref.id&&!x.closed);
  if(cmd==='backRule'){d.page='rule';return wfDraw(d);}
  if(cmd==='updates'){
    d.update=t?{...t.inputs,valid:t.status==='done'&&!t.invalid}:{};
    d.page='updates';return wfDraw(d);
  }
  if(cmd==='checkUpgrade'&&t)return wfTrialReceipt(d,t,false);
  if(cmd==='endUpgrade'&&t){
    if(!(await askOk(W('结束核对？已提交的请求不会撤销，可能仍会计费。','End check? Submitted requests may still be billed.'),W('结束核对','End check'))))return;
    t.closed=true;d.update={};return wfCommit(d);
  }
  if(t&&t.status==='pending')throw Error(W('先核对试用回执','Check the outstanding test'));
  const edit=d.edits;
  const unchanged=()=>{if(edit!==d.edits)throw Error(W('设置已修改，需重新预览','Settings changed. Preview again.'));};
  const current=await wfCurrent(ref);
  if(!wfLive(d))return;
  unchanged();
  if(current.digest!==ref.digest)throw Error(W('原版再次变化，需重新打开技能','Original changed again. Reopen the skill.'));
  const entry=g.rules.find(x=>x.id===ref.id)||{id:ref.id,history:[]};
  const last=entry.history.at(-1),pin=wfPin(g,ref.id);
  let revision;
  if(cmd==='rollback'){
    const old=g.originals.find(x=>x.id===ref.id).revisions[n];
    if(!old||!(await askOk(W('仅本组后续轮次恢复此版和当时的适配？','Restore this revision and its settings for future runs here?'),W('恢复','Restore'))))return;
    revision=wfClone(old);
  }else if(cmd==='pin'){
    if(pin||wfBase(d.book,g,ref.id).digest&&wfBase(d.book,g,ref.id).digest!==ref.digest)return;
    wfPinText(g,ref.id,{digest:ref.digest,text,settings:last||{}});return wfCommit(d);
  }else{
    const data=wfUpgradeData(d);
    const model=(await wfApi(d,{action:'model'}))?.model;
    if(!wfLive(d))return;
    unchanged();
    if(!model)throw Error(W('配置个人模型','Configure a personal model'));
    if(cmd==='previewUpgrade'){
      d.update.preview=data.text;d.update.model=model;return wfDraw(d);
    }
    if(cmd==='testUpgrade'){
      if(d.update.preview!==data.text||model!==d.update.model)throw Error(W('请求已变化，需重新预览','Request changed. Preview again.'));
      if(t)t.closed=true;
      const {preview,valid,model:previous,...inputs}=d.update;
      const trial={...data,inputs,model,op:wfId(),status:'pending',id:ref.id,at:Date.now()};
      (g.tests??=[]).push(trial);d.update={...inputs};wfCommit(d);
      return wfTrialReceipt(d,trial,true);
    }
    if(!t||t.invalid||t.status!=='done'||!d.update.valid||t.model!==model||t.text!==data.text||t.base!==data.base||t.target!==ref.digest)
      throw Error(W('选择、版本或模型已改变，需重新试用','Choices, revision or model changed. Test again.'));
    const receipt=await wfApi(d,{action:'check',op:t.op});
    if(!wfLive(d))return;
    unchanged();
    if(receipt.op!==t.op||receipt.status!=='done'||receipt.model!==model||receipt.text!==t.answer)
      throw Error(W('试用回执未核实','Test receipt not verified'));
    if(!(await askOk(W('已核对结果，仅切换本组后续试跑？','Accept the result and update future runs in this group?'),W('切换','Update'))))return;
    revision={text,digest:ref.digest,settings:data.settings,steps:data.steps,op:t.op};
  }
  if(pin)pin.settings=wfClone(last||{});
  if(t)t.closed=true;
  wfPinText(g,ref.id,revision);
  if(!g.rules.includes(entry))g.rules.push(entry);
  const settings=revision.settings||{};
  entry.history.push({...settings,removed:!wfRevisionFields.some(k=>settings[k]),at:Date.now(),digest:revision.digest});
  d.update=null;d.page='rule';wfCommit(d);
}
function wfRulePane(d){
  const {ref,text}=d.rule,b=d.book,g=wfGroup(b),history=g.rules.find(t=>t.id===ref.id)?.history||[],last=history.at(-1),btn=wfButton;
  const pin=wfPin(g,ref.id),base=wfBase(b,g,ref.id),changed=base.digest&&base.digest!==ref.digest;
  const used=wfVersions(b,g).filter(({v})=>v.steps.some(x=>wfRefs(x).some(t=>t.id===ref.id)));
  return [wfPane(`<h2>${esc(ref.name)}</h2><p${wfSha(ref)}>${W('当前原版','Current original')}</p><pre>${esc(text)}</pre>
    <h3>${W('生效范围','Affected versions')}</h3>${used.map(({v,n})=>'V'+(n+1)+' · '+esc(v.name)).join(' / ')||'—'}${b.groups.length>1?`<h3>${W('其他工作组','Other groups')}</h3>`:''}
    ${b.groups.filter(t=>t!==g).map(t=>`<p>${esc(t.name)} · ${esc(wfRulesText([t.rules.find(r=>r.id===ref.id)?.history.at(-1)].filter(x=>x&&!x.removed))||W('原版','Original'))}</p>`).join('')}`,btn(W('返回工作组','Groups'),'tab:groups')+btn(changed?W('核对原版更新','Review update'):W('原版历史','Original history'),'updates',!!changed)+(!pin&&!changed?btn(W('固定当前原版','Pin original'),'pin'):'') ),
    wfPane(`<h2>${esc(ndsGroupName(g))}</h2>
    <p${wfSha(base)}>${W('本组版本','Group revision')} · ${changed?W('有可用更新，试用验收后生效','Update available after review'):base.digest?W('与当前原版一致','Same as the current original'):'—'}</p>
    ${changed?`<details><summary>${W('查看本组现用正文','Inspect pinned text')}</summary><pre>${esc(base.text||W('旧版正文未保存','Previous text unavailable'))}</pre></details>`:''}
    <p class="wf-note">${W('原版保持不变，不增加工具或权限。步骤冲突时需核对并修订。','Resolve conflicting requirements before running. No new access or tools.')}</p>
    ${['language','requirement','delivery'].map((k,i)=>`<label>${[W('语言','Language'),W('处理要求','Instructions'),W('默认交付','Default deliverable')][i]}<textarea id="wfRule${i}" maxlength="4000">${esc(last?.[k]||'')}</textarea></label>`).join('')}
    ${history.length?`<h3>${W('适配历史','Revision history')}</h3>`:''}${history.map((x,i)=>`<article><pre>${esc(wfRulesText([x])||W('原版','Original'))}</pre>${btn(W('恢复此版','Restore'),'restore:'+i,false,x.digest!==(base.digest||ref.digest)||i===history.length-1)}</article>`).reverse().join('')}`,
    btn(W('保存本组适配','Save settings'),'adapt',!changed)+btn(W('移除适配','Remove'),'unadapt',false,!last||last.removed))];
}
async function wfGroupAction(d,cmd,n){
  const b=d.book,g=wfGroup(b),read=id=>$(id).value.trim();
  function ensure(ok,msg){if(!ok)throw Error(msg);}
  function safe(x){ensure(!wfSecret(JSON.stringify(x)),W('先移除疑似凭据','Remove possible credentials first'));}
  if(cmd==='createGroup'){
    const name=read('wfGroupName');safe(name);
    ensure(name&&!b.groups.some(t=>t.name===name),W('输入未使用的组名','Choose a unique group name'));
    const group={id:wfId(),name,roles:[],rules:[]};b.groups.push(group);wfActivate(d,group);
  }else if(cmd==='group')wfActivate(d,b.groups[n]);
  else if(cmd==='owners'){
    const roles=g.roles.map((x,i)=>({...x,owner:$('wfMain').querySelector(`[data-owner="${i}"]`).value.trim()}));
    const role=read('wfRole'),owner=read('wfOwner');
    if(role||owner){
      ensure(role&&owner&&!roles.some(x=>x.role===role),W('填写新角色与负责人，角色不能重复','Provide a unique role and owner'));
      roles.push({role,owner});
    }
    safe(roles);ensure(roles.every(x=>x.owner),W('负责人不能为空','Owner required'));
    g.roles=roles;d.assignments.clear();
  }else if(cmd==='dropRole'){
    const role=g.roles[n].role;
    ensure(![b.draft,...wfVersions(b,g).map(t=>t.v)].some(v=>v&&wfRoles(v).includes(role)),W('草案或已保存流程仍在使用该角色','A draft or saved version still uses this role'));
    g.roles.splice(n,1);
  }else if(cmd==='use'){
    d.v=n;d.assignments.clear();d.input='';d.limit='';d.page='plan';
  }else if(cmd==='copy'){
    d.copy={n,to:b.groups.findIndex(x=>x!==g)};d.page='copy';
  }else if(cmd==='duplicate'){
    const v=b.versions[d.copy.n],target=b.groups[d.copy.to],mapping=new Map(),added=[];
    ensure(target&&target!==g&&wfIn(v,g),W('重选工作组','Choose a destination again'));
    wfRoles(v).forEach((role,i)=>{
      const value=$('wfMain').querySelector(`[data-map="${i}"]`).value;
      ensure(value!=='',W('逐一确认角色','Map every role first'));
      if(value==='new'){added.push({role,owner:role});mapping.set(role,role);}
      else mapping.set(role,target.roles[+value].role);
    });
    const draft={name:v.name,goal:v.goal,criteria:v.criteria,group:target.id,from:d.copy.n,
      steps:v.steps.map(({id,name,output,role,body,deps,skill,source,origins})=>({
        id,name,output,body,deps:[...deps],skill:skill?wfClone(skill):null,role:mapping.get(role),source:[],
        origins:wfClone([...(origins||[]),...source.map(o=>o.origin).filter(Boolean)].map(({id,name,digest})=>({id,name,digest})))
      }))};
    safe(draft);wfValidate(draft);
    if(target.draft&&!(await askOk(W('替换目标组未保存的草案？已存版本保留。','Replace the destination draft? Saved versions stay intact.'),W('替换','Replace'))))return;
    target.roles.push(...added);wfActivate(d,target);return wfNewDraft(d,draft);
  }else if(cmd==='rule'){
    const t=d.skillList[n],src=await wfCurrent(t);
    if(!wfLive(d))return;
    d.rule={ref:{id:t.id,name:t.name,digest:src.digest},text:src.text};d.page='rule';
  }else{
    const {ref}=d.rule,entry=g.rules.find(x=>x.id===ref.id)||{id:ref.id,history:[]};
    const x=cmd==='restore'?wfClone(entry.history[n]):cmd==='unadapt'?{removed:true}:
      {language:read('wfRule0'),requirement:read('wfRule1'),delivery:read('wfRule2')};
    safe(x);ensure(x.removed||x.language||x.requirement||x.delivery,W('填写本组要求','Enter group settings'));
    const src=await wfCurrent(ref),pin=wfPin(g,ref.id),digest=pin?.digest||ref.digest;
    if(!wfLive(d))return;
    ensure(pin||!wfBase(b,g,ref.id).digest||wfBase(b,g,ref.id).digest===ref.digest,W('先核对更新','Review the update first'));
    ensure(src.digest===ref.digest&&(!x.digest||x.digest===digest),W('原版已变化，需重新核对','Original changed. Check the current version.'));
    if(!g.rules.includes(entry))g.rules.push(entry);
    if(!pin)wfPinText(g,ref.id,{digest,text:src.text});
    entry.history.push({...x,digest,at:Date.now()});
    for(const trial of g.tests||[])if(trial.id===ref.id&&!trial.closed)trial.invalid=true;
  }
  wfCommit(d);
}
// 本机只有可审阅的文字示例。新草案不携带试跑上下文、技能引用、成员或设备。
function wfExamples(){
  const research=W('研究','Research'), review=W('复核','Review'), editor=W('编辑','Editor');
  const intent=W('整理读者意图','Group reader intent'), links=W('交付前链接检查','Review links before delivery');
  const step=(name,role,output,prompt,needs=[])=>({name,role,output,prompt,needs});
  return [
    {key:'site',type:'flow',name:W('从关键词到首版页面','From search terms to a page'),goal:W('页面文案、语言检查与改动清单','Page copy, language review and changes'),steps:[
      step(W('选择一个问题','Choose one question'),research,W('选题与原始依据','Topic and evidence'),W('从给定关键词里选一个用户问题，引用依据','Identify one user question in the supplied terms and quote evidence')),
      step(W('起草页面','Draft the page'),editor,W('一页文字预览','One page of copy'),W('针对选定问题写标题、正文和行动按钮','Write a heading, body and call to action for that question'),[0]),
      step(W('复核语言','Review language'),review,W('按影响排序的问题','Issues ordered by impact'),W('标出容易误解的承诺、冗长的按钮和缺漏的条件','Flag unclear promises, long button labels and missing conditions'),[1]),
      step(W('核对支付说明','Review payment copy'),W('业务核对','Business review'),W('价格与条款疑问','Questions about prices and terms'),W('只核对给定的价格与条款。缺少依据时列出问题。','Check supplied prices and terms only. Flag missing evidence.'),[1]),
      step(W('列明改动','List changes'),editor,W('改动清单','Change list'),W('合并两份核对结果，逐项说明改动和待决定的问题','Combine both reviews. List changes and outstanding decisions.'),[2,3])]},
    {key:'weekly',type:'flow',name:W('每周读者选题','Weekly editorial shortlist'),goal:W('三个选题和逐条可核对的依据','Three topics with supporting evidence'),steps:[
      step(intent,research,W('意图与原话','Intent and quotes'),W('按读者的目的分组，每组保留一句可核对的原话','Group by reader intent and keep a verifiable quote for each group')),
      step(W('挑选三个问题','Shortlist three questions'),editor,W('候选题目','Proposed topics'),W('按证据强弱选出三个问题。证据不足时说明缺口。','Choose three questions by strength of evidence. Explain any gaps.'),[0]),
      step(W('回查原文','Verify quotes'),review,W('选题与引用清单','Topics and sources'),W('逐题核对引用，标出没有依据的推断','Check every reference and flag unsupported claims'),[0,1])]},
    {key:'pair',type:'group',name:W('双人研究组','Research pair'),goal:W('分别提出候选项并核验原始依据','Propose options and verify the evidence separately'),roles:[research,review]},
    {key:'editor',type:'member',name:W('语言编辑','Language editor'),goal:W('按严重程度列出语言问题、依据与建议','Language issues, evidence and remedies by severity'),role:W('对照提供的译文与原文。标出语言、位置、影响和修改建议。','Compare the supplied translations to the source. Identify the language, location, impact and suggested change.')},
    {key:'links',type:'skill',name:links,goal:W('待修清单与错误位置','Issues and their locations'),role:W('只核对提供的链接清单，不访问网址。列出格式、重复与锚点问题。','Review only the supplied link list. Do not open URLs. Flag invalid formats, duplicates and anchor issues.')},
    {key:'intent',type:'skill',name:intent,goal:W('按读者目的整理问题与原话','Questions and quotes organized by reader intent'),role:W('按读者想解决的问题分组。逐项列出原话和出处，区分事实与推测。','Group by the problem readers want to solve. List quotes and sources. Separate facts from assumptions.')}
  ];
}
const wfPaperTag='Nuttle practice 1\n';
function wfPaperRisk(text){
  return wfSecret(text)||/(?:\bwww\.|\b(?:https?|ftp):|[\u0000-\u0008\u000b-\u001f\u007f]|\b(?:access[_ -]?token|password|api[_ -]?key|client[_ -]?secret)\s*[:=])/i.test(text)||/(?:[a-z]:[\\/]|[\\/]{2}[^\s]|(?:^|[^a-z0-9])(?:~|\.{1,2})?[\\/](?:home|users|mnt|var|etc|tmp|private|root|volumes|opt|srv|run|proc|storage|media)[\\/]|[\w.+-]+@[\w.-]+\.[a-z]{2,}|\b(?:file|data|mailto|javascript):)/i.test(text);
}
function wfPaperRead(item){
  if(!item?.flow||typeof item.text!=='string'||!item.text.startsWith(wfPaperTag)||item.text.length>60000)return;
  try{
    const article=JSON.parse(item.text.slice(wfPaperTag.length));
    const field=(v,n)=>typeof v==='string'&&v.trim()&&v.length<=n&&!wfPaperRisk(v);
    if(!field(article.name,120)||!field(article.goal,500)||!Array.isArray(article.steps)||!article.steps.length||article.steps.length>100)return;
    const steps=article.steps.map((x,i)=>{
      if(!field(x.name,70)||!field(x.prompt,4000)||!field(x.output,500))throw Error();
      return {name:x.name,output:x.output,prompt:x.prompt,role:W('负责试跑','Practice'),needs:i?[i-1]:[]};
    });
    if(new Set(steps.map(t=>t.name.trim())).size!==steps.length)return;
    return {key:'example-'+item.id,type:'paper',name:article.name,goal:article.goal,steps,template:item.id,rev:item.rev};
  }catch{return}
}
function wfPaperText(item){
  const paper=wfPaperRead(item);
  return paper?paper.goal+'\n\n'+paper.steps.map((x,i)=>'## '+(i+1)+'. '+x.name+'\n'+x.prompt+'\n'+W('交付','Deliverable')+' · '+x.output).join('\n\n'):item.text;
}
function wfShelf(d){
  return d.shelf||(d.shelf={items:wfExamples(),kind:'all',q:'',key:'site',loading:false});
}
function wfShelfSaved(d,x){
  const ref=d.book.examples?.[x.key];
  if(!ref)return;
  if(x.type==='member')return wfShelf(d).members?.find(m=>m.id===ref.id);
  if(x.type==='skill')return wfShelf(d).skills?.find(t=>t.id===ref.id);
  return d.book.groups.find(g=>g.id===ref.id);
}
function wfShelfSelect(d){
  const h=wfShelf(d),q=h.q.trim().toLowerCase();
  const matches=h.items.filter(x=>(h.kind==='all'||h.kind===x.type)&&(x.name+' '+x.goal).toLowerCase().includes(q));
  if(!matches.some(x=>x.key===h.key))h.key=matches[0]?.key||'';
  return matches;
}
function wfShelfParts(d){
  const h=wfShelf(d),rows=wfShelfSelect(d),x=rows.find(x=>x.key===h.key),btn=wfButton;
  const kinds={all:W('全部','All'),flow:W('流程','Workflows'),group:W('工作组','Groups'),member:W('专业助理','Members'),skill:W('技能','Skills'),paper:W('我的示例','My examples')};
  const picks=Object.entries(kinds).map(([key,t])=>`<button class="ghost-pill ${key===h.kind?'act':''}" aria-pressed="${key===h.kind}" data-w="shelfKind:${key}">${t}</button>`).join('');
  const items=rows.map(row=>`<button class="wf-item ${row===x?'act':''}" data-w="shelfSelect:${h.items.indexOf(row)}" aria-pressed="${row===x}"><span>${esc(row.name)}<small>${esc(row.goal)}</small></span><small>${kinds[row.type]}</small></button>`).join('');
  const empty=W('没有匹配的示例','No matching examples');
  const list=items||dsNone('search',empty,'',btn(W('清除筛选','Clear filters'),'shelfClear'));
  const hint=h.loading?W('正在读取我的示例…','Loading saved examples…'):h.error?W('我的示例读取失败，内置示例仍可查看','Could not load saved items. Built-in examples are available.'):'';
  const left=wfPane(`<h2>${W('模板与示例','Templates and examples')}</h2><input id="wfShelfQuery" type="search" maxlength="120" placeholder="${W('查找成果或名称','Find an outcome or name')}" aria-label="${W('查找成果或名称','Find an outcome or name')}" value="${esc(h.q)}">
    <div class="slide" id="wfShelfFilters">${picks}</div><p role="status" id="wfShelfStatus">${hint}</p>
    <div id="wfShelfResults">${list}</div>`,btn(W('整理我的流程','Prepare an example'),'shelfWrite',false,!d.book.draft?.steps?.length)+btn(W('刷新','Refresh'),'shelfReload',false,h.loading));
  if(!x)return [left,wfPane(`<h3>${h.kind==='paper'?W('整理一份流程示例','Create a workflow example'):empty}</h3><p>${W('先打开草案，再挑选可展示的步骤','Open a draft to choose steps for an example')}</p>`,
    btn(d.book.draft?W('查看草案','Go to draft'):W('导入技能','Import skill'),d.book.draft?'tab:edit':'tab:import'))];
  const saved=wfShelfSaved(d,x),special=['member','skill'].includes(x.type),source=x.type==='paper'?W('本机','This device'):W('内置示例','Built-in example');
  const actions={flow:W('添加并检查流程','Add and review'),group:W('添加工作组','Add group'),member:W('配置助理','Configure member'),skill:W('另存独立技能','Save as skill'),paper:W('新建练习','Start a practice draft')};
  const hintText={
    flow:W('文字草案。重选资料、技能和执行人。不打开网站或执行支付。','Text draft only. Choose sources, skills and workers. No site access or payments.'),
    group:W('只创建角色。负责人、技能与接单授权另行设置。','Roles only. Choose owners, skills and device grants separately.'),
    member:W('需自行选择模型并测试。没有访问资料或设备的权限。','Pick and test a model. No data or device permissions are granted.'),
    skill:W('另存为本机文本技能，默认关闭。不执行安装脚本。','Save a local text skill, initially off. No install scripts run.'),
    paper:W('按文章顺序生成练习。重新选择资料、技能和负责人。','Practice in reading order. Choose materials, skills and owners again.')
  };
  const lines=x.steps?.map((t,i)=>`<article><strong>${i+1} · ${esc(t.name)}</strong><p>${esc(t.prompt)}</p>
    <p>${W('交付','Deliverable')} · ${esc(t.output)}</p><small>${esc(t.role)} · ${t.needs.length?W('前置步骤','After steps')+' '+t.needs.map(n=>n+1).join(', '):W('无前置步骤','No prerequisites')}</small></article>`).join('')||
    `<p>${esc(x.role||x.roles.join(' · '))}</p>`;
  const intro=`<small>${source} · ${kinds[x.type]}</small><h2>${esc(x.name)}</h2><p>${esc(x.goal)}</p>`;
  const found=saved?`<p>${W('已添加','Added')} · ${esc(saved.name)}</p>`:'';
  const blocked=!!(special&&(h.loading||h.error));
  const buttons=btn(saved?W('查看已添加','View added item'):actions[x.type],'shelfApply',true,blocked)
    +(x.template?btn(W('分享前核对','Review before sharing'),'shelfShare')+btn(W('管理示例','Manage example'),'shelfManage'):'');
  return [left,wfPane(intro+found+`<p class="wf-note">${hintText[x.type]}</p><div class="wf-paper">${lines}</div>`,buttons)];
}
function wfShelfRefresh(d,reveal=false){
  if(!wfLive(d)||d.page!=='market')return;
  const panel=$('wfMain'),left=panel.firstElementChild;
  if(!left||!$('wfShelfResults'))return;
  const [a,z]=wfShelfParts(d);
  // Keep the search field, IME composition, selection and the list scroll position.
  const old=left.firstElementChild.scrollTop,focus=left.contains(document.activeElement)?document.activeElement.dataset.w:null;
  const tmp=document.createElement('template');tmp.innerHTML=a+z;
  for(const id of ['wfShelfFilters','wfShelfResults','wfShelfStatus']){
    const target=$(id),next=tmp.content.querySelector('#'+id);
    if(target.innerHTML!==next.innerHTML)target.innerHTML=next.innerHTML;
  }
  left.lastElementChild.replaceWith(tmp.content.firstElementChild.lastElementChild);
  panel.lastElementChild.replaceWith(tmp.content.lastElementChild);
  left.firstElementChild.scrollTop=old;
  if(focus)([...left.querySelectorAll('[data-w]')].find(t=>t.dataset.w===focus)||$('wfShelfQuery')).focus({preventScroll:true});
  if(reveal&&matchMedia('(max-width:840px)').matches)panel.lastElementChild.scrollIntoView({block:'start'});
}
async function wfShelfLoad(d,pick){
  const h=wfShelf(d),ctx=dsContext(d.k);
  const ticket=h.ticket=wfId();h.loading=true;h.error=false;
  if(pick){h.kind='paper';h.key='example-'+pick;h.q='';}
  d.page='market';wfDraw(d);
  try{
    if(!ctx)throw Error();
    const [data,skills]=await Promise.all([dsApi(ctx,'load'),req('/api/bot/skills?lang='+LANG)]);
    if(!wfLive(d)||!dsValid(ctx)||ticket!==h.ticket)return;
    h.items=[...wfExamples(),...data.templates.map(wfPaperRead).filter(Boolean)];
    h.members=data.members;h.skills=skills.items||[];
    if(pick&&!h.q&&h.kind==='paper')h.key='example-'+pick;
  }catch{
    if(!wfLive(d)||ticket!==h.ticket)return;
    h.error=true;h.items=wfExamples();h.members=h.skills=[];
  }
  if(!wfLive(d)||ticket!==h.ticket)return;
  h.loading=false;
  if(pick)wfNotify(d,W('示例已保存在本机，没有对外发布','Example saved on this device. Nothing published.'));
  wfShelfRefresh(d,!!pick);
}
function wfPaperStart(d){
  const f=d.book.draft;
  if(!f?.steps?.length)throw Error(W('先打开流程草案','Open a workflow draft first'));
  const draftKey=JSON.stringify([d.book.group,...f.steps.map(x=>x.id)]);
  if(!d.paper||d.paper.draftKey!==draftKey){
    d.paper={id:wfId(),draftKey,name:'',goal:'',steps:f.steps.map((x,i)=>({
      pick:true,name:W('示例步骤 ','Example step ')+(i+1),output:'',
      prompt:W('仅用示例资料完成本步，并列出核对依据','Use only example materials. List evidence for this step.')
    }))};
  }
  d.paper.approved=false;d.page='paper';wfDraw(d);wfPaperPreview(d);
}
function wfPaperValue(s){
  return {name:s.name.trim(),goal:s.goal.trim(),steps:s.steps.filter(x=>x.pick).map(x=>({name:x.name.trim(),output:x.output.trim(),prompt:x.prompt.trim()}))};
}
function wfPaperPane(d){
  const f=d.book.draft,s=d.paper;
  const texts=(key,label,value,max,index='',long=false)=>`<label>${label}${long
    ?`<textarea data-paper="${key}" data-n="${index}" maxlength="${max}">${esc(value)}</textarea>`
    :`<input data-paper="${key}" data-n="${index}" maxlength="${max}" value="${esc(value)}">`}</label>`;
  const steps=s.steps.map((x,i)=>`<section><label class="wf-check"><input data-paper="pick" data-n="${i}" type="checkbox" ${x.pick?'checked':''}>${i+1} · ${esc(f.steps[i].name)}</label>
    <div id="wfExample${i}" ${x.pick?'':'hidden'}>${texts('name',W('示例步骤名','Example step name'),x.name,70,i)}
    ${texts('output',W('示例产物','Example output'),x.output,500,i)}
    ${texts('prompt',W('通用提示词','Instructions'),x.prompt,4000,i,true)}</div></section>`).join('');
  const left=wfPane(`
    <p>${W('原步骤名仅供选择。填写可展示的示例，不要放入原始资料。','Original step names are for selection only. Write a public-safe example without original materials.')}</p>
    ${texts('name',W('示例名称','Example name'),s.name,120)}
    ${texts('goal',W('示例成果','Expected result'),s.goal,500)}
    <div class="wf-paper">${steps}</div>`,wfButton(W('返回草案','Back to draft'),'tab:edit'));
  return [left,wfPane(`<h2>${W('核对保留字段','Review retained fields')}</h2>
    <p class="wf-note">${W('只保存预览内容。原文、身份、执行记录和授权不会带入。','Only the preview is saved. Sources, identities, run history and permissions stay behind.')}</p>
    <div class="wf-paper" id="wfPaperPreview"></div>`,
    `<label class="wf-check"><input type="checkbox" id="wfPaperOK">${W('已核对名称、示例提示和交付内容，已脱敏','I reviewed all names, instructions and results and removed private data.')}</label>`+
    wfButton(W('保存到本机并预览','Save locally and preview'),'shelfSave',true,true))];
}
function wfPaperPreview(d){
  const s=d.paper,v=wfPaperValue(s),lines=v.steps;
  const complete=v.name&&v.goal&&lines.length&&lines.every(x=>x.name&&x.output&&x.prompt);
  const unique=lines.length===new Set(lines.map(x=>x.name)).size;
  const text=wfPaperTag+JSON.stringify(v);
  const warn=!complete?W('填写名称、成果及所选步骤的产物和提示','Complete the title, result and all selected steps')
    :!unique?W('示例步骤名称不能重复','Use unique step names')
    :text.length>60000?W('示例过长，减少步骤或缩短提示','The example is too long. Shorten the steps.')
    :!wfPaperRead({flow:true,text})?W('移除路径、联系方式、网址或疑似凭据','Remove paths, contact details, links or possible credentials'):'';
  $('wfPaperPreview').innerHTML=`<h3>${esc(v.name)}</h3><p>${esc(v.goal)}</p>`+
    lines.map((x,i)=>`<article><b>${i+1} · ${esc(x.name)}</b><p>${esc(x.prompt)}</p><p>${W('交付','Deliverable')} · ${esc(x.output)}</p></article>`).join('');
  wfNotify(d,warn);
  $('wfPaperOK').disabled=!!warn;
  $('wfPaperOK').checked=s.approved=!warn&&s.approved;
  $('wfMain').querySelector('[data-w=shelfSave]').disabled=!s.approved;
  return warn?'':text;
}
function wfPaperInput(d,el){
  if(el.id==='wfPaperOK')d.paper.approved=el.checked;
  else{
    const target=el.dataset.n===''?d.paper:d.paper.steps[+el.dataset.n];
    const k=el.dataset.paper;
    if(k==='pick'){
      target.pick=el.checked;
      $('wfExample'+el.dataset.n).hidden=!el.checked;
    }else target[k]=el.value;
    d.paper.approved=false;
  }
  wfPaperPreview(d);
}
async function wfPaperSave(d){
  const s=d.paper,text=wfPaperPreview(d),ctx=dsContext(d.k);
  if(!s.approved||!text||!ctx)return;
  const panel=$('wfMain');panel.inert=true;
  try{
    const saved=await dsApi(ctx,'template.save',{id:s.id,rev:0,approved:true,name:s.name.trim(),flow:true,text});
    if(!wfLive(d)||!dsValid(ctx))return;
    d.paper=null;
    await wfShelfLoad(d,saved.id);
  }finally{if(wf===d)panel.inert=false}
}

function wfShelfRemember(ctx,p,item){
  const d=wf;
  if(!p.exampleKey||!d||!wfLive(d)||!dsValid(ctx)||ctx.k!==d.k||d.shelf?.ticket!==p.exampleTicket)return;
  const h=d.shelf,items=p.type==='skill'?h.skills:h.members;
  const i=items.findIndex(x=>x.id===item.id);
  if(i<0)items.push(item);else items[i]=item;
  (d.book.examples??={})[p.exampleKey]={id:item.id};
  try{wfSave(d)}catch(err){wfNotify(d,err.message)}
  wfShelfRefresh(d);
}
function wfShelfGroup(d,x,g){
  const book=d.book;
  if(!g){
    let name=x.name;
    for(let n=2;book.groups.some(y=>y.name===name);n++)name=x.name+' · '+n;
    const roles=x.roles||[...new Set(x.steps.map(t=>t.role))];
    g={id:wfId(),name,roles:roles.map(role=>({role,owner:role})),rules:[]};
    if(x.steps){
      const ids=x.steps.map(()=>wfId());
      g.draft={name:x.name,goal:x.goal,criteria:W('逐项核对交付内容、来源及待确认的问题','Check the deliverables, sources and open questions for each step'),
        steps:x.steps.map((t,i)=>({id:ids[i],name:t.name,role:t.role,output:t.output,body:t.prompt,deps:t.needs.map(j=>ids[j]),source:[],skill:null}))};
      wfValidate(g.draft);
    }
    book.groups.push(g);
    (book.examples??={})[x.key]={id:g.id};
  }
  wfActivate(d,g);d.page=book.draft?'edit':'groups';wfCommit(d);
}
async function wfShelfAction(d,cmd,num){
  if(cmd==='shelfWrite')return wfPaperStart(d);
  if(cmd==='shelfSave')return wfPaperSave(d);
  const h=wfShelf(d);
  if(cmd==='shelfKind'||cmd==='shelfClear'||cmd==='shelfSelect'){
    if(cmd==='shelfSelect')h.key=h.items[+num].key;
    else h.kind=num||'all';
    if(cmd==='shelfClear')$('wfShelfQuery').value=h.q='';
    return wfShelfRefresh(d,cmd==='shelfSelect');
  }
  const x=h.items.find(row=>row.key===h.key);
  if(!x)return;
  const ctx=dsContext(d.k),ticket=h.ticket;
  if(x.template){
    const data=await dsApi(ctx,'load');
    if(!wfLive(d)||!dsValid(ctx)||h.ticket!==ticket||h.key!==x.key)return;
    const item=data.templates.find(t=>t.id===x.template);
    if(!item||item.rev!==x.rev||!wfPaperRead(item)){
      await wfShelfLoad(d);
      throw Error(W('示例已变化，需重新核对','Example changed. Review again.'));
    }
    if(cmd==='shelfShare')return dsOpen(d.k,'copy',{name:x.name,sharing:true,text:wfPaperText(item)});
    if(cmd==='shelfManage')return dsOpen(d.k,'copy',{id:x.template,exampleRev:x.rev});
  }
  if(cmd!=='shelfApply')return;
  const saved=wfShelfSaved(d,x);
  if(!saved&&d.book.examples?.[x.key]&&!(await askOk(W('已添加的对象不在当前清单中。重新添加？','The saved item is missing. Add again?'),W('重新添加','Add again'))))return;
  const seed={exampleKey:x.key,exampleTicket:ticket,name:x.name};
  if(x.type==='member')return dsOpen(d.k,'member',{...seed,id:saved?.id,role:x.role});
  if(x.type==='skill'){
    if(!saved)return dsOpen(d.k,'skill',{...seed,description:x.goal,text:x.role});
    await skOpen();
    if(wfLive(d)&&dsValid(ctx)&&$('drSkill').open&&sk?.items.some(t=>t.id===saved.id))return skSource(saved.id);
    return;
  }
  wfShelfGroup(d,x,saved);
}
function wfImprovePane(d,r){
  const steps=r.plan.steps,attempts=r.attempts;
  const history=attempts.map((t,i)=>{
    if(!t.note)return '';
    const step=steps.find(x=>x.id===t.step);
    return `<article><b>${esc(step?.name||r.plan.name)} · #${i+1}</b><p>${esc(t.note)}</p>
      ${wfButton(W('采用该反馈','Use this feedback'),'feedback:'+i)}</article>`;
  }).join('');
  const choices=steps.map((s,i)=>`<option value="${i}" ${i===d.sel?'selected':''}>${i+1} · ${esc(s.name)}</option>`).join('');
  return [wfPane(`<h2>${W('复盘退回理由','Review return reasons')}</h2><small>${esc(r.plan.name)} · #${d.run+1}</small>
    <div class="wf-paper">${history||W('本轮没有退回记录，可以手动填写','No returns in this run. Enter an improvement manually.')}</div>`,
    wfButton(W('返回本轮','Back to run'),'tab:run')),
    wfPane(`<h2>${W('改进一个步骤','Improve a step')}</h2>
      <p class="wf-note">${W('把要求补充到本轮版本的副本。原验收记录和版本保留，复测需另行开始。','Append instructions to a copy of this run’s plan. Reviews and versions stay intact. Start a new test separately.')}</p>
      <label>${W('选择步骤','Choose step')}<nt-select id="wfImproveStep">${choices}</nt-select></label>
      <label>${W('改进要求','Improvement')}<textarea id="wfImproveText" maxlength="4000"></textarea></label>`,
      wfButton(W('生成改进草案','Create revised draft'),'applyFeedback',true))];
}
async function wfImproveAction(d,r,cmd,n){
  if(!r?.ended)return;
  if(cmd==='improve'){d.page='improve';return wfDraw(d)}
  if(d.page!=='improve')return;
  const field=$('wfImproveText'),choice=$('wfImproveStep'),plan=wfClone(r.plan);
  if(cmd==='feedback'){
    const a=r.attempts[n],i=plan.steps.findIndex(s=>s.id===a.step);
    if(field.value.trim()&&!(await askOk(W('替换已填写的改进要求？','Replace the current instructions?'),W('替换','Replace'))))return;
    if(i>=0)choice.value=String(i);
    field.value=a.note;
    field.focus();return;
  }
  const note=field.value.trim(),i=+choice.value;
  if(!note||note.length>4000)throw Error(W('填写改进要求，最多 4000 字','Enter up to 4,000 characters'));
  if(wfSecret(note))throw Error(W('先移除疑似凭据','Remove possible credentials first'));
  if(d.book.draft&&!(await askOk(W('用改进版替换当前草案？已保存版本保留。','Replace the current draft? Saved versions remain.'),W('替换','Replace'))))return;
  plan.steps[i].body+='\n\n'+note;
  d.book.draft=plan;d.undo=null;d.sel=i;d.page='edit';wfCommit(d);
}
