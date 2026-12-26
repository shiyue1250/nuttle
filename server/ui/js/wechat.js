// 微信本地：只读本地加密库，密钥由用户粘贴，默认关闭
// 微信本地：密钥 bar + 会话列表 + 点会话看气泡对话框
let wxStatus = null, wxChatData = [], wxConvoU = '', wxBad = false, wxLastChange;
// 微信有新动态时刷新界面：打开着会话 → 静默重读追加新消息；在会话列表 → 刷新；关注角标跟上。
// 一两秒一次：上一轮还没回来就只记一笔，回来后再刷一次（同 loadFollows）
let wxLiveP = null, wxLiveAgain = false;
let wxFlT = 0;
function wxLive() {
  if (document.hidden) return;   // 窗口藏着不取，露出来补一次（visibilitychange）
  wxFlT ||= setTimeout(() => { wxFlT = 0; loadFollows(); }, 5000);   // 关注的未读：群里连着来消息时合成一次取
  if (wxLiveP) { wxLiveAgain = true; return; }
  wxLiveP = Promise.all([
    // 微信页没打开就不取。会话表由后台看门狗读好存着（一次几秒），这里取存着的那份，不再让后端重读
    !wxShown() ? null : wxConvoU && $('wxConvoView') && !$('wxConvoView').hidden ? wxConvoLoad(true, true)
      : $('wxListView') && !$('wxListView').hidden && wxStatus?.chats ? wxChats(false, true) : null,
  ]).catch(() => {}).finally(() => { wxLiveP = null; if (wxLiveAgain) { wxLiveAgain = false; wxLive(); } });
}
// SSE 真推：后台看门狗一检测到微信新动态就推 'wx' 事件，这里立刻刷新，不等 3 秒轮询。断线浏览器自动重连，期间有轮询兜底。
function wxSSE() {
  try {
    const es = new EventSource('/api/events');
    es.addEventListener('wx', () => wxLive());
    es.addEventListener('crew', () => crewLoad());
  } catch {}
}
let wxRevision=0,wxRequest=0,wxLimit='500',wxPicked=new Set(),wxImporting=false,wxMaximum=100,wxListError=false;
function wxStatusLabel(){
  if(!wxStatus)return W('无法读取状态','Status unavailable');
  if(!wxStatus.chats)return W('未开启','Off');
  if(wxStatus.fda_missing)return W('需要授权','Permission needed');
  if(!wxStatus.key_saved)return W('尚未配置','Not set up');
  if(wxListError||wxStatus.last_error?.msg)return W('读取失败','Read failed');
  return W('已配置','Ready');
}
function wxLocalPanel(){
  const s=wxStatus;
  const ready=!!(s?.chats&&s.key_saved&&!s.fda_missing);
  const count=wxPicked.size;
  $('wxLocalBadge').textContent=wxStatusLabel();
  $('wxLocalBadge').dataset.warn=String(wxListError||!!s?.last_error?.msg||!!s?.fda_missing);
  $('wxForgetKey').hidden=!s?.key_saved||!!smp;
  $('wxConfigHelp').hidden=!s?.chats||!!smp;
  $('wxImportPick').hidden=!s?.chats||wxBad;
  $('wxImportPick').disabled=!ready||wxBad||wxImporting||(!count&&!$('wxIncludeFav').checked);
  $('wxImportPick').textContent=wxImporting?W('读入中…','Importing…'):W('读入所选','Import selected')+(count?' ('+count+')':'');
  $('wxFolderPick').title=W('选择本机微信数据目录','Choose the local data folder');
  $('wxRefreshList').disabled=!ready||wxImporting;
  $('wxChatSearch').disabled=!ready;
  $('wxFolderText').textContent=s?.dir||W('自动查找微信数据目录','Find the WeChat data folder automatically');
  $('wxFolderText').title=s?.dir||'';
  $('wxIncludeWrap').hidden=!s?.favorites;
  if(!s?.favorites)$('wxIncludeFav').checked=false;
  if(!s?.chats){$('wxChatSearch').value='';$('wxIncludeFav').checked=false;}
  $('wxUnpick').hidden=!count;
  $('wxPickedN').textContent=count?W('已选 '+count+' 个会话','Selected '+count+' chats'):W('勾选要读入的会话','Select chats to import');
  $('wxScope').querySelectorAll('[data-limit]').forEach(b=>{b.setAttribute('aria-pressed',String(b.dataset.limit===wxLimit));b.disabled=wxImporting;});
  const stored=s?.stored;
  $('wxLastRead').textContent=stored?W('本机已存 '+stored.chats+' 个会话 · '+stored.messages+' 条消息',stored.chats+' saved chats · '+stored.messages+' messages'):'';
  $('wxFolderPick').disabled=wxImporting;
  $('wxIncludeFav').disabled=wxImporting;
}
function wxSelectRange(b){
  if(wxImporting)return;
  wxLimit=b.dataset.limit;wxLocalPanel();
}
function wxSelectChat(b){
  if(wxImporting){b.checked=!b.checked;return;}
  if(b.checked)wxPicked.add(b.value);else wxPicked.delete(b.value);
  wxLocalPanel();
}
function wxSelectNone(){
  if(wxImporting)return;
  wxPicked.clear();$('wxIncludeFav').checked=false;
  $('wxChatList').querySelectorAll('input[type=checkbox]').forEach(el=>el.checked=false);
  wxLocalPanel();
}
function wxIdentity(s){
  return JSON.stringify([teamPageGeneration,s?.dir,s?.key_saved,s?.chats,s?.favorites]);
}
async function wxBatchImport(){
  if(wxImporting||wxBad||!wxStatus?.chats||!wxShown())return;
  const identity=wxIdentity(wxStatus),limit=wxLimit==='all'?'all':Number(wxLimit);
  const picked=wxChatData.filter(c=>wxPicked.has(c.username));
  const faves=!!(wxStatus.favorites&&$('wxIncludeFav').checked);
  if(!picked.length&&!faves)return;
  const scope=limit==='all'?W('全部可读取的消息','All available messages'):W('每个会话最近 '+limit+' 条','Up to '+limit+' recent messages per chat');
  const msg=[picked.length?scope:'',...picked.map(c=>c.name||c.username),faves?W('同时读入微信收藏','Include WeChat Favorites'):'',
    W('会话及消息会保存在本机资料库中，原文件保持不变','Saves a local copy. Source files stay unchanged.')].filter(Boolean).join('\n');
  const ok=await ask({title:W('核对读入范围','Review import'),msg,input:false,ok:W('确认读入','Import')});
  if(ok===null||!wxShown()||wxImporting)return;
  wxImporting=true;wxLocalPanel();
  const result=[];
  try{
    const check=await req('/api/wechat-local');
    if(!wxShown()||identity!==wxIdentity(check)||identity!==wxIdentity(wxStatus))throw Error(W('读取范围已更改，需重新核对','Review the updated source first'));
    if(picked.length){
      const r=await postJ('/api/wechat-local/import',{usernames:picked.map(c=>c.username),limit});
      result.push(W('已读入 '+(r.chats||0)+' 个会话 · '+(r.messages||0)+' 条消息',(r.chats||0)+' chats · '+(r.messages||0)+' messages'));
      picked.forEach(c=>wxPicked.delete(c.username));
    }
    if(faves&&wxShown()&&wxIdentity(wxStatus)===identity){
      const r=await postJ('/api/wechat-local/sync',{});
      result.push(W('已读入 '+(r.report?.favorites||0)+' 条收藏',(r.report?.favorites||0)+' favorites'));
      $('wxIncludeFav').checked=false;
    }
  }catch(e){result.push(e.message);}
  finally{
    wxImporting=false;wxLocalPanel();
    if(wxShown()){
      $('wxImportResult').textContent=result.join(' · ');
      await wxLoad();
      if(wxStatus?.chats&&!wxBad)await wxChats(false);
    }
    poll();
  }
}
async function wxForget(){
  if(!wxStatus?.key_saved||wxImporting||wxPasting||smp)return;
  const before=wxIdentity(wxStatus);
  const ok=await ask({title:W('清除已保存的微信密钥？','Forget the saved WeChat key?'),input:false,danger:true,
    msg:W('将从系统凭据中移除本机微信密钥，清理读取缓存。已读入的消息保留。下次读取前需重新配置。','Removes the saved local key and temporary cache. Imported messages stay. Set up again to read new messages.'),ok:W('清除密钥','Forget key')});
  if(ok===null||!wxShown())return;
  try{
    const s=await req('/api/wechat-local');
    if(!wxShown()||before!==wxIdentity(s))throw Error(W('配置已变更，需重新核对','Configuration changed. Check again.'));
    await postJ('/api/wechat-local/key-clear',{});
    wxSelectNone();wxChatData=[];wxChatFilter();wxEnter();
  }catch(e){toast(e.message);}
}
function wxHow(){
  ask({title:W('本机微信读取设置','Local WeChat setup'),input:false,ok:W('知道了','Got it'),
    msg:W('仅在自己的电脑上配置。先在微信设置中选择允许读取的内容，核对本机数据目录。已有密钥可在本页保存到系统凭据中，勿通过聊天或反馈发送。','Enable the data you want in WeChat settings and verify your local folder. Store your own key in system credentials. Never send it in chat or feedback.')});
}
async function wxLoad(){
  const rev=++wxRevision;
  const previous=wxStatus;
  let why='';
  const s=await req('/api/wechat-local').catch(e=>{why=e.message;});
  if(rev!==wxRevision)return;
  if(!s&&previous){toast(L([`微信设置读取失败：${why}`,`Couldn’t load the WeChat settings: ${why}`]));return previous;}   // 一次没读到：列表和正在看的会话留着
  wxStatus=s||null;
  if(!s)$('wxMissing').querySelector('strong').textContent=why;
  const enabled=!!wxStatus?.chats;
  if(!enabled||wxIdentity(previous)!==wxIdentity(wxStatus)){
    ++wxRequest;wxPicked.clear();wxChatData=[];wxListError=false;
    $('wxChatSearch').value='';$('wxIncludeFav').checked=false;
    put($('wxChatList'),'');$('wxImportResult').textContent='';
    $('wxKeyBar').replaceChildren();$('wxKeyBar').hidden=true;
  }
  const remote=wxRemote&&!$('wxConvoView').hidden;
  $('wxOff').hidden=enabled||!!remote;$('wxTwo').hidden=!$('wxOff').hidden||$('wxView').classList.contains('imp');
  $('wxMissing').hidden=!!wxStatus;
  $('wxNotOn').hidden=!wxStatus;
  if(!enabled&&!remote){
    ++wxConvoSeq;clearTimeout(wxConvoT);
    wxConvoU='';wxRemote=null;wxJumpTo=null;
    $('wxView').classList.remove('wx-rem');
    $('wxConvoMsgs').replaceChildren();$('wxConvoMsgs')._h=null;
    if(forwardDesk?.room?.platform==='wechat-local')ffClose();
    if(meetingBoard?.room?.platform==='wechat-local')meetClose();
    if(wxShown()||!$('wxConvoView').hidden)wxBack();
    $('wxOff').hidden=false;   // wxBack 在还没读到时整块收着，这里已经有结果
    $('wxFavBtn').hidden=!wxStatus?.favorites;
    $('wxKeyBar').hidden=true;wxBad=false;
  }else if(enabled){
    wxRenderBar();wxFirst();
  }
  wxLocalPanel();
  return s;
}
async function wxChats(refresh,keep){   // keep：后台来的更新，已加载的条数不收回
  if(!wxStatus?.chats||!wxStatus.key_saved||wxStatus.fda_missing)return;
  const seq=++wxRequest,identity=wxIdentity(wxStatus);
  if(refresh){$('wxRefreshList').disabled=true;$('wxAllChats').textContent=W('更新中…','Updating…');}
  const r=await fetch('/api/wechat-local/chats?refresh='+(refresh?1:0)).then(x=>x.ok?x.json():null).catch(()=>null);
  if(seq!==wxRequest||identity!==wxIdentity(wxStatus))return;
  wxListError=!Array.isArray(r?.chats);
  if(!wxListError)wxChatData=r.chats;
  if(!wxListError&&wxBad){await wxLoad();if(!wxStatus?.chats||seq!==wxRequest)return;}
  const ids=new Set(wxChatData.map(c=>c.username));
  for(const name of wxPicked)if(!ids.has(name))wxPicked.delete(name);
  wxChatFilter(!refresh&&!keep);wxFlwDraw();
}
function wxChatFilter(reset=true){
  if(reset)wxMaximum=100;
  const q=($('wxChatSearch').value||'').trim().toLowerCase();
  const matches=wxChatData.filter(c=>!q||[c.name,c.username,c.summary].join(' ').toLowerCase().includes(q));
  const list=matches.slice(0,wxMaximum);
  const none=wxListError?W('未能读取会话，核对目录后重试','Check the data folder and retry'):wxBad?
    W('需先完成读取设置','Complete the local setup first'):q?W('没有匹配的会话','No matching chats'):W('暂无会话','No conversations yet');
  $('wxAllChats').textContent=(q?W('匹配会话','Results'):W('全部会话','All chats'))+' ('+matches.length+')';
  const header=wxListError?W('重试','Retry'):wxBad?W('读取设置','Setup'):q?W('清除筛选','Clear filters'):W('更新列表','Refresh');
  const action=wxListError?'wxChats(true)':wxBad?'wxHow()':q?'wxClearQuery()':'wxChats(true)';
  const box=$('wxChatList'),top=box.scrollTop;
  put(box,list.map(c=>{
    const name=c.name||c.username,group=c.username.endsWith('@chatroom'),saved=!!c.imported;
    const amount=saved&&c.message_count!=null?W(c.message_count+' 条消息',c.message_count+' messages'):'';
    return `<div class="wx-entry">
      <input type="checkbox" aria-label="${esc(W('选择 ','Select ')+name)}" value="${esc(c.username)}" ${wxPicked.has(c.username)?'checked':''} onchange="wxSelectChat(this)">
      <button class="wx-chat" type="button" onclick="wxOpenConvo(${jsq(c.username)})">
        <span class="fl-av" style="--h:${flHue(name)}" aria-hidden="true" translate="no">${esc(flInit(name))}</span>
        <span class="wx-chat-b"><span class="wx-chat-n" translate="no" title="${esc(c.sys?c.username:name)}">${esc(name)}</span>
          <span class="wx-chat-s" translate="no">${[group?W('群聊','Group'):W('会话','Chat'),amount,wxEmo(esc(c.summary||''))].filter(Boolean).join(' · ')}</span></span>
        <span class="wx-entry-state"><time>${c.last_time?esc(wxShortT(c.last_time)):''}</time>
          <span class="lvl-badge" data-saved="${saved}">${saved?W('已读入','Saved'):W('未读入','Not imported')}</span></span>
      </button>
    </div>`;
  }).join('')+(list.length<matches.length?`<button type="button" class="nds-link wx-browse-more" onclick="wxMaximum+=100;wxChatFilter(false)">${W('显示更多','Show more')}</button>`:'')||
    wxListError?dsErr(none,action):dsNone(q&&!wxBad?'search':'talks',none,'',`<button type="button" class="ghost-pill" onclick="${action}">${header}</button>`));
  box.scrollTop=reset?0:top;
  wxLocalPanel();
}
function wxClearQuery(){
  $('wxChatSearch').value='';wxChatFilter();$('wxChatSearch').focus();
}
// 现在看得见这块吗：完整窗口里是「微信」页，小窗里是对话框
const wxShown = () => dlgWx.open || view === 'wx';
// 进页面：有等着打开的会话（从关注、搜索、原话点进来）就直接开它，否则是会话列表
let wxPend = null;
function wxEnter() {
  const p = wxPend;
  wxPend = null;
  if (p) { wxJumpTo = p.ts ? { ts: p.ts, text: p.text, id:p.id } : null; wxOpenConvo(p.u, (flView.length ? flView : follows?.items || []).find(i => i.source === 'wechat' && i.id === p.u)?.name, p.from); }
  else wxBack();
  wxLoad().then(s=>{
    if(!s?.chats||!wxShown())return;
    if(wxBad){wxChatData=[];wxChatFilter();}
    else wxChats(false);
  });
}
// 回平台详情（「‹ 微信」「去打开」）
const wxLeave = () => pfGo('weixin');
// 密钥 + 收藏缩成一行；已就绪时只一行小字 + 两个文字链接
let wxPasting = false;
// 粘贴框：一个输入框 + 保存，可带一条错误显在旁边。渲染前确保回到列表态（会话详情态 CSS 会把 keybar 藏掉）
function wxPasteBox(err) {
  $('wxKeyBar').hidden = false;
  $('wxKeyBar').innerHTML = `<input id="wxPassIn" class="wx-pass-in" type="password" placeholder="${L(['粘贴取钥工具取到的总密钥', 'Paste the master key from your key tool'])}" autocomplete="off" autocapitalize="off" spellcheck="false" onkeydown="if(event.key==='Enter')wxPaste()">`
    + ` <button class="mini pri" onclick="wxPaste()">${L(['保存', 'Save'])}</button>`
    + (err ? ` <span class="sub" style="color:var(--danger)">${esc(err)}</span>` : '');
}
function wxRenderBar() {
  if (wxPasting) return; // 正在保存读取：别让 3 秒一次的 poll 盖掉「读取中」或清掉正在输入的内容
  $('wxFavBtn').hidden = !wxStatus.favorites;
  // 先判断读取健康：FDA 失效 / 上次读取失败 / 没取过钥——任一不正常就先提示状态，不露后端原文；都正常才不占地方
  const fda = wxStatus.fda_missing;
  const bad = fda || !!wxStatus.last_error?.msg || !wxStatus.key_saved;
  wxBad = bad;
  $('wxKeyBar').hidden = !bad;
  if (bad) {
    // FDA 失效是系统权限，给「去授权」直达系统设置；否则给粘贴框：外部取钥器取到一把总密钥，粘进来即可。
    if (fda) {
      $('wxKeyBar').innerHTML = `<span style="color:var(--danger)">${L(['数据读取失败', 'Data read failed'])}</span> <button class="wx-link" onclick="postT('/api/wechat-local/fda', {})">${L(['去授权', 'Grant access'])}</button>`;
    } else {
      if ($('wxPassIn')) return; // 粘贴框已在（且可能正在输入）：别重渲染清掉已输入内容
      wxPasteBox();
    }
  }
}
async function wxPaste() {
  const el = $('wxPassIn');
  if (!el) return;
  const hex = el.value.trim();
  if (!hex) { el.focus(); return; }
  wxPasting = true;
  $('wxKeyBar').innerHTML = `<span class="sub">${L(['读取中…', 'Loading…'])}</span>`;
  const r = await post('/api/wechat-local/passphrase', { hex });
  if (r.error) {
    wxPasting = false;
    wxPasteBox(r.error); // 回到输入框，错误显在旁边（不靠一闪而过的 toast），保留刚输入的方便改
    const inp = $('wxPassIn');
    if (inp) { inp.value = hex; inp.focus(); inp.select(); }
    return;
  }
  // 成功：会话区中央先显「读取中…」（顶栏那条太细、太快看不到），再刷状态 + 真正拉列表（wxLoad 只刷状态，列表靠 wxChats），最后翻「已保存」
  await wxLoad();
  wxBad = false; // 刚存成功必然好：wxPasting 期间 wxRenderBar 被守卫跳过、wxBad 卡在旧 true，这里显式置回，否则下面不拉列表、wxChatFilter 还显「读取失败」
  if (wxStatus?.chats) await wxChats(false);
  wxLocalPanel();
  wxPasting = false;
  $('wxKeyBar').innerHTML = `<span class="sub" style="color:var(--good)">✓ ${L(['密钥已保存，微信可读', 'Key saved'])}</span>`;
  setTimeout(() => { $('wxKeyBar').hidden = true; }, 4000);
}
// 自己选微信数据目录：微信「设置 → 存储位置」里的目录下 xwechat_files\<wxid>\db_storage；选好只刷新状态（密钥走粘贴框）
async function wxPickDir() {
  let p = null;
  try { p = (await postJ('/api/files/pick', {})).path; } catch (e) { toast(e.message); return; }
  if (!p) return;
  const r = await post('/api/wechat-local/dir', { dir: p });
  if (r.error) { toast(r.error); return; }
  toast(L([`微信数据目录：${r.dir}`, `WeChat data folder: ${r.dir}`]));
  await wxLoad();
  if(wxShown()&&wxStatus?.chats&&!wxBad)await wxChats(true);
  poll();
}
// 收藏开关打开即读：没有密钥先去微信页获取，取到后自动读
async function wxFavRead() {
  const s = await req('/api/wechat-local').catch(() => null);
  if (s && !s.key_saved) { toast(L(['先在微信页「读取失败」处粘贴取钥器取到的总密钥', 'First paste the master key on the WeChat page'])); return; }
  wxSync();
}
// 查看收藏：数据页切到「微信收藏」这个来源
async function wxFavView() {
  let ss;
  try { ss = (await req('/api/products?size=1')).sources || []; } catch (e) { return toast(e.message); }
  sideOpen(ss.find(s => s.platform === 'wechat-local' && s.entity === 'favorite')?.name ?? null);
}
async function wxSync() {
  toast(L(['读入收藏中…', 'Reading favorites…']));
  const r = await post('/api/wechat-local/sync', {});
  const msg = r.error ? '✗ ' + r.error : L([`已读入收藏 ${r.report && r.report.favorites || 0} 条`, `Read ${r.report && r.report.favorites || 0} favorites`]);
  toast(msg);
  if (!r.error) { poll(); wxLoad(); }
}
// 会话列表：默认走缓存秒开；refresh=true 才重新解密刷新
// 点会话 → 切到对话框视图，读该会话消息成气泡
let wxFrom = 'list';
// 会话列表的时间：今天只写几点，其余写日子
const wxShortT = t => new Date(t * 1000).toDateString() === new Date().toDateString() ? fmtAt(t).slice(-5) : fmtDay(t);
let wxRemote = null;
function wxOpenConvo(u, name, from) {
  wxConvoU = u;
  wxFrom = from || 'list';
  const c = (wxChatData || []).find(x => x.username === u);
  // 别的电脑上的会话：消息取自那台、只读；跟进 / 整理在那台做
  wxRemote = c ? null : flView.find(i => i.source === 'wechat' && i.id === u && i._dev) || null;
  $('wxView').classList.toggle('wx-rem', !!wxRemote);
  $('wxRemBar').hidden = !wxRemote;
  if (wxRemote) $('wxRemBar').textContent = L([`在 ${wxRemote._devName} 上 · 本机微信中没有该会话，消息取自该电脑，仅供查看`, `On ${wxRemote._devName} · not in this computer’s WeChat; messages come from that computer, read-only`]);
  name = wxRemote?.name || name;
  const nm = c ? c.name : name || u;
  $('wxHdTitle').textContent = nm; $('wxMem').textContent = c?.members ? L([`${c.members} 人`, `${c.members} members`]) : '';
  $('wxCopyRef').dataset.ref = `「${nm}」nuttle:wechat-local/chat/${u}`;
  $('wxListView').hidden = $('wxOff').hidden = true; $('wxTwo').hidden = $('wxConvoView').hidden = false;
  $('wxView').classList.remove('imp'); $('wxView').classList.add('convo');
  $('wxCiteB').hidden = !(resumeAllowed() && teamPageScope) || !!wxRemote;
  if ($('wxMsgQ').value || wxMsgTyV !== 'all' || !$('wxMsgTools').hidden) { $('wxMsgTools').hidden = true; $('wxMsgQ').value = ''; wxMsgTyV = 'all'; }
  wxFlwDraw(); ndsTrailSync();
  // 关注的会话在这里看过就不再算新（微信自己的未读要在微信里点开才清零）
  if (follows?.items.some(i => i.source === 'wechat' && i.id === u)) flSeen('wechat', u);
  $('wxConvoRange').querySelector('[data-since]')?.remove();
  $('wxConvoRange').value = wxLimit;
  wxConvoLoad(false);
  if (wxRemote) { clearTimeout(wkT); wkU = ''; wk = null; put($('wkPanel'), `<div class="card" style="padding:12px 14px"><p class="sub" style="margin:0">${esc(L([`跟进、整理在 ${wxRemote._devName} 上做`, `Track and organize this chat on ${wxRemote._devName}`]))}</p></div>`); }
  else wkLoad(u);
  const grp = u.endsWith('@chatroom');
  $('wxSeg').hidden = !grp || !!wxRemote; $('wxShareToday').hidden = !grp;
  // 进来一律先看「聊天」（原来关注的群先看「今天」，当天没消息就是一片空，用户一脸懵）；「今天」点页签切过去
  wxTab('chat');
  // 统一对象层第二步：这个会话和哪些主题、在做、事物相关
  put($('wxRel'), obRel('chat:wechat-local/' + u)); obFill();
}
// 微信自带的小表情在正文里是 [强]、[捂脸]，小红书是 [笑哭R]，抖音是 [比心]：换成相近的 emoji，原文在悬停提示里；对不上的照原样
const WX_EMO = { 微笑: '🙂', 撇嘴: '😕', 色: '😍', 发呆: '😳', 得意: '😎', 流泪: '😢', 害羞: '☺️', 闭嘴: '🤐', 睡: '😴', 大哭: '😭', 尴尬: '😅', 发怒: '😠',
  调皮: '😜', 呲牙: '😁', 惊讶: '😲', 难过: '🙁', 囧: '😳', 抓狂: '😫', 吐: '🤮', 偷笑: '🤭', 愉快: '😊', 白眼: '🙄', 傲慢: '😤', 困: '😪', 惊恐: '😱',
  憨笑: '😄', 悠闲: '😌', 咒骂: '🤬', 疑问: '❓', 嘘: '🤫', 晕: '😵', 衰: '😩', 骷髅: '💀', 敲打: '🔨', 再见: '👋', 擦汗: '😓', 鼓掌: '👏', 坏笑: '😏',
  左哼哼: '😤', 右哼哼: '😤', 哈欠: '🥱', 鄙视: '😒', 委屈: '🥺', 快哭了: '🥲', 阴险: '😈', 亲亲: '😘', 可怜: '🥺', 笑脸: '😄', 生病: '😷', 脸红: '😳',
  破涕为笑: '😂', 恐惧: '😨', 失望: '😞', 无语: '😑', 嘿哈: '🙌', 捂脸: '🤦', 奸笑: '😏', 机智: '🤓', 皱眉: '😟', 耶: '✌️', 吃瓜: '🍉', 加油: '💪',
  汗: '😓', 天啊: '😱', Emm: '🤔', 社会社会: '😎', 旺柴: '🐶', 好的: '👌', 打脸: '🤕', 哇: '🤩', 翻白眼: '🙄', 让我看看: '👀', 叹气: '😮‍💨', 苦涩: '😣',
  裂开: '🫠', 嘴唇: '👄', 爱心: '❤️', 心碎: '💔', 拥抱: '🤗', 强: '👍', 弱: '👎', 握手: '🤝', 胜利: '✌️', 抱拳: '🙏', 拳头: '👊', OK: '👌', 合十: '🙏',
  啤酒: '🍺', 咖啡: '☕', 蛋糕: '🎂', 玫瑰: '🌹', 凋谢: '🥀', 菜刀: '🔪', 炸弹: '💣', 便便: '💩', 月亮: '🌙', 太阳: '☀️', 庆祝: '🎉', 礼物: '🎁',
  红包: '🧧', 發: '💰', 烟花: '🎆', 爆竹: '🧨', 猪头: '🐷', 跳跳: '💃', 发抖: '🥶', 转圈: '💫',
  比心: '🫰', 赞: '👍', 点赞: '👍', 強: '👍', ThumbsUp: '👍', 笑哭: '😂', 笑哭了: '😂', 破涕為笑: '😂', 哭惹: '😭', 哭哭: '😭', 泪奔: '😭', 大笑: '😆', 尬笑: '😅', 汗颜: '😅', 流汗: '😓',
  飞吻: '😘', 派对: '🥳', 感谢: '🙏', 黄脸祈祷: '🙏', Worship: '🙏', 打call: '🙌', 一起加油: '💪', doge: '🐶', Doge: '🐶', Facepalm: '🤦', 掩面: '🤦', 看: '👀', 暗中观察: '👀', 思考: '🤔', 举手: '🙋',
  石化: '🗿', 舔屏: '🤤', 色色: '😍', Grin: '😁', 愛心: '❤️', 钱: '💰' };
