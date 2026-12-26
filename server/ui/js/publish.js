// ── 发布包：你的 AI 经 MCP write_piece 放进来的视频 / 封面 / 图片（复制在数据目录 pieces/<id>/，只在本机）
//    + 标题、正文各自复制 + 打开发布页；发完把状态改成已发、填上地址，review.rs 每天回档 ──
const PC_ROLE = { video: ['视频', 'Video'], cover: ['封面', 'Cover'], image: ['图片', 'Image'] };
// A platform copy has its own title, body and image order. Never edit the
// source piece to prepare a post or contact a platform to record a URL.
let pubDesk=null;
const pubDrafts=new Map();
const pubChannel=c=>c==='xhs'?W('小红书','RedNote'):c==='wechat'||c==='article'?W('公众号','WeChat'):W('已发布','Published');
const pubMedia=(id,name)=>'/api/pieces/media?id='+id+'&file='+encodeURIComponent(name);
const pubEligible=x=>x&&!x.work&&['article','xhs'].includes(x.kind);
const pubLabel=(id,v)=>W('成品','Piece')+' #'+id+' · '+W('第 ','v')+v+zu(' 版');
const pubLive=d=>d&&pubDesk===d&&d.gen===teamPageGeneration&&!smp&&view==='pc'&&!teamNeedsReopen;
const pubApi=b=>postJ('/api/pieces/publication',b);
function pubButton(label,fn,cls='ghost-pill',icon=''){
  return `<button type="button" class="${cls}" onclick="${esc(fn)}">${icon?ndsIcon(icon):''}${esc(label)}</button>`;
}
function pubHead(actions){
  put($('pubHead'),pubDesk.mode==='package'?deskBar(W('图文物料','Article assets'),actions):`<div class="sub-hd-l">${pcTabs('pub')}</div><div class="sub-hd-r">${actions}</div>`);
}
function pubClose(refresh=true){
  const d=pubDesk;if(!d)return;
  pubDesk=null;
  clearTimeout(d.saveTimer);
  if(d.form?.dirty&&!d.form.pending&&d.gen===teamPageGeneration&&!teamNeedsReopen&&!smp)pubPersist(d,d.form);
  if($('ndsActions').dataset.kind==='publication')ndsActionReset();
  $('pubWorkspace').hidden=true;
  ['pubHead','pubMain','pubSide','pubFoot'].forEach(id=>$(id).replaceChildren());
  if(refresh&&view==='pc'){ndsTrailSync();pcRender();}
}
function pubOpenSource(id,ver,analytics=false){
  const gen=teamPageGeneration;
  pubClose(false);
  pcOpen(id).then(()=>{
    if(view!=='pc'||teamPageGeneration!==gen||pc.cur?.id!==id)return;
    if(analytics){pc.sec='after';pcRender();return;}
    if(ver&&pc.cur.versions?.some(x=>x.version===ver))pcVer(ver);
    else if(ver&&ver!==(pc.cur.versions?.[0]?.version||0)+1)toast(W('旧版不在历史记录中，已打开当前原稿','This version is unavailable. Showing the current work.'));
  });
}
async function pubOpen(mode,pid=null,selected=''){
  if(smp||!resumeAllowed()||teamNeedsReopen)return;
  const gen=teamPageGeneration,origin=pubDesk?.origin||view;
  if(view==='pc'&&pc.cur&&!await pcFlush(true))return;
  if(gen!==teamPageGeneration)return;
  if(view!=='pc')tab('pc');
  if(view!=='pc')return;
  const previous=pubDesk?.form;
  if(previous?.dirty){
    if(!await pubPersist(pubDesk,previous)||gen!==teamPageGeneration||view!=='pc')return;
  }
  pubClose(false);
  const d=pubDesk={mode,gen,origin,seq:0,metric:'views',day:'',broken:new Set(),index:0};
  $('pubWorkspace').hidden=false;$('pubFoot').hidden=true;
  $('pubMain').innerHTML=tmLoadingState();$('pubSide').replaceChildren();
  pubHead('');
  ndsTrailSync();
  try{
    if(mode==='package'){
      const library=await req('/api/pieces');
      if(!pubLive(d))return;
      d.sources=(library.items||[]).filter(pubEligible);
      const source=d.sources.find(x=>x.id===(pid||pc.cur?.id))||d.sources.find(x=>x.media?.length)||d.sources[0];
      if(!source){
        put($('pubMain'),dsNone('book',W('暂无图文成品','No articles yet'),W('先保存一篇图文或小红书笔记，再制作平台副本','Save an article or note first, then prepare the platform copy'),pubButton(W('成品库','Pieces'),'pubClose()','btn-ok')));
        return;
      }
      return await pubSource(d,source.id);
    }
    await pubTracking(d,selected);
  }catch(e){
    if(!pubLive(d))return;
    put($('pubMain'),dsErr(e.message,"pubOpen('"+mode+"')"));
  }
}
function pubPicker(){
  const d=pubDesk;if(!pubLive(d))return;
  const m=ndsActionStart('publication',W('选择原稿','Choose a work')),host=$('ndsActionBody');
  const field=document.createElement('input');field.type='search';field.placeholder=W('查找标题或成品编号','Title or piece number');field.className='pub-input';
  const rows=document.createElement('div');host.append(field,rows);
  const render=()=>{
    rows.replaceChildren();
    const q=knNameKey(field.value);
    const items=d.sources.filter(x=>!q||knNameKey(x.title+' #'+x.id).includes(q));
    for(const item of items){
      const b=ndsOption(rows,ndsIcon(item.kind==='xhs'?'tiles':'book')+`<span>${esc(item.title)}<small>#${item.id} · ${pubChannel(item.kind)}</small></span>`,()=>{
        if(!ndsActionLive(m)||!pubLive(d))return;
        ndsActionReset();if(item.id!==d.source?.piece_id)pubOpen('package',item.id);
      });
      if(d.source?.piece_id===item.id)b.setAttribute('aria-current','true');
    }
    if(!items.length)rows.textContent=W('没有匹配的原稿','No matching pieces');
  };
  field.oninput=render;render();field.focus();
}
async function pubSource(d,id){
  const [s,details]=await Promise.all([pubApi({action:'source',piece_id:id}),req('/api/pieces/one?id='+id)]);
  if(!pubLive(d))return;
  if(!s.source_key||s.piece_id!==id)throw Error(W('无法读取原稿','Could not load this work'));
  if(!Array.isArray(details?.refs)||details.id!==id)throw Error(W('需重新核对原稿和引用','Reload source and references'));
  d.refs=details.refs;d.source=s;d.original=d.sources.find(x=>x.id===id);
  pubHead(pubButton(pubLabel(id,s.version)+' ⌄','pubPicker()','nds-link')+
    pubButton(W('原稿','Original')+' ↗','pubOpenSource('+id+','+s.version+')','nds-link')+
    pubButton(W('发布跟踪','Publishing'),"pubOpen('performance')",'ghost-pill','list'));
  await pubForm(d,s.drafts[0]?.channel||(s.kind==='xhs'?'xhs':'wechat'));
}
function pubCleanSource(source,refs){
  let text=(source.body||'').replace(/!\[[^\]]*]\([^)]*\)/g,'').trim();
  const phrases=pubPrivatePhrases(refs);
  for(const label of phrases)text=text.replaceAll(label,'');
  // 平台上贴的是纯文字：标题、链接、加粗的记号去掉；「内部依据」那种标题留着记号，下面 pubPrivacy 要认它
  return text.split('\n').map(l=>PUB_INNER.test(l)?l:tkPlain(l)).join('\n').replace(/(?:\n[ \t]*){3,}/g,'\n\n').trim();
}
const PUB_INNER=/^\s*#+\s*(?:内部依据|internal (?:notes|evidence))/i;
function pubPrivatePhrases(refs){
  const terms=(refs||[]).flatMap(x=>[x?.quote,x?.label]).filter(x=>typeof x==='string').map(x=>x.trim()).filter(x=>Array.from(x).length>1);
  return [...new Set(terms)].sort((a,b)=>b.length-a.length);
}
async function pubForm(d,channel){
  if(!pubLive(d)||d.form?.channel===channel)return;
  if(d.form?.dirty&&(!await pubPersist(d,d.form)||!pubLive(d)))return;
  const s=d.source,cacheKey=s.source_key+'/'+channel,stored=s.drafts.find(x=>x.channel===channel);
  const local=pubDrafts.get(cacheKey);
  const initial=s.images.slice().sort((a,b)=>Number(b.role==='cover')-Number(a.role==='cover')).map(x=>x.file);
  const f=d.form=local?.dirty?local:{cacheKey,channel,edit:0,account:'',title:s.title||'',
    body:pubCleanSource(s,d.refs),media:initial,...stored};
  pubDrafts.set(cacheKey,f);
  d.index=0;d.broken.clear();
  const pick=c=>`<button type="button" aria-pressed="${channel===c}" onclick="pubForm(pubDesk,'${c}')">${ndsIcon(c==='xhs'?'tiles':'book')}${pubChannel(c)}</button>`;
  $('pubMain').innerHTML=`<section><h3>${W('发布账号','Publishing account')}</h3>
    <div class="pub-choice">${pick('xhs')}${pick('wechat')}
    <input id="pubAccount" class="pub-input" maxlength="80" value="${esc(f.account)}" placeholder="${W('账号备注（可选）','Account label (optional)')}" aria-label="${W('账号备注','Account label')}"></div></section>
    <section><div class="pub-line"><label for="pubTitle">${W('标题','Title')}</label><small id="pubCount"></small></div>
    <input class="pub-input" id="pubTitle" maxlength="120" value="${esc(f.title)}"></section>
    <section><div class="pub-line"><h3>${W('图片顺序','Image order')}</h3>${pubButton(W('管理图片','Manage images'),'pubManage()','nds-link','tiles')}</div>
    <div id="pubThumbs"></div></section>
    <section><div class="pub-line"><label for="pubBody">${W('正文','Post text')}</label><small>${W('独立副本 · 不改原稿','Separate copy · original stays intact')}</small></div>
    <textarea class="pub-input" id="pubBody" rows="7" maxlength="200000">${esc(f.body)}</textarea></section>`;
  $('pubMain').scrollTop=0;
  $('pubFoot').hidden=false;
  $('pubFoot').innerHTML=`<span id="pubHint" role="status"></span><button type="button" class="nds-link" id="pubSave" onclick="pubPersist(pubDesk,pubDesk.form,true)">${W('保存副本','Save copy')}</button>
    <button type="button" class="btn-ok" id="pubCheck" onclick="pubReview()">${W('发布前核对','Review post')} ${ndsIcon('arrow')}</button>`;
  for(const [id,k] of [['pubTitle','title'],['pubAccount','account'],['pubBody','body']]){
    $(id).oninput=()=>{f[k]=$(id).value;pubEdited(d,f);};
  }
  pubImages();pubPreview(d,f);
}
function pubPrivacy(d,f){
  const text=f.title+'\n'+f.body;
  return /(?:nuttle[:@]|file:\/\/|\/api\/pieces\/media|<!--|^\s*#+\s*(?:内部依据|internal (?:notes|evidence)))/im.test(text)||
    pubPrivatePhrases(d.refs).some(v=>text.includes(v));
}
function pubIssue(d,f){
  if(pubPrivacy(d,f))return W('需移除内部信息、链接或标注','Remove internal details, links or annotations');
  const length=Array.from(f.title.trim()).length,max=f.channel==='xhs'?20:64;
  if(!length)return W('尚未填写标题','Add a title');
  if(length>max)return W('标题超出 ','Title exceeds limit by ')+(length-max)+zu(' 字');
  if(!f.body.trim())return W('尚未填写正文','Add text');
  if(f.media.some(x=>d.broken.has(x)))return W('需修复或移除缺失图片','Repair or remove missing images');
  return '';
}
function pubStatus(d,f,tip=''){
  if(!pubLive(d)||d.form!==f)return;
  const issue=pubIssue(d,f),el=$('pubHint');
  el.textContent=tip||issue||f.error||(f.pending?W('保存中…','Saving…'):f.dirty?W('尚未保存','Unsaved'):f.id?W('副本已保存','Copy saved'):W('内部依据已排除','Internal sources excluded'));
  el.classList.toggle('pub-error',!!issue||!!f.error);
  $('pubCheck').disabled=!!issue||!!f.linking;
  $('pubSave').disabled=!!f.pending||!!f.linking;
  const length=Array.from(f.title.trim()).length,max=f.channel==='xhs'?20:64;
  $('pubCount').textContent=length+' / '+max+zu(' 字');
  $('pubCount').classList.toggle('pub-error',length>max);
}
function pubEdited(d,f){
  if(!pubLive(d)||d.form!==f)return;
  f.edit++;f.dirty=true;f.error='';
  pubPreview(d,f);
  clearTimeout(d.saveTimer);d.saveTimer=setTimeout(()=>pubPersist(d,f),850);
}
function pubPayload(d,f){
  return {piece_id:d.source.piece_id,source_key:d.source.source_key,channel:f.channel,account:f.account,
    title:f.title,body:f.body,media:[...f.media],id:f.id,rev:f.rev};
}
async function pubPersist(d,f,force=false){
  if(!d||!f||d.gen!==teamPageGeneration||smp||teamNeedsReopen||f.linking)return false;
  clearTimeout(d.saveTimer);
  if(f.pending){
    const ok=await f.pending;
    if(!ok)return false;
    if(!f.dirty)return true;
    return pubPersist(d,f);
  }
  if(!force&&!f.dirty)return true;
  const edit=f.edit;
  const payload=pubPayload(d,f);
  f.pending=pubApi({...payload,action:'save'}).then(res=>{
    if(!(res.id>0&&res.rev>0))throw Error(W('保存未确认','Save not confirmed'));
    f.id=res.id;f.rev=res.rev;f.error='';f.dirty=edit!==f.edit;
    const copy={...payload,id:f.id,rev:f.rev};
    d.source.drafts=[copy,...d.source.drafts.filter(x=>x.channel!==f.channel)];
    return true;
  }).catch(e=>{f.error=e.message;f.dirty=true;return false;}).finally(()=>{
    f.pending=null;pubStatus(d,f);
    if(f.dirty&&!f.error&&d.gen===teamPageGeneration&&pubDrafts.get(f.cacheKey)===f)pubPersist(d,f);
  });
  pubStatus(d,f);
  return f.pending;
}
function pubImage(d,file){
  const img=document.createElement('img');
  img.alt=file;img.draggable=false;
  img.onerror=()=>{
    if(pubLive(d)&&img.isConnected&&d.form){d.broken.add(file);img.classList.add('pub-broken');pubStatus(d,d.form);}
  };
  img.src=pubMedia(d.source.piece_id,file);
  return img;
}
function pubImages(){
  const d=pubDesk;if(!pubLive(d))return;
  const f=d.form,host=$('pubThumbs');
  host.replaceChildren();
  if(!f.media.length){
    const p=document.createElement('p');p.textContent=d.source.images.length?W('未选择图片。可在管理图片中重新加入。','No images selected. Restore them under Manage images.'):W('原稿未附图片，可先准备文案','No images attached. You can prepare the text first.');host.append(p);
  }
  for(const [i,file] of f.media.entries()){
    const item=document.createElement('div');host.append(item);
    const focus=ndsOption(item,`<small>${i?i+1:W('封面','Cover')}</small>`,()=>{d.index=i;pubPreview(d,f);});
    focus.setAttribute('aria-pressed',String(d.index===i));
    ndsLabel(focus,W('预览 ','Preview ')+file);
    focus.prepend(pubImage(d,file));
    const nav=document.createElement('div');item.append(nav);
    for(const [n,label,icon] of [[i-1,W('前移','Earlier'),'back'],[0,W('设封面','Cover'),''],[i+1,W('后移','Later'),'next']]){
      const b=ndsOption(nav,icon?ndsIcon(icon):label,()=>{
        f.media.splice(n,0,f.media.splice(i,1)[0]);d.index=n;
        pubImages();pubEdited(d,f);
        $('pubThumbs').children[n]?.querySelector('button')?.focus();
      });
      b.disabled=n<0||n>=f.media.length||n===i;
      ndsLabel(b,file+' · '+label);
    }
  }
}
function pubPreview(d,f){
  if(!pubLive(d)||d.form!==f)return;
  const info=[pubChannel(f.channel),f.account,f.media.length?(d.index+1)+'/'+f.media.length:''].filter(Boolean).join(' · ');
  const side=$('pubSide');
  const blocked=pubPrivacy(d,f);
  if(!side.querySelector('#pubPreviewLabel')||blocked!==d.blocked||d.previewForm!==f){
    d.blocked=blocked;d.previewForm=f;
    side.innerHTML=`<div class="pub-line"><b>${W('读者预览','Reader preview')}</b><small id="pubPreviewLabel"></small></div>`+
      (blocked?`<p class="pub-error">${W('正文可能含内部信息。修订后再预览。','Remove internal information before previewing.')}</p>`:
      `<article translate="no" class="pub-paper ${f.channel==='wechat'?'pub-letter':''}"><h2></h2><div id="pubCover"></div><p></p></article>`);
  }
  $('pubPreviewLabel').textContent=info;
  if(!blocked){
    const cover=$('pubCover'),name=f.media[d.index]||'';
    cover.hidden=!name;
    if(cover.dataset.image!==name||cover.dataset.count!==String(f.media.length)){
      cover.replaceChildren();cover.dataset.image=name;cover.dataset.count=String(f.media.length);
      if(name)cover.append(pubImage(d,name));
      if(f.media.length>1){
        const next=ndsOption(cover,ndsIcon('next'),()=>{d.index=(d.index+1)%f.media.length;pubPreview(d,f);});
        ndsLabel(next,W('下一张图片','Next image'));
      }
    }
    side.querySelector('h2').textContent=f.title;
    side.querySelector('p').textContent=f.body;
  }
  $('pubThumbs').querySelectorAll(':scope>div>button').forEach((b,i)=>b.setAttribute('aria-pressed',String(d.index===i)));
  pubStatus(d,f);
}
function pubManage(){
  const d=pubDesk;if(!pubLive(d))return;
  const f=d.form,m=ndsActionStart('publication',W('管理图片','Manage images'));
  const host=$('ndsActionBody');
  host.innerHTML=`<p>${W('移除图片只改这份物料。原稿中的图片和文件都会保留。','Removing an image only changes this copy. Original files stay in place.')}</p>`;
  const display=()=>{
    host.querySelectorAll('button:not([data-folder])').forEach(b=>b.remove());
    const show=host.querySelector('[data-folder]');
    for(const image of d.source.images){
      const file=image.file,kept=f.media.includes(file);
      const b=ndsOption(host,`<span>${esc(image.name||file)}</span>${kept?W('移除','Remove'):W('加入','Add')}`,()=>{
        if(!pubLive(d)||!ndsActionLive(m))return;
        if(kept)f.media=f.media.filter(x=>x!==file);else{f.media.push(file);d.broken.delete(file);}
        d.index=0;pubImages();pubEdited(d,f);display();
      });
      b.prepend(pubImage(d,file));
      if(show)host.insertBefore(b,show);
    }
    if(!d.source.images.length)host.append(W('原稿中暂无图片','No images attached to this work'));
  };
  display();
  if(d.source.images.length)ndsOption(host,ndsIcon('folder')+W('在文件夹中显示','Show in folder'),()=>{
    const file=d.source.images[0].file;
    if(pubLive(d)&&ndsActionLive(m))postT('/api/open',{path:'pieces/'+d.source.piece_id+'/'+file});
  }).dataset.folder='';
}
function pubValidLink(value){
  try{
    const text=value.trim(),x=new URL(text);
    return /^https?:\/\//i.test(text)&&!/\s/u.test(text)&&x.hostname.includes('.')&&!x.username&&!x.password;
  }catch{return false;}
}
function pubReview(){
  const d=pubDesk;
  if(!pubLive(d)||pubIssue(d,d.form))return;
  const f=d.form,m=ndsActionStart('publication',W('发布前核对','Review before posting'));
  const host=$('ndsActionBody'),foot=$('ndsActionTools');
  const live=()=>pubLive(d)&&ndsActionLive(m)&&d.form===f;
  host.innerHTML=`<small>${esc([pubChannel(f.channel),f.account,pubLabel(d.source.piece_id,d.source.version)].filter(Boolean).join(' · '))}</small>
    <h3>${esc(f.title)}</h3><p>${f.media.length?W('图片 ','Images ')+f.media.length+' · '+W('封面 ','Cover ')+esc(f.media[0]):W('仅文案','Text only')}</p>
    <p>${W('核对文案与图片，在平台发布后回填链接','Check text and images, publish on the platform, then save its link here')}</p>
    <label>${W('已发布的链接','Published link')}<input id="pubUrl" type="url" class="pub-input" placeholder="https://"></label>
    <p class="pub-error" id="pubLinkError" role="alert"></p>`;
  foot.hidden=false;
  const copy=ndsOption(foot,ndsIcon('copy')+W('只复制文案','Copy text only'),async()=>{
    if(!live()||pubIssue(d,f))return;
    const text=f.title+'\n\n'+f.body;
    try{
      await navigator.clipboard.writeText(text);
      if(live()){ndsActionReset();toast(W('已复制文案，尚未发布','Copied. Not posted.'));}
    }catch{
      if(!live())return;
      const area=document.createElement('textarea');area.readOnly=true;area.rows=8;area.value=text;area.className='pub-input';
      host.replaceChildren(W('选择文案后按 Ctrl C','Select and press Ctrl C'),area);foot.hidden=true;area.select();
    }
  });
  const button=ndsOption(foot,W('保存关联','Save link'),async()=>{
    if(!live()||!pubValidLink(input.value)||pubIssue(d,f)||f.linking)return;
    const url=input.value.trim();
    button.disabled=input.disabled=copy.disabled=true;
    try{
      if(!await pubPersist(d,f)||!live())throw Error(f.error||W('需重新核对副本','Review the draft again'));
      f.linking=true;
      const res=await pubApi({...pubPayload(d,f),action:'link',url,confirmed:true});
      if(!res.linked)throw Error(W('未确认保存，需刷新后核对','Refresh to check whether the link was saved'));
      pubDrafts.delete(f.cacheKey);
      if(d.source)d.source.drafts=d.source.drafts.filter(x=>x.id!==f.id);
      if(live()){ndsActionReset();pubOpen('performance',null,'kit:'+res.id);}
      else if(pubLive(d)&&d.form===f)pubOpen('package',d.source.piece_id);
    }catch(e){
      if(live()){$('pubLinkError').textContent=e.message;input.disabled=copy.disabled=button.disabled=false;}
    }finally{f.linking=false;}
  });
  button.className='btn-ok';
  const input=$('pubUrl');
  input.oninput=()=>{
    button.disabled=!pubValidLink(input.value);
    $('pubLinkError').textContent=input.value.trim()&&button.disabled?W('需填写完整的网页链接','Enter the full web address'):'';
  };
  input.oninput();input.focus();
}
function pubKey(t){return t.kind+':'+t.id;}
// 发到哪儿看链接：文章不一定发在公众号；直接标成已发布的那篇没记下是哪一版，不写版本
function pubPlace(t){
  let h='';try{h=new URL(t.url).hostname.replace(/^www\./,'');}catch{}
  return !h?pubChannel(t.channel):/(^|\.)xiaohongshu\.com$/.test(h)?pubChannel('xhs'):h==='mp.weixin.qq.com'?pubChannel('wechat'):h==='scys.com'?W('生财有术','Shengcai Youshu'):platOf(h)?.label||h;
}
function pubDisplay(t){
  return [pubPlace(t),t.account,t.kind==='kit'&&W('第 ','v')+t.version+zu(' 版'),t.title,'#'+t.id].filter(Boolean).join(' · ');
}
async function pubTracking(d,selected){
  const r=await pubApi({action:'list'});
  if(!pubLive(d))return;
  if(!Array.isArray(r.items))throw Error(W('暂时无法读取发布记录','Publication list unavailable'));
  d.records=r.items;
  const t=d.records.find(x=>pubKey(x)===selected)||d.records[0];
  pubHead(pubButton(W('图文物料','Article assets'),"pubOpen('package',pubDesk.post?.piece_id)",'ghost-pill','tiles'));
  $('pubFoot').hidden=true;
  if(!t){
    put($('pubMain'),dsNone('book',W('暂无发布记录','No publications yet'),W('在图文物料中关联已发布链接，或将成品标记为已发布','Save a post link in Article assets, or mark a piece as published'),pubButton(W('图文物料','Article assets'),"pubOpen('package')",'btn-ok')));
    $('pubSide').textContent=W('获得真实读数后显示每日采集明细','Daily details will appear when measurements arrive');
    return;
  }
  await pubSelect(d,pubKey(t));
}
async function pubSelect(d,key){
  const t=d.records.find(x=>pubKey(x)===key);
  if(!t||!pubLive(d))return;
  d.post=t;d.day='';d.metric='views';d.rows=[];
  const seq=++d.seq;
  const match=()=>pubLive(d)&&d.seq===seq;
  $('pubMain').innerHTML=`<div class="pub-line"><h3>${W('发布记录','Publication')}</h3><small>${t.kind==='kit'?W('手动关联','Linked manually'):W('已发成品','Published pieces')}</small></div>
    <nt-select id="pubHistory" class="pub-input" aria-label="${W('发布记录','Publication')}" onchange="pubSelect(pubDesk,this.value)">${d.records.map(x=>`<option value="${pubKey(x)}" ${x===t?'selected':''}>${esc(pubDisplay(x))}</option>`).join('')}</nt-select>
    <div class="pub-entry">
    ${t.cover?`<img src="${pubMedia(t.piece_id,t.cover)}" alt="" onerror="this.hidden=true">`:''}
    <div><b translate="no">${esc(t.title)}</b><small translate="no" title="${esc(t.url)}">${esc(t.url||W('未关联链接','No link'))}</small></div>
    ${pubButton(t.url?W('更正链接','Edit link'):W('关联链接','Add link'),'pubUrlEdit(false)','nds-link')}
    ${t.url?pubButton(W('解除关联','Unlink'),'pubUrlEdit(true)','nds-link'):''}</div>
    <div id="pubPlot"></div>`;
  $('pubSide').innerHTML=tmLoadingState();
  try{
    const result=await pubApi({action:'timeline',id:t.id,kind:t.kind});
    if(!match())return;
    if(!Array.isArray(result.rows)||result.rev!==t.rev||result.url!==t.url)throw Error(W('记录已变化，需重新核对','Publication changed. Review again.'));
    d.rows=result.rows;
    pubPlot(d);
  }catch(e){
    if(!match())return;
    const box=document.createElement('div');$('pubSide').replaceChildren(box);
    errIn(box,e.message);
    ndsOption(box,W('重新读取','Reload'),()=>pubTracking(d,key)).className='nds-link';
  }
}
function pubPlot(d,key=d.metric){
  if(!pubLive(d))return;
  const t=d.post,rows=d.rows;
  const columns=[['views',W('阅读','Views')],['collects',W('收藏','Saves')],...PC_M.filter(([k])=>k!=='views'&&k!=='collects'&&rows.some(x=>pcVal(x.data?.[k])!=null)).map(([k,l])=>[k,L(l)])];
  const groups=new Map();
  for(const x of rows){
    if(!groups.has(x.day))groups.set(x.day,[]);
    groups.get(x.day).push(x);
  }
  const dayLabel=fmtYmd;
  const observed=[...groups.keys()].sort();
  if(observed.length>1){
    const start=Date.parse(observed[0]),end=Date.parse(observed.at(-1));
    // Leave gaps visible even on days with no sample at all. Bound long histories.
    if(Number.isFinite(start)&&Number.isFinite(end)&&end-start<366*86400000){
      for(let at=start+86400000;at<end;at+=86400000){
        const day=new Date(at).toISOString().slice(0,10);
        if(!groups.has(day))groups.set(day,[]);
      }
    }
  }
  if(!columns.some(c=>c[0]===key))key='views';
  const dayValue=day=>pcVal(groups.get(day).at(-1)?.data?.[key]);
  const days=[...groups.keys()].sort();
  const total=days.filter(day=>dayValue(day)!=null).length;
  const peak=Math.max(1,...days.map(day=>dayValue(day)||0));
  d.metric=key;
  if(!groups.has(d.day))d.day=days.at(-1)||'';
  const metric=columns.find(x=>x[0]===key)?.[1];
  const buttons=columns.map(([k,name])=>`<button type="button" aria-pressed="${key===k}" onclick="pubPlot(pubDesk,'${k}')">${name}</button>`).join('');
  const bars=days.map(day=>{
    const value=dayValue(day);
    const tag=value==null?W('缺测','Missing'):indNum(value);
    return `<button type="button" title="${esc(day+' · '+metric+' · '+(value??tag))}" aria-pressed="${d.day===day}" onclick="pubDesk.day=${jsq(day)};pubPlot(pubDesk)">
      <b>${esc(tag)}</b><span>${value==null?'':`<i style="height:${Math.max(0,value/peak*100)}%"></i>`}</span><small>${esc(dayLabel(day))}</small></button>`;
  }).join('');
  $('pubPlot').innerHTML=`<div class="pub-line"><h3>${W('每日表现','Daily performance')}</h3><div class="pub-choice">${buttons}</div></div>
    <p>${zu('共 ')+rows.length+W(' 条快照 · ',' samples · ')+total+W(' 天有读数。同一天取最后一次，缺测不记作零。',' days with data. The last sample each day is shown. Gaps are left blank.')}</p>
    ${days.length?`<div class="pub-bars">${bars}</div>`:`<p class="pub-empty">${W('暂无读数，等待首条采集记录','Waiting for the first measurement')}</p>`}`;
  const selected=$('pubPlot').querySelector('.pub-bars [aria-pressed=true]');
  if(selected&&selected.parentElement.scrollWidth>selected.parentElement.clientWidth)selected.parentElement.scrollLeft=selected.offsetLeft-selected.parentElement.offsetLeft-selected.parentElement.clientWidth/2+selected.offsetWidth/2;
  const group=groups.get(d.day)||[];
  const label=at=>new Date(at*1000).toLocaleTimeString(LANG==='en'?'en-GB':'zh-CN',{hour:'2-digit',minute:'2-digit',hour12:false});
  const view=group.map(x=>`<tr><td>${esc(label(x.at))}</td>${columns.map(([k])=>`<td>${pcVal(x.data?.[k])??'—'}</td>`).join('')}</tr>`).join('');
  const inspect=`pubOpenSource(${t.piece_id},${t.version})`;
  $('pubSide').innerHTML=`<div class="pub-line"><h2>${W('采集明细','Samples')}</h2><span title="${esc(d.day)}">${esc(dayLabel(d.day))}</span></div>
    <div class="pub-paper pub-table">
      ${group.length?`<table><thead><tr><th>${W('时间','Time')}</th>${columns.map(([,name])=>`<th>${name}</th>`).join('')}</tr></thead><tbody>${view}</tbody></table>
        <p>${W('图中采用 ','Chart uses the ')+label(group.at(-1).at)+W(' 的读数。',' reading.')}</p>`:`<p>${d.day?W('这一天没有采集到数据','No data for this day'):W('选择有快照的日期后可查看每次读数','Choose a date with data to inspect individual readings')}</p>`}
    </div>
    ${pubButton(W('回看','Open ')+pubLabel(t.piece_id,t.version)+' ↗',inspect,'nds-link')}
    ${t.kind==='piece'?pubButton(W('对标与复盘','Benchmarks & review'),`pubOpenSource(${t.piece_id},null,true)`,'nds-link'):''}`;
}
function pubUrlEdit(off){
  const d=pubDesk;
  if(!pubLive(d))return;
  const t=d.post;
  const m=ndsActionStart('publication',off?W('解除关联','Unlink'):W('更正链接','Update link'));
  const host=$('ndsActionBody'),foot=$('ndsActionTools');
  host.innerHTML=`<p>${esc(pubDisplay(t))}</p>${off?`<p>${W('解除链接后，快照和原稿都会保留','Unlink this address? The original and its readings will be kept.')}</p>`:
    `<label>${W('新链接','New link')}<input type="url" id="pubCorrection" class="pub-input" placeholder="https://" value="${esc(t.url)}"></label>`}<p class="pub-error" role="alert" id="pubCorrectionError"></p>`;
  foot.hidden=false;
  ndsOption(foot,W('取消','Cancel'),ndsActionReset);
  const input=$('pubCorrection');
  const button=ndsOption(foot,off?W('确认解除','Confirm unlink'):W('保存链接','Save link'),async()=>{
    if(!pubLive(d)||d.post!==t||!ndsActionLive(m))return;
    button.disabled=true;if(input)input.disabled=true;
    try{
      const ok=await pubApi({action:'url',kind:t.kind,id:t.id,rev:t.rev,before:t.url,url:off?'':input.value.trim(),confirmed:true});
      if(!pubLive(d)||!ndsActionLive(m))return;
      if(!ok?.ok)throw Error(W('未确认更改','Update not confirmed'));
      ndsActionReset();await pubTracking(d,pubKey(t));
      if(t.kind==='piece')pcLoad(pc.cur?.id);
    }catch(e){
      if(ndsActionLive(m)){$('pubCorrectionError').textContent=e.message;button.disabled=false;if(input)input.disabled=false;}
      else if(pubLive(d))toast(e.message);
    }
  });
  button.className='btn-ok';
  if(input){
    input.oninput=()=>{
      const value=input.value.trim(),duplicate=d.records.some(x=>x!==t&&x.url&&x.url===value);
      button.disabled=duplicate||!pubValidLink(value)||value===t.url;
      $('pubCorrectionError').textContent=duplicate?W('此链接已关联其他记录','Already linked to another publication'):value&&!pubValidLink(value)?W('需检查链接格式','Check the URL'):'';
    };
    input.oninput();input.select();
  }
}
