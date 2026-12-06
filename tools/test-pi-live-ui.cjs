const fs=require('fs'),path=require('path'),assert=require('assert');
const pp=require('E:/nuttle-video/tools/node_modules/puppeteer-core');
const repo=path.resolve(__dirname,'..'),out=path.resolve(repo,fs.readFileSync(path.join(repo,'docs/evidence/.latest-pi-implementation'),'utf8').trim());
(async()=>{let browser;const checks=[],errors=[];const ok=(name,value)=>{checks.push({name,passed:!!value});assert(value,name);};
try{
 const base='http://127.0.0.1:8787';const get=async p=>{const r=await fetch(base+p);assert(r.ok,p);return r.json();};
 const engine=await get('/api/bot/engine');ok('live single Pi runtime ready',engine.engine==='pi'&&engine.installed&&engine.installation.state==='ready');
 const memory=await get('/api/bot/memory');ok('real memory schema and identity',Array.isArray(memory.list)&&typeof memory.namespace==='string'&&Number.isInteger(memory.epoch));
 const post=async(p,v)=>{const r=await fetch(base+p,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(v)});if(!r.ok)throw Error(await r.text());return r.json();};
 const marker='memoryverification'+require('crypto').randomBytes(8).toString('hex');let testId;
 try{
  const saved=await post('/api/bot/memory',{namespace:memory.namespace,epoch:memory.epoch,source:'acceptance:'+marker,content:'长期记忆接口验收 '+marker,priority:50});testId=saved.id;
  let found=await get('/api/bot/memory?q='+encodeURIComponent(marker));ok('real memory save and recall',found.list.some(v=>v.id===testId));let row=found.list.find(v=>v.id===testId);
  await post('/api/bot/memory',{...row,namespace:memory.namespace,epoch:memory.epoch,content:'更新后的验收记忆 '+marker});
  const stale=await fetch(base+'/api/bot/memory',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({...row,namespace:memory.namespace,epoch:memory.epoch})});ok('real stale revision rejected',stale.status===409);
  found=await get('/api/bot/memory?q='+encodeURIComponent(marker));row=found.list.find(v=>v.id===testId);ok('real memory edit',row.content.startsWith('更新后')&&row.revision===2);
  await post('/api/bot/memory/delete',{id:testId,revision:row.revision,namespace:memory.namespace,epoch:memory.epoch});testId=null;
  ok('real memory delete removes retrieval',(await get('/api/bot/memory?q='+encodeURIComponent(marker))).total===0);
 }finally{
  if(testId){const found=await get('/api/bot/memory?q='+encodeURIComponent(marker));const row=found.list.find(v=>v.id===testId&&v.source==='acceptance:'+marker);if(row)await post('/api/bot/memory/delete',{id:testId,revision:row.revision,namespace:memory.namespace,epoch:memory.epoch});}
 }
 const bad=await fetch(base+'/api/bot/memory',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify({namespace:'wrong-acceptance-fixture',epoch:-1,content:'MUST_NOT_SAVE',source:'user:negative-test'})});ok('stale identity write rejected',bad.status===409);
 ok('Harness plugin API removed',(await fetch(base+'/api/bot/plugins')).status===404);
 ok('invalid execution id rejected',(await fetch(base+'/api/bot/runs?run_id=invalid')).status===400);
 browser=await pp.launch({headless:true,executablePath:'C:/Program Files/Google/Chrome/Application/chrome.exe',args:['--no-proxy-server']});const page=await browser.newPage();page.on('pageerror',e=>errors.push(e.message));await page.setViewport({width:1600,height:980});
 await page.goto(base,{waitUntil:'networkidle2'});await page.waitForFunction(()=>typeof bmOpen==='function'&&typeof tab==='function');await page.evaluate(()=>tab('bot'));await page.waitForSelector('#botPane .bc-mdl');
 ok('model entry visible with current model',await page.$eval('#botPane .bc-mdl',e=>e.textContent.trim().length>0));ok('Bot toolbar has no Harness entry',await page.$eval('#btR',e=>!e.textContent.includes('Harness')&&!e.textContent.includes('插件')));
 await page.screenshot({path:path.join(out,'live-bot-1600.png')});await page.evaluate(()=>bmOpen());await page.waitForFunction(()=>bm!==null&&!bmError);
 ok('memory drawer uses real backend',await page.evaluate(()=>bm.namespace.length>0&&$('drBotMemory').open));await page.screenshot({path:path.join(out,'live-memory-1600.png')});
 await page.setViewport({width:480,height:850});ok('real drawer narrow viewport fits',await page.$eval('#drBotMemory',e=>e.getBoundingClientRect().width<=480&&e.scrollWidth<=e.clientWidth+1));await page.screenshot({path:path.join(out,'live-memory-480.png')});
 await page.evaluate(()=>{drClose('drBotMemory');return bcEngine()});await page.waitForSelector('#drBotEngine[open]');await page.screenshot({path:path.join(out,'live-runtime-480.png')});
 ok('no live page JS errors',errors.length===0);
}catch(e){checks.push({name:'failure',passed:false,error:e.stack});process.exitCode=1;}
finally{if(browser)await browser.close();fs.writeFileSync(path.join(out,'live-ui-tests.json'),JSON.stringify({checks,errors},null,2));console.log(JSON.stringify({checks,errors}));}
})();
