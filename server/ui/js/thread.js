// ── 视频 + 评论详情：按映射卡的关系声明组装，像在视频号里看；楼中楼缩进 ──
let th = null, thSort = 'hot', thSeq = 0;
function prRestoreAnchor() {
  const a=prAnchor;
  if(!a || view!=='pr' || pagePr!==a.page || JSON.stringify(prCond())!==a.cond)return;
  const row=[...$('viewPr').querySelectorAll('[data-i][data-p]')].find(el=>el.offsetWidth && el.dataset.p===a.p && el.dataset.k===a.k && el.dataset.i===a.i);
  if(!row && prBusy)return;
  prAnchor=null;
  if(!row){$('prKw').focus({preventScroll:true});return;}
  $('viewPr').scrollTop+=row.getBoundingClientRect().top-a.offset;
  row.tabIndex=0;row.focus({preventScroll:true});
  row.classList.add('hl');
}

// 从方案的原话点「查看原文」进来（第三阶段复验）：顶上写明这次核对的是哪一句，并在正文 / 评论里标出；找不到就如实说。
// 原话存在囤囤鼠里，媒体地址过期、视频播不了都不影响这条依据，所以引用块和媒体分开放；视频没有时间点，不假装定位到某一刻
let thCite = null;
const thNorm = t => String(t || '').replace(/\s+/g, '');
function thCiteHtml(c) {
  return `<div class="th-cite"><b>${L(['本次核对的原话', 'The quote you are checking'])}</b><blockquote translate="no">${esc(c.quote || '')}</blockquote>`
    + `<span class="sub" id="thCiteAt">${L(['正在原文中查找…', 'Looking for it in the source…'])}</span>`
    + `<span class="sub">${L(['原话已保存在本机', 'The quote is saved on this computer'])}</span></div>`;
}
// 在 roots 里找原话：按段落 / 单条评论分组（同一个最近的块元素里的文字算一组），组内去空白后比较，不跨组拼接。
// 整句都在 → full；找不到整句时，开头至少 16 字一致 → part，只标一致的那几个字；都没有 → null
function thCiteFind(roots, quote) {
  const q = thNorm(quote), groups = new Map();
  if (!q) return null;
  for (const root of roots) for (let n, w = document.createTreeWalker(root, NodeFilter.SHOW_TEXT); (n = w.nextNode());) {
    if (n.parentNode.closest('.th-cite')) continue;
    const blk = n.parentNode.closest('p,li,blockquote,h1,h2,h3,h4,.txt,div') || root;
    let g = groups.get(blk); if (!g) groups.set(blk, g = { flat: '', pos: [] });
    if (n.parentNode.className === 'wx-emo') { [...n.parentNode.title].forEach((c, i) => { g.pos.push([n, i && n.length - 1]); g.flat += c; }); continue; }   // 表情按代码比，标的时候标整个
    for (let i = 0; i < n.nodeValue.length; i++) if (!/\s/.test(n.nodeValue[i])) { g.pos.push([n, i]); g.flat += n.nodeValue[i]; }
  }
  let best = null;
  for (const g of groups.values()) {
    const k = g.flat.indexOf(q);
    if (k >= 0) { best = { g, k, len: q.length, full: true }; break; }
    for (let k = g.flat.indexOf(q.slice(0, 16)); k >= 0; k = g.flat.indexOf(q.slice(0, 16), k + 1)) {
      let len = 16; while (len < q.length && g.flat[k + len] === q[len]) len++;
      if (!best || len > best.len) best = { g, k, len, full: false };
    }
  }
  if (!best) return null;
  const segs = new Map();   // 文本节点 → [起, 止]
  for (const [n, i] of best.g.pos.slice(best.k, best.k + best.len)) { const x = segs.get(n); x ? (x[1] = i + 1) : segs.set(n, [i, i + 1]); }
  let first = null;
  for (const [n, [x, y]] of segs) {
    const rg = document.createRange(); rg.setStart(n, x); rg.setEnd(n, y);
    const m = document.createElement('mark'); m.className = 'th-cited' + (best.full ? '' : ' part'); rg.surroundContents(m); first ||= m;
  }
  return { m: first, full: best.full };
}
// 原话在评论里（楼中楼也算）：只标对上的字，去掉整条评论的黄底（接口给的焦点可能是父评论）；在正文里同理；都找不到如实说。
// 刷新重画后 <mark> 没了会再标一次，但只在第一次滚过去
function thCiteMark(c, r) {
  setTimeout(() => {   // 评论列表在这之后才画
    const at = $('thCiteAt');
    if (!at || !c.quote || document.querySelector('#dlgThread mark.th-cited')) return;
    const h = thCiteFind([$('thList'), $('thLeft')], c.quote), m = h?.m;   // 先评论后正文；整句命中优先于任何部分一致
    if (m) {
      document.querySelectorAll('#thList .cm.focus').forEach(e => e.classList.remove('focus'));
      const where = m.closest('#thList') ? L(['右侧评论', 'the comments']) : L(['下方正文', 'the text below']);
      at.textContent = h.full ? L([`已在${where}中标出`, `Highlighted in ${where}`])
        : L([`${where}里只有开头一致，后文与原话不同；只标出一致的部分，以上方原话为准`, `Only the beginning matches in ${where}; the rest differs. Rely on the quote above`]);
      if (!c.done) { c.done = 1; setTimeout(() => m.scrollIntoView({ block: 'center' }), 80); }   // 晚于 openThread 滚到焦点评论
      return;
    }
    const f = r.focus && document.getElementById('cm-' + r.focus);
    f?.classList.add('th-cited');
    at.textContent = f ? L(['已定位到该评论串，未找到逐字对应的句子，以上方原话为准', 'Found the thread, but not the exact sentence; rely on the quote above'])
      : L(['原文文字里没有找到这一句（可能出自图片或视频里的内容，或原文已改动），以上方原话为准', 'Not found in the source text (it may come from an image or video); rely on the quote above']);
  });
}
// pre：调用方已经取到的详情（首页先取过一次判断有没有详情，原来这里又取一次）；聊天记录的附加数据与详情同时取。
// 连点两条时只认最后一次（原来先发的晚回来会盖掉后点的那条）；请求失败如实提示
// 直播详情的评论 / 进场只在切到那个页签时取（抖音一场上万条，每次整份 4.4 MB、开发版 4 秒，3 秒一轮把转写线程挤慢）；别的页签只拿条数
const lvSkip = () => ['live_comment', 'live_member'].filter(k => k !== ({ cm: 'live_comment', mb: 'live_member' })[thTab]).join(',');
const thApi = q => '/api/thread?' + new URLSearchParams({ ...q, ...(isLiveThread(q) ? { skip: lvSkip() } : q.platform === 'wechat-local' && !q.device ? { skip: 'message' } : {}) });
// 只拿了条数的那类，本页已经取过内容就留着（stale：先显示、切过去时后台再更新），不让切页签时每次都从「读取中」开始
const lvKeep = x => {
  if (!th || th.id !== x.id || !isLiveThread(x)) return x;
  for (const c of x.children || []) {
    const o = c.skipped && (th.children || []).find(k => k.kind === c.kind && !k.skipped);
    if (o) Object.assign(c, { items: o.items, orphans: o.orphans, skipped: false, stale: true });
  }
  return x;
};
// 评论 / 进场页签 3 秒一轮只取新的（newer=上次取到的时间），按 id 并进已有列表；连击礼物同一 id 更新数量也会换掉旧的
const lvSince = {}, lvTabKind = () => ({ cm: 'live_comment', mb: 'live_member' })[thTab];
const lvMerge = x => {
  for (const c of x.children || []) {
    if (!c.delta) continue;
    const o = th?.id === x.id && (th.children || []).find(k => k.kind === c.kind && !k.skipped);
    if (o) { const m = new Map(o.items.map(i => [i.id, i])); for (const i of c.items) m.set(i.id, i); c.items = [...m.values()]; }
    c.delta = false;
  }
  return x;
};
async function openThread(q, pre, current = () => true, unavailable) {
  const generation = teamPageGeneration, seq = ++thSeq, cite = thCite; thCite = null;   // 只跟着这一次打开；详情里再点别的就不带了
  let r;
  try {
    [r] = await Promise.all([pre || fetch(thApi(q)).then(response=>{
      if ([401,403,404,410].includes(response.status)) throw Error(L(['原文已移除或当前无权访问','Original removed or access denied']));
      if (!response.ok) throw Error(L(['暂时无法读取，稍后重试','Temporarily unavailable. Try again later.']));
      return response.json();
    }), q.platform === 'wechat-chat' ? wcLoad() : null]);
  } catch (e) {
    if (generation===teamPageGeneration && seq === thSeq && current()) {
      unavailable?.();
      toast(L(['打开详情失败：','Could not open details: ']) + (e.message || e));
    }
    return;
  }
  if (generation!==teamPageGeneration || seq !== thSeq || !current()) return;
  if (!r || r.error) {
    unavailable?.();
    return toast(r?.error || L(['原话已不可用','Source unavailable']));
  }
  // 本机微信的会话 / 消息：回到对话框里那一句，不开通用详情；另一台电脑上的（r.device）本机对话框里没有，照通用详情开
  if (r.platform === 'wechat-local' && r.kind === 'chat' && !r.device) {
    const m = r.focus && r.children?.[0]?.items.find(x => x.id === r.focus);
    if (r.focus && !m) {
      unavailable?.();
      return toast(L(['原话已不可用','Source unavailable']));
    }
    if(!m||wxStatus?.chats)return wxGoto(r.id,m?.create_time,m?.content,m?.id);
    // 本机采集未连接时，仍可核对已经保留的那一条。不会用会话的操作修改消息。
    r={platform:r.platform,kind:'message',id:r.focus,item:m,children:[],tags:m.__tags||[],also:r.also||[]};
  }
  const other = !th || th.id !== r.id || th.kind !== r.kind || th.platform !== r.platform;
  th = r; thSort = 'hot';
  if (cite) thCite = { ...cite, key: `${r.platform}/${r.kind}/${r.id}` };
  renderThread();
  if (!dlgThread.open) dlgThread.showModal(); else if (other) dlgThread.querySelector('.th').scrollTop = 0;
  if (r.focus && !q.keepScroll) setTimeout(() => document.getElementById('cm-' + r.focus)?.scrollIntoView({ block: 'center' }), 60);
}
// 格式器只建一次：带参数的 toLocaleString 每次都新建一个，一千条评论光写时间就要 0.15 秒
const thFmt = new Intl.DateTimeFormat(LANG === 'en' ? 'en' : 'zh-CN', { hour12: false, year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: 'numeric', second: 'numeric' });
const thTime = v => { const d = new Date(+v * 1000); return v && !isNaN(d) ? thFmt.format(d).replace(/:\d\d$/, '') : ''; };
// 平台给的计数不一定是数字（小红书 0 赞是「赞」、大数是「1.2万」）：是数字才格式化，否则原样显示，别出 NaN
const thNum = v => v == null || v === '' ? '—' : Number.isFinite(+v) ? Number(v).toLocaleString() : esc(String(v));
function thValue(v, t) {
  if (v == null || v === '') return '—';
  if (t === 'unix_s') return thTime(v);
  if (t === 'duration_s' && Number.isFinite(+v)) return Math.floor(v / 60) + ':' + String(Math.floor(v % 60)).padStart(2, '0');
  if (t === 'int') return thNum(v);
  return typeof v === 'object' ? JSON.stringify(v) : String(v);
}
let thPlat = '';  // 详情所属平台的显示名（文案用）
// 也出现在：同一条在别处也存过，点开那一份（群里那条回到对话框里那一句）
function thAlso(r) {
  if (!r.also?.length) return '';
  const name = a => a.kind === 'message' ? (a.chat || L(['微信聊天', 'WeChat chat'])) + (a.from ? ' · ' + a.from : '')
    : a.kind === 'favorite' ? L(['微信收藏', 'WeChat Favorites']) : a.kind === 'article' ? L(['公众号文章', 'Official Account article']) : platName(a.platform);
  return `<div class="th-also">${L(['也出现在', 'Also in'])} ${r.also.map(a => `<a class="olink" translate="no" onclick="openThread({platform:${jsq(a.platform)},kind:${jsq(a.kind)},id:${jsq(a.id)}})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(name(a))}</a>`).join(' · ')}</div>`;
}
// 下载的高清文件本机解不了（常见：H.265 缺 HEVC 解码，只显示第一帧）：有预览轨就悄悄改播预览
function thVidCheck(v, preview, failed) {
  if (!failed && v.videoWidth === 0) hevcHint();
  if (v.dataset.fallback || (!failed && v.videoWidth > 0) || !preview) return;
  v.dataset.fallback = '1';
  v.preload = 'auto'; // 换源后先把第一帧加载出来，静止时不是黑框
  v.src = preview; v.load();
}