// 只处理 esc() 之后的文本
const wxEmo = h => h.replace(/\[([^[\]&<>]{1,8})\]/g, (s, k) => { const e = WX_EMO[k] || WX_EMO[k.replace(/R$/, '')]; return e ? `<span class="wx-emo" title="${s}">${e}</span>` : s; });
// 聊天图片：缩略图；点开用看大图弹窗（有高清给高清），左右切换这个会话里的图；微信没下载过的退回「[图片]」
const wxImg = m => `<img class="wx-img" src="/api/wechat-local/img?u=${encodeURIComponent(wxConvoU)}&md5=${esc(m.img)}" loading="lazy" alt="${W('[图片]','[Image]')}" onclick="wxImgBig(this)" onerror="wxImgGone(this)">`;
function wxImgGone(el, t = W('[图片]','[Image]')) { const s = document.createElement('span'); s.className = 'wx-bubble'; s.textContent = t; el.replaceWith(s); }
// 聊天视频：微信存的 mp4 直接内嵌播放（能拖动、全屏）；微信没下载过的退回「[视频]」
const wxVideo = m => `<video class="wx-vid" src="/api/wechat-local/video?md5=${esc(m.video)}" poster="/api/wechat-local/video?md5=${esc(m.video)}&thumb=1" controls preload="metadata" onloadedmetadata="wxVidCheck(this)" onerror="wxImgGone(this, W('[视频]','[Video]'))"></video>`;
// 聊天语音：解成 WAV 内嵌播放；「转文字」走设置里的语音转写，转过的直接回
const wxVoice = m => `<span class="wx-bubble wx-voice"><audio src="/api/wechat-local/voice?id=${esc(m.voice)}" controls preload="none" onerror="wxVoiceGone(this)"></audio><button class="mini" onclick="wxVoiceText(this, '${esc(m.voice)}')">${L(['转文字', 'Transcribe'])}</button></span>`;
// 点了播放却放不出来：写明原因（多半是微信还没把它下载到本机）
async function wxVoiceGone(el) {
  const why = await fetch(el.getAttribute('src')).then(r => r.ok ? '' : r.text(), () => '');
  wxImgGone(el.parentNode, W('[语音]','[Voice]') + (why ? ' ' + oneLang(why) : ''));
}
// 链接 / 公众号文章 → 卡片：标题 + 摘要 + 来源公众号，点开交系统浏览器（关注群里的文章只留卡片，要处理再手动走采集）
const wxLinkCard = m => `<div class="wx-bubble wx-linkcard" role="button" tabindex="0" onclick="openUrl(${jsq(m.url)})" onkeydown="if(event.key==='Enter'||event.key===' '){event.preventDefault();openUrl(${jsq(m.url)})}" title="${esc(m.miss ? oneLang(m.miss) : m.url)}" translate="no">
  <div class="wx-lc-t">${esc(m.text || L(['链接', 'Link']))}</div>
  ${m.link_desc && m.link_desc.replace(/[\s⠀]/g, '') ? `<div class="wx-lc-d">${esc(m.link_desc)}</div>` : ''}
  <div class="wx-lc-s">${esc(m.link_source || L(['链接', 'Link']))} · ${m.miss ? `<span class="warn-t">${W('未收录','Not saved')}</span> · ` : ''}${L(['打开 ↗', 'Open ↗'])}</div></div>`;
