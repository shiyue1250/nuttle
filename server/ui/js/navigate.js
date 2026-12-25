// 页面切换：左侧导航 + URL hash，刷新不丢位置。
// 导航 4 项：首页 / 数据（实体 pr + 原始接口 ep，页顶子切换）/ 市场 mk / 设置 sc
const PAGES = ['ov', 'ep', 'pr', 'in', 'kb', 'dl', 'mk', 'sc', 'wx', 'wk', 'bot', 'sb', 'pc', 'tm', 'rd', 'pj', 'as'];
const NAV = { ov: 'Ov', sb: 'Pr', pc: 'Pc', pr: 'Pr', ep: 'Sc', in: 'Pc', kb: 'Pc', dl: 'Pr', mk: 'Sc', sc: 'Sc', wx: 'Pr', wk: 'Pj', bot: 'Wk', tm: 'Tm', pj: 'Pj', as: 'Pj' };   // 项目页、AI 会话页归「项目」
// 简报与分析（v19）：从成品页的页签进，左栏亮「成品」（原来归 Bot）
// 聊天页不是一级入口：侧栏高亮停在你从哪一页点进来的那一项
let wxNavFrom = 'mk';
// 企业身份下不出现的页面：都是这台电脑上个人的东西
const ENT_HIDE = ['ov', 'pj', 'wk', 'kb', 'in', 'pc', 'pr', 'dl', 'mk', 'wx', 'as', 'rd', 'sb'];
function tab(v) {
  if(v!==view&&!ndsLeaveManaged())return;
  if(v==='rc')v='mk';   // 旧「场景」页的链接
  if(v==='mk'){
    if(!pfCur&&!document.documentElement.classList.contains('ent-space')){
      tab('sc');if(view!=='sc')return;
      scGo('scCap');return void $('scSrcN').closest('header').scrollIntoView();
    }
    if(view!=='mk')pfBack=view==='sc'?'':view;
  }
  if(v!==view&&reportDesk)reportClose();
  if(v!==view&&view==='ep'){epProof=null;epPage=[];epVisible=[];}
  if(v!==view&&view==='sc'&&svcPanel){const current=svcPanel.section;svcClose();current.dataset.reenter='service';}
  if(forwardDesk&&(v!==view||v==='pr'))ffClose();
  if(meetingBoard&&(v!==view||v==='pj'))meetClose();
  if(mediaDesk&&(v!==view||v==='pr'))mdvClose();
  if(pubDesk)pubClose(false);
  if(v!==view)clearTimeout(guideStartTimer);
  if(v!==view){if(view==="ov")ndsWelcomeRequested=false;dsRoomClose(false);ndsReleaseShots();ndsTeamRevoke();btSide=null;ndsClearRecords();clearTimeout(dsWatchTimer);dsWatchTimer=null;dsAtHide();if($('dsPanel').open)dsClose();}
  if(v!==view&&$('wfPanel').open)wfClose();
  if (smp && gp && !GP[gp.id].allowedPages.includes(v)) return void smpLeave(v);
  if (document.documentElement.classList.contains('ent-space') && ENT_HIDE.includes(v)) v = 'tm';
  if(v!==view){ndsActionReset();tmDocClose(true);sbCutClose();$('abilityPanel').close();$('deliverySheet').close();$('prReview').close();tmLibraryViewState=null;tmMaterialViewState=null;drFold(null);}
  let loading=null;
  if (v === 'rs') v = 'pr';   // 旧「资源」页并进了「数据」
  if (!PAGES.includes(v) || (v === 'sb' && !sb) || (v === 'rd' && !wkOutCur && !rdStack.length)) v = 'ov';
  if(pjReport && !((view==='pj'&&v==='rd')||(view==='rd'&&rdFrom==='pj'&&(v==='rd'||v==='pj'&&rdBacking))))pjWeekClose(false);
  if (view === 'pc' && v !== 'pc') {
    $('pcZoom').close();
    ++pcRequest; ++pcPreviewRequest; pcReturning = null;
  }
  if (v !== view && !resumeRestoring) { ++resumeSeq; resumePending = null; resumeSave(true); }
  drvCur?.destroy?.();   // 切页时收起上一页的提示，免得指向已隐藏的元素
  $('sbPeek')?.classList.remove('on');   // 截图放大跟着收起
  if(v==='pr' && view==='wx') requestAnimationFrame(prRestoreAnchor);
  if(v!=='pr' && v!=='wx') prAnchor=null;
  if (v !== 'pr') prFocus = null;
  if (v === 'wx' && view !== 'wx') wxNavFrom = view;
  if (v !== 'rd') rdSeq++;   // 去了别的页：还在路上的「打开稿件 / 方案」作废，晚回来也不再把人拉回阅读页
  if (view !== v) {
    ++inDialogSeq;
    if (dlgIn.open) dlgIn.close();
    if(view==='in'){++inListSeq;++inSelectSeq;inPoll=null;briefReset();}
  }
  if(view==='tm'&&v!=='tm')queueMicrotask(svcRail);
  view = v;
  setTimeout(gpTodo);
  gpHide();   // 帮助按钮每页都在：点开是「本页导览 + 黄金路径」，原来没有本页导览的 9 个页面连按钮都不显示
  renderSideSrc(sideSources);
  if (location.hash !== '#' + v) history.replaceState(null, '', '#' + v);
  const left = document.querySelector('.page.act .bc-feed'), back = left?.closest('#page-' + v) ? null : $('page-' + v).querySelector('.bc-feed');
  if (left && !left.closest('#page-' + v)) left._at = feedAt(left);
  PAGES.forEach(p => $('page-' + p).classList.toggle('act', p === v));
  atMark();
  if (back) back._at ? feedTo(back, back._at) : back.scrollTop = back.scrollHeight;   // 对话停回走之前那一条，没往上翻就在底部
  // 离开的页面里还在播的视频 / 音频停掉（分镜页播着视频回首页，声音还在）
  document.querySelectorAll('.page:not(.act) video, .page:not(.act) audio').forEach(m => m.pause());
  const nv = NAV[ndsRoot()]||NAV[v];
  ['Ov', 'Wk', 'Pj', 'Pr', 'Kb', 'Pc', 'Tm', 'Dl', 'Sc'].forEach(n => {
    const link = $('nav' + n);
    link.classList.toggle('act', nv === n);
    if (nv === n) link.setAttribute('aria-current', 'page');
    else link.removeAttribute('aria-current');
  });
  if (document.documentElement.classList.contains('side-over')) sideFit();
  sideRender();
  nwTop();
  if (v === 'ov') nwRender();
  $('subData').hidden = !['pr','dl'].includes(v);
  if (v === 'dl') loadDownloads();
  if (v === 'ep') { signalAsk(); if (state) renderDiscover(); }
  if(v==='in'){
    const archive=briefHistoryRoute;
    briefHistoryRoute=false;
    if(!archive&&resumeAllowed()&&teamPageScope)briefEnter();
    else briefArchive();
  }
  // 从阅读页返回（rdBacking）时留在原来那个主题页，不退回知识首页（返回保留位置与焦点）
  // kbKeep：从微信原文返回时原样留在那个子页（主题 / 案例…），只用一次
  if(v==='kb'){
    const topics=kbSel!=null&&(kbPg===null||rdBacking&&kn.v==='topics')&&kn.v!=='home-nav';
    if(!rdBacking)kbCheck.list=false;
    knView(kbKeep||(topics||!smp&&kn.v!=='home-nav'?'topics':'home'));
    kbKeep='';rdBacking=false;loadKb();if(kn.v==='home')knLoad();
  }
  if (v === 'wk') loadWk();
  if (v === 'pj') loadPj();
  if (v === 'as') asLoad();
  if (v === 'bot') loadBots();
  if (v === 'pc') pcLoad();
  if (v === 'tm') loading=tmLoad();
  if (v === 'ov' && ind) indHome();   // 行业卡片按最新数据重算
  if (v === 'wx') { wxLabels(); wxEnter(); }
  if (v === 'sc') { loadLlm();
    const last=document.querySelector('#page-sc .sc-grp.cur[data-reenter]');
    if(last){delete last.dataset.reenter;scGo(last.id,false,last.dataset.pref,true);}
 loadPush(); loadPolicy(); renderAgent(); renderAccount(); compLoad(); syLoad(); rlLoad(); genLoad(); imgLoad(); extLoad(); ptLoad(); phLoad(); sqLoad(); bkLoad(); }
  fetch('/api/usage', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ page: v }) }).catch(() => {});   // 使用统计：页面打开次数
  if (v === 'mk') { renderMarket(); if (!market && !mkRead && !mkIssue) loadMarket(); }
  if (v === 'pr') loadPr();   // 进数据页直接取数，不等轮询先取完状态
  fcWide();
  poll();
  return loading;
}
window.addEventListener('hashchange', () => tab(location.hash.replace('#', '')));
// 抽屉（方案 6.3）：编辑配置用，从右侧滑入。点遮罩不关；按 Esc、点「关闭」时有没保存的改动先问一句
const drDirtySet = new Set();
