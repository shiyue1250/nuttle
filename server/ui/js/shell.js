// 平台清单先到，首页、侧栏才能按平台归类
// NDS 25–27. Navigation uses the same live controls and workspace as the pages.
const ndsGlyphs = {
  bin:'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6',
  quote:'M10 5H4a1 1 0 0 0-1 1v7h4c0 2-1 4-3 5v2c4-1 6-4 6-8V5ZM21 5h-6a1 1 0 0 0-1 1v7h4c0 2-1 4-3 5v2c4-1 6-4 6-8V5Z',
  office:'M6 21V3h12v18M6 9H2v12h20V9h-4M10 7h1m3 0h.1M10 11h1m3 0h.1M10 15h1m3 0h.1M11 21v-3h2v3',
  cloud:'M7 19h11a4 4 0 0 0 .5-8 7 7 0 0 0-13-2 5 5 0 0 0 1.5 10Z',
  scanner:'M3 8V4h5m8 0h5v4M3 16v4h5m8 0h5v-4M15 11a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0m-1 3 3 3',
  folders:'M9 20H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h6l3 3h7a2 2 0 0 1 2 2v3M12 16a5 5 0 0 1 9-1m0-3v4h-4m4 3a5 5 0 0 1-9 0m0 3v-4h4',
  circlePlay:'M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M10 8l6 4-6 4z',
  pause:'M8 5v14m8-14v14',
  audio:'M3 9h4l5-4v14l-5-4H3ZM16 8a6 6 0 0 1 0 8m3-11a10 10 0 0 1 0 14',
  muted:'M3 9h4l5-4v14l-5-4H3ZM16 9l6 6m0-6-6 6',
  shield:'M12 3 3.5 6.7v5.7c0 4.1 3.8 7.5 8.5 9.1 4.7-1.6 8.5-5 8.5-9.1V6.7L12 3Zm-3.7 9 2.5 2.5 4.9-5',
  fork:'M3 4h6v6H3zM15 14h6v6h-6zM6 10v4q0 3 3 3h6M10 7h5q3 0 3 3v4',
  reply:'m9 5-6 6 6 6M4 11h9c5 0 7 3 7 8',
  keep:'M6 3h12v18l-6-4-6 4zM9 9h6m-3-3v6',
  copy:'M9 8h11v13H9zM5 16H3V3h11v2',
  previous:'m7 3-4 4 4 4M3 7h16M17 13l4 4-4 4M5 17h16',
  talks:'M3 4h12v9H8l-5 4zM18 9h3v12l-5-4h-6v-1',
  type:'M5 7V4h14v3 M12 4v16 M9 20h6',
  tiles:'M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z',
  list:'M4 6h.2M4 12h.2M4 18h.2M8 6h12M8 12h12M8 18h12',
  calendar:'M4 5h16v16H4z M8 3v4m8-4v4M4 10h16M8 14h.3m3.7 0h.3m3.7 0h.3M8 17h.3m3.7 0h.3',
  inbox:'M3 12l4-7h10l4 7v7H3z M3 12h5l2 3h4l2-3h5',
  alert:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M12 8v5m0 3h.1',
  play:'M4 5h16v14H4zM10 9l4 3-4 3z',
  tri:'M9 6.5v11l8.5-5.5z',mail:'M4 5.5h16v13H4zM4.5 6.5 12 12.5l7.5-6',doc:'M6 3.5h8l4 4v13H6zM9 11h6M9 15h6',image:'M5 4h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2V6q0-2 2-2M10 9.5a1.5 1.5 0 1 1-3 0 1.5 1.5 0 0 1 3 0M21 16l-5-5-9 9',go:'M9 6h9v9M18 6 7 17',
  star:'M12 4l2.4 5.1 5.6.7-4.1 3.8 1.1 5.6-5-2.8-5 2.8 1.1-5.6L4 9.8l5.6-.7z',
  clip:'M20 11 11 20a6 6 0 0 1-8-8l10-10a4 4 0 0 1 6 6L9 18a2 2 0 0 1-3-3l9-9',
  up:'M12 20V4m-7 7 7-7 7 7', top:'M5 4h14M12 20V9m-6 6 6-6 6 6', panel:'M3 4h18v16H3zM14 4v16',
  download:'M12 3v12m-5-5 5 5 5-5M3 14v6h18v-6',
  arrow:'M4 12h16m-7-7 7 7-7 7', lock:'M6 11h12v9H6zM8 11V8a4 4 0 0 1 8 0v3', next:'m9 5 7 7-7 7',
  edit:'M4 16 16 4l4 4L8 20H4zM13 7l4 4M12 20h9',
  add:'M12 5v14M5 12h14', close:'M5 5l14 14M5 19 19 5',
  expand:'M9 4H4v5m11-5h5v5M4 15v5h5m6 0h5v-5',
  chat:'M20 14a4 4 0 0 1-4 4H9l-5 3V7a4 4 0 0 1 4-4h8a4 4 0 0 1 4 4zM8 9h8m-8 4h5',
  person:'M19 21v-2a7 7 0 0 0-14 0v2 M16 7a4 4 0 1 1-8 0a4 4 0 1 1 8 0',
  swap:'m8 8 4-4 4 4m-8 8 4 4 4-4', back:'M20 12H4m7-7-7 7 7 7',
  search:'M18 10.5a7.5 7.5 0 1 1-15 0a7.5 7.5 0 1 1 15 0M16 16l5 5',
  moon:'M20.5 13.5A8.8 8.8 0 1 1 10.5 3a7 7 0 0 0 10 10.5Z',
  sun:'M17 12a5 5 0 1 1-10 0 5 5 0 0 1 10 0M12 1v2m0 18v2M1 12h2m18 0h2M4 4l1.5 1.5m13 13L20 20m0-16-1.5 1.5m-13 13L4 20',
  database:'M21 5c0 4-18 4-18 0s18-4 18 0v14c0 4-18 4-18 0V5m0 7c0 4 18 4 18 0',
  more:'M5 12h.1m6.9 0h.1m6.9 0h.1',
  layers:'m2 7 10-5 10 5-10 5L2 7m0 5 10 5 10-5M2 17l10 5 10-5',
  book:'M12 5C7 2 3 4 2 4v15s6-2 10 1c4-3 10-1 10-1V4s-5-2-10 1v15',
  palette:'M12 2a10 10 0 1 0 0 20c3 0 1-3 1-4a3 3 0 0 1 3-3h2c3 0 4-2 4-4 0-5-5-9-10-9ZM7 9h.1m4-3h.1m5 2h.1M6 14h.1',
  layout:'M4 3h16q2 0 2 2v14q0 2-2 2H4q-2 0-2-2V5q0-2 2-2M2 9h20M8 9v12',
  users:'M16 21v-2q0-4-4-4H6q-4 0-4 4v2M13 7a4 4 0 1 1-8 0a4 4 0 0 1 8 0m4-3a4 4 0 0 1 0 7m2 4q3 1 3 4v2',
  bot:'M6 7h12q2 0 2 2v9q0 2-2 2H6q-2 0-2-2V9q0-2 2-2M9 3h3v4M1 13h3m16 0h3M9 12v3m6-3v3',
  folder:'M2 18V6q0-2 2-2h5l2 3h9q2 0 2 2v9q0 2-2 2H4q-2 0-2-2',
  folderOpen:'M2 18V6q0-2 2-2h5l2 3h7q2 0 2 2v2M2.4 19.2 5.6 12q.4-1 1.5-1H21q1.7 0 1 1.6l-2.6 6.2q-.5 1.2-1.8 1.2H4q-2 0-2-2',
  phone:'M7 2h10q2 0 2 2v16q0 2-2 2H7q-2 0-2-2V4q0-2 2-2M11 18h2',
  send:'M2 11 22 2l-8 20-3-8-9-3Zm9 3L22 2',
  sliders:'M3 7h3m5 0h10M3 17h10m5 0h3M11 7a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Zm7 10a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Z',
  paneIn:'M4 3h16q2 0 2 2v14q0 2-2 2H4q-2 0-2-2V5q0-2 2-2M15 3v18M8 9l3 3-3 3',
  reset:'M3 4v6h6M3 10a9 9 0 1 1 1 7', check:'m5 12 4 4L19 6',down:'m6 9 6 6 6-6',
  boxes:'m12 2 9 5v10l-9 5-9-5V7l9-5M3 7l9 5 9-5m-9 5v10',
  code:'M7 7l-5 5 5 5m10-10 5 5-5 5M14 4l-4 16',
  help:'M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M9 9a3 3 0 1 1 5 2l-2 2v1m0 3h.1',
  gear:'M15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.01a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51h.01a1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.01a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z',board:'M5.500 4h13A2.500 2.500 0 0 1 21 6.500v11a2.500 2.500 0 0 1-2.500 2.500h-13A2.500 2.500 0 0 1 3 17.500v-11A2.500 2.500 0 0 1 5.500 4zM9 4v16M15 4v16',shelf:'M5.500 4h13A2.500 2.500 0 0 1 21 6.500v11a2.500 2.500 0 0 1-2.500 2.500h-13A2.500 2.500 0 0 1 3 17.500v-11A2.500 2.500 0 0 1 5.500 4zM9 4v16',timer:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 7v5l3 2',coin:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M8.5 7.500 12 12l3.500-4.500M12 12v5M9 13h6'
};
function ndsIcon(id) {
  return '<svg class="nds-glyph" viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor" stroke-width="' +
    (id==='more'?4:1.7) + '" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="' + ndsGlyphs[id] + '"/></svg>';
}
function ndsLabel(el, label) {
  el.title=label;
  el.setAttribute('aria-label',label);
}
function ndsDate() {
  const day=new Date(), loc=L(['zh-CN','en-US']),part=o=>day.toLocaleDateString(loc,o);
  $('nwGreetT').textContent=nwGreet();
  $('ndsDate').dateTime=day.toISOString();
  $('ndsDate').textContent=W(part({month:'long',day:'numeric'})+' '+part({weekday:'long'}),part({weekday:'long',month:'long',day:'numeric'}));
}
// The shell owns navigation only. Inspect pending items in their project, and
// re-read the delivery version before allowing approval.
function ndsRoot(){
  if(view==='rd')return rdFrom==='pj'||rdFrom==='wk'?'pj':'pc';
  return ({wk:'pj',as:'pj',dl:'pr',sb:'pr',wx:'pr',in:'pc',kb:'pc',ep:'sc'})[view]||view;
}
function ndsRootGo(){
  const root=ndsRoot();
  if(forwardDesk)return ffClose();
  if(mediaDesk)return mdvBack();
  if(root==='pj'&&pjReport)return pjWeekClose();
  if(root==='pc'&&pubDesk)return pubClose();
  if(root==='pc'&&view==='pc'&&pc.cur)return pcBack();
  if(root==='ov')nw.sub=null;
  tab(root);
}
function ndsLevelBack(){
  if(view==='as'&&ndsToolPage())return void ndsCloseTools();
  if(meetingBoard){const d=meetingBoard;meetClose();return d.room?ffEnter(d.room):d.origin.view!=='pj'&&tab(d.origin.view);}
  if(forwardDesk&&!forwardDesk.overlay)return ffBack();
  if(mediaDesk)return mdvBack();
  if(pubDesk){const o=pubDesk.origin;pubClose(o==='pc');return o!=='pc'&&tab(o);}
  if(view==='wk'&&bdMode[wkCur]==='rp'){bdMode[wkCur]='';return bdRender(bdEl(),wkCur);}
  if(view==='ov'&&nw.sub){const b=nw.back;nwSubGo('');return b&&tab(b);}
  if(view==='pr'&&prReads())return ndsFocusMessage(false);
  if(view==='rd')return rdBack();
  if(view==='sb')return $('sbCut').hidden?tab(sbFrom):sbCutClose(true);
  if(view==='as')return asBack();
  if(view==='wx')return wxBackGo();
  if(view==='kb'||view==='in')return knBack();
  if(view==='sc'&&scIn)return reportDesk?.run?reportBack():scGo(SC_IN[scIn][0]);
  if(view==='ep'){tab('sc');return scGo('devTools',false,'advanced');}
  if(view==='mk'){
    const b=pfBack;pfCur=null;pfBack='';return tab(b||'mk');
  }
  return ndsRootGo();
}
// 直播复盘、合并转发、图文物料、会中小窗这几页的标题栏：左边标题，右边动作；返回用统一的那个，回到打开它的那一页
const deskBar=(title,right='',n='')=>`<div class="sub-hd-l"><h2 class="sub-title">${title}</h2>${n}</div><div class="sub-hd-r">${right}</div>`;
function ndsTrailSync(){
  const back=$('ndsLevelBack'),desk=meetingBoard||mediaDesk||pubDesk?.mode==='package'||forwardDesk&&!forwardDesk.overlay,piece=view==='pc'&&pc.solo&&pc.cur&&!pubDesk;
  back.hidden=document.documentElement.classList.contains('ent-space')||!!smp&&view!=='wx'||!(desk||piece||view==='ov'&&nw.sub||view==='wx'&&wxInner()||view==='pj'&&!!pjReport||view==='kb'&&kn.v!=='topics'||view==='sc'&&scIn||view==='pr'&&prReads()||view==='as'&&ndsToolPage()||view==='mk'&&!!pfCur||['rd','as','wk','ep','sb'].includes(view));
  document.body.classList.toggle('can-back',!back.hidden);
  if(!back.hidden)ndsLabel(back,piece?W('返回成品库','Back to library'):W('返回上一页','Back to previous page'));
}
let ndsAction=null;
function ndsActionReset(){
  ndsAction=null;
  if($('ndsActions').open)$('ndsActions').close();
  $('ndsActionBody').replaceChildren();$('ndsActionTools').replaceChildren();
}
$('ndsActions').addEventListener('close',()=>{if(!$('ndsActions').open)ndsActionReset();});
$('ndsActions').addEventListener('click',e=>{if(e.target!==$('ndsActions'))return;
  const r=e.target.getBoundingClientRect();
  if(e.clientX<r.left||e.clientX>r.right||e.clientY<r.top||e.clientY>r.bottom)e.target.close();});
