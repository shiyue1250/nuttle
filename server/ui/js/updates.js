// 系统代理：状态由服务端缓存，轮询只读；证书与系统代理只在点击时改
function renderSettings() {
  const p = state.proxy || {};
  put($('certState'), p.cert_installed
    ? `<span class="stt on">${L(['已安装', 'Installed'])}</span>`
    : `<span class="stt">${L(['未安装', 'Not installed'])}</span>`);
  put($('certAct'), p.cert_installed
    ? `<details class="more"><summary class="mini" aria-label="${L(['更多', 'More'])}">⋯</summary><div class="more-pop"><button class="ghost danger-t" onclick="this.closest('details').open=false;certUninstall()">${L(['卸载证书…', 'Uninstall the certificate…'])}</button></div></details>`
    : `<button class="mini" onclick="proxyCert(true)">${L(['安装', 'Install'])}</button>`);
  const ago = state.ext.config_ago, alive = ago !== null && ago < EXT_ALIVE, old = alive && extOld(state.ext.version, state.ext.latest);
  $('extState').textContent = !alive ? '未连接' : old ? '需要更新' : '已连接';
}
// 应用内更新（src-tauri/src/updater.rs）：设置页手动查；启动后自动查、之后每 6 小时再查；有新版本侧栏「设置」与「通用」挂小红点，同一版本只提示一句
let updInfo = null, updToasted = '';
// 视频下载组件
// 视频下载组件：读取失败（HTTP 错误 / error 体 / 断网）不写「未安装」——从没读到过写原因 + 重试，
// 有上次状态就留着标「未更新」；只有后台真在装（busy）才禁用按钮；装 / 更新失败后按钮恢复
let comp = null, compErr = '', compSeq = 0;
async function compLoad() {
  const seq = ++compSeq;
  let r, e = '';
  try { r = await req('/api/components'); if (r?.error) throw new Error(r.error); } catch (x) { e = x.message || String(x); }
  if (seq !== compSeq) return;
  if (e) compErr = e; else { comp = r; compErr = ''; }
  compRender();
}
function compRender() {
  const r = comp, retry = ` · <a class="olink" role="button" tabindex="0" onclick="compLoad()" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a>`;
  $('cpQjs').closest('.ai-row').hidden = !r;
  if (!r) {
    $('compState').innerHTML = compErr ? errTiny(compErr, 'compLoad()') : L(['读取中…', 'Loading…']);
    $('btnComp').hidden = true; return;
  }
  $('btnComp').hidden = false;
  $('cpYt').textContent = r.installed ? r.ytdlp || '' : ''; $('cpQjs').innerHTML = r.installed ? `<span class="mono">${esc(String(r.quickjs || '').replace(/^v/, ''))}</span> · ${L(['yt-dlp 自带', 'bundled with yt-dlp'])}` : '';
  $('cpQjsSt').className = 'cp-st' + (r.installed ? ' on' : ''); $('cpQjsSt').textContent = r.installed ? L(['就绪', 'Ready']) : L(['未安装', 'Not installed']);
  $('compState').className = 'cp-st' + (r.installed && !r.busy ? ' on' : '');
  $('compState').innerHTML = esc(r.busy ? L(['正在安装 / 更新…', 'Installing / updating…'])
    : r.ready ? L(['当前下载完成后更新', 'Updates after the current download'])
    : r.installed ? L(['就绪', 'Ready'])
    : L(['未安装', 'Not installed'])) + (compErr ? L(['（未更新）', ' (not refreshed)']) + retry : '');
  $('btnComp').textContent = r.installed ? L(['检查更新', 'Check for updates']) : L(['安装', 'Install']);
  $('btnComp').disabled = !!r.busy;
}
async function compUpdate() {
  const b = $('btnComp');
  if (b.disabled) return;
  b.disabled = true;
  $('compState').textContent = L(['正在安装 / 更新…', 'Installing / updating…']);
  const r = await post('/api/components').catch(e => ({ error: e.message }));
  toast(r && r.error ? L([`视频下载组件安装失败：${r.error}`, `Video download component failed: ${r.error}`]) : L(['视频下载组件已就绪', 'Video download component ready']));
  b.disabled = false;   // 先恢复；后台真忙由重读的 busy 再禁用
  await compLoad();
}
async function dlLink(){
  if(dlParsing||dlPaused===null)return;
  const input=$('dlUrl'),url=input.value.trim(),g=teamPageGeneration;
  if(!url)return input.focus();
  let parsed;
  try{parsed=new URL(url);}catch{}
  if(!parsed||!['http:','https:'].includes(parsed.protocol)||parsed.username||parsed.password)
    return dlMessage(W('需填写不含账号密码的网页链接','Enter a web link without a username or password'),true);
  const live=()=>g===teamPageGeneration&&view==='dl'&&input.value.trim()===url;
  dlParsing=true;$('dlUrlBtn').disabled=true;$('dlUrlBtn').textContent=W('解析中…','Reading…');
  dlNote();
  try{
    const {preview:v}=await postJ('/api/downloads/link',{url,preview:true});
    if(!live())return;
    if(!v?.title)throw Error(W('无法读取文件信息','File details unavailable'));
    if(v.existing?.id){
      dlMessage(W('任务已存在，未重复下载','This download already exists'));
      $('dlQ').value='';await dlTab('');
      const old=$('dlList').querySelector(`[data-did="${+v.existing.id}"]`);
      old?.scrollIntoView({block:'nearest'});old?.querySelector('.dl-ops button')?.focus();
      return;
    }
    const info=[parsed.hostname,v.extension?.toUpperCase(),v.bytes?W('约 ','About ')+fmtBytes(v.bytes):''].filter(Boolean).join(' · ');
    const ok=await askPop(null,{title:W('确认下载文件','Confirm file'),input:false,
      html:`<div class="dl-review"><b translate="no">${esc(v.title)}</b><span>${esc(info)}</span><span>${W('保存到','Save to')} ${esc(v.dir)}</span></div>`,
      ok:W('加入队列','Add to queue')});
    if(ok===null||!live())return;
    $('dlUrlBtn').textContent=W('加入中…','Adding…');
    const r=await postJ('/api/downloads/link',{url});
    if(!r?.download?.id)throw Error(W('未收到下载任务编号','No download task returned'));
    if(!live())return;
    input.value='';$('dlQ').value='';
    dlMessage(r.download.state==='done'?W('已找到本地文件','Found a local file'):W('已加入下载队列','Added to the queue'));
    await dlTab('');poll();
  }catch(e){if(live())dlMessage(e.message,true,dlIssue(rawErr(e))==='component');}
  finally{dlParsing=false;$('dlUrlBtn').disabled=dlPaused===null;$('dlUrlBtn').textContent=W('解析链接','Read link');}
}
async function updCheck(manual) {
  const r = await fetch('/api/update').then(x => x.json()).catch(() => ({ error: '无法连接本机服务' }));
  if (r.error) { if (manual) toast(r.error); return; }
  updInfo = r;
  document.querySelectorAll('#navSc, #scNav [data-g=devTools]').forEach(e => e.classList.toggle('upd-dot', !!r.available));
  // 开着自动下载：下好了才提示一次；没开：查到就提示
  if (r.available && !manual && updToasted !== r.version && (r.ready || r.auto === false)) {
    updToasted = r.version;
    toast(r.ready ? L([`新版本 ${r.version} 已下载，重启后安装`, `${r.version} downloaded; installs on restart`])
      : `有新版本 ${r.version}`, { label: L(['更新', 'Update']), run: updInstall });
  }
  // 后台正在下：过一分钟再看是否下好
  if (r.downloading) setTimeout(() => updCheck(false), 60e3);
  else if (manual && !r.available) toast('已是最新版本');
}
// 版本说明：弹窗。编译时嵌入的 CHANGELOG.md（不联网，离线也能看）各版本新的在上；有新版本时最上面先列它的（更新服务给的说明）
let verLog = null;
const updNotes = u => (LANG === 'en' && u.notes_en) || u.notes || '';   // 更新服务给的说明，有英文版就用英文版
function verOpen() { if (!verLog) put($('verNotesBody'), tmLoadingState()); verNotesLoad(); if (!dlgVer.open) dlgVer.showModal(); }
async function verNotesLoad() {
  if (!verLog) {
    try { verLog = await req('/api/changelog'); }
    catch (e) { return put($('verNotesBody'), errBar(L(['无法读取版本说明', 'Couldn’t load release notes']), e.message, 'verNotesLoad()')); }
  }
  const one = (v, meta, items) => `<div class="ver-v"><b translate="no">${esc(v)}</b><span class="sub">${esc(meta)}</span></div>
    <ul class="ver-n" translate="no">${items.map(x => `<li>${esc(x)}</li>`).join('')}</ul>`;
  // 更新服务的说明是一段纯文本：去掉「x.y.z 更新内容：」那一行和每行开头的「· / -」
  const next = updInfo?.available ? updNotes(updInfo).split('\n').map(x => x.trim().replace(/^[·•-]\s*/, '')).filter(x => x && !/更新内容[:：]$/.test(x)) : [];
  const vs = (LANG === 'en' && verLog.versions_en) || verLog.versions || [];
  put($('verNotesBody'), (next.length ? one(updInfo.version, L(['新版本', 'New version']), next) : '')
    + (vs.map(v => one(v.version, [v.version === verLog.current ? L(['当前版本', 'Current']) : '', fmtYmd(v.date)].filter(Boolean).join(' · '), v.items)).join('')
      || `<p class="sub">${esc(L(['暂无版本说明', 'No release notes yet']))}</p>`));
}
async function updInstall() {
  const ok = await ask({ title: `更新到 ${updInfo.version}`, msg: (updNotes(updInfo) ? updNotes(updInfo) + '\n\n' : '') + L(['囤囤鼠将重启完成更新，重启期间暂停采集，数据不受影响', 'Nuttle restarts to finish the update. Capture pauses meanwhile; your data is safe']), input: false, ok: '更新' });
  if (ok === null) return;
  $('updTitle').textContent = L([`正在更新到 ${updInfo.version}`, `Updating to ${updInfo.version}`]);
  $('updBar').style.width = '0'; $('updPct').textContent = L(['准备下载…', 'Preparing download…']);
  dlgUpd.showModal();
  const t = setInterval(async () => {
    const p = await fetch('/api/update/progress').then(x => x.json()).catch(() => null);
    if (!p || !p.total) return;
    const n = Math.floor(p.downloaded * 100 / p.total);
    $('updBar').style.width = n + '%';
    $('updPct').textContent = n >= 100 ? L(['下载完成，正在安装…', 'Downloaded, installing…']) : L([`正在下载 ${n}%`, `Downloading ${n}%`]);
  }, 1000);
  const r = await post('/api/update').catch(() => null);
  // 成功时进程已被安装包接手，走不到这里；走到这里就是失败了
  clearInterval(t);
  dlgUpd.close();
  toast(r && r.error ? r.error : '更新未完成，稍后重试');
  updCheck(false);
}
setTimeout(() => updCheck(false), 8000);
setInterval(() => updCheck(false), 6 * 3600e3);
