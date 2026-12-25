// Workflows and the skill reader can be opened as pages. Only their content
// area owns the underlying editor. A nested dialog still owns its modal focus.
function ndsToolPage(){
  return document.querySelector('dialog[open][data-workspace-page]:not(:modal):not([data-library])');
}
function ndsShowTool(panel,asPage){
  const parent=document.querySelector('dialog:modal');
  if(panel.open&&panel.hasAttribute('data-workspace-page')!==asPage)panel.close();
  panel.toggleAttribute('data-workspace-page',asPage);
  if(panel.open)return;
  if(!asPage||(parent&&parent!==panel))panel.showModal();
  else panel.show();
  ndsToolSync();
}
function ndsToolSync(){
  const main=document.querySelector('.main-area>.main');
  if(!main)return;
  main.querySelectorAll('[data-nds-inert]').forEach(x=>{x.inert=false;delete x.dataset.ndsInert;});
  if(ndsToolPage())for(let el=main.querySelector('.page.act [data-bar]');el&&!el.classList.contains('page');el=el.parentElement)
    for(const x of el.parentElement.children)if(x!==el&&!x.inert){x.inert=true;x.dataset.ndsInert='';}
  if(view==='bot')renderBots();
  ndsTrailSync();
}
function ndsCloseTools(){
  if(!ndsLeaveManaged())return false;
  const panel=ndsToolPage();if(!panel)return;
  if(panel.id==='wfPanel')wfClose();else{
    panel.close();
    if($('wfPanel').hasAttribute('data-library'))wfClose();
  }
  ndsToolSync();
}
function ndsSubpages(){
  for(const id of ['wfPanel','abilityPanel']){
    const panel=$(id);
    new MutationObserver(ndsToolSync).observe(panel,{attributes:true,attributeFilter:['open']});
    panel.addEventListener('close',()=>{
      if(panel.open)return;
      panel.removeAttribute('data-workspace-page');
      ndsToolSync();
      if(id==='abilityPanel'){
        ndsLibraryReset();abilityCtx=null;
        $('abilityContent').replaceChildren();$('abilityAlert').textContent='';
      }
    });
  }
  document.addEventListener('keydown',e=>{
    if(e.key!=='Escape'||e.isComposing||e.defaultPrevented||!ndsToolPage()||document.querySelector('dialog:modal,:popover-open,details.more[open]'))return;
    const k=wf?.k||abilityCtx?.k;
    e.preventDefault();e.stopPropagation();
    if(ndsCloseTools()!==false&&k)dsInput(k)?.focus({preventScroll:true});
  },true);
  document.querySelector('.side .nav')?.closest('.side')?.addEventListener('click',e=>{
    if(e.target.closest('.nav a')&&ndsCloseTools()===false){e.preventDefault();e.stopImmediatePropagation();}
  },true);
}
// 和输入框里的是同一个模型菜单
function ndsModelControl(){
  const holder=$('ndsModelChoice');
  if(!holder)return;
  const active=holder.querySelector('details[open]');
  if(bcLlm?.managed||!bcMore?.items?.length||!llmCfg||llmCfg.managed){
    holder.replaceChildren();holder.hidden=true;$('llmSum').hidden=false;return;
  }
  if(!active){
    const restore=holder.contains(document.activeElement);
    holder.innerHTML=bcModelMenu();
    holder.hidden=false;$('llmSum').hidden=true;
    if(restore)holder.querySelector('summary')?.focus({preventScroll:true});
  }
}
function ndsRowDetail(row){return row?.closest('[data-pref-detail]')?.dataset.prefDetail?.split(' ')[0]||'';}
