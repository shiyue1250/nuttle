// 设置 · 模型（方案 7.1）：设置页一行摘要；抽屉里三步——选服务商 → 填 Key → 选模型（从这家的模型列表里选，取不到就手填）。
// 保存时顺手测一次连接：通了才关抽屉；没通，配置已存、抽屉留着把原因写出来
let llmErr='';
async function loadLlm() {
  useRow(); sgRow();
  const live=ndsModelSession();
  let model;
  try { model=await req('/api/llm'); } catch (e) { if(!live())return;llmErr=e.message;return put($('llmSum'), `<span class="sub">${errTiny(e.message, 'loadLlm()')}</span>`); }
  if(!live())return;
  const c=llmCfg=model;
  const available=await req('/api/llm/more').catch(()=>bcMore);
  if(!live()||llmCfg!==c)return;
  bcLlm=c;bcMore=available;bcModelRefreshPicker();
  // 企业身份下 Bot 用企业配的模型：这一行只显示，不给「管理」
  document.querySelectorAll('#rowLlm > button').forEach(b => b.hidden = !!c.managed);
  if (c.managed) return put($('llmSum'), `<span>${L(['企业配置', 'Set by company'])}</span><span class="sep">·</span><b class="mono" translate="no">${esc(c.managed)}</b>`);
  const d = bcMore?.items?.find(m => m.default);
  put($('llmSum'), d ? `<span translate="no">${esc(d.provider_name || d.provider)}</span><span class="sep">·</span><b class="mono" translate="no">${esc(d.model)}</b>` : `<span class="sub">${L(['未配置', 'Not set up'])}</span>`);
}
// 模型抽屉三个页签（三种接入，放「模型」这一行）：对话 = 原来的模型配置；生成视频 = 原「视频生成」；生成图片 = 新
let mdCur = 'chat';
function mdTab(t) {
  mdCur = t;
  document.querySelectorAll('#mdSeg button').forEach(b => b.classList.toggle('act', b.dataset.t === t));
  $('mdChat').hidden = t !== 'chat'; $('mdAsr').hidden = t !== 'asr'; $('mdImg').hidden = t !== 'img'; $('mdVid').hidden = t !== 'vid';
  clearTimeout(asrT);
  if(t!=='chat')ndsPiPause();
  else if($('drLlm').open)piLoad();
  if(t==='asr')asrLoad();
  for(const b of $('mdSeg').children)b.setAttribute('aria-pressed',String(b.dataset.t===t));
  $('mdSave').textContent = t === 'chat' ? L(['保存并测试', 'Save and test']) : L(['保存', 'Save']);
  llmEditVis();
}
// 对话页：模型与登录都在 Pi（/api/llm/pi）。piAdding = 展开「添加模型」；piForm = 正在填的那家（Key / 自定义地址）；piLogin = 正在浏览器里登录的那家
let piCat = null, piForm = null, piAdding = false, piLogin = null, piOpen = '';
function llmEditVis() {
  const chat = mdCur === 'chat';
  $('mdSave').hidden = chat && !piForm;
  $('llmEditX').hidden = !(chat && (piForm || piAdding));
  $('piAdd').hidden = !chat || !!piForm || piAdding || !piCat;
}
async function llmEditSet() {
  const form=piForm,live=ndsModelSession();
  if(form?.changed&&await ask({title:W('放弃模型设置的修改？','Discard the model changes?'),input:false,ok:W('放弃','Discard'),danger:true})===null)return;
  if(!live()||form!==piForm)return;
  piForm=null;piAdding=false;piRender();mdDirtySync();
}
// 语音转写（sherpa-onnx）：本机 = 选模型、第一次用时下载；在线服务 = 原来的地址 / Key / 模型
let asrL = null, asrT = 0;
const ASR_NOTE = { sensevoice: ['推荐', 'Recommended · marks applause, laughs'], qwen3: ['更准，较慢', 'More accurate, slower'], xasr: ['实时出字，带标点', 'Text as it listens, with punctuation'] };
async function asrLoad() {
  const live=ndsModelSession();
  const [speech,v]=await Promise.all([req('/api/asr/local').catch(() => null), req('/api/asr/vocab').catch(() => null)]);
  if(!live()||mdCur!=='asr'||!$('drLlm').open)return;
  asrL=speech||asrL;
  if (v && document.activeElement !== $('asrVocab') && !mdDiff('asr')) {   // 正在改的常用语不被重新读到的冲掉
    $('asrVocab').value = v.manual || ''; mdTake('asrVocab');
    $('asrVocabAuto').textContent = v.auto ? L([`另自动加入 ${v.auto} 个：${v.auto_sample.join('、')}${v.auto > v.auto_sample.length ? '…' : ''}`, `Plus ${v.auto} added automatically: ${v.auto_sample.join(', ')}${v.auto > v.auto_sample.length ? '…' : ''}`]) : '';
  }
  if (!asrL) return put($('asrLocal'), errBar(L(['无法读取转写模型', 'Couldn’t load speech models']), '', 'asrLoad()'));
  $('asrDefaultLabel').textContent = L(['普通语音 · 回放、录音、视频', 'General audio · replays, recordings and videos']);
  $('asrLiveLabel').textContent = L(['实时转写', 'Live transcription']);
  const realtime = asrL.models.find(m => m.id === 'xasr');
  put($('asrLiveModel'), `<option value="">${L(['跟随普通语音（默认）', 'Follow general audio (default)'])}</option>${realtime ? `<option value="xasr">${esc(realtime.name)}${realtime.ready ? '' : L(['（未下载）', ' (not downloaded)'])}</option>` : ''}`);
  $('asrLiveModel').value = asrL.live_model || '';
  $('asrLiveModel').setAttribute('aria-label', L(['实时转写模型', 'Live transcription model']));
  if (asrL.live_model && !realtime?.ready) {
    if (realtime?.downloading) $('asrLiveNote').textContent = L(['实时模型下载中，普通语音设置保持不变', 'The live model is downloading; general audio settings stay unchanged.']);
    else if (asrL.mode === 'online') put($('asrLiveNote'), `${esc(L(['实时模型尚未下载', 'The live model is not downloaded yet']))} <button class="mini" onclick="asrDl('xasr',this)">${L(['下载实时模型', 'Download live model'])}</button>`);
    else $('asrLiveNote').textContent = L(['所选实时模型尚未下载，需在上方下载。普通语音设置保持不变。', 'The live model is not downloaded yet. Download it above; general audio settings stay unchanged.']);
  } else $('asrLiveNote').textContent = L(['用于直播；未单独设置时跟随普通语音', 'Used for live streams; follows general audio unless set separately']);
  document.querySelectorAll('#asrSeg button').forEach(b => b.classList.toggle('act', b.dataset.m === asrL.mode));
  $('asrLocal').hidden = asrL.mode !== 'local'; $('asrOnline').hidden = asrL.mode === 'local';
  put($('asrLocal'), asrL.models.map(m => {
    const pct = m.total ? Math.min(99, Math.floor(m.done * 100 / m.total)) : 0, cur = asrL.model === m.id;
    const act = m.downloading ? `<span class="sub" style="font-variant-numeric:tabular-nums">${L([`下载中 ${pct}%`, `Downloading ${pct}%`])}</span>`
      : !m.ready ? `<button class="mini" onclick="asrDl('${m.id}',this)">${L(['下载', 'Download'])}</button>`
      : cur ? `<span class="chip m">${L(['使用中', 'In use'])}</span>`
      : `<button class="mini" onclick="asrUse('${m.id}')">${L(['使用', 'Use'])}</button>`;
    return `<div class="ml-row"><div class="ml-main"><b translate="no">${esc(m.name)}</b><span class="sub">${m.mb} MB · ${L(ASR_NOTE[m.id] || ['', ''])}${m.error ? ` · <span style="color:var(--danger)">${esc(oneLang(m.error))}</span>` : ''}</span></div>${act}
      ${m.ready ? `<details class="more"><summary aria-label="${L(['更多操作', 'More'])}">⋯</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false"><button class="ghost danger-t" onclick="asrDel('${m.id}')">${L(['删除模型文件', 'Delete model files'])}</button></div></details>` : ''}</div>`;
  }).join(''));
  // 下载中每秒刷新进度；抽屉关了就停
  clearTimeout(asrT);
  if (asrL.models.some(m => m.downloading) && $('drLlm').open) asrT = setTimeout(asrLoad, 1000);
}
async function asrMode(m) { await postJ('/api/asr/local', { mode: m }).catch(e => toast(e.message)); asrLoad(); }
async function asrUse(id) { await postJ('/api/asr/local', { mode: 'local', model: id }).catch(e => toast(e.message)); asrLoad(); }
async function asrLiveSet(model) {
  $('asrLiveModel').disabled = true;
  try { await postJ('/api/asr/local', { live_model: model }); }
  catch (e) { toast(e.message); }
  finally { $('asrLiveModel').disabled = false; await asrLoad(); }
}
async function asrDl(id, btn) {
  btn.disabled = true;
  await postJ('/api/asr/local/download', { id }).catch(e => toast(e.message));
  // 第一个下好的模型直接用上
  if (!asrL.models.some(m => m.ready) && asrL.live_model !== id) await postJ('/api/asr/local', { mode: 'local', model: id }).catch(() => {});
  setTimeout(asrLoad, 400);
}
async function asrDel(id) { await postJ('/api/asr/local', { remove: id }).catch(e => toast(e.message)); asrLoad(); }
// 对话与语音转写同属模型配置，一起存
// 保存（含连接测试）从提交到结束只受理一次：入口就挡，不只改样式（79B）；成功、失败都会恢复
const mdSave = async btn => {
  if (btn.getAttribute('aria-busy')) return;
  btn.setAttribute('aria-busy', 'true');
  try {
    if (mdCur === 'asr') return await asrSaveAll();
    return await (mdCur === 'chat' ? piSave(btn) : mdCur === 'img' ? imgSave(btn) : genSave(btn));
  } finally { btn.removeAttribute('aria-busy'); }
};
// 语音页：常用语与转写设置是两次请求（不是一次原子保存），分别看结果（79A：原来常用语失败了也关抽屉、提示「已保存」）；
// 都成了才关；有没存上的就留在抽屉里、写清哪部分没存，存上的那部分不再算改动
async function asrSaveAll() {
  const note = (cls, t) => { $('llmNote').className = 'dr-note ' + cls; $('llmNote').textContent = t; };
  const b = { asr_only: true, asr_model: $('asrModel').value.trim(), asr_base_url: $('asrBase').value.trim() };   // 只存语音转写，不被对话模型的校验挡住
  if ($('asrKey').value.trim()) b.asr_api_key = $('asrKey').value.trim();
  const sv = mdVals('asrVocab'), sc = mdVals('asrBase', 'asrKey', 'asrModel');   // 两次请求各自发出去的值（80A）
  const vErr = await postJ('/api/asr/vocab', { text: sv.asrVocab }).then(() => { mdAck(sv); return null; }, e => e.message);
  const cErr = await postJ('/api/llm', b).then(() => { mdAck(sc); return null; }, e => e.message);
  if (!cErr) await loadLlm();
  if (!vErr && !cErr) {
    if (drDirtySet.has('drLlm')) return note('', L(['已保存', 'Saved']) + MD_LATER());   // 存的时候又改了：不关，新输入留着
    drClose('drLlm'); return toast(L(['已保存', 'Saved']));
  }
  note('bad', [vErr ? L([`常用语未保存：${vErr}`, `Vocabulary not saved: ${vErr}`]) : L(['常用语已保存', 'Vocabulary saved']),
    cErr ? L([`转写设置未保存：${cErr}`, `Transcription settings not saved: ${cErr}`]) : L(['转写设置已保存', 'Transcription settings saved'])].join(L(['；', '; '])));
}
// 设置行第二行：生成图片 / 生成视频 现在是什么
function mdMoreRender() {
  const one = (t, c) => c ? `${L(t)} ${c.model ? esc(c.model) : L(['未配置', 'not set up'])}` : '';
  put($('mdMore'), [one(['生成图片', 'Images'], imgCfg), one(['生成视频', 'Video'], genCfg)].filter(Boolean).join(' · ') || errTiny('', 'imgLoad();genLoad()'));
}
let imgCfg = null;
async function imgLoad() {
  const live=ndsModelSession(),value=await req('/api/imggen/config').catch(()=>null);
  if(!live())return;
  imgCfg=value||imgCfg;
  mdMoreRender();
}
async function imgSave(btn) {
  btn.disabled = true;
  const sent = mdVals('img');   // 80A
  try { await postJ('/api/imggen/config', { base_url: sent.imgBase.trim(), model: sent.imgModel.trim(), key: sent.imgKey }); }
  catch (e) { btn.disabled = false; return toast(e.message); }
  btn.disabled = false; imgLoad();
  if (mdAck(sent)) return toast(L(['已保存', 'Saved']) + MD_LATER());   // 存的时候又改了（这页或别的页）：不关，新输入留着
  drClose('drLlm'); toast(L(['已保存', 'Saved']));
}
// 模型抽屉按页签分开记「已存的样子」：改没改按字段和快照比；切模型只看对话页，存成功只更新存上的那部分，
// 别的页签的草稿不跟着丢。drDirtySet 仍是关抽屉的保护，由 mdDirtySync 按快照重算
const MD_F = { asr: ['asrBase', 'asrKey', 'asrModel', 'asrVocab'], img: ['imgBase', 'imgKey', 'imgModel'], gen: ['genBase', 'genModel', 'genPrice', 'genKey'] };
let mdSnap = {};
const mdTake = (...ks) => ks.flatMap(k => MD_F[k] || [k]).forEach(k => { if ($(k)) mdSnap[k] = $(k).value; });
const mdDiff = part => MD_F[part].some(k => $(k) && k in mdSnap && $(k).value !== mdSnap[k]);
function mdDirtySync() { piForm?.changed || Object.keys(MD_F).some(mdDiff) ? drDirtySet.add('drLlm') : drDirtySet.delete('drLlm'); }
// 保存只确认实际发出去的值：提交瞬间 mdVals 记下这些字段的值，成功后 mdAck 把它们记为已存——不拿返回时输入框里的值，
// 请求在路上时又改的内容仍算没存。返回 true = 还有没存的（不该关抽屉）
const mdVals = (...ks) => Object.fromEntries(ks.flatMap(k => MD_F[k] || [k]).filter(k => $(k)).map(k => [k, $(k).value]));
const mdAck = sent => { Object.assign(mdSnap, sent); mdDirtySync(); return drDirtySet.has('drLlm'); };
const MD_LATER = () => L(['；上次提交已保存，当前更改尚未保存', '. The last submit was saved; your newer changes aren’t']);
async function llmOpen(tab = 'chat') {
  if($('drLlm').open)return mdTab(tab);
  if(!teamPageScope)await teamScopeReady();
  if(teamNeedsReopen)return;
  ++ndsModelEpoch;
  const live=ndsModelSession();
  await Promise.all([genLoad(),imgLoad(),llmCfg?null:loadLlm()]);
  if(!live())return;
  if (genCfg) { $('genBase').value = genCfg.base || ''; $('genModel').value = genCfg.model || ''; $('genPrice').value = genCfg.price_per_sec ?? ''; $('genKey').value = ''; $('genKey').placeholder = genCfg.has_key ? L(['已保存', 'Saved']) : ''; }
  if (imgCfg) { $('imgBase').value = imgCfg.base_url || 'https://api.siliconflow.cn/v1'; $('imgModel').value = imgCfg.model || ''; $('imgKey').value = ''; $('imgKey').placeholder = imgCfg.has_key ? L(['已保存', 'Saved']) : ''; }
  const c = llmCfg;
  if (!c) return toast(L([`无法读取模型配置：${llmErr}`, `Couldn’t load the model settings: ${llmErr}`]));
  $('asrModel').value = c.asr_model || ''; $('asrBase').value = c.asr_base_url || ''; $('asrKey').value = ''; $('asrKey').placeholder = c.asr_has_key ? L(['已保存', 'Saved']) : L(['选填，默认同对话', 'Optional; same as chat']);
  $('llmNote').className = 'dr-note'; $('llmNote').textContent = '';
  piForm = null; piAdding = false; piOpen = '';
  mdSnap = {}; mdTake('asr', 'img', 'gen');   // 打开时的样子 = 已存（常用语异步读到后在 asrLoad 里补记）
  drOpen('drLlm');
  mdTab(tab);
}
// —— 对话模型：Pi 的模型与登录（用户 2026-12-11 定：囤囤鼠没有自己的模型网关，Bot、项目会话、后台功能都用这里接好的）——
// 账号登录：Pi 内置的订阅登录，点了在浏览器里登；API Key：Pi 内置的几家 + 囤囤鼠给 Pi 加的自定义服务商（通义千问、智谱、硅基流动、Ollama、其他）
const PI_LOGINS = [['anthropic', 'Claude'], ['openai', 'ChatGPT'], ['google-ai-ultra', 'Google AI Ultra'], ['github-copilot', 'GitHub Copilot'], ['kimi-coding', 'Kimi Code'], ['xai', 'Grok']];
const PI_KEYS = [['deepseek', 'DeepSeek'], ['openai', 'OpenAI'], ['anthropic', 'Anthropic'], ['google', 'Google Gemini'], ['moonshotai-cn', 'Kimi（月之暗面）', 'Kimi (Moonshot)'], ['openrouter', 'OpenRouter']];
// Model setup belongs to this identity and this open drawer only.
let ndsModelEpoch=0,ndsPiRead=0,ndsPiWake=null;
function ndsModelSession(){
  const stamp=ndsModelEpoch,scope=teamPageScope?.namespace,gen=teamPageGeneration,example=smp;
  return ()=>stamp===ndsModelEpoch&&scope===teamPageScope?.namespace&&gen===teamPageGeneration&&!teamNeedsReopen&&example===smp;
}
function ndsPiPause(){
  ++ndsPiRead;
  ndsPiWake?.();
}
function ndsModelLeave(reset=false){
  ++ndsModelEpoch;
  ndsPiPause();clearTimeout(asrT);
  if(piLogin&&!reset)piLoginCancel();
  piLogin=piCat=piForm=null;piAdding=false;piOpen='';
  for(const id of ['piList','piEdit','ndsPiStage'])put($(id),'');
  $('ndsPiStage').hidden=true;
  for(const id of Object.values(MD_F).flat())if($(id))$(id).value='';
  mdSnap={};
  $('llmNote').textContent='';
  if(reset){
    bcLlm=bcMore=llmCfg=genCfg=imgCfg=asrL=null;
    $('drLlm').close();
    if($('drBotEngine').open)$('drBotEngine').close();
  }
}
$('drLlm').addEventListener('close',()=>{if(!$('drLlm').open)ndsModelLeave();});
function ndsPiLater(){
  return new Promise(resolve=>{
    const timer=setTimeout(wake,1250);
    function wake(){clearTimeout(timer);if(ndsPiWake===wake)ndsPiWake=null;resolve();}
    ndsPiWake=wake;
  });
}
function ndsPiProblem(err){
  const t=rawErr(err);
  if(/超时|timed? ?out|ETIMEDOUT/i.test(t))return W('连接超时，检查网络后重试','The connection timed out. Check your network and retry.');
  if(/ENOSPC|磁盘|空间不足/.test(t))return W('可用空间不足，清理后重试','Make room on the drive, then retry');
  if(/校验|完整性|不匹配|EINTEGRITY/.test(t))return W('组件校验未通过，需重新准备','The component check failed. Try setup again.');
  if(/权限|EACCES|EPERM/.test(t))return W('无法写入本机组件目录，需检查权限','Check write access to the local component folder');
  if(/中断|取消|cancel/i.test(t))return W('准备已中断，可以重新开始','Setup was interrupted. You can start again.');
  return W('检查网络和本机组件后重试','Check the network and local components, then try again');
}
function ndsPiStage(step,engine,err){
  const out=$('ndsPiStage'),cached=!!piCat,failed=step==='failed';
  out.dataset.phase=step;out.hidden=step==='ready';
  if(out.hidden)return put(out,'');
  const titles={
    checking:W('正在检查本机组件','Checking local components'),
    downloading:W('正在下载本机组件','Downloading components'),
    retrying:W('正在重新下载','Retrying the download'),
    installing:W('正在安装本机组件','Installing components'),
    verifying:W('正在校验本机组件','Verifying components'),
    catalog:W('正在更新可用模型','Refreshing models'),
    failed:W('暂时无法更新模型','Couldn’t refresh models')
  };
  const p=engine?.installation,counts=step==='downloading'&&p.total>0&&p.received>=0;
  const percent=counts?Math.min(100,Math.floor(100*p.received/p.total)):null;
  const mb=n=>(n/1048576).toFixed(1);
  const detail=failed?ndsPiProblem(err):step==='catalog'?W('正在读取服务商和默认模型','Reading providers and the default model'):
    W('可以先关闭，准备会在后台继续','You can close this panel. Setup continues in the background.');
  const badges=(engine?.components||[]).map(x=>`<span class="nds-pi-component" data-ready="${!!x.installed}">${esc(x.name)} <span>${x.installed?esc(x.version||W('就绪','Ready')):W('未安装','Not installed')}</span></span>`);
  put(out,`<div><b role="status">${titles[step]||titles.checking}</b>
    ${percent!=null?`<span>${percent}% · ${mb(p.received)} / ${mb(p.total)} MB</span>`:''}</div>
    ${percent!=null?`<progress max="100" value="${percent}" aria-label="${titles.downloading}"></progress>`:''}
    <p>${detail}${cached?' '+W('下方保留上次的目录。','Showing the previous list below.'):''}</p>
    <div class="nds-pi-steps">${badges.join('')}
    <button type="button" class="nds-link" onclick="bcEngine()">${W('组件详情','Components')}</button>
    ${failed?`<button type="button" class="btn-ok" id="ndsPiRetry" onclick="piLoad(true)">${W('重试','Retry')}</button>`:''}</div>`);
}
async function piLoad(retry=false){
  ndsPiPause();
  const seq=ndsPiRead,same=ndsModelSession();
  const live=()=>same()&&seq===ndsPiRead&&$('drLlm').open&&mdCur==='chat';
  if(!live())return false;
  let engine;
  const fail=err=>{if(live())ndsPiStage('failed',engine,err);return false;};
  const valid=v=>v&&Array.isArray(v.models)&&Array.isArray(v.providers);
  ndsPiStage('checking');
  try{
    if(!piCat){
      const cache=await postJ('/api/llm/pi',{op:'catalog_cached'}).catch(()=>null);
      if(!live())return false;
      if(valid(cache)){piCat=cache;piRender();}
    }
    engine=await req('/api/bot/engine');
    if(!live())return false;
    let requested=false;
    for(;;){
      const p=engine?.installation,state=p?.state;
      if(!p)return fail();
      if(state==='failed'&&!retry)return fail(p.error);
      if(!['checking','downloading','retrying','verifying','installing'].includes(state)){
        if(engine.installed&&state!=='failed')break;
        if(requested)return fail(p.error);
        requested=true;
        ndsPiStage('checking',engine);
        engine=await postJ('/api/bot/engine',{engine:'pi'});
        if(!live())return false;
        retry=false;
        continue;
      }
      retry=false;
      ndsPiStage(state,engine);
      await ndsPiLater();
      if(!live())return false;
      engine=await req('/api/bot/engine');
      if(!live())return false;
    }
    ndsPiStage('catalog',engine);
    const next=await postJ('/api/llm/pi',{op:'catalog'});
    if(!live())return false;
    if(!valid(next))return fail();
    piCat=next;
    ndsPiStage('ready');
    piRender();
    return true;
  }catch(e){return fail(e);}
}
function ndsPiEdit(){
  const edit=$('piEdit');
  if(piForm&&edit._provider===piForm&&$('piKey'))return;
  const changing=!!piForm&&edit._provider!==piForm;
  edit._provider=piForm;
  put(edit,piForm?piFormHtml():piAdding?piAddHtml():'');
  if(changing){
    ($('piBase')||$('piKey'))?.focus();
    edit.scrollIntoView({block:'nearest'});
  }
}
function ndsPiFilter(box){
  const value=box.value.toLocaleLowerCase().trim(),panel=box.closest('.pi-mods');
  let n=0;
  for(const button of panel.querySelectorAll('button')){
    button.hidden=!button.textContent.toLocaleLowerCase().includes(value);
    if(!button.hidden)n++;
  }
  panel.querySelector('[role=status]').hidden=n>0;
}
function ndsPiOptions(models,provider,current){
  const filter=models.length>8?`<input type="search" data-nodirty aria-label="${W('搜索模型','Find a model')}" placeholder="${W('搜索模型名称','Search models')}" oninput="ndsPiFilter(this)">`:'';
  return `<div class="pi-mods">${filter}${models.map(m=>`<button type="button" class="mini${m.id===current?' pri':''}" aria-pressed="${m.id===current}" onclick="piDefault(${jsq(provider)},${jsq(m.id)},this)" translate="no">${esc(m.id)}</button>`).join('')}
    <span hidden role="status">${W('没有匹配的模型','No matching models')}</span></div>`;
}
const piName = id => (PI_KEYS.find(k => k[0] === id) || PI_LOGINS.find(k => k[0] === id))?.slice(1).map(String) || null;
const piProvName = id => { const n = piName(id); if (n) return L([n[0], n[1] || n[0]]); const c = piCat?.presets?.find(p => p.id === id); return c ? L([c.name, c.name_en]) : piCat?.providers?.find(p => p.id === id)?.name || id; };
function piRender() {
  if (!piCat || !$('piList')) return;
  const def = piCat.default, cred = Object.fromEntries((piCat.credentials || []).map(c => [c.providerId, c.type]));
  const um = Object.fromEntries((useData?.agents?.find(a => a.own)?.models || []).map(x => [x.name, x]));
  // 一家一行：默认模型所在的那家排第一；点开一行列出这家的模型，点一个设为默认
  const by = new Map();
  for (const m of piCat.models || []) { if (!by.has(m.provider)) by.set(m.provider, []); by.get(m.provider).push(m); }
  const provs = [...by.keys()].sort((a, b) => (b === def?.provider) - (a === def?.provider));
  const rows = provs.map(p => {
    const ms = by.get(p), isDef = p === def?.provider, dm = isDef ? def.id : '', u = um[dm];
    const kind = cred[p] === 'oauth' ? L(['账号登录', 'Signed in']) : L(['API Key', 'API key']);
    const sub = `${isDef ? `<span translate="no">${esc(dm)}</span> · ` : L([`${ms.length} 个模型 · `, `${ms.length} models · `])}${kind}`;
    const use = u ? `<span class="sub" style="display:block">${L([`今天 ${useN(u.today)} · 近 7 天 ${useN(u.week)} token`, `Today ${useN(u.today)} · 7 days ${useN(u.week)} tokens`])}</span>` : '';
    const open = piOpen === p;
    const mods = open ? ndsPiOptions(ms,p,dm) : '';
    return `<div class="ml-row pick${open ? ' on' : ''}"><button type="button" class="ml-hit" aria-expanded="${open}" onclick="piOpen=piOpen===${jsq(p)}?'':${jsq(p)};piRender()"><span class="ml-main"><b translate="no">${esc(piProvName(p))}</b><span class="sub">${sub}</span>${use}</span><span class="f-go" style="font-size:var(--fs-xs)">${open ? L(['收起', 'Close']) : L(['选模型', 'Models'])}</span></button>${isDef ? `<span class="chip m">${L(['默认', 'Default'])}</span>` : ''}<details class="more" onclick="event.stopPropagation()"><summary aria-label="${L(['更多操作', 'More'])}">⋯</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false"><button type="button" class="ghost" onclick="piTest(${jsq(p)},${jsq(isDef ? dm : ms[0].id)},this)">${L(['测试连接', 'Test connection'])}</button><button type="button" class="ghost danger" onclick="piRemove(${jsq(p)})">${cred[p] === 'oauth' ? L(['退出登录', 'Sign out']) : L(['移除', 'Remove'])}</button></div></details></div>${mods}`;
  });
  const l = piLogin, a = l?.ask;
  const askHtml = !a ? '' : a.kind === 'select' ? `<span class="sub" style="display:block;margin-top:8px">${esc(a.message || '')}</span><span style="display:flex;flex-wrap:wrap;gap:8px;margin-top:4px">${(a.options || []).map(o => `<button type="button" class="mini" onclick="piAnswer(${jsq(o.id)})">${esc(o.label || o.id)}</button>`).join('')}</span>`
    : a.kind === 'manual_code' ? (l.manual ? `<span style="display:flex;gap:8px;margin-top:8px"><input id="piAsk" class="mono-in" placeholder="${esc(L(['粘贴那台电脑浏览器地址栏里的网址', 'Paste the URL from that browser’s address bar']))}" style="flex:1;min-width:0"><button type="button" class="mini" onclick="piAnswer()">${L(['确定', 'OK'])}</button></span>` : `<button type="button" class="sec-link" style="align-self:flex-start;width:fit-content;text-align:left;margin:2px 0 0 -8px;font-size:var(--fs-xs);font-weight:500;color:var(--mute)" onclick="piLogin.manual=true;piRender()">${L(['在其他电脑上登录', 'Sign in on another computer'])}</button>`)
    : `<span class="sub" style="display:block;margin-top:8px">${esc(a.message || '')}</span><span style="display:flex;gap:8px;margin-top:4px"><input id="piAsk" type="${a.kind === 'secret' ? 'password' : 'text'}" placeholder="${esc(a.placeholder || '')}" style="flex:1"><button type="button" class="mini pri" onclick="piAnswer()">${L(['确定', 'OK'])}</button></span>`;
  if (l) rows.push(`<div class="ml-row pick on"><span class="ml-main" style="flex:1;padding:12px 0"><b translate="no">${esc(l.name)}</b><span class="sub">${!l.url ? L(['正在打开登录页…', 'Opening the sign-in page…']) : l.code ? L([`在浏览器中输入 ${esc(l.code)} 完成登录`, `Enter ${esc(l.code)} in the browser to finish`]) : L(['在浏览器中完成登录', 'Finish signing in in the browser'])}</span>${askHtml}</span>${l.url ? `<button type="button" class="sec-link" style="flex:none" onclick="openUrl(${jsq(l.url)})">${L(['重新打开登录页 ↗', 'Reopen sign-in page ↗'])}</button>` : ''}<button type="button" class="mini" style="flex:none;margin-right:12px" onclick="piLoginCancel()">${L(['取消', 'Cancel'])}</button></div>`);
  if (piCat.managed) rows.unshift(`<div class="ml-row"><span class="ml-main" style="padding:12px"><b>${L(['企业配置', 'Set by company'])}</b><span class="sub" translate="no">${esc(piCat.managed)}</span></span></div>`);
  if(!rows.length&&!piAdding&&!piForm)rows.push(`<section class="nds-pi-empty">
    <b>${W('接入对话模型','Connect a chat model')}</b>
  </section>`);
  put($('piList'), rows.join(''));
  ndsPiEdit();
  llmEditVis();
}
function piAddHtml() {
  const has = new Set((piCat.providers || []).map(p => p.id));
  const logins = PI_LOGINS.filter(([id]) => has.has(id)).map(([id, n]) => `<button type="button" onclick="piLoginStart(${jsq(id)},${jsq(n)})" translate="no">${esc(n)}</button>`);
  const keys = PI_KEYS.filter(([id]) => has.has(id)).map(([id]) => `<button type="button" onclick="piForm={kind:'key',provider:${jsq(id)}};piAdding=false;piRender()" translate="no">${esc(piProvName(id))}</button>`);
  const custom = (piCat.presets || []).filter(p => !['openai', 'deepseek', 'kimi', 'openrouter'].includes(p.id)).map(p => `<button type="button" onclick="piForm={kind:'custom',id:${jsq(p.id)},base:${jsq(p.base_url)}};piAdding=false;piRender()" translate="no">${esc(L([p.name, p.name_en]))}</button>`);
  custom.push(`<button type="button" style="grid-column:span 2" onclick="piForm={kind:'custom',id:'',base:''};piAdding=false;piRender()">${L(['其他（OpenAI 兼容）', 'Other (OpenAI-compatible)'])}</button>`);
  return `${logins.length?`<div class="pi-grp"><b>${L(['账号登录', 'Sign in with an account'])}</b><div class="llm-prov">${logins.join('')}</div></div>`:''}<div class="pi-grp"><b>API Key</b><div class="llm-prov">${[...keys, ...custom].join('')}</div></div>`;
}
$('piEdit').addEventListener('input',()=>{if(piForm)piForm.changed=true;});
function piFormHtml() {
  const f = piForm, custom = f.kind === 'custom', name = custom ? (f.id ? piProvName(f.id) : L(['其他（OpenAI 兼容）', 'Other (OpenAI-compatible)'])) : piProvName(f.provider);
  const saved = !custom && (piCat.credentials || []).some(c => c.providerId === f.provider);
  return `<div class="pi-grp"><b translate="no">${esc(name)}</b><div class="llm-g">${custom ? `<span class="sub">${L(['地址', 'URL'])}</span><input id="piBase" aria-label="${W('地址','URL')}" class="mono-in" placeholder="https://api.example.com/v1" value="${esc(f.base || '')}" oninput="drDirty('drLlm')">` : ''}<span class="sub">Key</span><input id="piKey" aria-label="API Key" type="password" autocomplete="off" placeholder="${saved ? L(['已保存，填写即替换', 'Saved; type to replace']) : ''}" oninput="drDirty('drLlm')">${custom ? `<span class="sub">${L(['模型', 'Model'])}</span><input id="piModel" aria-label="${W('模型','Model')}" class="mono-in" autocomplete="off" oninput="drDirty('drLlm')">` : ''}</div></div>`;
}
// 保存并测试：存进 Pi → 还没有默认模型就把这家的设为默认 → 测一次连接；通了才关抽屉
async function piSave(btn) {
  const live=ndsModelSession(),f=piForm;
  const active=()=>live()&&$('drLlm').open&&piForm===f;
  if(!f||!active())return;
  const edit=mdVals('piKey','piModel','piBase');
  const note = (cls, t) => { if(!live())return; $('llmNote').className = 'dr-note ' + cls; $('llmNote').textContent = t; };
  const key = $('piKey')?.value.trim() || '';
  let provider = f.provider, model = '';
  try {
    if (f.kind === 'key') {
      if (!key) return note('bad', L(['未填写 Key', 'Enter a key']));
      await postJ('/api/llm/pi', { op: 'set_key', args: { provider, key } });
    } else {
      const base = $('piBase').value.trim().replace(/\/+$/, ''); model = $('piModel').value.trim();
      if (!/^https?:\/\//.test(base)) return note('bad', L(['地址要以 http:// 或 https:// 开头', 'The URL must start with http:// or https://']));
      if (!model) return note('bad', L(['未填写模型', 'Enter a model']));
      provider = f.id || 'custom-' + (base.split('://')[1] || '').split('/')[0].toLowerCase().replace(/[^a-z0-9]+/g, '-').slice(0, 30);
      await postJ('/api/llm/pi', { op: 'custom_save', args: { id: provider, name: f.id ? piProvName(f.id) : (base.split('://')[1] || '').split('/')[0], baseUrl: base, apiKey: key, models: [model] } });
    }
  } catch (e) { return note('bad', e.message); }
  if(!active())return;
  const changed=()=>Object.entries(edit).some(([id,v])=>$(id)?.value!==v);
  f.changed=changed();
  mdDirtySync();
  const paused=()=>note('',W('已保存。刷新目录后测试连接。','Saved. Refresh the model list to test the connection.'));
  if(changed())return note('',W('已保存上次提交，新输入的内容尚未保存','Saved the last submission. New edits are still unsaved.'));
  note('', L(['已保存，正在测试连接…', 'Saved — testing the connection…']));
  if(!await piLoad()||!active()||changed())return paused();
  const ms = (piCat.models || []).filter(m => m.provider === provider);
  if (!ms.length) return note('bad', L(['已保存，但 Pi 未列出该服务商的模型', 'Saved, but Pi lists no models for this provider']));
  const pick = ms.find(m => m.id === model) || ms.find(m => m.id === piCat.default?.id) || ms[0];
  if(!piCat.default){
    try{await postJ('/api/llm/pi',{op:'default',args:{provider,id:pick.id}});}
    catch(e){return note('bad',e.message);}
    if(!active()||changed()||!await piLoad()||!active()||changed())return paused();
  }
  piForm = null; piRender();
  try {
    const r = await postJ('/api/llm/pi', { op: 'test', args: { provider, id: pick.id } });
    if(!live())return;
    await loadLlm();
    if(!live())return;
    note('', L([`已保存，连接正常（${r.model} · ${(r.ms / 1000).toFixed(1)} 秒）`, `Saved and connected (${r.model} · ${(r.ms / 1000).toFixed(1)} s)`]));
    if (fuLlmU && fuLlmU === wkU) { fuLlmU = null; wk.model_ready = true; drClose('drLlm'); fuFollow(); }   // 从「跟进该群」来配模型的：配完接着走
  } catch (e) { if(!live())return;await loadLlm(); note('bad', L(['已保存，但连接失败：', 'Saved, but the connection failed: ']) + e.message); }
}
async function piDefault(provider, id, btn) {
  const live=ndsModelSession(),list=piCat;
  btn.disabled = true;
  try { await postJ('/api/llm/pi', { op: 'default', args: { provider, id } }); } catch (e) { btn.disabled = false; return toast(e.message); }
  if(!live()||!piCat)return;
  if(list!==piCat){piLoad();loadLlm();return;}
  piCat.default = { provider, id }; piRender(); loadLlm();
}
async function piTest(provider, id, btn) {
  toast(L(['正在测试连接…', 'Testing the connection…']));
  try { const r = await postJ('/api/llm/pi', { op: 'test', args: { provider, id } }); toast(L([`连接正常 · ${r.model} · ${(r.ms / 1000).toFixed(1)} 秒`, `Connected · ${r.model} · ${(r.ms / 1000).toFixed(1)} s`])); }
  catch (e) { toast('✗ ' + e.message); }
}
async function piRemove(provider) {
  const live=ndsModelSession(),list=piCat;
  const custom = (piCat.providers || []).find(p => p.id === provider)?.custom, oauth = (piCat.credentials || []).some(c => c.providerId === provider && c.type === 'oauth');
  const ok = await askPop(document.activeElement, { title: oauth ? L([`退出 ${piProvName(provider)}？`, `Sign out of ${piProvName(provider)}?`]) : L([`移除 ${piProvName(provider)}？`, `Remove ${piProvName(provider)}?`]), input: false, ok: oauth ? L(['退出登录', 'Sign out']) : L(['移除', 'Remove']), danger: true });
  if (ok === null||!live()||list!==piCat) return;
  try { await postJ('/api/llm/pi', { op: custom ? 'custom_del' : 'logout', args: custom ? { id: provider } : { provider } }); } catch (e) { return toast(e.message); }
  if(live()){piLoad();loadLlm();}
}
// 账号登录：Pi 起一个轻量进程跑 login（不建会话，几秒出登录网址），网址一出来就在浏览器里打开；
// 要回答的（选登录方式、填验证码；浏览器在别的电脑上时粘贴回调地址）在这一行里答
async function piLoginStart(provider, name) {
  const live=ndsModelSession();
  let r;
  try { r = await postJ('/api/llm/pi', { op: 'login', args: { provider } }); } catch (e) { return toast(e.message); }
  if(!live()||!$('drLlm').open)return;
  piLogin = { live, id: r.id, provider, name, url: '', code: '', ask: null };
  piAdding = false; piRender(); piLoginPoll();
}
async function piLoginPoll() {
  const l = piLogin;
  if (!l?.live()) return;
  let st;
  try { st = await postJ('/api/llm/pi', { op: 'login_state', args: { id: l.id } }); } catch { if(piLogin===l&&l.live())setTimeout(()=>{if(piLogin===l)piLoginPoll();},2000);return; }
  if (piLogin !== l||!l.live()) return;
  let changed = false;
  if (st.url && !l.url) { l.url = st.url; l.code = st.code || ''; openUrl(l.url); changed = true; }
  const ask = st.ask && st.ask.id ? st.ask : null;
  if ((ask?.id || '') !== (l.ask?.id || '')) { l.ask = ask; changed = true; }
  if (!st.done) { if (changed) piRender(); return setTimeout(()=>{if(piLogin===l)piLoginPoll();},1000); }
  piLogin = null; piRender();
  if (st.ok) toast(L([`已登录 ${l.name}`, `Signed in to ${l.name}`]));
  else toast('✗ ' + (st.error || L(['登录没有完成', 'Sign-in did not finish'])));
  await piLoad(); if(l.live())loadLlm();
}
async function piAnswer(pick) {
  const l = piLogin; if (!l?.ask) return;
  const value = pick ?? $('piAsk')?.value.trim() ?? '';
  if (!value) return;
  try { await postJ('/api/llm/pi', { op: 'login_answer', args: { id: l.id, ask: l.ask.id, value } }); if(l!==piLogin||!l.live())return;l.ask = null; piRender(); }
  catch (e) { toast(e.message); }
}
async function piLoginCancel() {
  if (!piLogin) return;
  piLogin = null; piRender();
  await postJ('/api/llm/pi', { op: 'login_cancel' }).catch(() => {});
}
