// 界面检查里在页面中执行的部分，由 ui-audit.mjs 载入：VIEWS 是要看的画面，OPEN 是每个弹窗怎么打开，look() 量当前画面。
// 加了新弹窗就在 OPEN 里加一行，没加会报「弹窗不在名单里」；手头没有那种数据、开不了的，返回一句原因，列在「没检查」里，不算通过。
{
  const net = { n: 0, at: 0 }, send = window.fetch, wait = ms => new Promise(r => setTimeout(r, ms));
  let changed = 0;
  window.fetch = function (...a) { net.n++; return send.apply(this, a).finally(() => { net.n--; net.at = performance.now(); }); };
  new MutationObserver(() => { changed = performance.now(); }).observe(document.documentElement, { childList: true, subtree: true, characterData: true });
  // 等到没有请求在途、画面也不再变
  const calm = async (max = 5000) => { if (window.audit?.quick) max = 400; const t = performance.now(); await wait(350); while (performance.now() - t < max && (net.n || performance.now() - Math.max(net.at, changed) < 250)) await wait(60); };

  const vis = e => e.checkVisibility({ opacityProperty: true, visibilityProperty: true, contentVisibilityAuto: true });
  const name = e => (e.closest('[id]') && !e.id ? '#' + e.closest('[id]').id + ' ' : '') + e.tagName.toLowerCase() + (e.id ? '#' + e.id : '') + (typeof e.className === 'string' && e.className.trim() ? '.' + e.className.trim().split(/\s+/).slice(0, 2).join('.') : '');
  const px = v => parseFloat(v) || 0, brief = (s, n = 14) => String(s || '').trim().replace(/\s+/g, ' ').slice(0, n);

  // 英文界面自动翻译时，用户自己起的名字（项目、会话、成品、关注的群与人、主题）不许被换掉：显示它们的元素要写 translate="no"
  const mine = new Set(), wrong = [], translate = window.trNode;
  const learn = async () => {
    const get = p => send('/api/' + p).then(r => r.json()).catch(() => ({})), [pcs, ag, fl, kbs] = await Promise.all(['pieces', 'agent', 'follows', 'kb'].map(get));
    for (const x of [pj.projects, pcs.items, ag.sessions, fl.items, fl.authors, kbs.topics].flatMap(l => l || [])) { const s = String(x.title || x.name || x.author || '').trim(); if (/[一-鿿]/.test(s)) mine.add(s); }
  };
  if (LANG === 'en') window.trNode = function (n, how) {
    const e = n.nodeType === 3 ? n.parentElement : n, keys = n.nodeType === 3 ? [''] : n.nodeType === 1 ? TR_ATTRS : [], read = k => k ? n.getAttribute(k) : n.data, before = keys.map(read);
    translate(n, how);
    keys.forEach((k, i) => { const a = String(before[i] ?? '').trim(); if (read(k) !== before[i] && e && [a, ...a.split(/ · |，|：|「|」/).map(s => s.trim())].some(s => mine.has(s))) wrong.push({ k: '英文界面翻译了用户的名字', el: `${name(e)}${k && ` [${k}]`} 「${brief(a, 24)}」` }); });
  };

  // 横着排不下、两头带箭头的：Chromium 是 ::scroll-button，WebKit 画在 ::after 上（look/small-parts.css）
  const arrows = e => /^"/.test(getComputedStyle(e, '::scroll-button(right)').content) || getComputedStyle(e, '::after').positionAnchor === '--slide';
  // 放进一个很长、没有空格的词（网址、路径、命令都是），看谁接不住：把一栏撑出横向滚动，或字被切掉又没有省略号。
  // 只试现在就写着一句话的位置（translate="no" 里 8 个汉字或 24 个字符以上）；AI 名、来源名、编号、时间这些短词不会变长。试完当场改回去
  const LONG = ' https://example.com/' + 'abcdefghij'.repeat(9), wordy = s => s.length >= 24 || (s.match(/[一-鿿]/g) || []).length >= 8;
  function longWords(top, hit) {
    const seen = new Set(), range = document.createRange();
    for (const e of top.querySelectorAll('*')) {
      if (!e.closest('[translate=no]') || e.closest('pre,table,.xterm,textarea,input,svg,option,nt-select,script,style,[contenteditable]')) continue;
      const t = [...e.childNodes].find(n => n.nodeType === 3 && wordy(n.data.trim())), key = t && name(e.parentElement) + name(e); if (!t || seen.has(key) || !vis(e)) continue;
      const box = e.getBoundingClientRect(); if (!box.width || box.bottom < 0 || box.top > innerHeight) continue;
      seen.add(key); const old = t.data; t.data = old.slice(0, 6) + LONG; range.selectNodeContents(t);
      const right = Math.max(...[...range.getClientRects()].map(r => r.right));
      for (let p = e; p && p !== document.documentElement; p = p.parentElement) {
        const c = getComputedStyle(p); if (c.overflowX === 'visible') continue;
        if (/auto|scroll/.test(c.overflowX)) {
          if (p.scrollWidth <= p.clientWidth + 2) continue;
          if (p.clientWidth > 60 && !arrows(p)) hit('长词把一栏撑宽', e, `${p.scrollWidth}/${p.clientWidth} 在 ${name(p)}`);
          break;   // 两端带箭头的，看得出还有
        }
        if (right <= p.getBoundingClientRect().right + 2) continue;
        if (c.textOverflow !== 'ellipsis' && c.webkitLineClamp === 'none') hit('长词被硬切', e, '在 ' + name(p));
        break;
      }
      t.data = old;
    }
  }

  // 给程序看的东西直接露在界面上：原始 JSON、20 位以上的编号、中文界面里单独一个状态代号。供人复制的写在 code / pre 里
  const CODES = new Set('open done noted raised doing delivered accepted dropped resolved active paused completed queued running failed succeeded pending ready unknown cancelled revoked approved rejected handoff unassigned archived'.split(' '));
  const inner = s => s.match(/[{[]"\w+":.{0,12}|\b(?=[a-f]*\d)[0-9a-f]{20,}\b/)?.[0] || LANG !== 'en' && s.split(/ · |\n/).map(x => x.trim()).find(x => CODES.has(x));

  // 量一个画面：弹窗开着只看最上面那个，没有弹窗看主区。返回 [{ k: 哪类问题, el: 哪个元素 }]
  function look() {
    const dlg = document.elementsFromPoint(innerWidth / 2, innerHeight / 2).map(e => e.closest('dialog[open]')).find(Boolean);
    const top = dlg || document.querySelector('.main-area') || document.body, found = new Map();
    const hit = (k, e, x = '') => found.set(k + name(e), { k, el: `${name(e)} ${x}`.trim() });
    const all = [...top.querySelectorAll('*')].filter(e => { if (!vis(e)) return false; const r = e.getBoundingClientRect(); return r.width && r.height && r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth; });
    const range = document.createRange(), columns = {};
    for (const e of all) {
      const r = e.getBoundingClientRect(), c = getComputedStyle(e);
      // 可点的东西左右被外框切掉（外框能左右滚的除外）
      if (e.matches('button,a,[tabindex="0"],summary,[onclick],label')) for (let p = e.parentElement; p && p !== document.body; p = p.parentElement) {
        const pc = getComputedStyle(p); if (pc.overflowX === 'visible') continue;
        const b = p.getBoundingClientRect(); if (r.bottom < b.top || r.top > b.bottom || r.right < b.left + 4 || r.left > b.right - 4 || /auto|scroll/.test(pc.overflowX) && p.scrollWidth > p.clientWidth + 2) break;
        const cut = Math.max(b.left - r.left, r.right - b.right); if (cut > 1.5) hit('可点的被切掉', e, `${cut.toFixed(0)}px 在 ${name(p)}`);
      }
      if (e.matches('button,.btn') && r.width > 380 && c.textAlign === 'center' && !e.querySelector('*') && e.textContent.trim().length < 12 && !e.closest('#dlgLogin')) hit('短按钮拉满整行', e, Math.round(r.width) + 'px');
      if (c.textOverflow === 'ellipsis' && c.overflowX !== 'visible' && e.scrollWidth > e.clientWidth + 1 && r.width >= 20) {
        // 截短了，右边却还有空位
        let free = 0, p = e;
        for (let i = 0; i < 4 && p.parentElement; i++) {
          const pr = p.getBoundingClientRect(), q = p.parentElement, qc = getComputedStyle(q), end = q.getBoundingClientRect().right - px(qc.paddingRight) - px(qc.borderRightWidth); let next = end;
          for (const s of q.children) { if (s === p || !vis(s)) continue; const sr = s.getBoundingClientRect(); if (sr.width && sr.left >= pr.right - 1 && sr.top < r.bottom && sr.bottom > r.top) next = Math.min(next, sr.left); }
          free = next - pr.right; if (Math.abs(free) > 24 || next < end - 1) break; p = q;
        }
        if (free > 40) hit('有空位却截短', e, `右边还空 ${Math.round(free)}px`);
        // 行尾的时间单独一段、不缩，不能被省略号切掉（应用自己写的日期横线后都带 U+2060，用户标题里的日期不带）
        if (/\d\d-\u2060\d\d(\u00a0\d\d:\d\d)?$/.test(e.textContent.trim())) { const w = document.createTreeWalker(e, 4); let last; for (let n; n = w.nextNode();) if (n.data.trim()) last = n; range.selectNodeContents(last); if (range.getBoundingClientRect().right > r.right + 2) hit('日期被切掉', e); }
      }
      if (/^(INPUT|TEXTAREA)$/.test(e.tagName) && e.placeholder && !e.value && !e.closest('[translate=no]')) {   // 占位文字放不下（用户原话当占位的除外）；右内边距只给清除按钮用，字可以压过去
        const g = Object.assign(document.createElement('span'), { textContent: e.placeholder }); g.style.cssText = `position:fixed;visibility:hidden;white-space:pre;font:${c.font};letter-spacing:${c.letterSpacing}`; document.body.append(g); const need = g.offsetWidth; g.remove();
        if (need > (e.clientWidth - px(c.paddingLeft) - 4) * (e.tagName === 'TEXTAREA' ? Math.max(1, Math.floor(e.clientHeight / (px(c.lineHeight) || 20))) : 1)) hit('占位文字放不下', e, brief(e.placeholder, 30));
      }
      // 高度被压扁、里面的字看不到又滚不动（做成淡出、带「展开」的折叠除外）
      if (/hidden|clip/.test(c.overflowY) && e.scrollHeight > e.clientHeight + 6 && e.clientHeight && c.webkitLineClamp === 'none' && c.maskImage === 'none' && r.width >= 8 && r.height >= 8) {
        const w = document.createTreeWalker(e, 4);
        for (let n; n = w.nextNode();) {
          if (!n.data.trim()) continue; range.selectNodeContents(n); const q = range.getBoundingClientRect(); if (!q.height || q.top < r.bottom - 1) continue;
          let own = true; for (let p = n.parentElement; p && p !== e; p = p.parentElement) if (/auto|scroll|hidden/.test(getComputedStyle(p).overflowY)) { own = false; break; }
          if (own && vis(n.parentElement)) { hit('压扁又滚不动', e, `高 ${e.clientHeight} 内容 ${e.scrollHeight}`); break; }
        }
      }
      if (e.matches('.set-row>button:last-child:not(.track,.set-row),.cfg-row button,.svc-row button:last-child:not(.track),.ml-row>button:last-child:not(.nds-icon)') && px(c.borderTopWidth) && !/, 0\)$/.test(c.borderTopColor)) (columns[Math.round(r.right)] ||= []).push([r.width, e]);
      if (e.matches('.sub-title,h1,h2,.dhd b') && !e.closest('[translate=no]') && !e.querySelector('[translate=no]') && e.scrollWidth > e.clientWidth + 1 && c.overflowX !== 'visible') hit('标题截短', e, brief(e.textContent, 24));
      // 左右居中的一栏没写宽度：宽度跟着内容走，内容短就缩到中间，左边和别处对不齐。放进一大段字会变宽的就是
      if (r.width > 40 && px(c.marginLeft) > 4 && Math.abs(px(c.marginLeft) - px(c.marginRight)) < 1.5 && /static|relative/.test(c.position) && c.textAlign !== 'center' && !e.closest('svg,button,pre,.xterm,.tm-loading,[class*=empty]')) {
        const p = getComputedStyle(e.parentElement), t = document.createElement('p');
        if (/grid/.test(p.display) || /flex/.test(p.display) && /column/.test(p.flexDirection)) { t.textContent = '宽'.repeat(300); t.style.cssText = 'margin:0;height:0;overflow:hidden'; e.append(t); const w = e.getBoundingClientRect().width; t.remove(); if (w > r.width + 8) hit('宽度跟着内容走', e, `${Math.round(r.width)}，字多时 ${Math.round(w)}`); }
      }
      if (e.matches('.tm-loading-spinner')) hit('一直在读取', e.parentElement, brief(e.parentElement.textContent));
    }
    // 读完了按钮还点不了，画它的那段 HTML 里却没写 disabled：是画完另外设的，内容没变时重画会跳过，就一直停在那。要写进 HTML 里
    for (let e = top; e; e = e.parentElement) all.push(e);
    for (const e of all) if (e._h && /<(button|input|textarea)/.test(e._h) && e.querySelector(':disabled')) {
      const t = document.createElement('template'), s = 'button,input,textarea'; t.innerHTML = e._h; const a = t.content.querySelectorAll(s), b = e.querySelectorAll(s);
      if (a.length === b.length) b.forEach((x, i) => { if (x.disabled && !a[i].disabled && vis(x)) hit('读完了按钮还点不了', x, brief(x.textContent || x.placeholder)); });
    }
    for (const l of Object.values(columns)) if (Math.max(...l.map(x => x[0])) - Math.min(...l.map(x => x[0])) > 1) hit('同列按钮不等宽', l[0][1], l.map(([w, e]) => `${brief(e.textContent, 10)} ${Math.round(w)}`).join(' / '));
    // 页签：选中第一项时不许整排左右挪，第一项的底色不许被切
    for (const s of top.querySelectorAll('.seg,.seg-pill,.f-chips,.fl-tabs,.ds-nav,[role=tablist]')) {
      const b = vis(s) ? [...s.querySelectorAll('button')].filter(vis) : [], on = ['act', 'on'].find(k => b.some(x => x.classList.contains(k))); if (b.length < 2) continue;
      const f = b[0], x = () => f.getBoundingClientRect().left, x1 = x();
      if (on) { const had = f.classList.contains(on); f.classList.toggle(on); const x2 = x(); f.classList.toggle(on, had); if (Math.abs(x1 - x2) > 3) hit('切换页签会挪位', s, Math.round(Math.abs(x1 - x2)) + 'px'); }
      if (x1 < s.getBoundingClientRect().left - 1 && getComputedStyle(s).overflowX !== 'visible' && s.scrollLeft < 1) hit('第一个页签被切', s);
    }
    if (dlg && !dlg.matches('[data-ability-section]')) {   // 标题栏、正文、底栏同一条左边线；正文右边线对着底栏最右的按钮。嵌在能力中心里的不是弹窗，不比
      const part = s => dlg.querySelector(s), [h, b, f] = [part(':scope>.dhd,#ffHead'), part(':scope>.dbd,#ffStream'), part(':scope>.dft,#ffFoot')].map(e => e && vis(e) && getComputedStyle(e).justifyContent !== 'center' ? e : null), left = e => Math.round(e.getBoundingClientRect().left + e.clientLeft + px(getComputedStyle(e).paddingLeft));
      const body = b || part(':scope>form'), first = body && !body.scrollTop && [...body.children].find(e => vis(e) && e.getBoundingClientRect().height > 1);
      if (first) { const gap = first.getBoundingClientRect().top - body.getBoundingClientRect().top - px(getComputedStyle(body).paddingTop); if (gap > 12 && !/center|end|around|evenly/.test(getComputedStyle(body).justifyContent + getComputedStyle(body).alignContent)) hit('弹窗开头空一块', first, Math.round(gap) + 'px'); }
      if (b) {
        for (const e of [h, f]) if (e && Math.abs(left(e) - left(b)) > 1) hit('弹窗左边不齐', e, `差 ${left(e) - left(b)}px`);
        const last = f && [...f.querySelectorAll('button')].filter(vis).pop(), right = b.getBoundingClientRect().left + b.clientWidth - px(getComputedStyle(b).paddingRight);
        if (last && dlg.matches('.drawer') && b.matches('.dbd') && Math.abs(right - last.getBoundingClientRect().right) > 1) hit('弹窗右边不齐', b, `${Math.round(right)}，底栏 ${Math.round(last.getBoundingClientRect().right)}`);
        if (b.scrollWidth > b.clientWidth + 1) hit('弹窗横向溢出', b, b.scrollWidth - b.clientWidth + 'px');
      }
    }
    // 文字：叠在一起、被硬切、超出控件、省略号没起作用、露出 undefined 或没格式化的日期
    const words = [], layer = e => { for (let p = e; p && p !== top; p = p.parentElement) if (/absolute|fixed|sticky/.test(getComputedStyle(p).position)) return p; return top; }, w = document.createTreeWalker(top, 4);
    for (let n; n = w.nextNode();) {
      const e = n.parentElement, s = n.data.trim(); if (!s || !e || !vis(e) || /^(SCRIPT|STYLE|OPTION|TEXTAREA)$/.test(e.tagName)) continue;
      if (/^20\d\d-\d\d-\d\d( \d\d:\d\d(:\d\d)?)?$/.test(s) && !e.closest('[translate=no],pre,code')) hit('日期没用统一写法', e, s);
      if (/\b(undefined|NaN)\b/.test(s) && !e.closest('[translate=no],pre,code,.md,.bc-a') || /\[object /.test(s) && !e.closest('pre,code,.md,.bc-a,.pc-pv,.wx-bubble')) hit('露出 undefined', e, brief(s));
      // 群里发的话、规则预览里的原始值本来就可能是这样，不算
      const code = !e.closest('pre,code,table,.md,.bc-a,.xterm,.pc-pv,.wx-bubble,#ffStream,#wxFlw,.fl-sum,#vwPrev2') && inner(s.slice(0, 160)); if (code) hit('露出内部代号', e, brief(code, 26));
      range.selectNodeContents(n);
      for (const q of range.getClientRects()) {
        if (q.width < 3 || q.bottom < 0 || q.top > innerHeight) continue;
        let { left: l, right: rr, top: t, bottom: b } = q, cut = null, free = false;
        for (let p = e; p && p !== document.documentElement; p = p.parentElement) {
          const c = getComputedStyle(p); if (free && (c.position !== 'static' || c.transform !== 'none')) free = false;
          if (!free && c.display !== 'inline' && (c.overflowX !== 'visible' || c.overflowY !== 'visible')) { const z = p.getBoundingClientRect(); if (!cut && c.overflowX !== 'visible' && (q.right > z.right + 2 || q.left < z.left - 2)) cut = [p, c, z]; l = Math.max(l, z.left); rr = Math.min(rr, z.right); t = Math.max(t, z.top); b = Math.min(b, z.bottom); }
          if (c.position === 'fixed') break; if (c.position === 'absolute') free = true;
        }
        const seen = rr - l > 3 && b - t > 5, ec = getComputedStyle(e), z = e.getBoundingClientRect();
        if (cut && seen && !/auto|scroll/.test(cut[1].overflowX) && cut[1].textOverflow !== 'ellipsis' && cut[1].webkitLineClamp === 'none') { let dots = false; for (let p = e; p && p !== cut[0]; p = p.parentElement) if (getComputedStyle(p).textOverflow === 'ellipsis') dots = true; if (!dots) hit('字被硬切', e, `${Math.round(Math.max(q.right - cut[2].right, cut[2].left - q.left))}px 在 ${name(cut[0])}`); }
        if (/flex|grid/.test(ec.display) && ec.textOverflow === 'ellipsis' && ec.overflowX !== 'visible' && (q.right > z.right - px(ec.paddingRight) + 2 || q.left < z.left + px(ec.paddingLeft) - 2)) hit('省略号没起作用', e, '字直接放在 flex / grid 里');
        if (seen) words.push({ l, r: rr, t, b, e, n, layer: layer(e) });
      }
    }
    words.sort((a, b) => a.t - b.t);
    for (let i = 0; i < words.length; i++) for (let j = i + 1; j < words.length && words[j].t < words[i].b; j++) {
      const a = words[i], b = words[j]; if (a.n === b.n || a.layer !== b.layer) continue;
      const ox = Math.min(a.r, b.r) - Math.max(a.l, b.l), oy = Math.min(a.b, b.b) - Math.max(a.t, b.t);
      if (ox > 3 && oy > .45 * Math.min(a.b - a.t, b.b - b.t)) hit('字叠字', a.e, `${Math.round(ox)}px 与 ${name(b.e)}`);
    }
    const pane = e => { while ((e = e.parentElement) && !/auto|scroll|hidden|clip/.test(getComputedStyle(e).overflowY)); return e; };
    for (const e of all) if (e.matches('a,button,summary,[role=button],[role=tab]')) {
      const c = getComputedStyle(e), r = e.getBoundingClientRect(); if (c.display === 'inline' || c.textOverflow === 'ellipsis') continue;
      // 带框按钮正下方的字离它不到 5 像素，看着像粘在一起（两个不在同一块滚动区里的不算：那是列表滚到边上）
      if (e.matches('button,.btn') && px(c.borderTopWidth) && !/, 0\)$/.test(c.borderTopColor)) { const y = words.find(y => !e.contains(y.e) && y.l < r.right && y.r > r.left && y.t > r.bottom - 1 && y.t < r.bottom + 5 && y.layer === layer(e) && pane(y.e) === pane(e)); if (y) hit('字贴着按钮', y.e, `离「${brief(e.textContent, 10)}」${(y.t - r.bottom).toFixed(1)}px`); }
      if (e.matches('.qm')) { const y = words.find(y => !e.contains(y.e) && !/\s$/.test(y.n.data) && y.t < r.bottom - 4 && y.b > r.top + 4 && y.r > r.left - 3 && y.r < r.left + 2 && y.layer === layer(e)); if (y) hit('问号贴着字', y.e, `${(r.left - y.r).toFixed(1)}px`); }
      if (words.some(y => e.contains(y.e) && (y.b > r.bottom + 3 || y.t < r.top - 3 || y.r > r.right - px(c.paddingRight) + 2 || y.l < r.left + px(c.paddingLeft) - 4) && !/absolute|fixed/.test(getComputedStyle(y.e).position))) hit('字超出控件', e, brief(e.textContent, 18));
    }
    longWords(top, hit);
    return [...found.values(), ...wrong.splice(0)];
  }

  const go = async (v, ms = 6000) => { if (view !== v) { tab(v); await calm(ms); } }, now = () => Date.now() / 1000;
  const click = async (v, css) => { await go(v); const b = document.querySelector(css); b?.click(); return b ? '' : '没有这种数据'; };
  const busiest = () => [...pj.projects].sort((a, b) => pjSesOf(b).length - pjSesOf(a).length)[0]?.id;
  // 打开会话最多的那个项目的看板；没有项目、或看板没读到时返回 0
  const board = async () => { const p = busiest(); if (p) { await wkGo(p); await calm(); } return bdPg[p] ? p : 0; };
  const DOT = 'data:image/svg+xml,' + encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" width="640" height="400"><rect width="640" height="400" fill="#888"/></svg>');

  const chat = async () => { await go('wx'); const f = wxFlws()[0]; if (!f) return false; wxGoto(f.id); await calm(); return true; };

  // 一级页面由 ui-audit.mjs 按 PAGES 走，这里是进到里面才看得见的画面
  const VIEWS = {
    等你处理: () => nwSubGo('today'), 邮件简报: async () => { await tkMail(); await calm(); return mbB ? '' : '没有邮件简报'; }, 关于我: () => nwSubGo('me'), 群的今天: async () => { await go('wx'); wxTab('today'); },
    ...Object.fromEntries(['home', 'topics', 'things', 'assess', 'in'].map(k => ['经验 ' + k, () => ndsInsightGo(k)])), 分析结果: async () => { await go('in'); briefArchive(); },
    项目看板: async () => { const p = await board(); if (!p) return '没有项目'; bdGo(p, ''); }, 项目会话: async () => { const p = await board(); if (!p) return '没有项目'; bdGo(p, 'ses'); }, 项目完成: async () => { const p = await board(); if (!p) return '没有项目'; bdGo(p, 'done'); }, 项目周报: () => pjWeekOpen(), 项目汇报: async () => { const p = await board(); if (!p) return '没有项目'; await calm(); bdMode[p] = 'rp'; rpRender(bdEl(), p); },
    一个会话: async () => { const p = pj.projects.find(p => p.id === busiest()), s = p && pjSesOf(p)[0]; if (!s) return '没有会话'; await asOpen(p.id, s.id); }, 新会话: () => { const p = busiest(); if (!p) return '没有项目'; return asOpen(p, null); }, 小组: () => { const p = busiest(); if (!p) return '没有项目'; return crewOpen(p); },
    最近记下: async () => { const r = await VIEWS.一个会话(); if (r) return r; await calm(); $('capPop').showPopover(); },
    // 挑图片和视频最多的那类会话：最近有回复里带图的
    会话的图片与文件: async () => { const r = await VIEWS.一个会话(); if (r) return r; await calm(); for (const s of ses.ag.sessions.slice(0, 20)) { const h = await req('/api/agent/session?id=' + s.id + '&limit=4000').catch(() => null); if (!h || !cfItems(h.events, { k: 'as' }).v.length) continue; const c = ses.ag.projects.find(x => x.id === s.project); if (!c) continue; await asOpen(c.project_id, s.id); await calm(); if (ses.pane?.k !== 'cf') asPaneGo({ k: 'cf', id: s.id }); return; } return '没有带视频的会话'; },
    会话里的文件: async () => { const r = await VIEWS.会话的图片与文件(); if (r) return r; await calm(); cfTab('as', 'f'); },
    'Bot 的图片与文件': async () => { await go('bot'); btTabSet('chat'); await calm(); btSideSet({ k: 'cf' }); },
    查找会话内容: async () => { const r = await VIEWS.一个会话(); if (r) return r; await calm(); await dsOpen('as', 'search'); await calm(); const i = document.querySelector('#dsBody [data-df=query]'); if (!i) return '没打开'; i.value = '的'; i.dispatchEvent(new Event('input', { bubbles: true })); },
    // 第一句不是你说的：定时任务开的、别的会话派来的
    ...Object.fromEntries([['定时任务开的会话', f => f.sub != null], ['派来的会话', f => f.id]].map(([k, is]) => [k, async () => { const ag = await req('/api/agent'); for (const s of ag.sessions.slice(0, 60)) { const h = await req('/api/agent/session?id=' + s.id + '&limit=4000').catch(() => null), e = h?.events.find(e => e.from && is(e.from)); if (!e) continue; const c = ag.projects.find(x => x.id === s.project); if (!c) continue; await asOpen(c.project_id, s.id); await calm(); await chatJump('as', e.id); document.querySelectorAll('#asFeed .bt-sys').forEach(d => d.open = true); return; } return '没有这样的会话'; }])),
    会话旁的成品: async () => { await go('pc'); const id = pc.items?.[0]?.id || 1, p = busiest(), s = pjSesOf(pj.projects.find(x => x.id === p))[0]; if (!s) return '没有会话'; await asOpen(p, s.id); await calm(); if (ses.pane?.k !== 'pc') asPaneGo({ k: 'pc', id }); },
    会话旁的步骤: async () => { const p = busiest(), s = pjSesOf(pj.projects.find(x => x.id === p))[0]; if (!s) return '没有会话'; await asOpen(p, s.id); await calm(); const b = document.querySelector('#asFeed [data-pane^="steps"]'); if (!b) return '没有步骤'; if (ses.pane?.k !== 'steps') b.click(); },
    我的周报: () => wkGo(-1), 未归属: () => wkGo(0), 一个来源: async () => { await go('mk'); pfGo('weixin'); }, 一个群聊: async () => { if (!await chat()) return '没有聊天'; wxTab('chat'); },
    ...Object.fromEntries(['scLook', 'scAcct', 'scAi', 'scCap', 'scPhone', 'devTools', 'scComp'].map(k => ['设置 ' + k, async () => { await go('sc'); scGo(k); }])),
    ...Object.fromEntries([['scAcct', 'profile'], ['scAcct', 'enterprise'], ['scCap', 'diagnose'], ['scCap', 'folders'], ['scOut', 'delivery'], ['devTools', 'advanced'], ['devTools', 'feedback']].map(([k, s]) => ['设置 ' + s, async () => { await go('sc'); scGo(k, false, s, true); }])),
    ...Object.fromEntries(['chat', 'tasks', 'mem', 'caps'].map(k => ['Bot ' + k, async () => { await go('bot'); btTabSet(k); }])),
    ...Object.fromEntries(['methods', 'plugins', 'services', 'market', 'overview', 'groups', 'compare'].map(k => ['能力 ' + k, async () => { await go('bot'); btTabSet('caps'); await calm(); await ndsCapGo(k); }])),
    读一份成品: async () => { await go('pc'); const x = pc.items?.[0]; if (!x) return '没有成品'; await pcGo(x.id); }, 会中小窗: () => meetBoardOpen(), 合并转发: () => ffEnter(), 改一个定时任务: async () => { await go('bot'); btTabSet('tasks'); await calm(); const x = (await req('/api/subs')).items?.[0]; if (!x) return '没有定时任务'; await tkNewSub(x.id); }, 执行详情: async () => { await tkOpen(); await calm(); const b = document.querySelector('#tkBody .tk-tr'); if (!b) return '没有执行过的任务'; b.click(); },
    批准定时任务: async () => { await go('ov'); await (agData || agLoad()); home = { ...home, approvals: [{ id: -1, action: 'schedule', payload: { title: '每周整站体检', brief: '检查站内失效链接，修好能修的，其余写明原因。\n\n结果记进项目看板。', times: ['09:00', '20:00'], days: [1, 3, 5], agent: 'codex', project_id: agData?.projects?.[0]?.id } }] }; void apAsk(-1, null); }, 直播复盘: () => mdvReport(), 回放评论: () => mdvPlayer(), 图文物料: () => pubOpen('package'), 发布跟踪: () => pubOpen('performance'),
  };

  const OPEN = {
    dlgView: async () => { await go('ep'); const e = state.endpoints?.[0]; if (!e) return '没有接口记录'; await viewRaw(e.path, '', e.host); }, dlgIface: async () => { await go('ep'); const p = [...state.platforms || []].sort((a, b) => epsOf(b.host).length - epsOf(a.host).length)[0]; if (!p) return '没有接口记录'; await openIfaces(p.host); }, dlgMedia: () => click('ep', '#page-ep [onclick*="viewMedia"]'),
    dlgThread: () => click('pr', '#ndsDetail [data-open]'), dlg: async () => { await loadMarket(); const r = (market?.installed || []).flatMap(x => x.recipes || [])[0]; if (!r) return '没有提取规则'; await viewRecipe(r.id, true); }, dlgPic: () => picOpen([DOT, DOT], 0, []),
    dlgRec: async () => { await go('wx'); await recOpen({ from: '甲', ts: now() - 7200, title: '聊天记录', record: [{ from: '乙', time: now() - 9000, text: '一句比较长的话，用来看折行以后两边留的空是不是一样，以及下面那张卡片有没有对齐' }, { from: '甲', time: now() - 8000, title: '另一段', record: [{ from: '丙', time: now() - 90000, text: '收到' }] }] }); }, dlgWxReg: async () => { if (!await chat() || !wxRecMsgs?.length) return '没有聊天'; wrOpen(0); },
    dlgUpd: () => { $('updTitle').textContent = '正在更新到 1.2.3'; $('updBar').style.width = '42%'; $('updPct').textContent = '42%'; dlgUpd.showModal(); }, dlgVer: () => verOpen(), dlgUsage: () => showUsage(), dlgFb: () => fbOpen('weixin', '微信'), dlgFbMine: () => fbMineOpen(), dlgDemo: () => demoPick(), drTalk: () => { const old = demo; demo = { tour: [{ title: '第一步', talk: '这一步要讲的话' }] }; demoTalk(); demo = old; }, drGuide: () => { gdForce = true; renderGuide(); drOpen('drGuide'); },
    dlgFollow: () => flPick(), drFollowMgr: () => drOpen('drFollowMgr'), dlgGtPick: async () => { if (!await chat()) return '没有聊天'; wxTab('today'); await calm(); await gtPick(); }, drGt: () => gtDrawer('话题', '一句总结', [{ from: '甲', text: '原话', ts: now() - 7200 }]), drWkRoles: async () => { if (!await chat() || !wk?.members?.length) return '没有聊天成员'; wkRolesOpen(); },
    drQa: async () => { const x = (await req('/api/qa?auto=0')).items?.[0]; if (!x) return '没有群问答'; await go('wx'); wxTab('today'); await calm(); qa = await req('/api/qa?auto=0'); qaOpen(x.id); }, drSh: async () => { const l = await req('/api/shares?auto=0'); if (!l.items?.[0]) return '没有群分享'; await go('wx'); wxTab('today'); await calm(); sh = l; shOpen(l.items[0].key); },
    drPolicy: () => drOpen('drPolicy'), drMcp: () => drOpen('drMcp'), drRelay: async () => { await rlLoad(); if (!rl?.on) return '没开云端 AI'; drOpen('drRelay'); }, drPush: () => drOpen('drPush'), drExt: () => extOpen(), drLlm: () => llmOpen('chat'), drUse: () => useOpen(), drSkill: () => skOpen(), drPiPackages: () => ppOpen(), drBotEngine: () => bcEngine(), drPiHost: () => sdkOpen(), drBotMemory: () => bmOpen(),
    dlgPiInteraction: () => { sdkShowQuestion('r', { id: 'q', title: '选择登录方式', method: 'select', options: ['a', 'b'], labels: ['浏览器登录', '填写密钥'] }, null); sdkQuestion = null; },   // 清掉，免得量到一半被定时刷新当成「已经答过」关掉
    drBotArtifact: async () => { const old = window.req; window.req = async (u, ...a) => String(u).startsWith('/api/bot/artifacts/preview') ? { id: 'ab'.repeat(16), name: '周报.md', kind: 'text', text: '# 进展\n\n- 一项\n- 两项' } : old(u, ...a); try { await go('bot'); await bcArtifactOpen('ab'.repeat(16)); await calm(); } finally { window.req = old; } },
    dlgFs: () => fsOpen(), dlgMail: () => mlOpen(), dlgConn: async () => { await loadPlatforms(); for (const k of PLATS.platforms.flatMap(p => p.parts || []).filter(m => m.local === 'http').map(m => m.packs?.[0]).filter(Boolean)) if (await hcLoad(k)) return void await hcOpen(k); return '没有这类连接器'; }, catalogConnect: async () => { await loadPlatforms(); const p = PLATS.platforms.find(p => p.parts?.length > 1); if (!p) return '没有这类来源'; catalogChoose(p); },
    drSync: () => syOpen(), drCy: () => cyManage(), drBk: () => bkOpen(), drPhone: () => phOpen(), drPartner: () => ptOpen(), drSq: () => sqOpen(), /* 没有配对请求时，每 3 秒的刷新会把它关掉：量的时候不让关 */ dlgPair: () => { const show = window._pair ??= cyPair; window.cyPair = () => {}; cyPairShown = ''; show({ code: '482 913', on: '另一台电脑' }); }, dlgLogin: () => loginPop(), drEnterprise: () => entOpen(),
    drPjCfg: async () => { const p = await board(); if (!p) return '没有项目'; await pjCfgOpen(p); }, dlgPjFound: () => pjFoundOpen(), dlgPjCv: async () => { const p = await board(); if (!p) return '没有项目'; await pjDirOpen(p); }, dlgPjGrp: async () => { const p = await board(); if (!p) return '没有项目'; await pjGrpOpen(p); }, drNote: async () => { const p = await board(); if (!p) return '没有项目'; await ntOpen(p); }, drTmSources: async () => { const p = await board(); if (!p) return '没有项目'; if (!tm) await tmFetch(); if (!tm?.shares?.['project:' + p]) return '项目没有共享'; await tsScopeOpen(p); },
    dlgFuReg: async () => { const p = await board(); if (!p) return '没有项目'; fuReg(null, p, 'raised'); }, drFuCard: async () => { const p = await board(), x = bdPg[p]?.items?.find(i => i.kind === 'need'); if (!x) return '没有事项'; fuCard(x.id); }, deliverySheet: async () => { const p = await board(), x = bdPg[p]?.items?.find(i => i.status === 'delivered'); if (!x) return '没有交付过的事项'; await dvOpen(x.id, p); }, drFu: async () => { await go('ov'); const k = Object.keys(fuMore).find(k => fuMore[k][1].length); if (!k) return '没有群里的事项'; fuList(k); }, dlgFuChk: () => fuCheck(), drDc: () => dcOpen(), resumeDialog: () => resumeShow(),
    dlgSub: () => tkNewSub(), drTask: () => tkOpen(), drRep: async () => { await go('bot'); const x = tk?.items?.[0]; if (!x) return '没有执行过的任务'; await rpOpen(x.id); }, dsPanel: async () => { await go('bot'); await dsOpen('bc', 'members'); }, wfPanel: async () => { await go('bot'); await wfOpen('bc'); }, abilityPanel: () => caseOpen(),
    dlgKb: async () => { await go('kb'); if (!kb) return '没有读到主题'; kbEdit(); }, dlgKnCh: async () => { await go('kb'); if (!(await req('/api/know/changes').catch(() => null))) return '更新还没改过说法'; await knChanges(); }, dlgKnUp: async () => { await go('kb'); if (!(await req('/api/kb/plan')).big) return '待更新的不多，不用选'; await knUpdate(); }, dlgKnDup: async () => { await ndsInsightGo('home'); await calm(); kn.d = { ...kn.d, dups: [[{ id: 1, name: '整理聊天记录' }, { id: 2, name: '聊天归类' }]] }; knDups(); },
    dlgKnCv: async () => { await ndsInsightGo('assess'); await calm(); kn.sub = { piece: { id: 1, title: '需求评估', revision: 1 }, tips: [], a: { points: [{ point: '第一项', verdict: 'ready', lo: 1, hi: 2, basis: '' }], questions: [], risks: [], lo: 1, hi: 2, total: '1–2 人天', conclusion: '可以接' } }; knConvert(); },
    dlgMe: async () => { await nwSubGo('me'); await calm(); meShare(); }, dlgK: () => kpOpen(), popAsk: () => void askPop(null, { title: '删除这个项目？', msg: '项目里的事项会一起删除', input: false, danger: true, ok: '删除' }), prReview: async () => { await go('pr'); if (!document.querySelector('#ndsDetail [data-open]')) return '没有内容'; prMultiMode(true); prPickPage(true); await prReview('export'); },
    ndsActions: () => { ndsActionStart('choose', '切换媒体'); for (const t of ['第一段', '第二段']) ndsOption($('ndsActionBody'), `<b>${t}</b><small>12-22 16:02</small>`, () => { }); $('ndsActionTools').innerHTML = '<button class="ghost-pill">取消</button><button class="btn-ok">确认</button>'; $('ndsActionTools').hidden = false; }, pcZoom: async () => { await go('pc'); for (const x of (pc.items || []).slice(0, 40)) { await pcGo(x.id); await calm(2500); const b = [...document.querySelectorAll('.pc-chart-tools button')].pop(); if (b) return void b.click(); } return '没有带图表的成品'; },
  };
  // 这里开不了的，列出来不算通过
  const SKIP = { dlgWx: '只在小窗里', dlgIn: '只在小窗里', dlgFiles: '只在小窗里', drMb: '没有入口', tmDocSheet: '要登录团队', drTmTransfers: '要登录企业', drTmAdmin: '要登录企业', drTmAccess: '要登录企业', drTmMember: '要登录企业', drTmMaterials: '要登录团队' };
  const tidy = () => { $('toast').textContent = ''; document.querySelectorAll(':popover-open').forEach(e => e.hidePopover()); [...document.querySelectorAll('dialog[open]')].reverse().forEach(d => d.close()); };
  window.audit = { calm, look, tidy, learn, arrows, VIEWS, OPEN, SKIP };
}