function ndsActionStart(k,title){
  const dlg=$('ndsActions');
  const d=ndsAction={gen:teamPageGeneration,sample:smp,origin:view};
  $('ndsActionTitle').textContent=title;
  ndsLabel($('ndsActionClose'),W('关闭','Close'));
  $('ndsActionBody').replaceChildren();$('ndsActionBody').scrollTop=0;
  $('ndsActionTools').replaceChildren();$('ndsActionTools').hidden=true;
  dlg.dataset.kind=k;
  if(!dlg.open)dlg.showModal();
  return d;
}
function ndsActionLive(d){
  return d===ndsAction&&d.gen===teamPageGeneration&&d.sample===smp&&view===d.origin&&$('ndsActions').open&&!teamNeedsReopen;
}
function ndsOption(el,html,action){
  const b=document.createElement('button');b.type='button';b.innerHTML=html;
  b.onclick=action;el.append(b);return b;
}
function ndsPage(home) {
  $('dlHd').hidden=view!=='dl';$('prHd').hidden=view!=='pr';
  put($('prTabs'),recTabs(view));ndsLabel($('prFind'),W('搜索','Search'));$('prFind').innerHTML=ndsIcon('search');
  ndsTrailSync();
  if (home) ndsDate();
}
function ndsSwitchTheme() {
  const choice=document.documentElement.dataset.theme==='night'?'linen':'night';
  themeSet(choice);
  ndsUpdateDisplay();
}
function ndsInit() {
  const root=document.documentElement;
  root.dataset.nds='workbench';
  for(const icon of document.querySelectorAll('[data-nds-icon]')) icon.innerHTML=ndsIcon(icon.dataset.ndsIcon);
  $('ndsSpace').querySelector('span').textContent=L(['我的空间','My space']);
  ndsLabel($('ndsSpace'),L(['切换工作台与空间','Switch workspace']));
  for(const [id,ico] of Object.entries({navNew:'add',navFind:'search',navOv:'timer',navPr:'layers',navPc:'book',navWk:'bot',navPj:'boxes',navMk:'database',navTm:'users',navSc:'gear'})) $(id).querySelector('i').innerHTML=ndsIcon(ico);
  sideFit();
  // 采集状态在按钮下面打开，我的空间在按钮上面打开
  for(const b of [$('capTrack'),$('ndsSpace')]){
    b.addEventListener('keydown',()=>{railKind=b===$('capTrack')?'status':'space';});
    b.addEventListener('click',()=>{
      const r=b.getBoundingClientRect(),pop=$('railPop'),up=b===$('ndsSpace');
      pop.style.left=r.left+'px';
      pop.style.top=up?'auto':r.bottom+6+'px';
      pop.style.bottom=up?innerHeight-r.top+6+'px':'auto';
    });
  }
  ndsInitSettings();
  ndsModelControl();
  ndsMiniSetup();
  ndsChatSetup();
  ndsReaderSetup();
  ndsSubpages();
  ndsDate();
  setInterval(ndsDate,60000);
}
