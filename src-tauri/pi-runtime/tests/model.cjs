// Model-only operations (adapter c.modelOp): catalog, keys, custom providers and one completion through a synthetic OpenAI-compatible server.
// Run from desktop/: node src-tauri/pi-runtime/tests/model.cjs
const fs=require('fs'),path=require('path'),http=require('http'),assert=require('assert'),os=require('os'),{spawnSync,spawn}=require('child_process'),{pathToFileURL}=require('url');
const root=fs.mkdtempSync(path.join(os.tmpdir(),'nuttle-pi-model-'));
const sdk=path.resolve(process.env.NUTTLE_PI_TEST_SDK||'data/pi/runtime/1.12.0/node_modules/@earendil-works/pi-coding-agent/dist/index.js');
const adapter=path.join(root,'adapter.mjs');fs.writeFileSync(adapter,fs.readFileSync('src-tauri/pi-runtime/adapter.mjs','utf8').replace("'@earendil-works/pi-coding-agent'",JSON.stringify(pathToFileURL(sdk).href)));
const agentDir=path.join(root,'agent');let n=0;
const op=(modelOp,args,extra={})=>new Promise(done=>{const dir=path.join(root,'run'+(++n));fs.mkdirSync(dir,{recursive:true});const f=path.join(dir,'config.json');fs.writeFileSync(f,JSON.stringify({modelOp,args,agentDir,runDir:dir,...extra}));
 const child=spawn(process.execPath,[adapter,f],{windowsHide:true,env:{...process.env,PI_CODING_AGENT_DIR:agentDir,HOME:root,USERPROFILE:root}});let out='',err='';child.stdout.on('data',b=>out+=b);child.stderr.on('data',b=>err+=b);
 child.on('close',()=>{const line=out.trim().split('\n').pop()||'{}';done({...JSON.parse(line),stderr:err});});});
(async()=>{let server;const bodies=[];try{
 server=http.createServer(async(req,res)=>{let b='';for await(const x of req)b+=x;bodies.push({url:req.url,auth:req.headers.authorization,body:JSON.parse(b||'{}')});res.setHeader('content-type','text/event-stream');
  res.end('data: '+JSON.stringify({id:'x',object:'chat.completion.chunk',model:'m',choices:[{index:0,delta:{role:'assistant',content:'FIXTURE-ANSWER'},finish_reason:null}]})+'\n\ndata: '+JSON.stringify({id:'x',object:'chat.completion.chunk',model:'m',choices:[{index:0,delta:{},finish_reason:'stop'}],usage:{prompt_tokens:11,completion_tokens:3,total_tokens:14}})+'\n\ndata: [DONE]\n\n');});
 await new Promise(r=>server.listen(0,'127.0.0.1',r));const url='http://127.0.0.1:'+server.address().port+'/v1';
 let r=await op('custom_save',{id:'fixture-cn',name:'Fixture',baseUrl:url,apiKey:'fixture-key',models:['fixture-model']});assert.equal(r.type,'result',r.message||r.stderr);
 r=await op('catalog',{});assert.equal(r.type,'result',r.message||r.stderr);
 assert(r.data.models.some(m=>m.provider==='fixture-cn'&&m.id==='fixture-model'),'custom provider model is listed as configured');
 assert(r.data.providers.some(p=>p.id==='deepseek'&&p.apiKey)&&r.data.providers.some(p=>p.id==='google-ai-ultra'&&p.oauth),'built-in key and sign-in providers are listed');
 r=await op('complete',{provider:'fixture-cn',id:'fixture-model',system:'SYS-FIXTURE',user:'USER-FIXTURE'});assert.equal(r.type,'result',r.message||r.stderr);
 assert.equal(r.data.text,'FIXTURE-ANSWER');assert.equal(r.data.usage.input,11);assert.equal(bodies.at(-1).auth,'Bearer fixture-key');
 assert(JSON.stringify(bodies.at(-1).body.messages).includes('SYS-FIXTURE')&&JSON.stringify(bodies.at(-1).body.messages).includes('USER-FIXTURE'),'system and user reach the model');
 r=await op('complete',{provider:'ent',id:'ent-model',user:'E'},{providers:{ent:{api:'openai-completions',baseUrl:url,apiKey:'member-token',models:[{id:'ent-model',name:'ent-model',input:['text'],cost:{input:0,output:0,cacheRead:0,cacheWrite:0},contextWindow:128000,maxTokens:8192}]}}});
 assert.equal(r.type,'result',r.message||r.stderr);assert.equal(bodies.at(-1).auth,'Bearer member-token');
 r=await op('set_key',{provider:'deepseek',key:'sk-fixture'});assert.equal(r.type,'result',r.message||r.stderr);
 r=await op('catalog',{});assert(r.data.credentials.some(c=>c.providerId==='deepseek'&&c.type==='api_key')&&r.data.models.some(m=>m.provider==='deepseek'),'stored key configures built-in provider');
 r=await op('logout',{provider:'deepseek'});r=await op('catalog',{});assert(!r.data.models.some(m=>m.provider==='deepseek'),'logout removes the key');
 r=await op('custom_del',{id:'fixture-cn'});r=await op('catalog',{});assert(!r.data.models.some(m=>m.provider==='fixture-cn'),'custom provider removed');
 r=await op('complete',{provider:'nope',id:'x',user:'x'});assert.equal(r.type,'error');
 // 账号登录走轻量路径：几秒内交出登录网址（不起会话）；取消后进程报错退出。只走到打开登录页，不联网登录
 {const dir=path.join(root,'login');fs.mkdirSync(dir,{recursive:true});const f=path.join(dir,'config.json');fs.writeFileSync(f,JSON.stringify({modelOp:'login',args:{provider:'google-ai-ultra'},agentDir,runDir:dir}));
  const child=spawn(process.execPath,[adapter,f],{windowsHide:true,env:{...process.env,PI_CODING_AGENT_DIR:agentDir}});const t=Date.now();let buf='',lines=[];
  const got=await new Promise(done=>{child.stdout.on('data',d=>{buf+=d;let i;while((i=buf.indexOf('\n'))>=0){const v=JSON.parse(buf.slice(0,i));buf=buf.slice(i+1);lines.push(v);if(v.type==='auth'&&v.event.url){child.stdin.write(JSON.stringify({cancel:true})+'\n');}}});child.on('exit',()=>done(lines));setTimeout(()=>child.kill(),30000);});
  assert(got.some(v=>v.type==='auth'&&/^https:\/\/accounts\.google\.com\//.test(v.event.url)),'login URL streamed: '+JSON.stringify(got).slice(0,300));
  assert(Date.now()-t<15000,'login URL within 15s, took '+(Date.now()-t)+'ms');assert.equal(got.at(-1).type,'error','cancel ends the login');}
 console.log('model ops: all checks passed');
}finally{server?.close();fs.rmSync(root,{recursive:true,force:true});}})().catch(e=>{console.error(e);process.exit(1);});
