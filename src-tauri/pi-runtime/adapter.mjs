// Full SDK worker. The host owns namespace, tasks and product memory; native auth is in its private SDK profile.
import {readFileSync,mkdirSync,realpathSync,existsSync,readdirSync,lstatSync,copyFileSync,writeFileSync,renameSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {execFileSync} from 'node:child_process';
import {resolve,relative,dirname,isAbsolute} from 'node:path';
import {createInterface} from 'node:readline';
import {createAgentSession,AgentSessionRuntime,ModelRuntime,DefaultResourceLoader,DefaultPackageManager,SessionManager,SettingsManager,createReadTool,createWriteTool,createEditTool,createGrepTool,createFindTool,createLsTool,createBashTool,createPowerShellTool,createCodemodeExtension,createToolSearchExtension,createMcpExtension,loadProjectContextFiles} from '@earendil-works/pi-coding-agent';
const c=JSON.parse(readFileSync(process.argv[2],'utf8'));
// Rust canonical paths use the Win32 namespace prefix; SDK path walkers require a normal drive/UNC cwd.
if(process.platform==='win32')for(const key of ['cwd','sessionDir','sessionFile','runDir','agentDir','homeDir'])if(typeof c[key]==='string'&&c[key].startsWith('\\\\?\\'))c[key]=c[key].startsWith('\\\\?\\UNC\\')?'\\\\'+c[key].slice(8):c[key].slice(4);

const emit=v=>process.stdout.write(JSON.stringify(v)+'\n');
if(c.packageAction){
 try{
  const root=resolve(c.runDir),agent=resolve(root,'agent');mkdirSync(agent,{recursive:true});
  const settings=SettingsManager.inMemory({npmCommand:[process.execPath,c.npmCli],packages:[]});
  const manager=new DefaultPackageManager({cwd:root,agentDir:agent,settingsManager:settings});
  manager.setProgressCallback(e=>emit({type:'progress',message:e.message||e.type}));
  let source=c.source;
  if(c.update&&source.startsWith('npm:')){
   const spec=source.slice(4),at=spec.lastIndexOf('@'),name=spec.slice(0,at);
   const response=await fetch('https://registry.npmjs.org/'+encodeURIComponent(name)+'/latest');
   if(!response.ok)throw Error('Unable to check package update: '+response.status);
   const latest=await response.json();if(!/^\d+\.\d+\.\d+(?:-[a-zA-Z0-9.-]+)?$/.test(latest.version))throw Error('Unsupported package version');source='npm:'+name+'@'+latest.version;
   emit({type:'progress',message:'Installing '+source});
  }
  if(isAbsolute(source)){
   const target=resolve(root,'local');let files=0,bytes=0;
   const copy=(src,dst)=>{const st=lstatSync(src);if(st.isSymbolicLink())throw Error('Local package links are not supported; select a regular package folder');
    if(st.isDirectory()){mkdirSync(dst,{recursive:true});for(const n of readdirSync(src))if(!['.git','.pi'].includes(n))copy(resolve(src,n),resolve(dst,n));}
    else if(st.isFile()){if(++files>20000||(bytes+=st.size)>150*1024*1024)throw Error('Local package exceeds 20,000 files / 150 MB');copyFileSync(src,dst);}
    else throw Error('Unsupported local package file');};copy(source,target);source=target;
  }
  await manager.install(source);settings.setPackages([source]);
  const resolved=await manager.resolve(()=> 'error');
  if(resolved.installFailures?.length)throw Error(resolved.installFailures.map(e=>e.message).join('; '));
  const installed=manager.getInstalledPath(source,'user');
  let meta={};if(installed&&existsSync(resolve(installed,'package.json')))meta=JSON.parse(readFileSync(resolve(installed,'package.json'),'utf8'));
  const manifest={name:meta.name||c.source,description:meta.description||'',version:meta.version||'local',sdk:'1.12.0',root,source:c.source,installedSource:source,hashes:[],compatibility:'Headless extensions/tools/events/commands, skills and prompt templates. Terminal UI and themes do not change Nuttle UI.'};
  if(source.startsWith('npm:'))manifest.url='https://www.npmjs.com/package/'+meta.name;
  else if(/^https?:\/\//.test(meta.homepage||''))manifest.url=meta.homepage;
  if(source.startsWith('git:'))manifest.gitRevision=execFileSync('git',['rev-parse','HEAD'],{cwd:installed,encoding:'utf8',windowsHide:true,timeout:10000}).trim();
  const paths=new Set();
  const belongs=p=>{const rel=relative(root,resolve(p));return rel!==''&&rel!=='..'&&!rel.startsWith('..'+(process.platform==='win32'?'\\':'/'))&&!isAbsolute(rel);};
  const hasExtension=p=>{const st=lstatSync(p);if(st.isSymbolicLink())throw Error('Package resource links are not supported');if(st.isDirectory())return readdirSync(p).some(n=>n!=='node_modules'&&hasExtension(resolve(p,n)));return /\.(?:[cm]?js|ts)$/.test(p);};
  for(const key of ['extensions','skills','prompts','themes']){manifest[key]=resolved[key].filter(r=>r.enabled&&r.metadata.origin==='package'&&r.metadata.source===source&&belongs(r.path)&&(key!=='extensions'||hasExtension(r.path))).map(r=>r.path);for(const p of manifest[key])paths.add(p);}
  const hashPath=p=>{const st=lstatSync(p);if(st.isSymbolicLink())throw Error('Package resource links are not supported');if(st.isDirectory()){for(const n of readdirSync(p))hashPath(resolve(p,n));}else if(st.isFile()){if(st.size>8*1024*1024)throw Error('Package resource exceeds 8 MB');manifest.hashes.push({path:p,sha256:createHash('sha256').update(readFileSync(p)).digest('hex')});}};
  // Include code and dependencies, not just entrypoints. A changed dependency must invalidate the generation too.
  const hashTree=p=>{const name=p.split(/[\\/]/).pop();if(name==='.git'||p===resolve(root,'request.json')||p===resolve(root,'manifest.json'))return;const st=lstatSync(p);if(st.isSymbolicLink())throw Error('Package links are not supported');if(st.isDirectory()){for(const n of readdirSync(p))hashTree(resolve(p,n));}else{if(manifest.hashes.length>=5000)throw Error('Package exceeds 5,000 verified files');hashPath(p);}};
  hashTree(root);
  if(!paths.size)throw Error('This package exposes no Pi extensions, skills, prompts or themes');
  writeFileSync(resolve(root,'manifest.json'),JSON.stringify(manifest));await new Promise((done,fail)=>process.stdout.write(JSON.stringify({type:'result',manifest})+'\n',e=>e?fail(e):done()));
 }catch(e){await new Promise(done=>process.stdout.write(JSON.stringify({type:'error',message:String(e)})+'\n',done));process.exitCode=1;}
 process.exit(process.exitCode||0);
}
const agentDir=resolve(c.agentDir||resolve(c.runDir,'agent'));mkdirSync(agentDir,{recursive:true});
// 只调模型 / 管模型与登录（宿主 bot_pi/model.rs）：不建会话、不加载插件，做完一件就退。囤囤鼠所有大模型调用与「配置模型」都走这里
if(c.modelOp){
 const out=v=>new Promise(done=>process.stdout.write(JSON.stringify(v)+'\n',done));
 try{
  const runtime=await ModelRuntime.create({authPath:resolve(agentDir,'auth.json'),modelsPath:resolve(agentDir,'models.json'),modelsStorePath:resolve(agentDir,'models-cache.json'),refreshOnCreate:false,allowModelNetwork:false});
  for(const [id,p] of Object.entries(c.providers||{}))runtime.registerProvider(id,p); // 企业下发的模型：钥匙在企业服务器，这里只有成员凭证
  const a=c.args||{},file=resolve(agentDir,'models.json');
  const readModels=()=>existsSync(file)?JSON.parse(readFileSync(file,'utf8')):{};
  const writeModels=m=>{writeFileSync(file+'.tmp',JSON.stringify(m,null,1),{mode:0o600});renameSync(file+'.tmp',file);};
  let data;
  switch(c.modelOp){
   case 'complete':{const m=runtime.getModel(a.provider,a.id);if(!m)throw Error('Model not available: '+a.provider+'/'+a.id);
    const content=Array.isArray(a.user)?a.user:[{type:'text',text:String(a.user??'')}];
    const r=await runtime.completeSimple(m,{systemPrompt:a.system||undefined,messages:[{role:'user',content,timestamp:Date.now()}]},{temperature:a.temperature??0.2});
    if(r.stopReason==='error'||r.stopReason==='aborted')throw Error(r.errorMessage||'Model call failed');
    data={text:r.content.filter(x=>x.type==='text').map(x=>x.text).join(''),usage:r.usage,provider:m.provider,model:m.id};break;}
   case 'catalog':{const custom=readModels().providers||{};const ready=await runtime.getAvailable(); // 凭据异步解析，先取可用模型，下面的登录状态才准
    data={providers:runtime.getProviders().filter(p=>!c.providers?.[p.id]).map(p=>({id:p.id,name:p.name,apiKey:!!p.auth?.apiKey?.login||!!custom[p.id],oauth:!!p.auth?.oauth?.login,custom:custom[p.id]?{baseUrl:custom[p.id].baseUrl}:undefined,auth:runtime.getProviderAuthStatus(p.id)})),
     models:ready.filter(m=>!c.providers?.[m.provider]).map(m=>({provider:m.provider,providerName:custom[m.provider]?.name||runtime.getProvider(m.provider)?.name||m.provider,id:m.id,name:m.name,reasoning:!!m.reasoning,image:(m.input||[]).includes('image')})),
     credentials:await runtime.listCredentials()};break;}
   case 'set_key':{if(!a.provider||!a.key)throw Error('Provider and key required');await runtime.login(a.provider,'api_key',{prompt:async()=>String(a.key),notify(){}});await runtime.settleCredentialWrites();data={ok:true};break;}
   case 'logout':{await runtime.logout(a.provider);await runtime.settleCredentialWrites();data={ok:true};break;}
   case 'custom_save':{if(!/^[a-z0-9-]{1,40}$/.test(a.id||'')||!/^https?:\/\//.test(a.baseUrl||'')||!Array.isArray(a.models)||!a.models.length)throw Error('Provider id, address and model required');
    const m=readModels();m.providers??={};m.providers[a.id]={name:a.name||a.id,baseUrl:a.baseUrl,api:'openai-completions',apiKey:a.apiKey||m.providers[a.id]?.apiKey||'none',models:a.models.map(id=>({id:String(id),name:String(id),input:['text','image']}))};writeModels(m);data={ok:true};break;}
   case 'custom_del':{const m=readModels();if(m.providers)delete m.providers[a.id];writeModels(m);data={ok:true};break;}
   // 账号登录：不建会话，约 3 秒出登录网址（完整会话要 15～40 秒）。网址、要人回答的问题逐行写出；回答 / 取消从标准输入读回
   case 'login':{
    const ac=new AbortController(),waits=new Map();let n=0;
    const input=createInterface({input:process.stdin});
    input.on('line',l=>{let v;try{v=JSON.parse(l)}catch{return}if(v.cancel){ac.abort();for(const w of waits.values())w.reject(Error('Authentication cancelled'));waits.clear();return}const w=waits.get(String(v.id));if(w){waits.delete(String(v.id));w.resolve(String(v.value??''));}});
    input.on('close',()=>ac.abort());
    await runtime.login(a.provider,'oauth',{signal:ac.signal,
     prompt:p=>new Promise((res,rej)=>{const id=String(++n);waits.set(id,{resolve:res,reject:rej});out({type:'ask',id,kind:p.type,message:p.message,placeholder:p.placeholder,options:p.options?.map(o=>({id:o.id,label:o.label}))});}),
     notify:e=>out({type:'auth',event:e})});
    await runtime.settleCredentialWrites();input.close();data={ok:true};break;}
   default:throw Error('Unknown model operation');
  }
  await out({type:'result',data});
 }catch(e){await out({type:'error',message:String(e?.message||e)});process.exitCode=1;}
 process.exit(process.exitCode||0);
}
mkdirSync(resolve(c.runDir,'sessions'),{recursive:true});
const rpc=async(path,body,signal)=>{const r=await fetch(c.url+path,{method:'POST',headers:{authorization:'Bearer '+c.toolToken,'content-type':'application/json'},body:JSON.stringify(body),signal});const b=await r.json();if(!r.ok)throw Error(b.error?.message||'Host request rejected');return b;};
const toolcall=async(name,args,signal)=>{const r=await rpc('/mcp',{jsonrpc:'2.0',id:1,method:'tools/call',params:{name,arguments:args}},signal);if(r.error)throw Error(r.error.message);if(r.result?.isError)throw Error(r.result.content?.map(x=>x.text||'').join('\n'));return {content:r.result?.content||[],details:{}};};
const real=p=>{const path=process.platform==='win32'?realpathSync.native(p):realpathSync(p);return process.platform==='win32'&&path.startsWith('\\\\?\\')?(path.startsWith('\\\\?\\UNC\\')?'\\\\'+path.slice(8):path.slice(4)):path;};
const boundary=real(c.cwd);
async function operation(name,args,id,signal,execute){
 const ticket=await rpc('/operation',{phase:'begin',toolName:name,callId:id,arguments:args},signal);
 if(ticket.status==='cached')return {...ticket.result,content:[{type:'text',text:'This operation completed in an earlier invocation. It was NOT executed again. The following is its historical receipt; read current files separately if necessary.'},...(ticket.result.content||[])],details:{...ticket.result.details,reusedReceipt:true}};
 try{const result=await execute(ticket);const succeeded=!result?.isError&&(result?.details?.exitCode===undefined||result.details.exitCode===0);await rpc('/operation',{phase:'finish',intent:ticket.intent,result,succeeded},signal);return result;}
 catch(e){try{await rpc('/operation',{phase:'finish',intent:ticket.intent,result:{content:[{type:'text',text:String(e)}]},succeeded:false,denied:Boolean(e.nuttleDenied)},signal);}catch{}throw e;}
}
const rawShell=process.platform==='win32'?createPowerShellTool(c.cwd):createBashTool(c.cwd);
const builtin=[createReadTool(c.cwd),createWriteTool(c.cwd),createEditTool(c.cwd),createGrepTool(c.cwd),createFindTool(c.cwd),createLsTool(c.cwd),createBashTool(c.cwd),...(process.platform==='win32'?[createPowerShellTool(c.cwd)]:[])];
const custom=builtin.map(t=>({...t,label:t.label||t.name,async execute(id,args,signal,update,ctx){
 // No path boundary on file tools: Pi has full access to the user's computer ; bash never had one
 if(['read','grep','find','ls'].includes(t.name))return t.execute(id,args,signal,update,ctx);
 return operation(t.name,args,id,signal,async ticket=>{
  const r=await rpc('/approval',{toolName:t.name,callId:id,arguments:args,reason:'This operation may modify files or run a command with your user permissions. Working directory: '+c.cwd+(ticket.previous_status?' Earlier invocation '+ticket.previous_status+'; this new call will execute again only if approved.':'')},signal);
  if(r.outcome!=='allowed-once'){const error=Error('User denied this exact operation');error.nuttleDenied=true;throw error;}
 return t.execute(id,args,signal,update,ctx);
 });
}}));
custom.push({name:'load_tools',label:'Load tools',description:'Search available host tools by query and activate matches, or activate exact names; up to 8 tools',parameters:{type:'object',properties:{query:{type:'string',maxLength:200},names:{type:'array',maxItems:8,items:{type:'string'}}}},async execute(id,args){const asked=(Array.isArray(args.names)?args.names:[args.names]).filter(n=>typeof n==='string'),known=asked.filter(n=>custom.some(t=>t.name===n)||extNames.has(n));/* 名字少了前缀、写错的，当搜索词去找，不当参数错误 */const query=[typeof args.query==='string'?args.query:'',...asked.filter(n=>!known.includes(n))].join(' ').trim().slice(0,200).toLowerCase();const words=query.split(/[\s,，、]+/).filter(Boolean);const found=query?custom.filter(t=>t.name!=='load_tools').map(t=>{const hay=(t.name+' '+t.description).toLowerCase();return [words.filter(w=>hay.includes(w)).length,t]}).filter(x=>x[0]).sort((a,b)=>b[0]-a[0]).slice(0,8).map(x=>x[1]):[];const names=[...new Set([...known,...found.map(t=>t.name)])].slice(0,8);if(!query&&!names.length)throw Error('Provide query or valid tool names');session.setActiveToolsByName([...new Set([...session.getActiveToolNames(),...names])]);return {content:[{type:'text',text:JSON.stringify({loaded:names,tools:names.map(name=>{const t=custom.find(t=>t.name===name);return {name,description:(t?.description||'').slice(0,240)}}),...(names.length?{}:{hint:'没有匹配的已接入工具，不要再换词搜索。本机已装的命令行程序（CLI）不是工具：load_tools 传 names:["bash"] 后直接运行它。'})})}],details:{}};}});
// 待办清单（计划要像 todolist）：模型列出步骤、做完一步改一次状态，界面画成清单；只是呈现，不碰文件不联网
if(c.main||c.projectSession)custom.push({name:'update_plan',label:'Plan',description:'多步任务的待办清单。动手前列出全部步骤（每步一句短话）；每做完一步、或改了做法，就把整份清单连同最新状态重发一次，和下一步的工具放在同一次回复里一起调用。',parameters:{type:'object',properties:{items:{type:'array',maxItems:12,items:{type:'object',properties:{text:{type:'string',maxLength:80},status:{type:'string',enum:['pending','doing','done']}},required:['text','status']}}},required:['items']},async execute(id,args){const items=(Array.isArray(args.items)?args.items:[]).slice(0,12).map(i=>({text:redact(String(i?.text||'')).slice(0,80),status:['pending','doing','done'].includes(i?.status)?i.status:'pending'}));emit({type:'plan',items});return {content:[{type:'text',text:'ok'}],details:{}};}});
for(const d of c.tools){const f=d.function;if(custom.some(t=>t.name===f.name))throw Error('Duplicate tool: '+f.name);custom.push({name:f.name,label:f.name,description:f.description,parameters:f.parameters,async execute(id,args,signal){
 if(f.name==='run_skill_script'){
  return operation(f.name,args,id,signal,async()=>{const ticket=await rpc('/execution/resolve',{...args,call_id:id},signal);
  let failed=false;let result;
  try{result=await rawShell.execute(id,{command:ticket.command,timeout:600},signal);failed=Boolean(result.isError);}catch(e){failed=true;result={content:[{type:'text',text:String(e)}]};}
  const receipt=await rpc('/execution/complete',{ticket:ticket.ticket,exit_code:failed?1:0,aborted:Boolean(signal?.aborted),sandbox:{mode:'host-approved'}},signal);
  return {content:[{type:'text',text:JSON.stringify(receipt)}],details:{}};});
 }
 return toolcall(f.name,args,signal);
}});}
const hc=c.hostConfig||{},configMarker=resolve(agentDir,'.host-config.json');
let previous={};try{previous=JSON.parse(readFileSync(configMarker,'utf8'))}catch{}
for(const name of ['settings','mcp','models'])if(hc[name]&&JSON.stringify(hc[name])!==JSON.stringify(previous[name])){
 const dest=resolve(agentDir,name+'.json');if(existsSync(dest)&&lstatSync(dest).isSymbolicLink())throw Error('Linked Pi configuration is not allowed');
 const tmp=dest+'.'+process.pid+'.tmp';writeFileSync(tmp,JSON.stringify(hc[name]),{mode:0o600});renameSync(tmp,dest);
}
writeFileSync(configMarker,JSON.stringify(hc),{mode:0o600});
const runtime=await ModelRuntime.create({authPath:resolve(agentDir,'auth.json'),modelsPath:resolve(agentDir,'models.json'),modelsStorePath:resolve(agentDir,'models-cache.json'),refreshOnCreate:false,allowModelNetwork:false});
// 模型都是 Pi 自己的（auth.json / models.json）；企业下发的模型按这一轮临时注册（宿主 llm::pi_target）
for(const [id,p] of Object.entries(c.providers||{}))runtime.registerProvider(id,p);
const settings=SettingsManager.create(c.cwd,agentDir,{projectTrusted:!!c.projectSession});
if(!existsSync(resolve(agentDir,'settings.json')))settings.applyOverrides({compaction:{enabled:true,reserveTokens:7000,keepRecentTokens:c.contextWindow>100000?20000:2500},retry:{enabled:true,maxRetries:2,baseDelayMs:1000}});
const packages=c.packages||{},extensionErrors=[],dialogs=new Map(),secrets=new Set([c.modelToken,c.toolToken].filter(Boolean));
const redact=s=>{s=String(s);for(const key of secrets)if(key)s=s.replaceAll(key,'[redacted]');return s;};
let extNames=new Set(),uid=0,editorText='',running=null,closing=false,session,sessionRuntime,turnLast=null,said=[],goesOn=false;
// 只记一笔、不带回新内容的工具
const NOTES=new Set(['update_plan','ask_user','nuttle__remember']);
// 这一轮的答复 = 最后一次查到东西、做完事之后说的全部话：写完正文再勾清单、记一笔，后面补的那句收尾不顶掉正文。出错会重来的那条不算
function heard(m){turnLast=m;if(['error','aborted'].includes(m.stopReason))return;const parts=m.content||[],text=parts.filter(p=>p.type==='text').map(p=>p.text).join('');if(text.trim())said.push(text);goesOn=parts.every(p=>p.type!=='toolCall'||NOTES.has(p.name));}
const uiEvent=(method,fields={})=>{const id=process.pid+'-'+(++uid);emit({type:'extension_ui_request',id,method,...fields});return id;};
function dialog(method,fields={},opts={}){
 if(closing)return Promise.resolve(method==='confirm'?false:undefined);
 if(dialogs.size>=64)throw Error('Too many pending Pi interactions');
 const id=process.pid+'-'+(++uid);return new Promise(resolve=>{
  let timer;const finish=value=>{if(!dialogs.delete(id))return;clearTimeout(timer);opts.signal?.removeEventListener('abort',cancel);emit({type:'extension_ui_closed',id});resolve(value);};
  const cancel=()=>finish(method==='confirm'?false:undefined);dialogs.set(id,{method,finish,fields});
  if(opts.timeout>0)timer=setTimeout(cancel,Math.min(opts.timeout,2147483647));opts.signal?.addEventListener('abort',cancel,{once:true});
  if(opts.signal?.aborted)return cancel();emit({type:'extension_ui_request',id,method,...fields});
 });
}
const ui={select:(title,options,opts)=>dialog('select',{title,options},opts),confirm:(title,message,opts)=>dialog('confirm',{title,message},opts),input:(title,placeholder,opts)=>dialog('input',{title,placeholder},opts),editor:(title,prefill)=>dialog('editor',{title,prefill}),
 notify:(message,notifyType='info')=>uiEvent('notify',{message,notifyType}),setStatus:(statusKey,statusText)=>uiEvent('setStatus',{statusKey,statusText}),
 setWidget:(widgetKey,widgetLines,options)=>{if(widgetLines===undefined||Array.isArray(widgetLines))uiEvent('setWidget',{widgetKey,widgetLines,widgetPlacement:options?.placement})},setTitle:title=>uiEvent('setTitle',{title}),
 setEditorText:text=>{editorText=text;uiEvent('set_editor_text',{text})},pasteToEditor:text=>ui.setEditorText(editorText+text),getEditorText:()=>editorText,
 custom:async()=>undefined,onTerminalInput:()=>()=>{},setWorkingMessage:()=>{},setWorkingVisible:()=>{},setWorkingIndicator:()=>{},setHiddenThinkingLabel:()=>{},setFooter:()=>{},setHeader:()=>{},addAutocompleteProvider:()=>{},setEditorComponent:()=>{},getEditorComponent:()=>undefined,setToolsExpanded:()=>{},getToolsExpanded:()=>false,getAllThemes:()=>[],getTheme:()=>undefined,setTheme:()=>({success:false,error:'Terminal themes require Pi TUI'})};
// tool_search 只在已注册的工具里检索并加载，不碰文件、不联网，不该停下来等人批准（被拦后 Bot 一直「正在囤…」）
const NO_APPROVAL=new Set(['tool_search']);
const hostGuard=pi=>{pi.on('tool_call',async event=>{if(NO_APPROVAL.has(event.toolName)||custom.some(t=>t.name===event.toolName))return;const answer=await rpc('/approval',{toolName:event.toolName,callId:event.toolCallId,arguments:event.input,reason:'Run a tool from a trusted Pi package or configured MCP server with your current user permissions.'});if(answer.outcome!=='allowed-once')return {block:true,reason:'User denied this exact tool operation'};});};
const within=(root,p)=>{const rel=relative(root,p);return rel!=='..'&&!rel.startsWith('..\\')&&!rel.startsWith('../')&&!isAbsolute(rel);};
const chosen=k=>{const available=packages[k]||[],selection=hc.resources?.[k];if(!selection)return available;if(!Array.isArray(selection))throw Error('Invalid '+k+' selection');return available.filter(p=>selection.includes(p)||(packages.resource_choices||[]).some(c=>c.kind===k&&c.path===p&&selection.includes(c.key)));};
let loader;
async function factory({sessionManager,sessionStartEvent}){
 loader=new DefaultResourceLoader({cwd:c.cwd,agentDir,settingsManager:settings,noExtensions:true,noSkills:true,noPromptTemplates:true,noThemes:true,noContextFiles:!(c.projectSession||c.main),
  agentsFilesOverride:({agentsFiles})=>({agentsFiles:agentsFiles.filter(f=>{try{return within(boundary,real(f.path))||within(real(agentDir),real(f.path))}catch{return false}})}),
  additionalExtensionPaths:chosen('extensions'),additionalSkillPaths:chosen('skills'),additionalPromptTemplatePaths:chosen('prompts'),additionalThemePaths:chosen('themes'),
  extensionFactories:[hostGuard,createCodemodeExtension({mode:'on'}),createToolSearchExtension(),createMcpExtension({openUrl:url=>uiEvent('auth_link',{url})})],systemPrompt:c.system});
 await loader.reload();const errors=[...loader.getExtensions().errors.map(e=>({path:e.path,error:String(e.error)})),...loader.getSkills().diagnostics.filter(d=>d.type==='error')];
 writeFileSync(resolve(c.runDir,'package-diagnostics.json'),JSON.stringify({packages:packages.packages||[],errors}));if(errors.length)throw Error('Pi package could not load: '+JSON.stringify(errors).slice(0,1000));
 const tools=loader.getExtensions().extensions.flatMap(e=>[...e.tools.keys()]);const names=new Set(custom.map(t=>t.name));for(const name of tools){if(names.has(name))throw Error('Pi package tool name conflict: '+name);names.add(name)}
 const selected=hc.nativeModel;const model=selected?runtime.getModel(selected.provider,selected.id):undefined;
 const result=await createAgentSession({cwd:c.cwd,agentDir,modelRuntime:runtime,model,thinkingLevel:selected?.thinkingLevel??c.thinking?.level,resourceLoader:loader,settingsManager:settings,sessionManager,sessionStartEvent,noTools:'builtin',customTools:custom});
 extNames=new Set(tools);
 // c.thinking: the configured model's entry in Pi's own catalog plus the level the user picked; Pi builds the wire parameters, the host forwards them
 if(c.thinking&&!selected)try{result.session.setThinkingLevel(c.thinking.level)}catch{}
 // 主 Bot 每条消息都带全部工具定义太重：起始只放核心几个、读写 / 命令、检索和看原文，其余（任务文件 / codemode / tool_search……）用 load_tools 按名字加载
 const core=['read','write','edit','grep','find','ls','bash','powershell','nuttle__search','nuttle__get_thread','load_tools','update_plan','ask_user','nuttle__read_guide','nuttle__dispatch','nuttle__task_status','nuttle__recall_memory','nuttle__remember'];
 result.session.setActiveToolsByName(c.main?[...custom.map(t=>t.name).filter(n=>core.includes(n)),...tools.filter(n=>!['codemode','tool_search'].includes(n))]:[...custom.map(t=>t.name).filter(n=>['read','write','edit','grep','find','ls','bash','powershell','load_tools','update_plan','ask_user','list_task_files','read_task_file','create_artifact','publish_artifact','run_skill_script','nuttle__dispatch','nuttle__task_status','nuttle__recall_memory','nuttle__remember'].includes(n)),...tools]);
 return {...result,services:{cwd:c.cwd,agentDir,modelRuntime:runtime,settingsManager:settings,resourceLoader:loader,diagnostics:[]},diagnostics:[]};
}
const sessionDir=resolve(c.sessionDir||resolve(c.runDir,'sessions'));mkdirSync(sessionDir,{recursive:true});
const sessionPath=p=>{const canonical=real(p);if(dirname(canonical)!==real(sessionDir)||!canonical.endsWith('.jsonl'))throw Error('Session path is outside this conversation');return canonical;};
const activeFile=resolve(sessionDir,'active.json');
const initial=await factory({sessionManager:c.sessionFile?SessionManager.open(sessionPath(c.sessionFile),sessionDir):SessionManager.create(c.cwd,sessionDir)});
sessionRuntime=new AgentSessionRuntime(initial.session,initial.services,factory);
async function bind(current){
 session=current;for(const [k,v]of Object.entries(hc.flags||{})){if(typeof v!=='boolean'&&typeof v!=='string')throw Error('Invalid extension flag');session.extensionRunner.setFlagValue(k,v)}
 session.subscribe(e=>{
  if(e.type==='message_end'&&e.message?.role==='assistant')heard(e.message);
  if(e.type==='message_start'&&e.message?.role==='assistant'){if(!goesOn)said=[];emit({type:'assistant_start',...(said.length?{text:said.join('\n\n')+'\n\n'}:{})});}
  if(e.type==='message_end'&&e.message?.role==='assistant'&&e.message.usage)emit({type:'usage',provider:e.message.provider,model:e.message.model,usage:e.message.usage});
  if(e.type==='message_update'&&e.assistantMessageEvent?.type==='text_delta')emit({type:'text_delta',text:e.assistantMessageEvent.delta});
  if(c.projectSession&&e.type==='message_end'&&e.message?.role==='assistant'){const text=(e.message.content||[]).filter(b=>b.type==='text').map(b=>b.text).join('');if(text)emit({type:'text',text})}
  if(e.type==='tool_execution_start'){guardStart(e);emit({type:'tool_start',name:e.toolName,args:redact(brief(e.args)).slice(0,120)});}
  if(e.type==='tool_execution_end'){emit({type:'tool',name:e.toolName,ok:!e.isError,args:redact(brief(guard?.args.get(e.toolCallId))).slice(0,120),sum:redact(JSON.stringify(e.result?.content||[])).slice(0,2000)});guardEnd(e);}
  if(['agent_start','agent_end','agent_settled','queue_update','compaction_start','compaction_end','auto_retry_start','auto_retry_end','session_info_changed','thinking_level_changed'].includes(e.type))emit({type:'sdk_event',event:e.type,...(e.type==='queue_update'?{steering:e.steering,followUp:e.followUp}:{})});
 });
 await session.bindExtensions({mode:'rpc',uiContext:ui,shutdownHandler:async()=>{closing=true;await session.abort()},abortHandler:()=>void session.abort(),
  commandContextActions:{waitForIdle:()=>session.waitForIdle(),newSession:o=>sessionRuntime.newSession(o),fork:(id,o)=>sessionRuntime.fork(id,o),navigateTree:(id,o)=>session.navigateTree(id,o),switchSession:(p,o)=>sessionRuntime.switchSession(sessionPath(p),{...o,cwdOverride:c.cwd}),reload:()=>session.reload()},
  onError:e=>{extensionErrors.push({path:e.extensionPath,error:redact(e.error||e.message)});writeFileSync(resolve(c.runDir,'package-diagnostics.json'),JSON.stringify({errors:extensionErrors}))}});
 if(hc.nativeModel){const model=runtime.getModel(hc.nativeModel.provider,hc.nativeModel.id);if(!model)throw Error('Selected native Pi model is not available');await session.setModel(model);if(hc.nativeModel.thinkingLevel&&session.getAvailableThinkingLevels().includes(hc.nativeModel.thinkingLevel))session.setThinkingLevel(hc.nativeModel.thinkingLevel);}
 // 接着旧会话时，把此前各轮加载过的工具照样启用，不让模型每轮重新 load_tools
 if(c.main&&c.sessionFile&&!activeRestored){activeRestored=true;try{const names=JSON.parse(readFileSync(activeFile,'utf8')).filter(n=>custom.some(t=>t.name===n)||extNames.has(n));session.setActiveToolsByName([...new Set([...session.getActiveToolNames(),...names])]);}catch{}}
 emit({type:'ready',sessionFile:session.sessionFile});
}
// 护栏：不按次数截断，
// 原地打转或外部服务不通时停下这一轮，把停的原因和做过的步骤作为回复交给用户；回「继续」时这条回复在历史里，模型据此接着做
let guard=null,activeRestored=false,activeCompacted=false;
const brief=v=>{if(v==null)return '';if(typeof v==='string')return v;const o=typeof v==='object'?Object.values(v).find(x=>typeof x==='string'&&x.trim()):null;return o||JSON.stringify(v)};
const shortName=n=>String(n||'').replace(/^nuttle__/,'');
const resultText=r=>(r?.content||[]).filter(b=>b.type==='text').map(b=>b.text).join(' ');
function guardStop(reason){if(!guard||guard.stop)return;guard.stop=reason;void session.abort();}
function guardStart(e){if(!guard)return;
 // 待办清单不靠系统提示词要求（不占每轮的提示词）：这一轮调到第三个工具还没列清单，就插一句提醒，只提醒一次；清单和下一步的工具一起发，不多占一次来回
 if(c.main||c.projectSession){if(e.toolName==='update_plan')guard.planned=true;else if(!['load_tools','tool_search'].includes(e.toolName)&&++guard.calls===3&&!guard.planned)void session.steer(guard.zh?'（系统提醒，不是用户说的）这件事要做多步：下一次回复里就把 update_plan（全部步骤和状态，做完的标 done）和下一步的工具一起调用；以后每做完一步，也和再下一步的工具一起更新，不要单独为它占一次回复。':'(System reminder, not from the user) This takes several steps: in your next reply, call update_plan (all steps with their status, finished ones done) together with the tool for the next step. After each step, update it together with the tool for the following step, never in a reply of its own.').catch(()=>{});}guard.args.set(e.toolCallId,e.args);
}
function guardEnd(e){if(!guard)return;const text=resultText(e.result),args=guard.args.get(e.toolCallId),ok=!e.isError,err=ok?'':redact(text).replace(/\s+/g,' ').slice(0,160);
 guard.steps.push({name:e.toolName,args:redact(brief(args)).slice(0,240),ok,err});
 if(e.toolName==='load_tools'||e.toolName==='tool_search'){const none=/"loaded":\[\]|No matching tools|Provide query or valid tool names/.test(text);guard.miss=none?guard.miss+1:0;if(guard.miss>=4)return guardStop(guard.zh?`连续 ${guard.miss} 次没找到需要的工具`:`Could not find the needed tool ${guard.miss} times in a row`);}else if(ok)guard.miss=0;
 // Stop only on real no-progress . The old rules stopped legitimate work: the same command rerun after a fix,
 // three script errors while debugging, and FileNotFoundError read as a network failure.
 // a) the same call returning the exact same result 4 times in a row
 const sig=e.toolName+'\0'+JSON.stringify(args??null)+'\0'+text;guard.rep=sig===guard.last?guard.rep+1:1;guard.last=sig;
 if(guard.rep>=4)return guardStop(guard.zh?`同一操作连续 ${guard.rep} 次得到一模一样的结果（${shortName(e.toolName)}），没有进展`:`The same step returned the identical result ${guard.rep} times in a row (${shortName(e.toolName)})`);
 if(ok){guard.fail=0;guard.errRep=0;guard.lastErr='';return;}
 // b) the same error 3 times in a row, or 8 failures in a row of any kind
 guard.fail++;guard.errRep=err===guard.lastErr?guard.errRep+1:1;guard.lastErr=err;
 if(guard.errRep>=3)return guardStop(guard.zh?`连续 ${guard.errRep} 次同一个错误（${shortName(e.toolName)}）：${err}`:`The same error ${guard.errRep} times in a row (${shortName(e.toolName)}): ${err}`);
 if(guard.fail>=8)guardStop(guard.zh?`连续 ${guard.fail} 次失败，最后一次是 ${shortName(e.toolName)}：${err}`:`${guard.fail} failures in a row, last ${shortName(e.toolName)}: ${err}`);}
// 这一轮做成了的步骤（工具名 + 命令），交给宿主存下，下一轮带进上下文
function guardDid(){return (guard?.steps||[]).filter(s=>s.ok&&!['load_tools','tool_search','ask_user','nuttle__read_guide','update_plan'].includes(s.name)).slice(-10).map(s=>shortName(s.name)+(s.args?' · '+s.args:'')).join('\n');}
function guardReport(){const g=guard,steps=g.steps.filter(s=>!s.ok||!['load_tools','tool_search'].includes(s.name)).slice(-12);
 const list=steps.map(s=>`- ${s.ok?'✓':'✗'} ${shortName(s.name)}${s.args?' · '+s.args.slice(0,80):''}${s.ok?'':(g.zh?'：':': ')+s.err}`).join('\n');
 return g.zh?`已停下：${g.stop}\n\n${list?'做过的步骤：\n'+list+'\n\n':''}问题解决后回复「继续」，我接着做。`:`Stopped: ${g.stop}\n\n${list?'Steps so far:\n'+list+'\n\n':''}Reply "continue" once it is fixed and I will pick up from here.`;}
sessionRuntime.setRebindSession(bind);await bind(initial.session);
async function control(action,a={},request={}){
 switch(action){
  case 'ui_response':{const d=dialogs.get(request.request_id);if(!d)throw Error('Pi interaction expired');let answer=a.cancelled?(d.method==='confirm'?false:undefined):d.method==='confirm'?a.confirmed:a.value;if(d.method==='select'&&answer!==undefined&&!d.fields.options.includes(answer))throw Error('Invalid selection');d.finish(answer);return {accepted:true}}
  case 'state':return {streaming:session.isStreaming,compacting:session.isCompacting,sessionFile:session.sessionFile,model:session.model&&{provider:session.model.provider,id:session.model.id},thinking:session.thinkingLevel,steering:session.getSteeringMessages(),followUp:session.getFollowUpMessages(),context:session.getContextUsage(),stats:session.getSessionStats()};
  case 'catalog':return {providers:runtime.getProviders().filter(p=>p.id!=='nuttle').map(p=>({id:p.id,name:p.name,auth:runtime.getProviderAuthStatus(p.id),apiKey:!!p.auth.apiKey?.login,oauth:!!p.auth.oauth?.login})),models:runtime.getModels().filter(m=>m.provider!=='nuttle').map(m=>({provider:m.provider,id:m.id,name:m.name,reasoning:m.reasoning,configured:runtime.hasConfiguredAuth(m.provider)})),credentials:await runtime.listCredentials(),currentModel:{provider:session.model.provider,id:session.model.id},thinkingLevels:session.getAvailableThinkingLevels(),thinkingLevel:session.thinkingLevel};
  case 'refresh_models':{const r=await runtime.refresh({allowNetwork:true,force:true,providers:a.providers});return {...await control('catalog'),warnings:[...r.errors].map(([provider,error])=>({provider,error:redact(error)}))};}
  case 'complete':{session.setActiveToolsByName([]);await session.prompt(String(a.text||''));return {text:session.getLastAssistantText(),stats:session.getSessionStats()};}
  case 'commands':return {commands:session.extensionRunner.getRegisteredCommands().map(v=>({name:v.name,description:v.description})),skills:loader.getSkills().skills.map(v=>({name:v.name,description:v.description,filePath:v.filePath})),prompts:session.promptTemplates.map(v=>({name:v.name,description:v.description})),flags:[...session.extensionRunner.getFlags()].map(([name,v])=>({name,...v,value:session.extensionRunner.getFlagValues().get(name)}))};
  case 'tools':return {tools:session.getAllTools(),active:session.getActiveToolNames()};
  case 'stats':return {stats:session.getSessionStats(),context:session.getContextUsage()};
  case 'tree':return {tree:session.sessionManager.getTree(),leaf:session.sessionManager.getLeafId(),sessions:(await SessionManager.list(c.cwd,sessionDir)).map(s=>({id:s.id,name:s.name,path:s.path,modified:s.modified}))};
  case 'steer':await session.steer(String(a.text||''));return {queued:true};
  case 'follow_up':await session.followUp(String(a.text||''));return {queued:true};
  case 'clear_queue':return session.clearQueue();
  case 'abort':await session.abort();return {aborted:true};
  case 'abort_compaction':session.abortCompaction();session.abortBranchSummary();return {aborted:true};
  case 'abort_retry':session.abortRetry();return {aborted:true};
  case 'compact':return session.compact(a.instructions);
  case 'reload':if(!session.isIdle)throw Error('Wait for the current turn before reloading');await session.reload();return {reloaded:true};
  case 'set_tools':if(!Array.isArray(a.names)||a.names.some(n=>!session.getAllTools().some(t=>t.name===n)))throw Error('Unknown tool');session.setActiveToolsByName(a.names);return {active:session.getActiveToolNames()};
  case 'set_thinking':if(!session.getAvailableThinkingLevels().includes(a.level))throw Error('Thinking level unavailable');session.setThinkingLevel(a.level);return {thinking:session.thinkingLevel};
  case 'set_model':{if(!session.isIdle)throw Error('Wait for the current turn before changing model');const model=runtime.getModel(a.provider,a.id);if(!model)throw Error('Unknown model');await session.setModel(model);return {provider:model.provider,id:model.id}}
  case 'settings':if(a.compaction!==undefined)session.setAutoCompactionEnabled(!!a.compaction);if(a.retry!==undefined)session.setAutoRetryEnabled(!!a.retry);if(a.steeringMode)session.setSteeringMode(a.steeringMode);if(a.followUpMode)session.setFollowUpMode(a.followUpMode);return {global:settings.getGlobalSettings(),project:settings.getProjectSettings()};
  case 'set_flag':if(!session.extensionRunner.getFlags().has(a.name))throw Error('Unknown flag');session.extensionRunner.setFlagValue(a.name,a.value);return {changed:true};
  case 'export':{const dir=resolve(c.runDir,'exports');mkdirSync(dir,{recursive:true});const format=a.format==='html'?'html':'jsonl',dest=resolve(dir,'session.'+format);const p=format==='html'?await session.exportToHtml(dest):session.exportToJsonl(dest);return {path:p,format}}
  case 'new_session':return sessionRuntime.newSession();
  case 'fork':return sessionRuntime.fork(a.entry_id,{position:a.position||'at'});
  case 'navigate':return session.navigateTree(a.entry_id,{summarize:!!a.summarize,label:a.label});
  case 'switch_session':return sessionRuntime.switchSession(sessionPath(a.path),{cwdOverride:c.cwd});
  case 'login':{if(!a.provider||!['api_key','oauth'].includes(a.type))throw Error('Provider and authentication type required');const abort=new AbortController();authAbort=abort;
   try{await runtime.login(a.provider,a.type,{signal:abort.signal,prompt:async p=>{const value=await dialog(p.type==='select'?'select':'input',{title:p.message,options:p.options?.map(o=>o.id),labels:p.options?.map(o=>o.label),secret:p.type==='secret'}, {signal:p.signal});if(value===undefined)throw Error('Authentication cancelled');if(p.type==='secret'||p.type==='manual_code')secrets.add(value);return value;},notify:e=>uiEvent('auth_event',{event:e})});return {provider:a.provider,authenticated:true};}finally{authAbort=null}}
  case 'cancel_login':authAbort?.abort();return {cancelled:true};
  case 'logout':await runtime.logout(a.provider);return {provider:a.provider,authenticated:false};
  default:throw Error('Unknown Pi control: '+action);
 }
}
let authAbort=null;
// Bot 主对话的进程空闲时留着接下一轮（宿主 protocol.rs）：每轮的网关地址、令牌、运行目录、系统提示随这一轮换掉，其余配置相同才会复用
async function nextTurn(t){
 for(const k of ['url','modelToken','toolToken','runDir'])if(typeof t[k]==='string')c[k]=t[k];
 for(const k of [t.modelToken,t.toolToken])if(k)secrets.add(k);
 for(const [id,p] of Object.entries(t.providers||{}))runtime.registerProvider(id,p);
 // 重新注册后会话手里还是旧的模型对象（旧地址）：换成新注册的那份
 {const m=session.model;if(m&&t.providers?.[m.provider]){const n=runtime.getModel(m.provider,m.id);if(n)await session.setModel(n);}}
 // AGENTS.md 是 Bot 自己的笔记，上一轮可能刚改过：照新起进程时那样重读
 if(!loader.noContextFiles)loader.agentsFiles=loader.agentsFilesOverride({agentsFiles:loadProjectContextFiles({cwd:c.cwd,agentDir})}).agentsFiles;
 if(typeof t.system==='string'){loader.systemPromptSource=t.system;loader.systemPrompt=t.system;}
 session.setActiveToolsByName(session.getActiveToolNames());
 c.compactFirst=!!t.compactFirst;activeCompacted=false;
}
const rl=createInterface({input:process.stdin});
rl.on('line',async line=>{let v;try{v=JSON.parse(line);
 if(v.op==='control'){const data=await control(v.action,v.arguments||{},v);emit({type:'control_result',id:v.id,ok:true,data});}
 else if(v.op==='prompt'){
  if(running)throw Error('A turn is already active');if(v.turn)await nextTurn(v.turn);let text=v.text,images=c.projectSession?(c.images||[]):[];if(c.main){const context=JSON.parse(text);text=context.prompt;images=context.images||[];const direct=context.latest_user_text?.trim(),name=direct?.split(/\s/,1)[0]?.slice(1);if(direct?.startsWith('/')&&(session.extensionRunner.getRegisteredCommands().some(c=>c.name===name)||session.promptTemplates.some(p=>p.name===name)||name?.startsWith('skill:')))text=direct;}
  turnLast=null;said=[];goesOn=false;guard={steps:[],fail:0,miss:0,calls:0,planned:false,rep:0,last:'',errRep:0,lastErr:'',args:new Map(),stop:null,zh:/[一-鿿]/.test(text)};if(c.compactFirst&&!activeCompacted){activeCompacted=true;try{await session.compact()}catch{}}running=session.prompt(text,{images});try{await running;}finally{running=null}
  if(c.main)try{writeFileSync(activeFile,JSON.stringify(session.getActiveToolNames().slice(-40)))}catch{}
  const did=guardDid();if(guard.stop){const report=guardReport();guard=null;emit({type:'done',text:report,steps:did,stopped:true});return;}guard=null;
  if(extensionErrors.length)throw Error('Pi package error: '+JSON.stringify(extensionErrors).slice(0,1000));if(turnLast?.stopReason==='error')throw Error(turnLast.errorMessage||'Provider failed');if(turnLast?.stopReason==='aborted')throw Error('Execution cancelled');const answer=said.join('\n\n');emit({type:'done',text:answer||(text.trim().startsWith('/')?'命令已完成。':''),steps:did});
 }else if(v.op==='cancel'){authAbort?.abort();for(const d of [...dialogs.values()])d.finish(d.method==='confirm'?false:undefined);await session.abort();emit({type:'cancelled'});}
 else if(v.op==='close'){closing=true;authAbort?.abort();for(const d of [...dialogs.values()])d.finish(d.method==='confirm'?false:undefined);await session.abort();if(running)await running.catch(()=>{});await sessionRuntime.dispose();rl.close();}
}catch(e){if(v?.op==='control')emit({type:'control_result',id:v.id,ok:false,error:redact(e)});else emit({type:'error',message:redact(e)});if(closing)rl.close();}});
rl.on('close',()=>{if(!closing){closing=true;authAbort?.abort();for(const d of [...dialogs.values()])d.finish(d.method==='confirm'?false:undefined);void session.abort().finally(()=>sessionRuntime.dispose());}});
