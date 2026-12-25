// ── 知识：分类 = 不变的需求；看过的内容、群里聊的编成方案，新的取代旧的，每条挂原文 ──
let kb = null, kbSel = null, kbPg = null, kbT;
const kbDate = t => t ? new Date(t * 1000).toLocaleDateString(LANG === 'en' ? 'en' : 'zh-CN', { month: 'numeric', day: 'numeric' }) : '';
// 知识页「主题 / 分享」
let kbView = 'topics';
function kbViewSet(v) {
  kbView = v;
  knView(v);
  if (v === 'things') tgLoad();
  if (v === 'shares') shLoad(1);
  if (v === 'qa') qaLoad(1);
}
// ── 事物：知识页「事物」页签。左边确认过的事物，右边按平台分组列提到它的内容；等你拍板的别名在右边顶上确认或拆开 ──
let tg = { list: [], cur: null, mine: false };
// 能力成熟度：0 不是能力
const TG_MAT = [null, ['产品化', 'Productized'], ['有可复用代码', 'Reusable code'], ['做过一次', 'Done once'], ['只调研过', 'Researched']];
const tgMine = t => t.maturity > 0 || t.cases > 0;
const TG_KIND = { tool: ['工具', 'Tool'], model: ['模型', 'Model'], product: ['产品', 'Product'], work: ['作品', 'Work'] };
function tgInitial(){
  return {list:[],cur:null,mine:false,query:'',seq:0,gen:teamPageGeneration,sample:smp};
}
function tgContext(){
  return view==='kb'&&kn.v==='things'&&tg.gen===teamPageGeneration&&smp===tg.sample;
}
function tgLive(r){return tgContext()&&r===tg.step;}
function tgBegin(){
  if(!tgContext())return null;
  tg.step={};tg.current=tg.other=null;
  $('tgMain').scrollTop=0;$('tgFoot').replaceChildren();
  return tg.step;
}
function tgMessage(msg,action=''){
  put($('tgMain'),`<div role="status"><h2>${esc(msg)}</h2>${action}</div>`);
}
const tgRetry=()=>`<button type="button" class="ghost-pill" onclick="tgLoad()">${W('重新读取','Retry')}</button>`;
const tgNewButton=(c='ghost-pill')=>smp?'':`<button type="button" class="${c}" id="tgFrom" onclick="tgCreate()">${ndsIcon('add')}${W('从记录建立','Create from record')}</button>`;
function tgAll(){
  const pending=(home?.things_pending||[]).map(x=>({...x,pending:true}));
  const byId=new Map(tg.list.map(x=>[x.id,x]));
  for(const x of pending)byId.set(x.id,{...byId.get(x.id),...x});
  return [...byId.values()].sort((a,b)=>Number(!!b.pending)-Number(!!a.pending));
}
function tgLabel(x){
  return (x.pending?W('待确认','Review'):TG_KIND[x.kind]?L(TG_KIND[x.kind]):W('事物','Thing'))+
    (x.maturity?' · '+L(TG_MAT[x.maturity]):'');
}
async function tgLoad(id) {
  if(tg.gen!==teamPageGeneration||tg.sample!==smp)tg=tgInitial();
  if(!tgContext())return;
  const token=++tg.seq,step=tgBegin();
  tgMessage(W('正在读取…','Loading…'));
  try{
    const list=await req('/api/things');
    if(!tgLive(step)||token!==tg.seq)return;
    if(!Array.isArray(list))throw Error(W('读取失败','Could not read things'));
    tg.list=list;
    const rows=tgAll(),wanted=id??tg.cur;
    const item=rows.find(t=>t.id===wanted)||rows[0];
    if(!item){
      tg.cur=null;
      tgList();
      put($('tgMain'),dsNone('layers',W('暂无事物','No things yet'),W('从已有记录建立工具、模型、产品或作品，更新经验时也会识别','Name a tool, model, product or work from a saved record; updating knowledge also finds them'),tgNewButton('btn-ok')));
    }else await tgOpen(item.id);
  }catch(e){
    if(tgLive(step)){$('tgList').replaceChildren();tgMessage(e.message,tgRetry());}
  }
}
const tgPlain = () => (home?.things_pending || []).filter(p => p.new && !(p.aliases || []).some(a => a !== p.name));
async function tgConfirmPlain(btn) {
  const ids = tgPlain().map(p => p.id);
  if (!ids.length) return;
  if (await askPop(btn, { input: false, title: L([`确认这 ${ids.length} 个新事物？`, `Confirm these ${ids.length} new things?`]), msg: L(['仅确认没有其他写法的事物；带别名的仍需逐个核对', 'Only things with no other spellings; ones with aliases still need review']), actions: [['no', L(['取消', 'Cancel'])], ['yes', L(['确认', 'Confirm']), 'pri']] }) !== 'yes') return;
  for (const id of ids) { const r = await post('/api/things/decide', { id, same: true }); if (r.error) { toast('✗ ' + r.error); break; } }
  await loadHome();
  tgLoad();
}
function tgList(){
  const list=$('tgList'),top=list.scrollTop,all=tgAll(),plain=tgPlain();
  const filters=all.some(tgMine)||all.length>6;
  put(list,`<div class="brief-line"><h3>${W('事物、技能与能力','Things & abilities')}</h3><span class="review-tag">${all.length}${W(' 项',' items')}</span></div>
    ${filters?`<div class="brief-line tg-filter">${all.length>6?`<input id="tgFind" class="pj-search" type="search" value="${esc(tg.query)}" placeholder="${W('搜索名称、别名','Name or alias')}" oninput="tg.query=this.value;tgRows()">`:''}
    ${all.some(tgMine)?`<label><input type="checkbox" onchange="tg.mine=this.checked;tgRows()" ${tg.mine?'checked':''}>${W('只看我们的能力','Our abilities only')}</label>`:''}</div>`:''}
    <div id="tgRows"></div>${plain.length?`<button type="button" class="nds-link" onclick="tgConfirmPlain(this)">${W('批量确认单个写法','Confirm simple names')} · ${plain.length}</button>`:''}`);
  if(all.length<=6)tg.query='';
  if(!all.some(tgMine))tg.mine=false;
  tgRows();list.scrollTop=top;
}
function tgRows(){
  const q=knNameKey(tg.query);
  const rows=tgAll().filter(t=>(!tg.mine||tgMine(t))&&(!q||knNameKey([t.name,...t.aliases||[]].join(' ')).includes(q)));
  put($('tgRows'),rows.map(t=>`<button type="button" class="review-link" aria-pressed="${t.id===tg.cur}" onclick="tgOpen(${t.id})"><b translate="no">${esc(t.name)}</b><small>${esc([tgLabel(t),...(t.aliases||[]).filter(a=>a!==t.name)].join(' · '))}</small></button>`).join('')||(q||tg.mine?`<p>${W('没有匹配条目','No matching items')}</p>`:''));
}
function tgOriginal(x){
  const where=[x.author||platName(x.platform),x.time?fmtAgo(x.time):''].filter(Boolean).join(' · ');
  return `<div class="review-original"><div class="brief-line"><b>${ndsIcon('reply')} ${esc(where)}</b>
    <button type="button" class="nds-link" onclick="homeOpen('entity',${jsq(x.platform)},${jsq(x.kind)},${jsq(x.id)})">${W('原话','Original')} ↗</button></div><p translate="no">${wxEmo(esc(ndsOriginalText(x)||x.id))}</p></div>`;
}
function tgCard(t,tag,compare=false){
  const refs=(t.groups||[]).flatMap(g=>g.items),cases=t.cases||[];
  const first=refs.find(x=>x.pinned)||refs[0];
  return `<section class="review-card">
    <div class="brief-line"><b translate="no">${esc(t.name)}</b><span class="review-tag">${esc(tag)}</span></div>
    <p>${esc(tgLabel(t))}</p>
    <small>${W('别名','Aliases')} · ${esc(t.aliases.map(a=>a.alias).join(W('、', ', '))||'—')}</small>
    <small>${t.mentions} ${W('处引用','references')}${cases.length?' · '+esc(cases.map(x=>x.title).join(W('、', ', '))):''}</small>
    ${first?tgOriginal(first):''}
    ${compare&&refs.length>1?`<details><summary>${W('更多来源','Other sources')} · ${refs.length-1}</summary>${refs.filter(x=>x!==first).map(tgOriginal).join('')}</details>`:''}
  </section>`;
}
function tgHeader(title){
  return `<div class="brief-line"><h2>${esc(title)}</h2>${tgNewButton()}</div>`;
}
function tgDetails(t){
  const {id}=t,confirmed=t.state==='confirmed',known=t.aliases.filter(a=>a.confirmed),others=t.aliases.filter(a=>!a.confirmed);
  const single=!confirmed&&others.length===1;
  const refs=t.groups||[];
  const choices=tg.list.filter(x=>x.id!==id);
  const ask=others.length?`<div class="brief-next tg-ask"><b translate="no">${esc(others.map(a=>a.alias).join(' / '))}</b>
    <p>${single?W('要持续跟踪该事物吗？','Track this item?'):W('以上名称指向同一事物？','Do these names refer to the same thing?')}</p>
    <div class="brief-line"><button type="button" class="ghost-pill" onclick="tgDecide(${id},false)">${single?W('忽略','Ignore'):W('分开保留','Keep separate')}</button>
      <button type="button" class="btn-ok" onclick="tgDecide(${id},true)">${single?W('追踪','Track'):W('是同一个','Same thing')}</button></div></div>`:'';
  const mat=confirmed?`<div class="brief-line tg-status">
      <label>${W('我们的能力','Our ability')}<nt-select onchange="tgMat(${id},+this.value)">
      ${TG_MAT.map((x,n)=>`<option value="${n}" ${(t.maturity||0)===n?'selected':''}>${esc(n?L(x):W('未设','Unset'))}</option>`).join('')}</nt-select></label>
      <button type="button" class="nds-link" onclick="tgAdd(this,${id})">${ndsIcon('add')}${W('添加别名','Add alias')}</button></div>
    <div class="tg-alias">${known.map(x=>`<span class="review-tag" translate="no">${esc(x.alias)}${known.length>1?`<button type="button" aria-label="${esc(W('移除别名 ','Remove alias ')+x.alias)}" onclick="tgRemove(${id},${jsq(x.alias)})">×</button>`:''}</span>`).join('')}</div>`:'';
  const links=t.cases?.map(c=>`<button type="button" class="review-link" onclick="pcGo(${c.id})">${esc(c.title)} ↗</button>`).join('')||'';
  put($('tgMain'),tgHeader(t.name)+ask+mat+
    (confirmed?`<section class="brief-block"><h3>${W('相关原话','Source records')}<small>${t.mentions}</small></h3>${refs.map(g=>
      `<details open><summary>${esc(platName(g.platform))} · ${g.count}${g.count>g.items.length?W('（最近 ',' (latest ')+g.items.length+')':''}</summary>${g.items.map(tgOriginal).join('')}</details>`).join('')||`<p>${W('尚未找到提及','No references found yet')}</p>`}</section>`:'')+
    (links?`<section class="brief-block"><h3>${W('案例','Cases')}</h3>${links}</section>`:'')+
    `<div class="brief-line brief-block">${choices.length?`<button type="button" class="ghost-pill" onclick="tgMerge(${id},this)">${ndsIcon('layers')}${W('与另一条对照','Compare another item')}</button>`:''}
      <button type="button" class="nds-link danger-t" onclick="tgDelete(${id})">${W('删除','Delete')}</button></div>`);
}
async function tgOpen(id,into=null){
  const step=tgBegin();if(!step)return;
  tg.cur=id;tgList();
  const known=tgAll().find(y=>y.id===id);
  if(known)put($('tgMain'),tgHeader(known.name)+`<p role="status">${W('正在读取…','Loading…')}</p>`);
  else tgMessage(W('正在读取…','Loading…'));
  const same=tg.list.find(x=>x.id!==id&&knNameKey(x.name)===knNameKey(known?.name));
  const twin=into===false?null:into??same?.id;
  try{
    const read=x=>req('/api/things/one?id='+x);
    const [me,other]=await Promise.all([read(id),twin?read(twin):null]);
    if(!tgLive(step))return;
    if(me?.id!==id||me.state==='dismissed'||twin&&(other?.id!==twin||other.state!=='confirmed'))throw Error(W('条目已变化，需重新读取','Items changed. Reload to continue.'));
    tg.current=me;tg.other=other;
    if(other)return tgCompare();
    tgDetails(me);
  }catch(e){if(tgLive(step))tgMessage(e.message,tgRetry());}
}
function tgCompare(preview=false){
  const a=tg.current,b=tg.other;
  if(!a||!b||!tgContext())return;
  const diff=a.kind!==b.kind,ready=!diff&&!!a.revision&&!!b.revision;
  const conflict=diff?`<p class="brief-problem">${W('类型不同，需分别保留，避免改写引用','Different types. Keep them separate to preserve references.')}</p>`:'';
  const aliases=[...new Set([...b.aliases.filter(x=>x.confirmed),...a.aliases].map(x=>x.alias))];
  const same=knNameKey(a.name)===knNameKey(b.name);
  put($('tgMain'),tgHeader(preview?W('确认对照','Confirm comparison'):same?W('同名条目','Same name'):W('对照条目','Compare items'))+
    conflict+`<div class="tg-compare">${tgCard(b,W('保留项','Keep'),true)}${tgCard(a,W('待并入','Merge'),true)}</div>
    ${preview?`<section tabindex="-1" class="brief-next" id="tgImpact"><h3>${W('合并后','After merging')}</h3><b translate="no">${esc(b.name)}</b><p>${W('别名','Aliases')} · ${esc(aliases.join(W('、', ', ')))}</p>
      <p>${W('两条的出处归到保留项，重复引用只计一次。原话保持原样。','Source links will move to the retained item. Duplicates count once. Originals stay unchanged.')}</p></section>`:''}
    <div id="tgConflict" role="alert"></div>
    <div class="brief-line tg-status">${ready?`<button type="button" class="nds-link" onclick="tgOpen(${a.id},false)">${W('分开保留','Keep separate')}</button>`:''}
    ${a.state==='confirmed'?`<button type="button" class="nds-link" onclick="tgOpen(${b.id},${a.id})">${ndsIcon('swap')}${W('交换保留项','Swap items')}</button>`:''}</div>`);
  put($('tgFoot'),preview?`<button type="button" class="ghost-pill" onclick="tgCompare()">${W('取消','Cancel')}</button><button type="button" class="btn-ok" onclick="tgCommit(this)">${W('确认合并','Confirm merge')}</button>`:
    ready?`<button type="button" class="btn-ok" onclick="tgCompare(true)">${W('预览合并','Preview merge')}</button>`:
    `<button type="button" class="ghost-pill" onclick="tgOpen(${a.id},false)">${W('分开保留','Keep separate')}</button>`);
  $('tgImpact')?.focus();
}
async function tgCommit(btn){
  const {current:a,other:b,step}=tg;
  if(!tgLive(step)||!a?.revision||!b?.revision||a.kind!==b.kind||btn.disabled)return;
  btn.disabled=true;
  try{
    const r=await postJ('/api/things/merge',{from:a.id,into:b.id,revisions:{from:a.revision,into:b.revision}});
    if(!r?.ok)throw Error(r?.error||W('合并失败','Merge failed'));
    if(!tgLive(step))return;
    toast(W('已合并到','Merged into ')+b.name);await loadHome();
    if(tgLive(step))tgLoad(b.id);
  }catch(e){
    if(!tgLive(step))return;
    put($('tgConflict'),`<p class="brief-problem">${esc(e.message)}</p>`);
    btn.disabled=false;btn.textContent=W('重新对照','Review again');btn.onclick=()=>tgOpen(a.id,b.id);
    $('tgConflict').scrollIntoView({block:'nearest'});
  }
}
function tgGo(id){tab('kb');knView('things');tgLoad(id);}
function tgCreate(){
  if(smp||!tgContext())return;
  const s=tgBegin();
  tg.cur=null;tgList();
  put($('tgMain'),`<h2>${W('从原话建立事物','Create from a source')}</h2>
    <label class="review-field">${W('已有记录','Existing record')}
      <input type="search" id="tgQuery" placeholder="${W('查找原话、标题…','Search original text or titles…')}"></label>
    <div id="tgRecords"></div><div id="tgPicked"></div>
    <label class="review-field">${W('类型','Type')}<nt-select id="tgKind">${Object.keys(TG_KIND).map(k=>`<option value="${k}">${L(TG_KIND[k])}</option>`).join('')}</nt-select></label>
    <label class="review-field">${W('名称','Name')}<input id="tgName" maxlength="40" placeholder="${W('为该记录中的事物命名','Name the item in this record')}"></label>
    <p id="tgWarning" class="brief-problem" role="alert"></p>`);
  put($('tgFoot'),`<button type="button" class="ghost-pill" onclick="tgLoad()">${W('取消','Cancel')}</button>
    <button type="button" class="btn-ok" id="tgSave" disabled>${W('建立条目','Create')}</button>`);
  let seq=0,timer,rows=[],source=null,query='',saving=false;
  const validate=()=>{
    const key=knNameKey($('tgName').value);
    const exists=key&&tgAll().some(t=>[t.name,...t.aliases||[]].some(x=>knNameKey(x)===key));
    $('tgWarning').textContent=exists?W('已有同名条目，先回列表核对','This name is in use. Review the existing item.'):'';
    $('tgSave').disabled=saving||!source||key.length<2||!!exists;
  };
  const pick=i=>{
    source=rows[i];
    if(!source)return;
    put($('tgPicked'),tgOriginal(source));
    $('tgRecords').querySelectorAll('button').forEach((b,j)=>b.setAttribute('aria-pressed',String(j===i)));
    validate();
  };
  const search=async()=>{
    const stamp=++seq;
    query=$('tgQuery').value.trim();source=null;
    put($('tgRecords'),W('正在查找…','Searching…'));put($('tgPicked'),'');validate();
    try{
      const data=await ndsOriginals(query,'','');
      if(!tgLive(s)||stamp!==seq)return;
      rows=(data||[]).filter(x=>!!x.platform&&x.kind&&x.id&&ndsOriginalText(x));
      put($('tgRecords'),rows.map(x=>`<button type="button" class="review-link"><b>${esc(ndsOriginalText(x).slice(0,100))}</b><small>${esc(x.author||platName(x.platform))}</small></button>`).join('')||`<p>${W('没有匹配的记录','No matching records')}</p>`);
      $('tgRecords').querySelectorAll('button').forEach((b,i)=>b.onclick=()=>pick(i));
      if(rows.length)pick(0);
    }catch(e){if(tgLive(s)&&seq===stamp)put($('tgRecords'),esc(e.message));}
  };
  $('tgName').oninput=validate;
  $('tgQuery').oninput=()=>{
    seq++;source=null;clearTimeout(timer);validate();put($('tgRecords'),'');put($('tgPicked'),'');
    timer=setTimeout(()=>{if(tgLive(s))search();},220);
  };
  $('tgSave').onclick=async()=>{
    if(!source||saving)return;
    const orig=source,body={name:$('tgName').value.trim(),kind:$('tgKind').value,source:{platform:orig.platform,kind:orig.kind,id:orig.id}};
    saving=true;validate();
    try{
      const verify=await ndsOriginals(query,'','');
      if(!tgLive(s))return;
      if(orig!==source||!verify.some(x=>ndsSameSource(x,orig))||body.name!==$('tgName').value.trim()||body.kind!==$('tgKind').value)
        throw Error(W('记录或输入已变化，需再次核对','The record or input changed. Review again.'));
      const result=await postJ('/api/things',body);
      if(!tgLive(s))return;
      if(!result?.id)throw Error(result?.error||W('建立失败','Could not create item'));
      tg.query='';tg.mine=false;
      await tgLoad(result.id);
    }catch(e){if(tgLive(s))$('tgWarning').textContent=e.message;}
    finally{saving=false;if(tgLive(s))$('tgSave').disabled=!source;}
  };
  $('tgQuery').focus();search();
}
async function tgMat(id, m) {
  try { await postJ('/api/things/maturity', { id, maturity: m }); } catch (e) { return toast(e.message); }
  tgLoad(id);
}
// 统一对象层：三类对象关联到同一批原文就互相列出（共同几条），在做挂着的主题也算
const OB_T = { topic: ['主题', 'Topic'], project: ['在做', 'Project'], thing: ['事物', 'Thing'], chat: ['会话', 'Chat'] };
const obRel = r => `<div class="ob-rel" data-ref="${esc(r)}"></div><div class="ob-sh" data-ref="${esc(r)}"></div>`;
// 一起用：主题 / 在做 / 群的今天分享成链接，随对象更新；可选允许评论，评论在这一行下面列出
let obShares = null;
async function obShare(r, anchor) {
  const v = await askPop(anchor, { title: L(['分享', 'Share']), msg: L(['链接随内容更新，不含微信聊天原话', 'Stays up to date; no WeChat messages']), ok: L(['生成链接', 'Create link']),
    options: [['30|1', L(['30 天 · 允许评论', '30 days · comments on'])], ['30|0', L(['30 天', '30 days'])], ['7|1', L(['7 天 · 允许评论', '7 days · comments on'])], ['7|0', L(['7 天', '7 days'])], ['0|1', L(['不过期 · 允许评论', 'No expiry · comments on'])], ['0|0', L(['不过期', 'No expiry'])]] });
  if (v == null) return;
  const [ttl, c] = v.split('|');
  const x = await postJ('/api/share-links', { obj: r, ttl: +ttl, comments: c === '1' }).catch(e => { toast(e.message); return null; });
  if (!x) return;
  await navigator.clipboard.writeText(x.url).catch(() => {});
  toast(L(['链接已复制', 'Link copied']));
  obShares = null; document.querySelectorAll('.ob-sh').forEach(e => delete e.dataset.done); obShFill();
}
async function obShFill() {
  obShares ||= (await req('/api/share-links').catch(() => null))?.items || [];
  for (const el of document.querySelectorAll('.ob-sh:not([data-done])')) {
    el.dataset.done = '1';
    const sh = obShares.find(x => x.obj === el.dataset.ref && !x.expired);
    if (!sh) { put(el, ''); continue; }
    const until = sh.expires ? L([`${fmtDate(new Date(sh.expires * 1000)).slice(0, 10)} 到期`, `expires ${fmtDate(new Date(sh.expires * 1000)).slice(0, 10)}`]) : L(['不过期', 'no expiry']);
    put(el, `<span class="sub">${L(['已分享', 'Shared'])} · ${until}${sh.comments ? L([' · 允许评论', ' · comments on']) : ''} · <a class="olink" onclick="obShCopy('${esc(sh.id)}')" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['复制链接', 'Copy link'])}</a> · <a class="olink" onclick="obShStop('${esc(sh.id)}', this)" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['停止分享', 'Stop'])}</a></span><div class="ob-cm"></div>`);
    if (!sh.comments) continue;
    const c = await req('/api/share-links/comments?id=' + sh.id).catch(() => null);
    if (c?.items?.length) put(el.querySelector('.ob-cm'), c.items.map(x => `<div class="ob-cmi"><b translate="no">${esc(x.name || L(['匿名', 'Anonymous']))}</b><span class="sub">${fmtAgo(x.at)}</span><p translate="no">${esc(x.text || '')}</p></div>`).join(''));
  }
}
async function obShCopy(id) { await navigator.clipboard.writeText(obShares.find(x => x.id === id).url).catch(() => {}); toast(L(['链接已复制', 'Link copied'])); }
async function obShStop(id, a) {
  if (await askPop(a, { title: L(['停止分享？', 'Stop sharing?']), msg: L(['链接立即失效，评论一并删除', 'The link stops working and its comments are deleted']), input: false, danger: true, ok: L(['停止分享', 'Stop sharing']) }) === null) return;
  const r = await postJ('/api/share-links/stop', { id }).catch(e => { toast(e.message); return null; });
  if (!r) return;
  toast(L(['已停止分享', 'Sharing stopped']));
  obShares = null; document.querySelectorAll('.ob-sh').forEach(e => delete e.dataset.done); obShFill();
}
async function obFill() {
  obShFill();
  for (const el of document.querySelectorAll('.ob-rel:not([data-done])')) {
    el.dataset.done = '1';
    const o = await req('/api/objects?ref=' + encodeURIComponent(el.dataset.ref)).catch(() => null);
    if (!o?.related?.length) { el.remove(); continue; }
    // 聊天页：收成「相关 N」，点开才铺开；已挂的在做项目一直露着（CLARITY-R2）
    const fold = !!el.closest('#wxRel'), n = Math.min(8, o.related.length);
    put(el, (fold ? `<button class="mini ob-fold" aria-expanded="false" onclick="const r=this.closest('.ob-rel');r.classList.toggle('open');this.setAttribute('aria-expanded',r.classList.contains('open'))">${L([`相关 ${n}`, `Related ${n}`])}</button>` : `<span class="sub">${L(['相关', 'Related'])}</span>`) + o.related.slice(0, 8).map(r => `<button class="chip t-${r.type}" onclick="obGo(${jsq(r.ref)})"
      title="${esc(r.shared ? L([`共同引用 ${r.shared} 条内容`, `${r.shared} items in common`]) : L(['已挂接的知识主题', 'Attached topic']))}">${L(OB_T[r.type])} · <span translate="no">${esc(r.name)}</span>${r.shared ? ` <b>${r.shared}</b>` : ''}</button>`).join(''));
  }
}
function obGo(r) {
  const t = r.split(':')[0], id = r.slice(t.length + 1);
  if (t === 'topic') { kbViewSet('topics'); wkKbGo(+id); }
  else if (t === 'project') wkGo(+id);
  else if (t === 'chat') { const [p, ...c] = r.slice(5).split('/'); if (p === 'wechat-local') wxGoto(c.join('/')); else toast(L(['在项目里查看该会话', 'Open this chat in Projects'])); }
  else tgGo(+id);
}
async function tgDecide(id, same) {
  document.querySelectorAll('#tgMain .tg-ask button').forEach(b => b.disabled = true);   // 点了马上有反应，免得以为没点上
  const r = await post('/api/things/decide', { id, same });
  if (r.error){toast(r.error);return tgLoad(id);}
  await loadHome();
  tgLoad(same ? id : null);
}
async function tgAdd(btn, id) {
  const v = await askPop(btn, { title: L(['添加写法', 'Add spelling']), placeholder: L(['如 CC、克劳德', 'e.g. CC']), ok: L(['添加', 'Add']) });
  if (!v?.trim()) return;
  const r = await post('/api/things/alias', { id, add: v });
  if (r.error) return toast(r.error);
  tgLoad(id);
}
async function tgRemove(id, alias) {
  const r = await post('/api/things/alias', { id, remove: alias });
  if (r.error) return toast(r.error);
  toast(L([`已拆开「${alias}」`, `Split off “${alias}”`]));
  tgLoad(id);
}
// 并入：选一个确认过的事物，写法都挪过去；名字开头越像的排越前
async function tgMerge(id, btn) {
  const me = (home?.things_pending || []).find(x => x.id === id)?.name || tg.list.find(x => x.id === id)?.name || '';
  const pre = n => { let i = 0; while (i < n.length && n[i] === me[i]) i++; return i; };
  const opts = tg.list.filter(x => x.id !== id).sort((a, b) => pre(b.name) - pre(a.name) || b.mentions - a.mentions).map(x => [x.id, x.name]);
  const into = await askPop(btn, { title: L([`把「${me}」并入`, `Merge “${me}” into`]), msg: L(['其全部写法归入选中的事物，合并后仅保留一个', 'Its spellings move to the chosen one; only that one stays']), options: opts, ok: L(['并入', 'Merge']) });
  if (into == null) return;
  if(tg.cur===id&&tgContext()&&+into!==id)await tgOpen(id,+into);
}
async function tgDelete(id) {
  const t = tgAll().find(x => x.id === id);
  if (await askPop(null, { title: L([`删除「${t?.name || ''}」？`, `Delete “${t?.name || ''}”?`]), input: false, danger: true, ok: L(['删除', 'Delete']) }) === null) return;   // 原来直接删、没确认
  const r = await post('/api/things/delete', { id });
  if (r.error) return toast(r.error);
  tg.cur = null;
  await loadHome();
  tgLoad();
}
