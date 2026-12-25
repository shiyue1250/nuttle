// 设置：目录六组。组件、企业服务这些二级页不进目录：标题栏写页名、左上角返回，目录仍亮着它所在的那一组
const ndsGroups = [
  ['scLook','palette','外观','Appearance'],['scAcct','users','账号与团队','Account & team'],['scAi','bot','AI','AI'],
  ['scCap','download','采集','Capture'],['scPhone','phone','设备与备份','Devices & backup'],['devTools','help','关于','About']
];
const SC_IN = {
  profile:['scAcct','身份与空间','Identity & space'],enterprise:['scAcct','企业服务','Enterprise services'],
  diagnose:['scCap','采集诊断','Capture diagnostics'],folders:['scPhone','目录与 WebDAV','Folders & WebDAV'],delivery:['scPhone','外发与导出','Delivery and export'],
  scComp:['devTools','组件','Components'],feedback:['devTools','问题反馈','Feedback'],advanced:['devTools','高级接口','Advanced interfaces']
};
let scIn='';
function scPlace(id,key='') {
  scIn=SC_IN[key]?key:'';
  const own=scIn?SC_IN[scIn][0]:id;
  for(const a of $('scNav').children){
    const on=a.dataset.g===own;
    a.classList.toggle('act',on);on?a.setAttribute('aria-current','page'):a.removeAttribute('aria-current');
  }
  $('scTitle').textContent=scIn?L(SC_IN[scIn].slice(1)):L(['设置','Settings']);
  $('page-sc').classList.toggle('sc-in',!!scIn);
  $('scRecheck').hidden=id!=='scComp';
  if(view==='sc')ndsTrailSync();
}
// 来源一行一个：只有一项的直接开关，有几项的进去分别开（一个总开关会把原来关着的也打开）
function scSrcDraw() {
  if(!PLATS)return;
  const inst=PLATS.platforms.filter(p=>p.installed),why=new Map(pfAttention(inst).map(a=>[a.p.id,a.why]));
  $('scSrcN').textContent=inst.length;
  put($('scSrcs'),[...inst,...PLATS.platforms.filter(p=>!p.installed)].map(p=>{
    const n=p.parts.filter(m=>m.installed&&m.enabled).length,go=`onclick="pfGo(${jsq(p.id)})"`;
    return `<div class="set-row"><button type="button" class="sc-src" ${go}>${pfIco(p)}<span translate="no">${esc(LP(p.name))}</span></button>
      ${why.has(p.id)?`<span class="stt bad">${esc(why.get(p.id))}</span>`:''}
      ${mkBusy===p.id?`<span class="set-v">${W('处理中…','Working…')}</span>`:!p.installed?`<button type="button" class="ghost-pill" onclick="pfInstall(${jsq(p.id)})">${W('连接','Connect')}</button>`
        :p.parts.length>1||p.parts[0].local==='wechat-chat'?`<button type="button" class="sc-n num" ${go}>${n} / ${p.parts.length}</button>`:pfSw(p,p.parts[0])}</div>`;
  }).join('')+catalogArchives().map(x=>`<button type="button" class="set-row" onclick="sideOpen(${jsq(x.name)})"><span class="set-k">${appIco(appOf(x.platform,x.entity))}<span translate="no">${esc(srcLabel(x))}</span></span>
    <span class="set-v num">${x.n.toLocaleString()} · ${W('仅历史','History only')}</span></button>`).join(''));
}
// 设置里的每一行都能在搜索里直接找到：整行可点的直接打开，其余跳到那一行
const scFind=()=>[...document.querySelectorAll('#page-sc .sc-grp .set-row:not([hidden])>.set-k')]
  .filter(k=>!(k.closest('.own-only')&&document.documentElement.classList.contains('ent-space'))).map(k=>{
    const row=k.parentNode,g=row.closest('.sc-grp').id;
    return [L(['设置','Settings'])+' · '+k.firstChild.textContent.trim(),row.dataset.search||'',()=>{
      tab('sc');if(view!=='sc')return;
      scGo(g,false,ndsRowDetail(row));
      if(row.matches('button'))return row.click();
      row.tabIndex=-1;row.focus({preventScroll:true});row.scrollIntoView({block:'center'});
    }];
  });
// 外观：选了就生效，记在本机
const ndsSizes=[15,16,17,19,21],ndsViewKey='nuttle.display.v1';
function ndsSaved() {
  let size=17,theme='';
  try{
    const t=localStorage.getItem('theme'),n=JSON.parse(localStorage.getItem(ndsViewKey)||'{}')?.size;
    if(t==='linen'||t==='night')theme=t;
    if(ndsSizes.includes(n))size=n;
  }catch{}
  return {theme,size};
}
function ndsPick(key,value) {
  if(key==='theme')themeSet(value);
  else try{localStorage.setItem(ndsViewKey,JSON.stringify({size:value}));}
  catch{return toast(L(['未能保存，检查本机存储后重试','Could not save. Check local storage and retry.']));}
  ndsUpdateDisplay();
}
function ndsUpdateDisplay() {
  const data=ndsSaved(),root=document.documentElement;
  root.style.setProperty('--nds-reading',data.size+'px');
  const dark=data.theme?data.theme==='night':matchMedia('(prefers-color-scheme: dark)').matches;
  if(root.dataset.theme!==(dark?'night':'linen'))root.dataset.theme=dark?'night':'linen';
  for(const group of document.querySelectorAll('.nds-choices[data-option]'))
    for(const b of group.children)b.setAttribute('aria-pressed',String(b.dataset.value===String(data[group.dataset.option])));
}
async function langPick(btn,next) {
  if(next===LANG)return;
  if(await askPop(btn,{input:false,title:W('更改应用语言？','Change app language?'),msg:W('整个界面会重新载入，需先保存工作','The app will reload. Save your work first.'),
    ok:W('更改并重新载入','Change and reload')})!==null)setLang(next);
}
function ndsInitSettings() {
  for(const [id,icon,zh,en] of ndsGroups){
    const a=document.createElement('a');a.dataset.g=id;a.role='button';a.tabIndex=0;a.onclick=()=>scGo(id);
    a.innerHTML=ndsIcon(icon)+'<span>'+esc(L([zh,en]))+'</span>';$('scNav').append(a);
    $(id).querySelector('h2').textContent=L([zh,en]);
  }
  const add=(box,key,value,html)=>{
    const b=document.createElement('button');b.type='button';b.dataset.value=value;b.innerHTML=html;b.onclick=()=>ndsPick(key,value);box.append(b);
  };
  for(const [v,k,zh,en] of [['linen','day','浅色','Light'],['night','night','深色','Dark'],['','auto','跟随系统','System']])
    add($('thSeg'),'theme',v,`<span class="lk-pv ${k}" aria-hidden="true"><i></i><i><b></b><b></b><b></b></i></span>`+esc(L([zh,en])));
  for(const n of ndsSizes)add($('ndsReadLine').querySelector('.nds-choices'),'size',n,n);
  $('ndsLang').children[LANG==='en'?1:0].setAttribute('aria-pressed','true');
  $('ndsSample').textContent=L(['广播报出下一站，车轮碾过地砖的缝隙。他们隔着车窗，谁也没有先挥手。','The next stop comes over the speaker. Wheels rattle over tile. Neither waves first.']);
  window.addEventListener('storage',e=>{if(e.key===ndsViewKey||e.key==='theme')ndsUpdateDisplay();});
  ndsUpdateDisplay();
  scGo('scLook');
}
