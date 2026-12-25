// 文章排版：插件存的精简 HTML 在这里按白名单逐个节点重建，这是安全边界（详情页能调本机接口）：
// 只留排版标签和安全的 style；图片只放行微信图床；脚本、iframe、svg、链接、带 url() 的样式一律不留。
// DOMParser 解析出的文档是惰性的：不执行脚本、不加载图片。
const RICH_TAGS = new Set('p,section,div,span,strong,b,em,i,u,s,br,hr,h1,h2,h3,h4,h5,h6,blockquote,ul,ol,li,pre,code,figure,figcaption,sup,sub,table,thead,tbody,tr,td,th'.split(','));
const RICH_DROP = new Set('script,style,iframe,object,embed,svg,math,template,link,meta,noscript,form,input,button,textarea,select,video,audio,canvas'.split(','));
const RICH_CSS = /^(color|background-color|text-align|font-weight|font-style|font-size|line-height|letter-spacing|text-decoration(-line|-color)?|text-indent|white-space|margin(-top|-bottom|-left|-right)?|padding(-top|-bottom|-left|-right)?|border(-top|-bottom|-left|-right)?(-width|-style|-color)?|border-radius)$/;
const richCache = new Map();
function richHtml(html) {
  if (richCache.has(html)) return richCache.get(html);
  const src = new DOMParser().parseFromString(`<body>${html}</body>`, 'text/html').body;
  const out = document.createElement('div');
  const walk = (from, to) => {
    for (const n of from.childNodes) {
      if (n.nodeType === 3) { to.appendChild(document.createTextNode(n.nodeValue)); continue; }
      if (n.nodeType !== 1) continue;
      const tag = n.tagName.toLowerCase();
      if (n.hasAttribute('data-mpvid')) {
        const box = document.createElement('div');
        box.className = 'th-vid';
        let cv = '';
        try { cv = decodeURIComponent(n.getAttribute('data-cover') || ''); } catch (e) { /* 封面地址坏了就不显示封面 */ }
        if (/^https?:\/\/mmbiz\.qpic\.cn\//.test(cv)) { const im = document.createElement('img'); im.src = cv.replace(/^http:/, 'https:'); im.referrerPolicy = 'no-referrer'; box.appendChild(im); }
        const tip = document.createElement('span');
        tip.textContent = '▶ ' + L(['在公众号中播放后可下载', 'Play it in WeChat to download']);
        box.appendChild(tip);
        to.appendChild(box);
        continue;
      }
      // 正文里嵌的视频号：封面与视频都要微信的凭证才取得到，写清是谁的哪条，回微信看
      if (tag === 'mp-common-videosnap') {
        const box = document.createElement('div');
        box.className = 'th-vid th-snap';
        const b = document.createElement('b');
        b.textContent = '▶ ' + L(['视频号', 'Channels']) + (n.getAttribute('data-nickname') ? ' · ' + n.getAttribute('data-nickname') : '');
        const d = document.createElement('span');
        d.textContent = n.getAttribute('data-desc') || L(['正文里的视频号视频', 'A Channels video in the article']);
        const tip = document.createElement('small');
        tip.textContent = L(['在微信中打开原文观看', 'Open the article in WeChat to watch']);
        box.append(b, d, tip);
        to.appendChild(box);
        continue;
      }
      if (tag === 'img') {
        const u = n.getAttribute('data-src') || n.getAttribute('src') || '';
        if (/^https?:\/\/mmbiz\.qpic\.cn\//.test(u)) { const im = document.createElement('img'); im.src = u.replace(/^http:/, 'https:'); im.loading = 'lazy'; im.referrerPolicy = 'no-referrer'; to.appendChild(im); }
        continue;
      }
      if (RICH_DROP.has(tag)) continue;
      // ponytail: 不认识的标签（mp-style-type 之类）当 span，保留里面的文字
      const el = document.createElement(RICH_TAGS.has(tag) ? tag : 'span');
      for (let i = 0; i < n.style.length; i++) {
        const k = n.style[i], v = n.style.getPropertyValue(k);
        if (RICH_CSS.test(k) && !/url\(|expression|var\(|attr\(/i.test(v)) el.style.setProperty(k, v);
      }
      walk(n, el);
      to.appendChild(el);
    }
  };
  walk(src, out);
  const res = out.innerHTML;
  richCache.set(html, res);
  return res;
}
// 文章正文：有排版 HTML 就原样显示；其次按 blocks 排段落和插图；旧数据只有纯文本
// 飞书文档的全文（Markdown，由 src-tauri/src/feishu_docs.rs 还原）→ 详情右栏：只认它会写出的几种行，其余当段落
// 一行里的图片与链接：![说明](地址) → 图（经本机图片缓存：浏览器显示过的飞书图片代理已存下，取不到就写「[图片]」）；
// [文字](地址) → 外链（文档提及、超链接）；其余转义
// 视频附件 [附件：名](/api/feishu/file?t=…)：名字 +「下载」，下过的上面直接播放（没下过 404，去掉播放器）。
// 打开文档不自动下，点了才下、存在下载目录（只一份）；播放器自带菜单的下载在应用窗口里不起作用，隐藏
function docInl(s) {
  let out = '', i = 0;
  for (const m of s.matchAll(/(!?)\[([^\]]*)\]\((https?:\/\/[^)\s]+|\/api\/feishu\/file\?t=[\w-]+)\)/g)) {
    out += esc(s.slice(i, m.index));
    out += m[3].startsWith('/') ? `<span class="th-dvidw" data-t="${esc(m[3].split('t=')[1])}" data-n="${esc(m[2].replace(/^附件：/, ''))}"><video class="th-dvid" src="${m[3]}" controls controlslist="nodownload" preload="metadata" onerror="this.remove()"></video><span class="th-dvidn">🎬 ${esc(m[2].replace(/^附件：/, ''))}<button class="mini" onclick="docVidSave(this)">${L(['下载', 'Download'])}</button></span></span>`
      : m[1] ?`<img class="th-dimg" src="/api/img?u=${encodeURIComponent(m[3])}" alt="${esc(m[2])}" title="${esc(m[2])}" loading="lazy" onclick="docPic(this)" onerror="this.outerHTML='<span class=th-dmiss>[图片]</span>'">`
      : extLink(m[3], esc(m[2]), 'th-dlink');
    i = m.index + m[0].length;
  }
  return out + esc(s.slice(i));
}
function thDoc(md) {
  const out = [];
  let tbl = null;
  const flush = () => { if (tbl) out.push(`<table>${tbl.map((r, i) => `<tr>${r.map(c => i ? `<td>${docInl(c)}</td>` : `<th>${docInl(c)}</th>`).join('')}</tr>`).join('')}</table>`); tbl = null; };
  for (const l of String(md).split('\n')) {
    if (l.startsWith('| ')) { if (!/^\|( --- \|)+$/.test(l)) (tbl ||= []).push(l.slice(2, -2).split(' | ')); continue; }
    flush();
    const h = /^(#{1,6}) (.*)/.exec(l), li = /^( *)(- \[ \] |- |\d+\. )(.*)/.exec(l), fig = /^!\[([^\]]*)\]\((https?:\/\/[^)\s]+)\)$/.exec(l);
    out.push(h ? `<h${Math.min(h[1].length + 2, 5)}>${docInl(h[2])}</h${Math.min(h[1].length + 2, 5)}>`
      : li ? `<p class="li" style="--d:${li[1].length / 2}">${li[2] === '- ' ? '•' : li[2] === '- [ ] ' ? '☐' : li[2].trim()} ${docInl(li[3])}</p>`
      : fig ? `<figure>${docInl(l)}${fig[1] && fig[1] !== '图片' ? `<figcaption>${esc(fig[1])}</figcaption>` : ''}</figure>`
      : l === '---' ? '<hr>' : l ? `<p>${docInl(l)}</p>` : '');
  }
  flush();
  return `<div class="th-art th-doc" translate="no">${out.join('')}</div>`;
}
// 文档里的图点一下看大图，同一篇的图左右切换
function docPic(el) {
  const all = [...el.closest('.th-doc').querySelectorAll('img.th-dimg')];
  picOpen(all.map(i => i.src), all.indexOf(el));
}
// 对话里发出去的、输入框里待发的图（Bot 与项目会话同一套）：点开看大图，同一条消息的图左右切换
function bcPic(el) {
  const all = [...(el.closest('.bc-a,.bc-att') || el.parentNode).querySelectorAll('img')];
  picOpen(all.map(i => i.src), all.indexOf(el));
}
// 文档目录：按正文标题列出来（飞书左侧的目录也是由标题生成），点了跳到那一节，打开时标出正读到的那一节。
// 正文里指向本文的链接（如开头「目录」那几行）也改成在这里跳：地址里的 #share-… 在飞书数据里对不上任何块
// （实测像是从别的文档复制来的旧锚点），按文字对——去掉标点后全文相同，否则开头的章节号相同（「第三章」）且只有一个
function docNav(id) {
  const list = $('thList'), hs = [...list.querySelectorAll('.th-doc :is(h3,h4,h5)')];
  // 图是懒加载的、加载前高度为 0：跳过去之后上面的图陆续加载会把那一节往下推（实测停在前一节），1.5 秒内每加载完一张就重新对齐
  let aim = null, aimT = 0;
  const go = h => { aim = h; clearTimeout(aimT); aimT = setTimeout(() => aim = null, 1500); list.classList.add('tx-full'); h.scrollIntoView({ block: 'start' }); };
  list.querySelectorAll('.th-doc img.th-dimg').forEach(i => i.onload = () => aim?.scrollIntoView({ block: 'start' }));
  const norm = s => s.replace(/[^\p{L}\p{N}]+/gu, ''), lead = s => norm(s.trim().split(/[\s:：]/)[0]);
  list.querySelectorAll(`.th-doc a.th-dlink[href*="/${CSS.escape(id)}#"]`).forEach(a => {
    const t = a.textContent, by = f => hs.filter(h => f(h.textContent) === f(t));
    const h = by(norm)[0] || (lead(t).length > 1 && by(lead).length === 1 ? by(lead)[0] : null);
    if (h) a.onclick = e => { e.preventDefault(); e.stopPropagation(); go(h); };
  });
  const old = document.querySelector('#dlgThread .th-toc');
  if (old?._first === hs[0]) return;
  old?.remove();
  if (hs.length < 3) return;
  const nav = document.createElement('details');
  nav._first = hs[0];
  nav.className = 'more th-toc';
  nav.innerHTML = `<summary>${L(['目录', 'Contents'])} <span class="num">${hs.length}</span></summary><div class="more-pop">${hs.map((h, i) => `<button type="button" style="--d:${+h.tagName[1] - 3}" data-i="${i}">${esc(h.textContent)}</button>`).join('')}</div>`;
  nav.onclick = e => { const b = e.target.closest('[data-i]'); if (b) { nav.open = false; go(hs[+b.dataset.i]); } };
  nav.ontoggle = () => {
    if (!nav.open) return;
    const top = list.closest('.th').getBoundingClientRect().top + 72, at = Math.max(0, hs.findLastIndex(h => h.getBoundingClientRect().top <= top));
    nav.querySelectorAll('[data-i]').forEach((b, i) => i === at ? b.setAttribute('aria-current', 'true') : b.removeAttribute('aria-current'));
    nav.querySelector('[aria-current]').scrollIntoView({ block: 'nearest' });
  };
  $('thCount').before(nav);
}
// 公众号文章抬头：号名可点，署名和时间照旧
const thByline = it => { const a = auOf('weixin-mp', it); return [a ? auLink('weixin-mp', 'article', a) : it.account && esc(it.account), it.author && esc(it.author), it.create_time && esc(thTime(it.create_time))].filter(Boolean).join(' · '); };
function thArticle(it) {
  if (it.html) return `<article class="th-art" translate="no"><h2>${esc(it.title || '')}</h2>
    <span class="sub">${thByline(it)}</span>
    <div class="th-rich">${richHtml(it.html)}</div></article>`;
  const bl = Array.isArray(it.blocks) && it.blocks.length ? it.blocks : String(it.content || '').split('\n').filter(Boolean).map(v => ({ t: 'p', v }));
  return `<article class="th-art" translate="no"><h2>${esc(it.title || '')}</h2>
    <span class="sub">${thByline(it)}</span>
    ${bl.map(b => b.t === 'img' ? `<img src="${esc(cimg(b.v))}" referrerpolicy="no-referrer" loading="lazy" alt="">`
      : b.t === 'video' ? `<div class="th-vid">${b.cover ? `<img src="${esc(cimg(b.cover))}" referrerpolicy="no-referrer" loading="lazy" alt="">` : ''}<span>▶ ${L(['在公众号中播放后可下载', 'Play it in WeChat to download'])}</span></div>`
      : `<p>${esc(b.v)}</p>`).join('')}
    ${Array.isArray(it.blocks) ? '' : `<div class="th-more">${L(['仅含文字。在公众号中重新打开可补齐插图', 'Text only. Reopen it in WeChat to restore the images'])}</div>`}</article>`;
}
// X 文章：全文是插件整理的 Markdown（小标题、列表、引用、表格），配图不在正文里；渲染不认引用，显示时去掉「> 」
function thXArticle(it) {
  return `<article class="th-art" translate="no"><h2>${esc(it.title || '')}</h2>
    <span class="sub">${esc([it.author, thTime(it.create_time)].filter(Boolean).join(' · '))}</span>
    <div class="sk-md">${bcMd(String(it.content).replace(/^> /gm, ''))}</div></article>`;
}
function thSortBy(s) { thSort = s; renderThread(); fadeIn($('thList')); }