// 唯一引用 nuttle:平台/类型/ID：Agent 用 get_thread(ref=…) 能准确读到这一条，不用再按标题去搜
// 导入微信聊天记录：选 ZIP / txt，原样发给本机解析，导入后直接打开这段聊天记录
// 微信「转发到其他应用 → 囤囤鼠」：在这里启用，按当前这份程序注册；以前要管理员手动跑脚本
// 微信转发菜单里的囤囤鼠（是平台详情里的一个开关，原「转发入口」按钮）：状态取一次记着，开关前照旧说清楚
let stState = null;
// 微信转发菜单里有囤囤鼠时，转发直接进来，不再给 ZIP「导入」；入口没开或开不了才留着兜底
const stHere = () => stState?.supported !== false && !!stState?.here;
async function stLoad() { stState = await req('/api/share-target').catch(() => null); if (stState) renderMarket(); }
async function stOpen() {
  const s = await req('/api/share-target').catch(e => ({ error: e.message }));
  if (s.error) { renderMarket(); return toast(s.error); }
  stState = s;
  if (!s.supported) return toast(L(['仅 Windows 支持此入口', 'Only available on Windows']));
  const how = L(['微信中多选消息 → 转发 → 其他应用 → 囤囤鼠', 'In WeChat: select messages → Forward → Other apps → Nuttle']);
  const msg = (s.registered ? L([`当前注册的是另一份程序（${s.location}），启用后将改为当前程序。\n\n`, `Currently registered to another copy (${s.location}); turning it on switches to this one.\n\n`]) : '')
      + how + L(['\n\n首次启用需管理员权限，将证书加入「受信任的人」后显示在分享菜单中。',
        '\n\nThe first time asks for administrator approval once, to add Nuttle\'s certificate to this PC\'s Trusted People so Windows lists it in the share menu.']);
  // 关掉直接做（原来关也弹一遍开启说明）
  const ok = s.here || await ask({ title: L(['在微信转发菜单里显示囤囤鼠', 'Show Nuttle in WeChat’s Forward menu']), msg, input: false, ok: L(['显示', 'Show it']) });
  if (ok === null) return renderMarket();   // 开关当帧翻过去了：取消就翻回来
  toast(L(['处理中…', 'Working…']));
  const r = await post('/api/share-target', { on: !s.here });
  toast(r.error || (r.here ? L(['已显示，可在微信中转发聊天记录', 'Done — try forwarding a chat from WeChat']) : L(['已不再显示', 'Hidden'])));
  stLoad();
}
function wcImport() {
  const inp = document.createElement('input');
  inp.type = 'file'; inp.accept = '.zip,.txt';
  inp.onchange = async () => {
    const f = inp.files[0];
    if (!f) return;
    toast('正在导入…');
    const r = await fetch('/api/wechat-chat/import', { method: 'POST', headers: { 'x-file-name': encodeURIComponent(f.name) }, body: f })
      .then(x => x.json()).catch(() => ({ error: '无法连接本机服务' }));
    if (r.error) return toast(r.error);
    toast(`已导入 ${r.messages} 条消息`);
    openThread({ platform: r.platform, kind: r.kind, id: r.id });
  };
  inp.click();
}
// 囤囤鼠编号（原「复制给 AI」按钮）：AI 读得到的东西都有一个——帖子、会话等常驻在页头，评论、消息等单条悬停才出现。
// 显示 🐹 #编号末 6 位，点一下复制「标题」nuttle:平台/类型/编号，粘给接入了囤囤鼠的 AI 就能读到这一条
// 所有「交给 AI」的地方都是这个牌子（前端显示全换）：复制的是编号还是一段文字看场合，onclick 决定
// 编号一律 6 位：纯数字的前面补 0，牌子等宽才排得成一列
const refId = s => /^\d{1,5}$/.test(s) ? s.padStart(6, '0') : s;
const refTag = (label, on, hov) => `<button class="ref${hov === 'sm' ? ' sm' : hov ? ' hov' : ''}" translate="no" onclick="event.stopPropagation();${on}"
    title="${L(['囤囤鼠编号：点击复制，粘贴给你的 AI', 'Nuttle ID: click to copy, then paste it to your AI'])}"><span class="h">#</span>${esc(refId(String(label)))}</button>`;