// 视频号卡片 → 封面（有 http 地址才显示）+ 描述 + 作者 + 时长（视频本身地址带 token，不能直开，只规整展示）
const wxFinderCard = m => { const f = m.finder || {}; const cover = /^https?:/.test(f.cover || '') ? `<img class="wx-lc-cover" src="${esc(f.cover)}" alt="" loading="lazy" onerror="this.remove()">` : '';
  return `<div class="wx-bubble wx-linkcard wx-finder" style="cursor:default" translate="no">${cover}
  <div class="wx-lc-t">${esc(f.desc || f.nickname || m.text)}</div>
  <div class="wx-lc-s">${f.live ? L(['视频号直播', 'Channels live']) : L(['视频号', 'Channels'])}${f.desc && f.nickname ? ' · ' + esc(f.nickname) : ''}${f.duration ? ' · ' + Math.round(f.duration) + 's' : ''}</div></div>`; };
async function wxVoiceText(b, id) {
  b.disabled = true; b.textContent = L(['转写中…', 'Transcribing…']);
  const r = await post('/api/wechat-local/voice', { id });
  // 转过的有缓存、不用转写设置；没缓存又没设转写才问
  if (r.error) { b.disabled = false; b.textContent = L(['转文字', 'Transcribe']); return await asrReady().catch(() => true) ? toast('✗ ' + r.error) : asrGate(L(['取消', 'Cancel'])); }
  const t = document.createElement('span'); t.className = 'wx-vtext'; t.textContent = r.text || L(['（未识别到内容）', '(nothing recognized)']); b.replaceWith(t);
}
// 解不出 HEVC 画面：提示条给「安装 HEVC 扩展」，一次会话只提一次。点了问：商店装（免费版），商店装不上就直接装官网托管的安装包
let hevcTold = false;
function hevcHint() {
  if (hevcTold || /Mac/.test(navigator.platform)) return;
  hevcTold = true;
  toast(L(['该视频为 H.265 编码，安装 HEVC 扩展后可显示画面', 'This video is H.265; install the HEVC extension to see the picture']), { label: L(['安装 HEVC 扩展', 'Install HEVC']), run: hevcAsk });
}
async function hevcAsk() {
  const v = await askPop(null, { title: L(['安装 HEVC 视频扩展', 'Install HEVC Video Extensions']),
    msg: L(['微软免费的「设备制造商」版。商店会先请求一次管理员权限，以便在采集时联网。', 'Microsoft’s free “from Device Manufacturer” edition. The Store asks for admin once so it can go online while capturing.']),
    actions: [['direct', L(['不经商店，直接安装', 'Install without the Store'])], ['store', L(['打开商店', 'Open the Store']), 'pri']] });
  if (v === 'store') return post('/api/hevc/store', {}).then(r => r.error && toast('✗ ' + r.error));
  if (v !== 'direct') return;
  toast(L(['正在下载并安装 HEVC 扩展（约 11 MB）…', 'Downloading and installing HEVC (~11 MB)…']));
  const r = await post('/api/hevc/install', {});
  toast(r.error ? '✗ ' + r.error : L(['HEVC 扩展已安装，重新打开视频即可显示画面', 'HEVC installed; reopen the video to see the picture']));
}
// 微信视频约八成是 H.265，WebView2 没有 HEVC 解码，只有声音没画面：换成封面，点开交给系统播放器
function wxVidCheck(v) {
  if (v.videoWidth) return;
  hevcHint();
  const md5 = new URL(v.src).searchParams.get('md5'), b = document.createElement('button');
  b.className = 'wx-vx'; b.title = L(['用系统播放器打开', 'Open in the system player']);
  b.innerHTML = `<img src="${v.poster}" alt=""><span>▶ ${L(['系统播放', 'System player'])}</span>`;
  b.onclick = () => post('/api/wechat-local/video', { md5 }).then(r => r.error && toast('✗ ' + r.error));
  v.replaceWith(b);
}
function wxImgBig(el) {
  const all = [...document.querySelectorAll('#wxConvoMsgs .wx-img')];
  picOpen(all.map(i => i.src + '&hd=1'), all.indexOf(el));
}
// 合并转发的聊天记录：聊天里只放一张卡——标题 + 前 4 条「发送人：内容」一行一条 +「聊天记录 · N 条」；
// 点开单独弹窗按聊天排。嵌套的聊天记录在弹窗里也是这样一张卡
let wxRecMsgs = [], wxChatGeneration;
const recTitle = m => (m.text || '').replace(/^\[聊天记录\] ?/, '') || L(['聊天记录', 'Chat history']);
function wxRecCard(m, open) {
  const line = x => `<div class="wx-rec-l"><b translate="no">${esc(x.from || '')}</b>${x.from ? '：' : ''}<span translate="no">${wxEmo(esc(x.text))}</span></div>`;
  return `<div class="wx-bubble wx-rec" role="button" tabindex="0" onclick="${open}"><div class="wx-rec-t" translate="no">${esc(recTitle(m))}</div>
    <div class="wx-rec-b">${m.record.slice(0, 4).map(line).join('')}</div>
    <div class="wx-rec-f">${L([`聊天记录 · ${m.record.length} 条`, `Chat history · ${m.record.length}`])}</div></div>`;
}
function recJump(id){
  const i=forwardDesk?.levels.at(-1)?.items.findIndex(x=>x?.id===id);
  if(i>=0)ffJump(i);
}
