const pcHasKit = c => !c.work && (c.media || []).length > 0;
// 正文的前几行，去掉 Markdown 记号，给手机预览用
const pcPlain = md => md.split('\n').map(l => l.replace(/^#+\s*|^[-*]\s+|\*\*/g, '').trim()).filter(Boolean).join('\n');
// 阅读态：完整标题 + 一行「类型 · 状态」+ 一个主按钮（已发：打开发布的那条；没发：编辑）+ ⋯ 管理；
// 已发且有发布后数据时两个页签，默认「发布后记录」；正文只读（公众号成稿预览），引用 / 版本 / 分享在文末
function pcResumeControl(pid){
  if(!pid||smp||tm?.shares?.['project:'+pid])return '';
  const session=pjSesAllList().find(s=>s._pid===pid)||pj?.projects?.find(p=>p.id===pid)?.recent?.[0];
  if(!session)return '';
  return `<button class="ghost-pill pc-resume" onclick="pcResumeSession(${Number(pid)},${jsq(session.id)})" title="${esc(session.title||'')}">${ndsIcon('chat')}${W('继续会话','Resume chat')}</button>`;
}
async function pcResumeSession(pid,sid){
  const origin=view,current=origin==='pc'?pc.cur:wkOutCur,generation=teamPageGeneration;
  const active=()=>origin===view&&generation===teamPageGeneration&&current===(origin==='pc'?pc.cur:wkOutCur);
  if(!current||current.project_id!==pid||smp||tm?.shares?.['project:'+pid])return;
  try{
    const data=await resumeRead();
    if(!active())return;
    if(!data.rows.some(s=>s.sid===sid&&s.pid===pid)||tm?.shares?.['project:'+pid])throw Error(W('当前没有可访问的会话','Conversation unavailable'));
    if(origin==='pc'&&!await pcFlush(true))return;
    if(!active())return;
    pj=data.projects;agData=ses.ag=data.ag;asOpen(pid,sid);
  }catch(e){if(active())toast(e.message);}
}
function pcReadView(c, opt) {
  const pub = c.status === 'published', kit = pcHasKit(c), xhs = c.kind === 'xhs', tabs = pub && !!c.after, sec = tabs ? pc.sec || 'after' : 'content';
  // 主按钮只有一个：已发的看发布的那条，待发的去备图文，其余交给会话
  const pack = !smp && pubEligible(c) && !pc.ver, cite = resumeAllowed() && !!teamPageScope, first = pub ? 'url' : pack && c.status === 'ready' ? 'pack' : cite ? 'cite' : '';
  const btn = (k, go, t) => `<button class="${first === k ? 'pri' : 'ghost'}" onclick="${go}">${t}</button>`;
  const go = { pack: pack ? btn('pack', `pubOpen('package',${c.id})`, W('图文物料', 'Article assets')) : '', cite: cite ? btn('cite', 'pcCite()', W('引用到会话', 'Quote in chat')) : '',
    url: pub ? c.url ? btn('url', `openUrl(${jsq(c.url)})`, xhs ? L(['打开笔记', 'Open post']) : L(['打开发布地址', 'Open published link'])) : btn('url', 'pcPubUrl(this)', L(['补填发布链接', 'Add post link'])) : '' };
  const sh = pcShOf(c.id), t = c.after?.track || {}, doc = PC_DOC.has(c.kind);
  // 关联项目：标题下一行显示，⋯ 里改；项目列表没读过就读一次再画
  if (!pj && !pcG.pjAsk) { pcG.pjAsk = 1; req('/api/projects').then(x => { pj = x; pcRender(); }).catch(() => { }); }
  const pjOpt = `<option value="0">${L(['不关联', 'None'])}</option>` + (pj?.projects || []).map(p => `<option value="${p.id}"${p.id === c.project_id ? ' selected' : ''}>${esc(p.name)}</option>`).join('');
  const menu = wkMore(['pack', 'cite'].map(k => k === first ? '' : go[k]).join('') + `<button class="ghost" onclick="pcExport('md')">${W('复制全文','Copy all')}</button>`
    + `<div class="pc-mrow"><label>${L(['类型', 'Type'])}<nt-select class="mini" onchange="pcSave({kind:this.value})">${opt(PC_KIND, c.kind)}</nt-select></label>${doc ? '' : `<label>${L(['状态', 'Status'])}<nt-select class="mini" onchange="pcStatus(this)">${opt(PC_ST, c.status)}</nt-select></label>`}<label>${L(['项目', 'Project'])}<nt-select class="mini" onchange="pcPjSet(this.value)">${pjOpt}</nt-select></label></div>`
    + (pub && c.url ? `<button class="ghost" onclick="pcPubUrl(this.closest('details'))">${L(['改发布链接', 'Change post link'])}</button>` : '')
    + (doc ? '' : `<button class="ghost" onclick="pcBind(this.closest('details'))">${L(['关联到已发的内容…', 'Link to a published post…'])}</button>`)
    + (t.ref ? `<button class="ghost" onclick="pcBind(this.closest('details'), true)">${L(['解除关联', 'Unlink'])}</button>` : '')
    + '<hr class="wk-hr">'
    + `<button class="ghost" onclick="pcShare(this.closest('details'))">${sh && !sh.expired ? L(['复制分享链接', 'Copy share link']) : L(['分享…', 'Share…'])}</button>`
    + `<button class="ghost" onclick="pcExport('wechat')">${L(['复制为公众号格式', 'Copy for WeChat'])}</button><button class="ghost" onclick="pcExport('xhs')">${L(['复制为小红书文案', 'Copy for RedNote'])}</button>`
    + `<button class="ghost" onclick="pcAgent()">${L(['交给我的 AI', 'Hand to my AI'])}</button>`
    + (c.kind === 'assess' ? `<button class="ghost" onclick="pcPartner(this.closest('details'))">${L(['发给伙伴', 'Send to partner'])}</button>` : '')
    + (kit ? `<button class="ghost" onclick="pcKitDir(${jsq(c.media[0].file)})">${L(['打开文件夹', 'Show in folder'])}</button><button class="ghost" onclick="pcKitClear()">${L(['移除文件', 'Remove files'])}</button>` : '')
    + `<hr class="wk-hr"><button class="ghost danger-t" onclick="pcDel(this.closest('details'))">${L(['删除…', 'Delete…'])}</button>`);
  const title=(pc.ver&&c.versions.find(v=>v.version===pc.ver)?.title)||c.title||W('未命名','Untitled');
  const owner=pcPjName(c.project_id);
  const seg=tabs?`<div class="seg-pill">${[['content',W('阅读','Read')],['after',W('发布跟踪','After posting')]].map(([k,t])=>`<button id="pcSec-${k}" class="${sec===k?'act':''}" onclick="pcSec('${k}')">${t}</button>`).join('')}</div>`:'';
  const find=`<details class="more pc-search-in"><summary aria-label="${W('搜索本文','Find in article')}" title="${W('搜索本文','Find in article')}">${ndsIcon('search')}</summary><div class="more-pop"><input id="pcFindQ" type="search" class="pj-search" value="${esc(pc.findQ||'')}" placeholder="${W('搜索本文','Find in article')}" aria-label="${W('搜索本文','Find in article')}" oninput="pc.findQ=this.value;pcFind(0)" onkeydown="if(event.key==='Enter'){event.preventDefault();pcFind(event.shiftKey?-1:1)}"><span class="num pc-find-n" id="pcFindN"></span></div></details>`;
  const off=pcRailHid(),name=W('来源与版本','Sources and versions'),kind=L(PC_KIND[c.kind]||PC_KIND.other);
  const hd=`<div class="sub-hd pc-shd" data-bar><div class="sub-hd-l"><button class="nds-icon back-btn" title="${W('返回','Back')}" aria-label="${W('返回','Back')}" onclick="pcBack()">${ndsIcon('back')}</button>${seg||`<h2>${kind}</h2>`}${pc.ver?`<span class="num">${W(`第 ${pc.ver} 版`,`Version ${pc.ver}`)}</span>`:''}</div>
    <div class="sub-hd-r">${sec==='content'?find+`<button class="nds-icon" id="pcRailBtn" title="${name}" aria-label="${name}" aria-pressed="${!off}" onclick="pcRailT()">${ndsIcon('panel')}</button>`:''}${menu}<button onclick="pcMode('edit')">${W('编辑','Edit')}</button>${go[first]||''}</div></div>`;
  const meta=`<div class="lk-mt">${owner?`<button type="button" class="pc-pj" onclick="wkGo(${c.project_id})">${sideHue(owner)}<b translate="no">${esc(owner)}</b></button>`:''}
    ${doc?'':`<span class="stt ${{ready:'warn',published:'on'}[c.status]||''}">${L(PC_ST[c.status]||PC_ST.draft)}</span>`}<span>#${c.id}</span>${c.updated?`<span>${fmtAgo(c.updated)}</span>`:''}
    ${(c.source||'').startsWith('desk:')?`<button type="button" class="lk-more" onclick="pcJobGo(${c.id})">${W('回到原委托','Back to the job')}</button>`:''}</div>`;
  return hd + `<section class="pc-read pc-rd lk-rd"><h1 translate="no">${esc(title)}</h1>${meta}${sec === 'after' ? pcAfterView(c) : `${pc.ver ? pcVerBar(c) : ''}${kit ? pcKitView(c) : ''}<div class="pc-pv" id="pcPv" translate="no"></div>`}</section>`
    + (off || sec !== 'content' ? '' : pcRail(c));
}
// 引用到会话：打开这个项目最近的会话，把「成品 #编号《标题》」写进输入框，不发送；项目里没有会话的由人选一个
async function pcCite(){
  const c=pc.cur,name=c.title||W('未命名','Untitled'),text=W(`成品 #${c.id}《${name}》`,`Piece #${c.id} “${name}”`);
  const s=c.project_id&&(pjSesAllList().find(x=>x._pid===c.project_id)||pj?.projects?.find(p=>p.id===c.project_id)?.recent?.[0]);
  if(!s)return ndsQuoteRecord({t:'item',title:text,project_id:null},()=>view==='pc'&&pc.cur===c,async()=>true,text);
  if(!await pcFlush(true)||view!=='pc'||pc.cur!==c)return;
  asOpen(c.project_id,s.id);ndsInsertPrompt('as',text+'\n');
}
function pcSec(s) {
  pc.sec = s; pcRender(); $('pcSec-' + s)?.focus(); }
// 文末：分享状态、引用（没有就如实写）、历史版本；视频作品另带发布地址（它没有阅读态主按钮）
function pcSide(c, url, open) {
  return `${url && c.url ? `<span>${L(['发布地址', 'Published at'])}${W('：', ': ')}<a class="olink" onclick="openUrl(${jsq(c.url)})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(c.url)}</a></span>` : ''}${pcShLine(c)}
    ${c.refs.length ? `<details${open ? ' open' : ''}><summary>${L([`引用 ${c.refs.length} 处`, `${c.refs.length} sources`])}</summary>${c.refs.map(r => `<div translate="no"><a class="olink" onclick="pcRef(${jsq(r.ref)})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(r.label || r.ref)}</a>${r.quote ? ` · ${W('「', '“')}${wxEmo(esc(r.quote))}${W('」', '”')}` : ''}</div>`).join('')}</details>` : `<span>${L(['未附引用记录', 'No sources attached'])}</span>`}
    ${c.versions.length ? `<details${open ? ' open' : ''}><summary>${L([`历史版本 ${c.versions.length}`, `${c.versions.length} versions`])}</summary>${c.versions.map(v => `<div>v${v.version} · ${fmtAgo(v.created)} · ${esc(v.by === 'human' ? L(['你', 'you']) : v.by.replace('agent:', ''))} · ${v.chars} ${L(['字', 'chars'])} <a class="pc-open" onclick="pcMode('view').then(() => pcVer(${v.version}))" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['打开', 'Open'])}</a></div>`).join('')}</details>` : ''}`;
}
// 编辑态：标题、正文两个框 + 保存状态 + 「完成编辑」（存不上会问放弃还是留下，见 pcFlush）；小红书带字数上限
function pcEditView(c) {
  const lim = PC_LIM[c.kind];
  return `<div class="sub-hd pc-shd" data-bar><div class="sub-hd-l"><button class="nds-icon back-btn" title="${W('返回', 'Back')}" aria-label="${W('返回', 'Back')}" onclick="pcBack()">${ndsIcon('back')}</button><h2>${W('编辑', 'Edit ')}${L(PC_KIND[c.kind] || PC_KIND.other)}</h2><span class="num">#${c.id}</span></div>
    <div class="sub-hd-r">${lim ? '<small class="pc-n" id="pcTitleN"></small><small class="pc-n" id="pcBodyN"></small>' : ''}<span class="sub" id="pcSaved" role="status" aria-live="polite"></span><button class="pri" onclick="pcMode('view')">${L(['完成编辑', 'Done'])}</button></div></div>
    <div class="pc-edit"><textarea class="pc-title" id="pcTitle" rows="1" aria-label="${esc(L(['标题', 'Title']))}" oninput="pc.dirtyT=true;pcGrow(this);pcCount()" onchange="pcSaveTitle(this)" onkeydown="if(event.key==='Enter'){event.preventDefault();this.blur()}" translate="no">${esc(c.title)}</textarea>
    <textarea id="pcBody" aria-label="${esc(L(['正文', 'Text']))}" spellcheck="false" oninput="pc.dirty=true;pcAutosave();pcCount()" translate="no">${esc(c.body)}</textarea></div>`;
}
// 发布物料（你的 AI 经 MCP write_piece 放进来的视频 / 封面 / 图片，只在本机）：封面小图 + 没发时去发 + 标题 / 正文分开复制（平台上是两个框）
function pcKitView(c) {
  const m = c.media, src = x => x && `/api/pieces/media?id=${c.id}&file=${encodeURIComponent(x.file)}`;
  const vid = m.find(x => x.role === 'video'), cov = m.find(x => x.role === 'cover'), imgs = m.filter(x => x.role === 'image');
  if (!vid && !cov) return '';
  return `<div class="pc-kit"><div class="pc-cover">${vid ? `<div class="pc-ph-v" onclick="if(!this.classList.contains('on')){this.classList.add('on');const v=this.firstChild;v.controls=true;v.play().catch(()=>{})}"><video class="pc-ph-m" src="${src(vid)}" ${cov ? `poster="${src(cov)}"` : ''} playsinline preload="none"></video><i>▶</i></div>`
    : `<img class="pc-ph-m" src="${src(cov)}" alt="">`}</div><div class="pc-acts">${pcKitActs(c)}</div></div>`;
}
// 封面右边的动作：没发时去发 + 标题 / 正文分开复制（平台上是两个框）
const pcKitActs = c => (c.status === 'published' ? '' : (c.kind === 'xhs' ? `<button onclick="openUrl('https://creator.xiaohongshu.com/publish/publish')">${L(['打开小红书发布页', 'Open RedNote publisher'])}</button>` : '')
    + `<button onclick="pcPubMark(this)">${L(['标为已发', 'Mark published'])}</button>`)
  + `<button onclick="pcCopyF(this, 'title')">${L(['复制标题', 'Copy title'])}</button><button onclick="pcCopyF(this, 'body')">${L(['复制正文', 'Copy text'])}</button>`;
// 右边那一栏（点标题栏的来源按钮才有）：评论 · 来源 · 目录 · 配图 · 历史版本，没有内容的那段不出；
// 历史版本点开 = 只读看那一版
function pcRail(c) {
  const imgs = (c.media || []).filter(x => x.role !== 'video'), sh = pcShLine(c);
  const part = (id, name, n, body) => `<section id="${id}"${n ? '' : ' hidden'}><h3 class="lk-h">${L(name)}<span class="num">${n || ''}</span></h3>${body}</section>`;
  const row = (tag, when, by, n, v) => `<button type="button" class="lk-ln"${pc.ver === v ? ' aria-current="true" disabled' : ` onclick="pcVer(${v})"`}><span class="lk-x"><b>${tag}</b><small>${[when, esc(by)].filter(Boolean).join(' · ')}</small></span><span class="lk-r">${n}</span></button>`;
  return `<aside class="side-pane pc-pane"><header><b>${W('来源与版本', 'Sources and versions')}</b><span class="grow"></span><button class="nds-icon" title="${W('关闭', 'Close')}" aria-label="${W('关闭', 'Close')}" onclick="pcRailT()">${ndsIcon('close')}</button></header><div class="as-pb">${sh ? `<div class="pc-side">${sh}</div>` : ''}`
    + part('pcCmF', ['评论', 'Comments'], pc.cm?.length, `<div class="ob-cm" id="pcCm">${pcCmHtml()}</div>`)
    + `<section><h3 class="lk-h">${W('来源', 'Sources')}<span class="num">${c.refs.length || ''}</span></h3>${pc.ver ? `<p class="lk-none">${W('历史版本需核对当时的正文与出处', 'Check the text and citations of this saved version')}</p>`
      : c.refs.map((r, i) => `<button type="button" class="lk-ln pc-cite" onclick="pcRef(${jsq(r.ref)})"><span class="lk-x"><b translate="no">${esc(r.label || r.ref || '#' + (i + 1))}</b>${r.quote ? `<q translate="no">${wxEmo(esc(r.quote))}</q>` : pcRefFrom(r.ref)}</span></button>`).join('') || `<p class="lk-none">${W('未附引用记录', 'No sources attached')}</p>`}</section>`
    + part('pcTocF', ['目录', 'Outline'], 0, '<div id="pcToc" class="pc-toc"></div>')
    + (c.kind === 'xhs' ? part('pcPicsF', ['配图', 'Images'], imgs.length, pcPics(c)) : part('pcPicsF', ['配图', 'Images'], 0, '<div class="pc-pics-g" id="pcPics"></div>'))   // 文章类只列正在看的这一版正文里用到的图，跟着版本走
    + part('pcVersF', ['历史版本', 'Versions'], c.versions.length + 1, row(L(['最新', 'Latest']), c.updated ? fmtAgo(c.updated) : '', '', (c.chars || c.body?.length || 0) + L(['字', ' ch']), null)
      + c.versions.map(v => row(W(`第 ${v.version} 版`, `Version ${v.version}`), fmtAgo(v.created), v.by === 'human' ? L(['你', 'you']) : v.by.replace('agent:', ''), v.chars + L(['字', ' ch']), v.version)).join(''))
    + '</div></aside>';
}
// 一段里来了内容才露出来
const pcPart = (id, n) => { const e = $(id); if (e) { e.hidden = !n; e.querySelector('.num').textContent = n || ''; } };
// 看旧版：只读；点「编辑」以这一版为底稿改，存下就是最新一版（旧的最新留成版本）
function pcVerBar(c) {
  const v = c.versions.find(x => x.version === pc.ver) || {};
  return `<div class="pc-verbar"><span>${v.created ? fmtAgo(v.created) + ' · ' : ''}${v.chars || 0} ${L(['字', 'chars'])}</span><a class="pc-open" onclick="pcVer(null)" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['回到最新版本', 'Back to latest'])}</a></div>`;
}
// 本文内搜索：只标当前正文（不是全局 Ctrl K）；CSS 高亮不改正文 DOM。Enter 下一个，Shift+Enter 上一个
// ponytail: 只在单个文本节点内匹配，跨粗体等标签断开的词搜不到；要支持时把各节点文字拼起来再映射回位置
let pcFindR = [], pcFindI = 0;
function pcFind(step) {
  const q = (pc.findQ || '').trim().toLowerCase(), pv = $('pcPv');
  if (!pv || !window.CSS?.highlights) return;
  if (!step) {
    pcFindR = []; pcFindI = 0;
    const w = document.createTreeWalker(pv, NodeFilter.SHOW_TEXT);
    for (let n; q && (n = w.nextNode());) { const t = n.data.toLowerCase(); for (let i = t.indexOf(q); i >= 0; i = t.indexOf(q, i + q.length)) { const r = new Range(); r.setStart(n, i); r.setEnd(n, i + q.length); pcFindR.push(r); } }
  } else if (pcFindR.length) pcFindI = (pcFindI + step + pcFindR.length) % pcFindR.length;
  const cur = pcFindR[pcFindI];
  CSS.highlights.set('pcf', new Highlight(...pcFindR));
  CSS.highlights.set('pcf1', new Highlight(...(cur ? [cur] : [])));
  if (cur) { pv.classList.add('tx-full'); cur.startContainer.parentElement.scrollIntoView({ block: 'center', behavior: step ? 'smooth' : 'auto' }); }
  if ($('pcFindN')) $('pcFindN').textContent = q ? `${cur ? pcFindI + 1 : 0}/${pcFindR.length}` : '';
}
async function pcPjSet(v) {
  const id = Number(v) || 0;
  if (await pcSave({ project_id: id })) { const it = pc.items.find(x => x.id === pc.cur?.id); if (it) it.project_id = id || null; toast(id ? L([`已关联到「${pcPjName(id)}」`, `Linked to “${pcPjName(id)}”`]) : L(['已取消关联', 'Unlinked'])); }
}
function pcRailT(){
  const y=document.querySelector('#pcView .pc-rd')?.scrollTop||0;
  pc.railOff=!pcRailHid();
  try{localStorage.setItem('pcRailOff',pc.railOff?'1':'0');}catch{}
  pcRender();pcPreview(y);
}
// 没附原话的出处：写来自哪里，同名的两条才分得开
const pcRefFrom = ref => { const m = /^nuttle:([^/]+)\/([^/]+)\/(.+)$/.exec(ref || ''); return m ? `<small class="sub" translate="no">${esc(platName(m[1]))} · ${esc(kindName(m[2]))} · ${esc(m[3].slice(-6))}</small>` : ''; };
function pcVer(v) { pc.ver = v; if (pc.sec !== 'content') pc.sec = 'content'; pcRender(); pcPreview(); }   // 在「发布跟踪」里点历史版本：切回阅读才看得到
function pcTocGo(i) { $('pcPv')?.classList.add('tx-full'); $('pcPv')?.querySelectorAll('h2,h3,h4')[i]?.scrollIntoView({ behavior: 'smooth', block: 'start' }); }
function pcPics(c) {
  const imgs = (c.media || []).filter(x => x.role !== 'video'), u = x => `/api/pieces/media?id=${c.id}&file=${encodeURIComponent(x.file)}`;
  return imgs.length ? `<div class="pc-pics-g">${imgs.map((x, i) => `<button type="button" class="media-thumb" title="${esc(x.file)}" onclick="picOpen(pc.cur.media.filter(x => x.role !== 'video').map(x => '/api/pieces/media?id=${c.id}&file=' + encodeURIComponent(x.file)), ${i})"><img src="${u(x)}" loading="lazy" alt="" onerror="this.remove()"></button>`).join('')}</div>` : '';
}
// 发布后记录：框架固定画全、铺满这一栏——
// 左：4 格数据（最新值 + 走势线）+ 每日记录表（展开、占满剩余高度）；右：关联 / 复盘 / 对标三张卡。没数据的框照样在，写一句缺什么、能补的给入口；
// 数值与记录日期一起写（不是实时值），未知写「—」不当 0
// 图文（长文、生财帖）的 views 是阅读不是播放，第 4 格放收藏（截图：生财帖走势写着播放 / 转发）
const pcM = c => c.kind === 'article' ? PC_M.map(([k, l]) => k === 'views' ? [k, ['阅读', 'Reads']] : [k, l]) : PC_M;
const pcBaseCols = c => pcM(c).filter(([k]) => (c.kind === 'xhs' ? ['likes', 'comments', 'shares', 'collects'] : c.kind === 'article' ? ['views', 'likes', 'comments', 'collects'] : ['views', 'likes', 'comments', 'shares']).includes(k));
const pcVal = v => v == null || v === '' || !Number.isFinite(+v) ? null : +v;   // 缺失 = null，不当 0（表格写「—」，走势线断开）
// 走势线：横轴按真实日期间隔；缺值那天断开（不补 0、不连成假趋势）；已知点不到 2 个不画；孤立的一个点画小圆点
function pcSpark(st, k) {
  const t0 = Date.parse(st[0]?.day), span = Date.parse(st[st.length - 1]?.day) - t0;
  if (!(span > 0)) return '';
  const pts = st.map(s => [(Date.parse(s.day) - t0) / span, pcVal(s.data[k]), s.day]), known = pts.filter(p => p[1] != null);
  if (known.length < 2) return '';
  const mx = Math.max(...known.map(p => p[1])), mn = Math.min(...known.map(p => p[1])), xy = ([x, v]) => [(x * 120).toFixed(1), (28 - (v - mn) / ((mx - mn) || 1) * 24).toFixed(1)];
  const segs = [];
  let cur = [];
  for (const p of pts) { if (p[1] == null) { if (cur.length) segs.push(cur); cur = []; } else cur.push(xy(p)); }
  if (cur.length) segs.push(cur);
  return `<svg class="ib-spark" viewBox="0 0 120 32" preserveAspectRatio="none">${segs.map(s => s.length > 1 ? `<polyline points="${s.map(q => q.join(',')).join(' ')}"/>` : `<circle cx="${s[0][0]}" cy="${s[0][1]}" r="1.5"/>`).join('')}${known.map(p => { const [x, y] = xy(p); return `<circle class="hit" cx="${x}" cy="${y}" r="5"><title>${esc(p[2])}${W('：', ': ')}${indNum(p[1])}</title></circle>`; }).join('')}</svg>`;
}
function pcAfterView(c) {
  const a = c.after, t = a.track || {}, st = a.stats || [], last = st[st.length - 1], r = a.review || {}, b = a.bench;
  // 4 格按平台先定好，不随采到几项变（Codex 规格：只有部分指标时原来缩成 1 格）；平台另有的指标只进每日记录表
  const cols = pcBaseCols(c), more = pcAfterCols(c).filter(([k]) => !cols.some(x => x[0] === k)), tcols = [...cols, ...more];
  const n = v => pcVal(v) == null ? '—' : indNum(+v);
  const days = new Set(st.map(s => s.day)).size;   // 按不同日期数，不拿记录条数当天数
  const how = { url: ['按发布地址关联', 'Linked by URL'], title: ['按标题与时间关联', 'Linked by title and time'], human: ['手动关联', 'Linked manually'] }[t.how];
  const card = (h, body) => `<section class="pc-cd"><h4>${h}</h4>${body}</section>`;
  const tiles = `<div class="pc-mt">${cols.map(([k, l]) => `<div><b>${n(last?.data[k])}</b><small>${L(l)}</small>${pcSpark(st, k)}</div>`).join('')}</div>`;
  const table = `<div class="pc-cd pc-days"><h4>${st.length ? L([`每日记录 · ${st.length} 次`, `Daily records · ${st.length}`]) : L(['每日记录', 'Daily records'])}</h4>${st.length ? `<table class="pc-tb"><thead><tr><th>${L(['记录日期', 'Recorded'])}</th>${tcols.map(([, l]) => `<th>${L(l)}</th>`).join('')}</tr></thead>
      <tbody>${[...st].reverse().map(s => `<tr><td>${esc(s.day)}</td>${tcols.map(([k]) => `<td>${n(s.data[k])}</td>`).join('')}</tr>`).join('')}</tbody></table>`
    : `<p class="sub">${t.ref ? L(['已关联，等第一次记录', 'Linked — waiting for the first record']) : L(['暂无记录', 'No records yet'])}</p>`}</div>`;
  // 关联：已关联 / 你解绑了 / 地址已填但本机还没读到原文 / 地址也没有——各说各的下一步，不让人再填已经填了的地址
  const link = card(L(['关联', 'Link']), t.how === 'candidate' ? pcCand(t) : t.ref ? `<p>${how ? L(how) : L(['已关联', 'Linked'])}</p><a class="olink" onclick="pcRef(${jsq(t.ref)})" title="${esc(t.title || t.ref)}" role="button" tabindex="0" onkeydown="keyAct(event,this)">${c.kind === 'xhs' ? L(['看原笔记 ›', 'Open the post ›']) : L(['看原文 ›', 'Open the original ›'])}</a>`
    : t.how === 'none' ? `<p class="sub">${L(['已解绑，不再自动认', 'Unlinked; no longer auto-matched'])}</p>`
    : c.url && /scys\.com\/articleDetail\//.test(c.url) ? `<p class="sub">${L(['经生财有术 MCP 取数中（每小时一次）', 'Fetching via the Shengcai Youshu MCP (hourly)'])}</p>`
    : c.url ? `<p class="sub">${c.kind === 'xhs' ? L(['发布地址已填，本机尚未读到原文，需用上方「打开笔记」在电脑上打开一次', 'Link saved, but the post hasn’t been seen on this computer yet: open it once with “Open post” above']) : L(['发布地址已填，本机尚未读到原文，需用上方「打开发布地址」在电脑上打开一次', 'Link saved, but the post hasn’t been seen on this computer yet: open it once with “Open link” above'])}</p>`
    : `<p class="sub">${L(['无发布地址，未关联到原文', 'No post link, and no post matched'])} <a class="olink" onclick="pcPubUrl(this)" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['补填发布链接', 'Add post link'])}</a>${L(['（填写后需在电脑上打开一次）', ' (then open it once on this computer)'])}</p>`);
  // 复盘：没出就照服务端说的缺什么（不一律承诺「满 3 天」）
  const review = card(L(['复盘', 'Review']), r.ready ? `<b class="pc-rv-a">${esc(L([r.action, PC_ACT[r.action] || r.action]))}</b><p>${esc(r.say)}</p><ul>${(r.basis || []).map(x => `<li>${x.ref ? `<a class="olink" onclick="pcRef(${jsq(x.ref)})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(x.text)}</a>` : esc(x.text)}</li>`).join('')}</ul><small class="sub">${L(['基于规则，不是验证过的因果', 'Rule-based, not a verified cause'])}</small>`
    : `<p class="sub">${esc(r.why || L(['暂无复盘建议', 'No review yet']))}</p>${days ? `<small class="sub">${L([`已记录 ${days} 天`, `${days} days recorded`])}</small>` : ''}`);
  const bench = card(L(['对标', 'Benchmark']), b ? `<a class="olink" onclick="pcRef(${jsq(b.ref)})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['看对标作品 ›', 'Open the benchmark ›'])}</a><div class="pc-kv">${cols.map(([k, l]) => `<span>${L(l)}</span><b>${n(b.data?.[k])}</b>`).join('')}</div>`
    : `<p class="sub">${L(['未关联对标作品', 'No benchmark linked'])}</p>`);
  return `<div class="pc-af"><div class="pc-st">${last ? L([`数据记录日期 ${last.day}（不是实时值）`, `Recorded ${last.day} (not live)`]) : L(['暂无发布后的数据', 'No data after posting yet'])}<span class="grow"></span>${smp ? '' : pubButton(W('全部发布记录','All publications'),`pubOpen('performance',null,'piece:${c.id}')`,'nds-link','list')}</div>${tiles}${link}${pcObserve(c, cols, st, t)}${review}${bench}${table}</div>`;
}
// 观察计划（NDS 28 observe / result）：一个指标、一个目标、看几天，窗口从发布当天起。
// 每天分三种：有记录（含实测为 0）/ 已过但没记录 = 缺测 / 还没到。窗口结束才下结论：达标 / 未达标 / 数据不全；没确认关联不推算
function pcObserve(c, cols, st, t) {
  const o = c.observe, card = body => `<section class="pc-cd"><h4>${L(['观察计划', 'Observation plan'])}</h4>${body}</section>`;
  if (!o) return card(`<p class="sub">${L(['暂无观察目标', 'No target yet'])}</p><button class="mini" onclick="pcObsSet()">${L(['设定目标', 'Set a target'])}</button>`);
  const name = L((cols.find(([k]) => k === o.metric) || [, [o.metric, o.metric]])[1]);
  if (!t.ref || t.how === 'candidate') return card(`<p>${esc(name)} ≥ ${indNum(o.target)} · ${L([`${o.days} 天`, `${o.days} days`])}</p><p class="sub">${L(['先确认关联发布的那一条，未关联不推算效果', 'Confirm the published post first; nothing is inferred until then'])}</p>`);
  const ymd = d => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
  const start = new Date((c.published_at || c.updated) * 1000), today = ymd(new Date()), by = new Map(st.map(x => [x.day, x.data?.[o.metric]]));
  const days = Array.from({ length: o.days }, (_, i) => { const d = new Date(start); d.setDate(d.getDate() + i); const k = ymd(d); return { k, v: by.get(k), future: k > today }; });
  const seen = days.filter(d => d.v != null && pcVal(d.v) != null), gaps = days.filter(d => !d.future && (d.v == null || pcVal(d.v) == null)).length;
  const lastV = seen.length ? +seen.at(-1).v : null, ended = !days.at(-1).future && days.at(-1).k !== today;
  const verdict = !ended ? ['观察中', 'Observing', 'w'] : gaps ? ['数据不全', 'Incomplete', 'w'] : lastV >= o.target ? ['已达标', 'Met', 'n'] : ['未达标', 'Not met', 'f'];
  // NDS 28 observe / result：大数字（当前累计 / 目标）+ 逐日柱，缺测画斜纹、未到画横线、0 照常画；结论带下一步建议；写清数据依据
  const top = Math.max(o.target, ...seen.map(d => +d.v || 0), 1);
  const bars = days.map((d, i) => { const v = d.v == null ? null : +d.v; return `<span class="ob-b${d.future ? ' fut' : v == null ? ' gap' : ''}" title="${esc(d.k)} · ${d.future ? L(['未到', 'Not yet']) : v == null ? L(['缺测', 'Missing']) : indNum(v)}"><i style="height:${d.future || v == null ? 100 : Math.max(2, Math.round(v / top * 100))}%"></i><small>${i + 1}</small></span>`; }).join('');
  const goal = `<i class="ob-goal" style="bottom:calc(16px + (100% - 16px) * ${(o.target / top).toFixed(3)})" title="${L(['目标', 'Target'])} ${indNum(o.target)}"></i>`;
  const advice = verdict[0] === '已达标' ? L(['达到目标：复盘这一版带来效果的入口和写法，可以用于下一篇', 'Target met: review what drove it and reuse it next time'])
    : verdict[0] === '未达标' ? L(['未达到目标：先查入口和引导，交付的技术验收照样有效', 'Target missed: check the entry point and call to action first; the delivery acceptance still stands.'])
    : verdict[0] === '数据不全' ? L(['有几天没有记录，结论先不下', 'Some days have no record, so no verdict yet']) : L(['观察期尚未结束', 'The observation window is still open']);
  const at = c.published_at || c.updated, fmt = x => new Date(x * 1000).toLocaleString(L(['zh-CN', 'en-US']), { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
  const end = new Date(start); end.setDate(end.getDate() + o.days); end.setHours(0, 0, 0, 0);
  return card(`<div class="ob-hd"><span class="sub">${esc(name)} · ${L([`${o.days} 天`, `${o.days} days`])}</span><span class="tg ${verdict[2]}">${L(verdict)}</span></div>
    <div class="ob-big"><b>${lastV == null ? '—' : indNum(lastV)}</b><span>${L(['目标', 'Target'])} ${indNum(o.target)}</span></div>
    <div class="ob-chart">${goal}${bars}</div><small class="sub">${L(['斜纹 = 当天没有记录；横线 = 未到；0 为实测。指标为累计值，取最后一天与目标比较。', 'Stripes = no record that day; line = not yet; 0 is measured. Cumulative metric; the last day is compared with the target.'])}</small>
    <div class="dv-note ${verdict[2]}">${ndsIcon(verdict[2] === 'n' ? 'check' : verdict[2] === 'f' ? 'alert' : 'timer')}<span><b>${L(verdict)}</b><small>${advice}</small></span></div>
    <details><summary>${L(['数据依据', 'Data basis'])}</summary><div class="pc-kv"><span>${L(['关联记录', 'Linked record'])}</span><b><a class="olink" onclick="pcRef(${jsq(t.ref)})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(t.title || t.ref)}</a></b>
      <span>${L(['起点（计入）', 'Start (included)'])}</span><b>${esc(fmt(at))}</b><span>${L(['终点（不计入）', 'End (excluded)'])}</span><b>${esc(fmt(end / 1000))}</b>
      <span>${L(['有记录的天数', 'Days with records'])}</span><b>${seen.length} / ${days.filter(d => !d.future).length}</b></div></details>
    <div><button class="mini ghost" onclick="pcObsSet()">${L(['修改', 'Edit'])}</button> <button class="mini ghost" onclick="pcSave({observe:null})">${L(['取消观察', 'Stop observing'])}</button></div>`);
}
async function pcObsSet() {
  const c = pc.cur, o = c?.observe || {}, cols = pcBaseCols(c);
  if (!c || !cols.length) return;
  const v = await askPop(null, { title: L(['观察目标', 'Observation target']), html: `<label>${L(['指标', 'Metric'])} <nt-select id="obM">${cols.map(([k, l]) => `<option value="${esc(k)}"${k === o.metric ? ' selected' : ''}>${esc(L(l))}</option>`).join('')}</nt-select></label>
    <label>${L(['目标（累计）', 'Target (cumulative)'])} <input id="obT" type="number" min="1" value="${esc(o.target || '')}"></label>
    <label>${L(['观察天数', 'Days'])} <input id="obD" type="number" min="1" max="90" value="${esc(o.days || 7)}"></label>`, input: false, ok: L(['保存', 'Save']) });
  if (!v) return;
  pcSave({ observe: { metric: $('obM').value, target: +$('obT').value, days: Math.round(+$('obD').value) } });
}
// 小红书发布页：标题最多 20 字、正文最多 1000 字，超了变红（贴进去会被截掉）
const PC_LIM = { xhs: [20, 1000] };
function pcCount() {
  const lim = PC_LIM[pc.cur?.kind], t = pcTitleEl(), b = $('pcBody');
  if (!t || !b || !$('pcTitleN')) return;
  const n = (el, v, max) => { el.textContent = max ? `${v}/${max}` : `${v}`; el.classList.toggle('over', !!max && v > max); };
  n($('pcTitleN'), [...t.value].length, lim?.[0]);
  n($('pcBodyN'), [...pcPlain(b.value)].length, lim?.[1]);
}
// 分开复制：标题原样；正文按小红书的纯文字（去掉 Markdown 记号），和贴进去的一致
async function pcCopyF(btn, what) {
  let t = pc.cur.title;   // 阅读态复制已存的标题
  if (what === 'body') {
    if (!await pcFlush()) return;
    const r = await req(`/api/pieces/export?id=${pc.cur.id}&fmt=xhsbody`).catch(e => { toast(e.message); return null; });
    if (!r) return;
    t = r.text;
  }
  navigator.clipboard.writeText(t).then(() => okMark(btn, L(['已复制', 'Copied'])));
}
async function pcPubMark(btn) {
  const u = await askPop(btn, { title: L(['标为已发', 'Mark published']), placeholder: L(['发布链接（可稍后填）', 'Post link (optional)']), ok: L(['标为已发', 'Mark published']) });
  if (u == null) return;
  pcSave(u.trim() ? { status: 'published', url: u.trim() } : { status: 'published' });
}
async function pcPubUrl(a) {
  const u = (await askPop(a, { title: L(['发布链接', 'Post link']), placeholder: 'https://', value: pc.cur.url || '', ok: L(['保存', 'Save']) }))?.trim();
  if (u) pcSave({ url: u });
}
async function pcKitClear() {
  if (await ask({ title: L(['移除视频和图片？', 'Remove the files?']), msg: L(['仅从成品移除，原文件保留', 'Removed from the piece; your files stay']), input: false, ok: L(['移除', 'Remove']), danger: true }) === null) return;
  for (const x of pc.cur.media) await postJ('/api/pieces/media/remove', { id: pc.cur.id, file: x.file }).catch(() => {});
  pcLoad(pc.cur.id);
}
const pcKitDir = file => postT('/api/open', { path: `pieces/${pc.cur.id}/${file}` });