const refChip = (p, k, id, title, hov) => {
  const t = (title || '').toString().replace(/\s+/g, ' ').slice(0, 60), s = String(id);
  return refTag(s.replace(/@[a-z]+$/i, '').slice(-6), 'refCopy(this)', hov).replace('<button ', `<button data-ref="${esc(`${t ? `「${t}」` : ''}nuttle:${p}/${k}/${s}`)}" `);
};
async function refCopy(b) {
  await navigator.clipboard.writeText(b.dataset.ref);
  okMark(b, L(['已复制', 'Copied']));
}
// 编号前的小图标就是应用图标，只设一次，不在每个编号里重复一遍图片
document.documentElement.style.setProperty('--logo', `url("${document.querySelector('link[rel=icon]')?.href || ''}")`);
// 关注作者：内容卡有作者就能关注，首页「关注」显示之后新采到的内容
// 作者：有没有、关没关注（菜单项和左侧的状态共用）
function thAuthor(r) {
  const it = r.item || {};
  if (['comment', 'message'].includes(r.kind) || !(it.author_id || it.author)) return null;
  const id = String(it.author_id || ''), name = String(it.author || id);
  return { id, name, on: (follows?.authors || []).some(a => a.platform === r.platform && (id ? a.author_id === id : a.author === name)) };
}
// 左侧只写已经发生的事：收藏了、关注了作者；没发生的不占位置，要做去 ⋯
const thStar = r => r.device ? '' : `<button type="button" class="nds-icon" data-mark aria-pressed="${isFav(r.tags)}" aria-label="${L(['收藏', 'Save'])}" title="${isFav(r.tags) ? L(['取消收藏', 'Unsave']) : L(['收藏', 'Save'])}" onclick="toggleTag(${jsq(r.platform)},${jsq(r.kind)},${jsq(r.id)},'收藏',${isFav(r.tags) ? 1 : 0})">${ndsIcon('star')}</button>`;
// 页头 ⋯：原文、文件夹、关注作者、旧版本、归入主题（主题由 thKbLoad 补进 #thKbMenu）
function thMenu(r, res, isVid) {
  const a = thAuthor(r), url = thUrl(r), v = r.attention?.versions, b = (on, t) => `<button class="ghost" translate="no" onclick="${on}">${t}</button>`;
  // 另一台电脑上的原文（r.device）：收藏、关注、引用这些都写本机的库，对不上那一条，只留打开原网页
  if (r.device) return url ? b(`openUrl(${jsq(url)})`, L(['打开原文 ↗', 'Open original ↗'])) : '';
  return (url ? b(`openUrl(${jsq(url)})`, L(['打开原文 ↗', 'Open original ↗'])) : '')
    + (isVid && res.download && res.download.id ? b(`dlOpen(${+res.download.id}, true)`, L(['打开所在文件夹', 'Show in folder'])) : '')
    + (a ? b(`thFollow(${jsq(r.platform)},${jsq(a.id)},${jsq(a.name)},${!a.on})`, a.on ? L([`取消关注 ${esc(a.name)}`, `Unfollow ${esc(a.name)}`]) : L([`关注作者 ${esc(a.name)}`, `Follow ${esc(a.name)}`])) : '')
    + (v ? b(`thVersions(${jsq(r.platform)},${jsq(r.kind)},${jsq(r.id)})`, L([`旧版本（${v}）`, `Earlier versions (${v})`])) : '')
    + b(`pcQuoteFromThread(this)`, L(['引用到成品…', 'Quote into a piece…']))
    + '<div id="thKbMenu"></div>';
}
async function thFollow(platform, author_id, author, on) {
  const r = await post('/api/follows/author', { platform, author_id, author, on });
  if (r.error) return toast(r.error);
  follows = { ...follows, ...r };
  toast(on ? L(['已关注', 'Following']) : L(['已取消关注', 'Unfollowed']));
  renderThread(); loadFollows();
}
// 旧版本（入口在页头 ⋯）：点开才取，随轮询重绘时保持展开
let thVer = { key: '', html: '' };
async function thVersions(p, k, id) {
  const key = `${p}/${k}/${id}`;
  if (thVer.key === key) { thVer = { key: '', html: '' }; return renderThread(); }
  const v = await req(`/api/versions?platform=${encodeURIComponent(p)}&kind=${encodeURIComponent(k)}&id=${encodeURIComponent(id)}`).catch(e => (toast(e.message), null));
  if (!v) return;
  // 只列文字字段；和后一个版本不同的字段才列（第一个旧版本与当前比）
  const txt = o => Object.entries(o || {}).filter(([, x]) => typeof x === 'string' && x.trim());
  const d = th?.display || {}, lbl = d.labels && (d.labels[LANG === 'en' ? 'en' : 'zh'] || d.labels.zh) || {};
  const rows = v.versions.map((x, i) => {
    const next = i === 0 ? v.current.data : v.versions[i - 1].data;
    const changed = txt(x.data).filter(([f, val]) => (next || {})[f] !== val && !/^https?:/.test(val));   // 封面等地址的签名天天换，不算改动
    return changed.length ? `<div class="th-ver"><span class="sub">${L(['当时看到', 'Seen'])} ${fmtAgo(x.seen_until)}</span>${changed
      .map(([f, val]) => `<div><b>${esc(lbl[f] || f)}</b> ${esc(val.length > 300 ? val.slice(0, 300) + '…' : val)}</div>`).join('')}</div>` : '';
  }).join('');
  thVer = { key, html: `<div class="th-vers" translate="no">${rows || `<span class="sub">${L(['文字没有改动', 'No text changes'])}</span>`}</div>` };
  renderThread();
}
// 卡和资源都没有宽高时框按封面原比例定：不定的话框宽靠内容撑，没下载的视频会挤成一条细长条
function thImgAr(img) {
  const box = img.closest('.th-media');
  if (box && !box.style.getPropertyValue('--ar') && img.naturalWidth && img.naturalHeight) box.style.setProperty('--ar', `${img.naturalWidth}/${img.naturalHeight}`);
}
// 封面地址带时间签名（小红书等），过期后取不到：黑底框会塌成一条细线。有下载按钮就留框写明原因，没有就按纯文字帖子显示
function thImgGone(img) {
  const box = img.closest('.th-media');
  if (box && !box.querySelector('.th-cta')) return box.remove();
  box?.classList.add('gone');
  img.replaceWith(Object.assign(document.createElement('span'), { className: 'sub', textContent: L(['封面链接已过期', 'Cover link expired']) }));
}
function renderThread() {
  if (!(isLiveThread(th))) { $('thLiveBtn').hidden = $('thLiveVidSw').hidden = $('thLiveFiles').hidden = true; const vd = LV_VID; if (!vd.hidden) { vd.pause(); vd.hidden = true; vd.removeAttribute('src'); } const au = $('thLiveAu'); if (!au.hidden) { au.pause(); au.hidden = true; au.removeAttribute('src'); } }
  document.querySelector('.th').classList.toggle('th-wc', th.platform === 'wechat-chat');
  const r = th, it = r.item || {}, d = r.display || {}, types = d.types || {};
  const lbl = d.labels && (d.labels[LANG === 'en' ? 'en' : 'zh'] || d.labels.zh) || {};
  // 没有标题（小红书不少笔记只有正文）就用正文作标题，下面不再重复列正文
  const head = it.title || it.content || '';
  put($('thRef'), r.device ? '' : refChip(r.platform, r.kind, r.id, head));   // 编号复制出的是本机引用，另一台的原文不给
  const cols = (d.columns || Object.keys(it)).filter(c => !['title', 'cover'].includes(c) && !(c === 'content' && !it.title) && types[c] !== 'image');
  const cover = (d.columns || []).find(c => types[c] === 'image'), times = cols.filter(c => types[c] === 'unix_s' && it[c]).length;
  // 另一台的原文：文件地址是那台的（接口已去掉，这里再兜一层，XDEV01），一律不当本机文件放
  const res = r.device && r.resource ? { ...r.resource, file_url: '' } : r.resource;
  const isLive = isLiveThread(r);
  if (thTabFor !== r.id) { thTab = 'art'; thPic = 0; thTabFor = r.id; }
  // 左侧图片轮播：文章的正文插图（旧数据只有封面）、多图笔记 / 帖子的每张图（不只文章）；下载过的视频照旧直接播
  const vidFile = res && res.file_url && !/image/.test(res.kind || '');
  // 正文里已经有图的文章不再单独放一组轮播
  const inText = r.kind === 'article' && (/<img/i.test(it.html || '') || Array.isArray(it.blocks) && it.blocks.some(b => b.t === 'img'));
  const pics = !inText && (r.kind === 'article' || (!vidFile && thPics(it).length > 1)) ? thPics(it) : [];
  // 左：视频下载过就直接播放；图片资源和没下载的显示封面和下载按钮
  const media = pics.length ? thCarousel(pics, +it.image_count)
    : res && res.file_url && !/image/.test(res.kind || '')
    ? `<video controls playsinline preload="metadata" src="${esc(res.file_url)}" poster="${esc(cimg(cover ? it[cover] || '' : ''))}"
        onloadedmetadata="thVidCheck(this, ${jsq(res.preview_url || '')})" onerror="thVidCheck(this, ${jsq(res.preview_url || '')}, true)"></video>`
    : `${cover && it[cover] ? `<img src="${esc(cimg(it[cover]))}" referrerpolicy="no-referrer" alt="" onload="thImgAr(this)" onerror="thImgGone(this)">`
        : isLive ? `<span class="th-none">${L(['无封面', 'No cover'])}</span>` : ''}
       ${res ? `<div class="th-cta">${thDl(res, r.platform === 'youtube')}</div>` : ''}
       ${+it.image_count > 1 ? `<span class="th-n">${L([`${+it.image_count} 张`, `${+it.image_count} images`])}</span>` : ''}`;
  // 有宽高就按视频本身的比例（竖屏视频不会被压扁）；没有（如 X 的配图）按图片原比例
  // 卡里没有就用资源轨道上的宽高（抖音、X 等插件给了）；都没有时封面加载后按封面比例补（thImgAr）
  const sz = res && res.size;
  const ar = +it.width && +it.height ? `--ar:${+it.width}/${+it.height}` : sz ? `--ar:${sz[0]}/${sz[1]}` : '';
  // 纯文字的帖子：无封面也没有对应视频，就不留媒体框
  const isVid = !pics.length && res && res.file_url && !/image/.test(res.kind || '');
  // 视频按资源里的宽高先画好框（画面没加载前浏览器不知道尺寸，会显示成 300×150 的小黑框）；宽不超左栏、高不超窗口
  const vs = isVid && res.size;
  // 不列字段表：只留时长、几天前和各项数字（作者在标题栏），放不下折行，不藏在横向滚动里
  // 视频号直播一律留封面区：录像放在这里（lvFilesShow）；没采到封面时原来整块不画，录了画面也看不到；
  // 没有封面、也没录画面时只留一条浅色的「无封面」；录了画面，录像盖住封面，框按录像的比例（lvPart）
  const cite = thCite?.key === `${r.platform}/${r.kind}/${r.id}` ? thCite : null;
  const au = r.device ? null : auOf(r.platform, it), who = au ? auLink(r.platform, r.kind, au) : esc(it.author || it.account || it.source || ''), by2 = au ? it.account && it.author !== it.account && it.author : it.author && it.account !== it.author && it.account;
  const facts = cols.filter(c => it[c] != null && it[c] !== '' && ['int', 'duration_s', 'unix_s'].includes(types[c]) && (types[c] === 'int' || +it[c])).sort((a, b) => (types[a] === 'int') - (types[b] === 'int'));
  put($('thLeft'), `${cite ? thCiteHtml(cite) : ''}<div class="th-title${it.title ? '' : ' plain'}" translate="no">${wxEmo(esc(head))}</div>
    <div class="lk-mt th-meta" translate="no">${who ? `<b>${who}</b>` : ''}${by2 ? `<span>${esc(by2)}</span>` : ''}${!r.device && thAuthor(r)?.on ? `<span>${L(['已关注', 'Following'])}</span>` : ''}${facts
      .map(c => `<span${types[c] === 'unix_s' ? ` title="${esc(thTime(it[c]))}"` : ''}>${types[c] === 'int' ? `${esc(lbl[c] || c)} <b>${esc(Number.isFinite(+it[c]) ? new Intl.NumberFormat(LANG === 'en' ? 'en' : 'zh-CN', { notation: 'compact', maximumFractionDigits: 1 }).format(+it[c]) : String(it[c]))}</b>` : esc(types[c] === 'unix_s' ? (times > 1 ? `${lbl[c] || c} ` : '') + fmtAgo(+it[c]) : thValue(it[c], types[c]))}</span>`).join('')}</div>${!inText && (pics.length || res || (cover && it[cover]) || isLive) ? `<div class="th-media${pics.length ? ' th-car' : ''}${isVid ? ' th-mv' : ''}${vs ? ' sized' : ''}" style="${ar}">${media}</div>` : ''}
    ${thText(r)}${['post', 'note', 'article', 'link'].includes(r.kind) && r.platform !== 'x' && !it.blocks && !prBodyText(it) ? textGap(!r.device && thUrl(r)) : ''}${thAtts(r)}${thFields(r)}
    ${thVer.key === `${r.platform}/${r.kind}/${r.id}` ? thVer.html : ''}${r.platform === 'wechat-chat' && r.kind === 'chat' ? wcLeft(r) : ''}`);
  put($('thSide'), `<!--${esc(`${r.platform}/${r.kind}/${r.id}`)}-->${thAlso(r)}<div class="th-kb" id="thKb"></div><div class="th-parts" id="thParts" hidden></div>`);
  put($('thStar'), thStar(r));
  // 次要操作都在页头 ⋯ 里；菜单开着时不重画，免得 3 秒一次的刷新把它关掉
  if (!$('thMore').querySelector('details[open]')) { const m = thMenu(r, res, isVid); put($('thMore'), m ? wkMore(m) : ''); }
  if (cite) thCiteMark(cite, r);
  // 归在哪些分类、拆解都按编号查本机的库：另一台的原文不查（对不上那一条）
  if (!r.device) {
    thKbLoad(r);   // 归在哪些分类
    tpLoad(r);     // 拆解
  }
  $('thTitle').textContent = $('thTitle').title = (typeof head === 'string' && head.trim()) || it.author || it.source || L(['详情', 'Detail']);
  $('thSub').textContent = $('thSub').title = [d.name ? ((LANG === 'en' && d.name_en) || d.name).replace(/\s*[（(][^）)]*[）)]$/, '') : '', r.device ? L(['原文在另一台电脑上（只读）', 'On another computer (read-only)']) : ''].filter(Boolean).join(' · ');
  const ch = (r.children || [])[0];
  const thBox = $('thLeft').parentNode;
  thBox.classList.remove('th-solo', 'th-bare');
  // 直播一律用直播版式（左画面 / 右口播）：原来按「左栏有没有录像」切，回放处理完只留音频就跳回通用版式
  thBox.classList.toggle('th-live', isLiveThread(r));
  // 文案按平台说（视频号 / X …）
  const pc = CATALOG.find(c => c.id === r.platform || (c.packs || []).includes(r.platform));
  thPlat = pc ? L(pc.name) : r.platform;
  if (/^[ -~]+$/.test(thPlat)) thPlat = ` ${thPlat} `;   // 中文里夹拉丁名两边留空格（「在 X 里」）
  document.querySelectorAll('#thSort button').forEach(b => b.classList.toggle('act', b.dataset.s === thSort));
  // 文章：右侧分「文章 / 留言」两个页签，默认文章（换一条内容时回到文章）
  // X 文章（长文）：帖子卡带了全文（content）也按文章看
  const art = (r.kind === 'article' && (it.blocks || it.content)) || (r.platform === 'x' && it.content);
  $('thTabs').hidden = !art;
  thBox.classList.toggle('th-read', !!(art && thTab === 'art'));   // 正文在下半部分：拆解等排在正文后面
  $('thSort').hidden = !!(art && thTab === 'art');
  if (art) {
    put($('thTabs'), `<button data-t="art" onclick="thTabSet('art')">${L(['文章', 'Article'])}</button><button data-t="cm" onclick="thTabSet('cm')">${L(r.platform === 'x' ? ['回复', 'Replies'] : ['留言', 'Comments'])} ${ch ? thNum(ch.total != null ? ch.total : ch.captured) : ''}</button>`);
    document.querySelectorAll('#thTabs button').forEach(b => b.classList.toggle('act', b.dataset.t === thTab));
    if (thTab === 'art') { $('thCount').textContent = ''; $('thNote').textContent = ''; put($('thList'), r.platform === 'x' ? thXArticle(it) : thArticle(it)); longBlocks($('thList')); return; }
  }
  if (r.kind !== 'doc') document.querySelector('#dlgThread .th-toc')?.remove();
  // 飞书文档：右侧是全文；长文档后几段由页面陆续加载，还没收齐时说一声
  if (r.kind === 'doc' && it.text) {
    thBox.classList.add('th-read');
    $('thSort').hidden = true; $('thCount').textContent = '';
    $('thNote').textContent = it.complete === false ? L(['后续段落未收齐，保持文档打开即可', 'Later parts missing — keep the doc open']) : '';
    put($('thList'), thDoc(it.text)); longBlocks($('thList'));
    docNav(r.id);
    return;
  }
  if (isLiveThread(r)) return thLive(r);
  if (!ch) { thBox.classList.add('th-solo', 'th-bare'); $('thCount').textContent = ''; $('thNote').textContent = ''; put($('thList'), ''); return; }
  $('thCount').textContent = art ? '' : `${(LANG === 'en' && ch.name_en) || ch.name || '评论'} ${ch.total != null ? thNum(ch.total) : ch.captured || ''}`;
  if (r.platform === 'wechat-chat') {
    $('thSort').hidden = true;
    $('thNote').textContent = '';
    put($('thList'), `<div class="wc">${wcBubbles(ch.items, r.focus)}</div>`);
    return;
  }
  $('thNote').textContent = L([`已采 ${ch.captured} 条 · 楼中楼 ${ch.replies_captured} 条`, `${ch.captured} captured · ${ch.replies_captured} replies`]);
  // 微信主窗口分屏打开的公众号文章：只有「听全文」的标题与正文（没有 blocks），配图、留言、阅读数要独立窗口打开才采得到
  const split = r.platform === 'weixin-mp' && r.kind === 'article' && (r.item || {}).blocks == null;
  if (split) $('thNote').textContent = '分屏打开采不到配图与留言，点文章右上角「独立窗口显示」';
  if (!art && !ch.items.length && !ch.orphans.length) {
    thBox.classList.add('th-solo');
    $('thNote').textContent = split ? '分屏打开采不到留言，点「独立窗口显示」后下滑' : ch.total === 0 ? L(['暂无评论', 'No comments yet']) : L([`未采集，在${thPlat}打开详情并下滑`, `Not captured — open it in ${thPlat} and scroll`]);
    return put($('thList'), '');
  }
  const items = [...ch.items].sort(thSort === 'new' ? (a, b) => (+b.create_time || 0) - (+a.create_time || 0) : (a, b) => (+b.like_count || 0) - (+a.like_count || 0));
  put($('thList'), items.length || ch.orphans.length ? items.map(c => thComment(c, r.focus)).join('')
      + (ch.orphans.length ? `<div class="th-more" style="margin-top:12px">另有 ${ch.orphans.length} 条回复的原评论尚未采集</div>` + ch.orphans.map(c => thComment(c, r.focus)).join('') : '')
    : `<div class="empty">${split ? '分屏打开采不到留言，点「独立窗口显示」后下滑' : L([`尚未采集。在${esc(thPlat)}中打开该内容详情，向下浏览几页`, `Not captured yet. Open this post in ${esc(thPlat)} and scroll down a few pages`])}</div>`);
}
// 只在列表里刷到过的内容没有正文：写明没记到，给原网页的入口
const textGap = url => `<p class="nds-gap">${W('正文未记录', 'Text not captured')}${url ? `<button type="button" class="nds-link" onclick="openUrl(${jsq(url)})">${W('打开原网页', 'Open original page')}${ndsIcon('arrow')}</button>` : ''}</p>`;
// 自己接的接口没有版式卡：没有正文、也没有子内容时把记下的字段列出来，不然只剩一个标题
function thFields(r) {
  const it = r.item || {};
  if (r.display || (r.children || []).length || it.content || it.blocks || it.text) return '';
  const rows = Object.entries(it).filter(([k, v]) => !['id', 'title', 'author', 'source'].includes(k) && ['string', 'number'].includes(typeof v) && String(v).trim() && !/^https?:/.test(v));
  return rows.length ? `<dl class="cd-kv th-fields" translate="no">${rows.map(([k, v]) => `<dt>${esc(k)}</dt><dd>${esc(String(v))}</dd>`).join('')}</dl>` : '';
}
// 标题下接正文，以标题开头时去掉重复的那段；文章、X 长文的正文在下面整篇读，不重复
function thText(r) {
  const it = r.item || {}, t = it.title || '', c = (it.content || '').trim();
  if (r.kind === 'article' || r.platform === 'x' || !t || !c || c === t) return '';
  const body = c.startsWith(t) ? c.slice(t.length).trim() : c;
  return `<div class="th-text" translate="no">${r.platform === 'mail' ? thMail(body) : wxEmo(esc(body))}</div>`;
}
// 邮件的网址常带几百个字符的跟踪参数，占正文一半以上（实测 400 封里 130 封）：「文字 (网址)」收成文字后的 ↗，单独的长网址只留域名；点开照旧，悬停看全
function thMail(s) {
  let out = '', at = 0;
  s = s.replace(/(?:[^\S\n]|[\u00ad\u034f\u200b-\u200f\u2060\ufeff])+$/gm, '').replace(/\n{3,}/g, '\n\n');   // 连带邮件里占位的不可见字符
  for (const m of s.matchAll(/\s?\((https?:\/\/[^\s()]+)\)|https?:\/\/[^\s()<>]+/g)) {
    const url = m[1] || m[0];
    out += esc(s.slice(at, m.index)) + (m[1] ? ' ' + extLink(url, '↗') : extLink(url, esc(url.length > 60 ? hostOf(url) + '/… ↗' : url)));
    at = m.index + m[0].length;
  }
  return out + esc(s.slice(at));
}
// 邮件附件（20c 后半）：一行一个——类型字块 + 文件名 + 「大小 · 能不能读出文字」+「打开所在文件夹」；读出了文字的点开看全文（拆解也会连附件一起拆）
const TH_ATT = { ok: ['已提取文字', 'Text extracted'], unsupported: ['无法提取文字', 'No text for this type'], too_large: ['文件过大', 'Too large'], failed: ['读取失败', 'Could not read'] };
function thAtts(r) {
  const as = (r.item || {}).attachments;
  if (!Array.isArray(as) || !as.length) return '';
  return `<div class="th-atts">${as.map(a => {
    const ext = (String(a.name || '').split('.').pop() || '').slice(0, 4).toUpperCase(), st = TH_ATT[a.text_state];
    const meta = [fmtBytes(+a.size || 0), st ? L(st) + (a.text_state === 'ok' ? L([` · ${(a.text || '').length.toLocaleString()} 字`, ` · ${(a.text || '').length.toLocaleString()} chars`]) : '') : ''].filter(Boolean).join(' · ');
    const row = `<span class="th-at-ic">${esc(ext || '附')}</span><span class="th-at-m"><b translate="no">${esc(a.name || '')}</b><small>${esc(meta)}</small></span>${a.file ? `<button class="mini ghost" onclick="event.preventDefault();event.stopPropagation();postT('/api/open',{path:${jsq(a.file)}})">${L(['打开所在文件夹', 'Show in folder'])}</button>` : ''}`;
    return a.text_state === 'ok' && a.text ? `<details class="th-at"><summary>${row}</summary><pre translate="no">${esc(a.text)}</pre></details>` : `<div class="th-at">${row}</div>`;
  }).join('')}</div>`;
}
// 详情实时更新：开着时随轮询重取；没变化不动页面（视频不重载、滚动不跳），新进来的评论 / 回复闪一下
const thIds = r => (r.children || []).flatMap(ch => [...ch.items, ...ch.orphans].flatMap(c => [c.id, ...(c.replies || []).map(x => x.id)]));
let thRefreshing = false;
async function refreshThread() {
  if (thRefreshing || !th || th.device) return;   // 另一台的原文不跟着本机的新采集刷新（原来按编号重读本机，同名会话被换成本机的）
  // 直播：口播由 liveRec 按分钟刷；评论 / 进场页签 3 秒一轮只取新的几条（一场上万条，整份重取会把转写线程挤慢）
  const live = isLiveThread(th), k = live && lvTabKind(), q = { platform: th.platform, kind: th.kind, id: th.id };
  if (live && (!['cm', 'mb', 'gd'].includes(thTab) || (th.children || []).find(c => c.kind === k)?.skipped)) return;
  if (k && lvSince[th.id + k]) q.newer = lvSince[th.id + k] - 2;
  thRefreshing = true;
  const t0 = Math.floor(Date.now() / 1000);
  try {
    const r = await fetch(thApi(q)).then(x => x.json()).catch(() => null);
    if (!r || r.error || !dlgThread.open || r.id !== th.id || r.kind !== th.kind) return;
    if (k) lvSince[th.id + k] = t0;
    const before = new Set(thIds(th));
    r.focus = th.focus;
    th = lvKeep(lvMerge(r));
    const y = $('thList').scrollTop;
    renderThread();
    $('thList').scrollTop = y;
    for (const id of thIds(r).filter(id => !before.has(id))) document.getElementById('cm-' + id)?.classList.add('fresh');
  } finally {
    thRefreshing = false;
  }
}
// 原文链接：主体自己有就用；没有（小红书笔记接口不带访问令牌）就借评论带出来的笔记链接
const thUrl = r => (r.item || {}).url || (r.children || []).flatMap(ch => [...ch.items, ...ch.orphans]).map(c => c.url).find(Boolean) || '';
function thComment(c, focus) {
  const subs = c.replies || [];
  const likeR = th && th.platform === 'weixin-mp';   // 公众号的留言把点赞放在右侧
  // 评论配图的写法各平台不同：images（网址数组）、image（单个网址）、pictures（小红书，对象数组）
  const imgs = [c.images, c.pictures, c.image ? [c.image] : null].find(a => Array.isArray(a) && a.length)?.map(picUrl).filter(Boolean) || [];
  const more = (+c.reply_count || 0) - subs.length;
  return `<div class="cm${c.id === focus ? ' focus' : ''}" id="cm-${esc(c.id)}">
    ${c.head ? `<img class="av" src="${esc(cimg(c.head))}" referrerpolicy="no-referrer" loading="lazy" alt="">` : '<span class="av"></span>'}
    <div><div class="who${likeR ? ' lr' : ''}" translate="no"><b>${esc(c.nickname || '')}</b>${c.reply_to_nickname ? `${L(['回复', 'replying to'])} <b>${esc(c.reply_to_nickname)}</b>` : ''}${esc([c.ip_location, thTime(c.create_time)].filter(Boolean).join(' · '))}${likeR ? `<span class="cm-like">👍 ${thNum(c.like_count)}</span>` : ''}</div>
      <div class="txt" translate="no">${wxEmo(esc(c.content || ''))}</div>
      ${imgs.map((u, i) => `<img class="cm-img" src="${esc(cimg(u))}" referrerpolicy="no-referrer" loading="lazy" alt="" onclick="picOpen(${esc(JSON.stringify(imgs.map(cimg)))}, ${i})">`).join('')}
      ${c.gif ? `<video class="cm-img" src="${esc(c.gif)}" autoplay loop muted playsinline></video>` : ''}
      <div class="meta">${likeR ? '' : `<span>👍 ${thNum(c.like_count)}</span>`}${+c.reply_count > 0 ? `<span>${L([`${+c.reply_count} 条回复`, `${+c.reply_count} replies`])}</span>` : ''}
        ${c.__kind ? favBtn(th.platform, c.__kind, c.id, c.__tags) : ''}${c.url && c.url !== thUrl(th) ? extLink(c.url, L(['原文 ↗', 'Original ↗'])) : ''}${c.__kind ? refChip(th.platform, c.__kind, c.id, '', 1) : ''}</div>
      ${subs.length || more > 0 ? `<div class="subs">${subs.map(x => thComment(x, focus)).join('')}
        ${more > 0 ? `<div class="th-more">${L([`另有 ${more} 条回复未采集`, `${more} more replies not captured`])}</div>` : ''}</div>` : ''}</div></div>`;
}
