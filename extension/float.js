// 悬浮 logo（ISOLATED world，只在顶层页面）：平时只是一个 logo，可拖动、松手吸附到左 / 右边缘；
// 页面上出现能做的事时，logo 变成一句话按钮（如「展开 12 处回复」），点一下就做，做完给下一步
// （「继续展开 3 处回复」/「已全部展开，往下翻可加载更多评论」）。
// 要点的元素在弹出框（如小红书笔记弹窗）的滚动区里时，按钮贴到这个弹出框右侧，离评论近。
// 工具栏图标 / Alt+Shift+E 走同一个入口。
//
// 以后其它平台的功能加到 NUTTLE_ACTIONS 里即可（再把平台 id 和主域名加到 background.js 的 FLOAT_SITES）：
//   sites           在哪些主域名上生效（含子域名）
//   find()          返回页面上当前要点的元素（只算已经显示出来的）
//   label(n, again) 按钮上的字；again = 本页已经做过一次
//   done            做完、页面上没有可点的了，给用户的下一步提示
// 点击一律一个一个来、间隔约 1 秒、单次最多 60 个，不瞬间发一堆请求（平台风控）。
// 只点按下那一刻已有的元素；点开后新冒出来的下一层，按钮会再次出现，留给用户下一次点。

// 顶层一律 var：补注入与静态注册可能落到同一页面，见 content.js 同款说明
// 各平台评论「展开回复」的写法：B 站、YouTube 在真实页面实测过；TikTok 在 Chrome 实测两层都能展开；快手暂不做，已去掉（快手上不出悬浮 logo，采集不受影响）。
// 抖音、Instagram（Windows）：要登录才看得到评论，按公开的写法只认整句（「展开 N 条回复」/「View replies (N)」「查看回复（N）」），
// 写法不对时只是不出按钮、不会误点别的；点击效果待用户在登录的 Chrome 里验。X 每条回复是独立页面，不需要
var NUTTLE_REPLY_LABEL = (n, again) => `${again ? '继续展开' : '展开'} ${n} 处回复`;
var NUTTLE_REPLY_DONE = '已全部展开，往下翻可加载更多评论';
var NUTTLE_ACTIONS = [
  { id: 'expand-replies', sites: ['xiaohongshu.com'], find: () => findByText(/^展开\s*(\d+\s*条\s*)?(更多)?\s*回复$/) },
  // 「共 N 条回复，点击查看」，评论区在 B 站自己的组件里（shadow DOM）
  { id: 'bili-replies', sites: ['bilibili.com'], deep: true, find: () => findByText(/^点击查看$/, true) },
  // 「658 条回复」/「658 replies」按钮位置固定，不看界面语言（新版在 #more-replies-sub-thread，旧版 #more-replies，看得见的那个算）；展开后的「显示更多回复」在同一块里
  { id: 'yt-replies', sites: ['youtube.com'], find: () => visible(document.querySelectorAll('ytd-comment-replies-renderer :is(#more-replies, #more-replies-sub-thread) button, ytd-comment-replies-renderer ytd-continuation-item-renderer button')) },
  // 「—— 查看 20 条回复 ⌄」（Safari 截图，不登录也能看）；英文界面「View 20 replies」未核对
  // 展开一层后同一楼下是「查看其它 57 条评论」，部分楼层是繁体「查看 26 则回覆」（Chrome 截图）
  { id: 'tt-replies', sites: ['tiktok.com'], find: () => findByText(/^(查看\s*(其[它他]\s*)?\d+\s*[条條則则]\s*(更多)?(回复|回覆|评论|評論)|View\s*\d+\s*(more\s*)?(repl(y|ies)|comments?)?)$/i) },
  // 抖音网页版：「展开 12 条回复」
  { id: 'dy-replies', sites: ['douyin.com'], find: () => findByText(/^展开\s*\d+\s*条回复$/) },
  // Instagram：「View replies (12)」/ 旧版「View all 12 replies」/ 中文界面「查看回复（12）」
  { id: 'ig-replies', sites: ['instagram.com'], find: () => findByText(/^(View (all )?(\d+ )?repl(y|ies)( \(\d+\))?|查看(全部\s*\d+\s*条)?回复(（\d+）)?)$/i) },
].map((a) => ({ label: NUTTLE_REPLY_LABEL, done: NUTTLE_REPLY_DONE, ...a }))
  .filter((a) => a.sites.some((h) => location.hostname === h || location.hostname.endsWith('.' + h)));
var NUTTLE_MAX_CLICKS = 60;

// 找文字完全匹配 re 且正显示着的元素。走文本节点而不是全量 querySelectorAll，页面再大也便宜；
// 文字被拆成几个节点时向上找两层。deep = 也进开放的 shadow DOM（B 站评论区）
function findByText(re, deep) {
  const out = new Set();
  const walk = (root) => {
    const w = document.createTreeWalker(root, deep ? NodeFilter.SHOW_TEXT | NodeFilter.SHOW_ELEMENT : NodeFilter.SHOW_TEXT);
    for (let t = w.nextNode(); t; t = w.nextNode()) {
      if (t.nodeType === 1) { if (t.shadowRoot) walk(t.shadowRoot); continue; }
      if (t.nodeValue.length > 40 || !/\S/.test(t.nodeValue)) continue;
      let el = t.parentElement;
      for (let i = 0; el && i < 3; i++, el = el.parentElement) {
        if (re.test(el.textContent.trim())) {
          if (el.getClientRects().length) out.add(el);
          break;
        }
      }
    }
  };
  walk(document.body);
  return [...out];
}

// 只留正显示着的
function visible(list) {
  return [...list].filter((el) => el.getClientRects().length);
}

// 元素所在的「自己会滚动的区域」（弹出框里的评论区）；页面本身滚动的返回 null
function scrollBoxOf(el) {
  for (let p = el.parentElement; p && p !== document.body && p !== document.documentElement; p = p.parentElement) {
    const oy = getComputedStyle(p).overflowY;
    if ((oy === 'auto' || oy === 'scroll') && p.scrollHeight > p.clientHeight + 10) return p;
  }
  return null;
}

if (window.top === window && !window.__NUTTLE_FLOAT__ && NUTTLE_ACTIONS.length) {
  window.__NUTTLE_FLOAT__ = 1;
  nuttleFloat();
}

function nuttleFloat() {
  // 扩展重载 / 更新后，旧脚本成了孤儿（看不到新脚本的 window 标记），它的按钮还挂在页面上：按 DOM 标记清掉旧的
  document.querySelectorAll('[data-nuttle-float]').forEach((el) => el.remove());
  const host = document.createElement('div');
  host.setAttribute('data-nuttle-float', '');
  const root = host.attachShadow({ mode: 'closed' });
  root.innerHTML = `<style>
    :host{all:initial}
    .w{position:fixed;z-index:2147483646;display:flex;touch-action:none}
    .w.r{flex-direction:row-reverse}
    .f{display:flex;align-items:center;gap:8px;height:36px;padding:0;border:0;border-radius:18px;background:transparent;cursor:pointer;
      box-shadow:0 2px 6px rgba(0,0,0,.2);opacity:.9;transition:opacity .15s;font:600 14px/1 "PingFang SC","Microsoft YaHei",system-ui,sans-serif;color:#fff}
    .lg{width:36px;height:36px;border-radius:50%;overflow:hidden;flex:none;background:#3f7a66;pointer-events:none}
    .lg img{width:100%;height:100%;display:block;transform:scale(1.25)} /* 图标原图四周有浅色边，放大裁掉，只留绿底 */
    .f span{display:none;padding-right:16px;white-space:nowrap}
    .f:hover,.f.on,.f.tip{opacity:1}
    .f.on{background:#3f7a66}
    .f.tip{background:#5c5a55;cursor:default}
    .f.on span,.f.tip span{display:inline}
    .f.on.new{animation:p .6s ease-out 2}
    .f:focus-visible{outline:2px solid #9a5b13;outline-offset:2px}
    .w.drag .f{cursor:grabbing;box-shadow:0 4px 16px rgba(0,0,0,.28)}
    .x{position:absolute;top:-6px;width:18px;height:18px;border:0;border-radius:50%;background:#5c5a55;color:#fff;
      font:12px/18px system-ui;text-align:center;cursor:pointer;padding:0;display:none}
    .w.r .x{right:-6px}.w:not(.r) .x{left:-6px}
    .w:hover .x{display:block}.w.drag .x{display:none}
    @keyframes p{50%{transform:scale(1.08)}}
    @media (prefers-reduced-motion:reduce){.f.on.new{animation:none}}
  </style><div class="w r"><button class="f" type="button" title="Nuttle 囤囤鼠 · 可拖动"><i class="lg"><img alt=""></i><span></span></button>
  <button class="x" type="button" title="在这个网站上隐藏（点工具栏的囤囤鼠图标可恢复）">×</button></div>`;
  const wrap = root.querySelector('.w');
  const btn = root.querySelector('.f');
  const txt = root.querySelector('span');
  root.querySelector('img').src = chrome.runtime.getURL('icon48.png');

  const hideKey = 'floatHidden:' + location.hostname;
  const posKey = 'floatPos:' + location.hostname;
  let pos = { side: 'r', top: 0.58, dock: 0.5 }; // 用户拖到的边缘位置；dock = 贴弹出框时的上下位置（占框高比例）
  let dockBox = null; // 当前贴着的弹出框，null = 在网页边缘
  let cur = null; // { action, els }
  let busy = false;
  let dragging = false;
  let shown = '';
  let again = false; // 本页（本条笔记）已经执行过
  let page = location.href;
  let tipTimer = 0;
  let runId = 0; // 每次开始 / 停止都换号：停止后马上再点开始，旧循环醒来发现号不对就退出，不会两轮一起点

  // 有要点的元素、且它们在弹出框的滚动区里：贴到弹出框右侧（右侧放不下就放左侧）；否则回到用户的边缘位置。
  // 执行中不挪，免得用户要点「停止」时按钮跑了
  function place() {
    if (busy || dragging) return;
    const box = cur ? scrollBoxOf(cur.els[0]) : null;
    const s = wrap.style;
    dockBox = null;
    if (box) {
      const b = box.getBoundingClientRect();
      const w = wrap.offsetWidth || 200;
      const top = Math.max(8, Math.min(innerHeight - 48, b.top + (pos.dock ?? 0.5) * b.height - 20)) + 'px';
      if (b.right + 8 + w < innerWidth - 8) {
        Object.assign(s, { left: b.right + 8 + 'px', right: '', top });
        wrap.classList.remove('r');
        dockBox = box;
        return;
      }
      if (b.left - 8 - w > 8) {
        Object.assign(s, { left: '', right: innerWidth - b.left + 8 + 'px', top });
        wrap.classList.add('r');
        dockBox = box;
        return;
      }
    }
    // 网页边缘：和其它扩展的悬浮图标一样离边 6px
    const top = Math.max(8, Math.min(innerHeight - 48, pos.top * innerHeight - 18)) + 'px';
    Object.assign(s, pos.side === 'r' ? { left: '', right: '6px', top } : { left: '6px', right: '', top });
    wrap.classList.toggle('r', pos.side === 'r');
  }

  function scan() {
    // 扩展被重载：本脚本已是孤儿，chrome.runtime.id 变 undefined。收掉自己的按钮和监听，交给新脚本
    if (!chrome.runtime?.id) { host.remove(); mo.disconnect(); return; }
    if (busy || dragging || !host.isConnected) return;
    if (location.href !== page) { page = location.href; again = false; } // 换了一条笔记，从「展开」重新开始
    cur = null;
    for (const a of NUTTLE_ACTIONS) {
      const els = a.find();
      if (els.length) { cur = { action: a, els }; break; }
    }
    if (!cur && btn.classList.contains('tip')) return; // 「已全部展开」的提示留着，到时自己消失
    btn.classList.remove('tip');
    const label = cur ? cur.action.label(cur.els.length, again) : '';
    btn.classList.toggle('on', !!cur);
    // 从无到有时闪两下，提醒用户这里有事可做
    btn.classList.toggle('new', !!cur && !shown);
    txt.textContent = label;
    btn.title = label || 'Nuttle 囤囤鼠 · 可拖动';
    shown = label;
    place();
  }

  function tip(text) {
    btn.classList.remove('on', 'new');
    btn.classList.add('tip');
    txt.textContent = text;
    clearTimeout(tipTimer);
    tipTimer = setTimeout(() => { btn.classList.remove('tip'); shown = ''; scan(); }, 4000);
  }

  async function run() {
    if (busy) { busy = false; runId++; return; } // 执行中再点一下 = 停
    if (btn.classList.contains('tip')) return;
    scan();
    if (!cur) return;
    const action = cur.action;
    busy = true;
    const my = ++runId;
    const els = cur.els.slice(0, NUTTLE_MAX_CLICKS);
    let n = 0;
    for (const el of els) {
      if (my !== runId) return; // 被停止（或已有新一轮）：这一轮到此为止，后续状态由新一轮 / 停止负责
      if (!el.isConnected) continue;
      el.click();
      n++;
      txt.textContent = `${n}/${els.length} · 点此停止`;
      await new Promise((r) => setTimeout(r, 700 + Math.random() * 600));
    }
    if (my !== runId) return;
    busy = false;
    again = true;
    shown = '';
    // 等新一层渲染出来再看：还有就给「继续…」，没有了就告诉用户下一步
    await new Promise((r) => setTimeout(r, 600));
    if (action.find().length) scan();
    else tip(action.done);
  }

  // ── 拖动：按住移动超过 4px 算拖；没移动就是点击。
  //    在网页边缘：随意拖，松手吸附到最近的左 / 右边缘并记住。
  //    贴着弹出框：只能上下挪，松手记住在框里的高度比例 ──
  let start = null;
  btn.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    start = { x: e.clientX, y: e.clientY };
    btn.setPointerCapture(e.pointerId);
  });
  btn.addEventListener('pointermove', (e) => {
    if (!start) return;
    if (!dragging && Math.hypot(e.clientX - start.x, e.clientY - start.y) < 4) return;
    dragging = true;
    wrap.classList.add('drag');
    if (dockBox) { wrap.style.top = e.clientY - 20 + 'px'; return; }
    wrap.classList.remove('r');
    Object.assign(wrap.style, { left: e.clientX - 20 + 'px', right: '', top: e.clientY - 20 + 'px' });
  });
  btn.addEventListener('pointerup', (e) => {
    if (!start) return;
    start = null;
    if (!dragging) return;
    const clamp = (v) => Math.max(0.05, Math.min(0.95, v));
    if (dockBox) {
      const b = dockBox.getBoundingClientRect();
      pos = { ...pos, dock: clamp((e.clientY - b.top) / b.height) };
    } else {
      pos = { ...pos, side: e.clientX > innerWidth / 2 ? 'r' : 'l', top: clamp(e.clientY / innerHeight) };
    }
    chrome.storage.local.set({ [posKey]: pos }).catch(() => {});
    wrap.classList.remove('drag');
    // 拖完浏览器还会补发一个 click，等它过去再清标记，免得松手就执行功能
    setTimeout(() => { dragging = false; scan(); }, 0);
  });
  btn.addEventListener('click', () => { if (!dragging) run(); });

  // 工具栏图标 / 快捷键：隐藏着就先恢复显示，否则执行当前功能
  chrome.runtime.onMessage.addListener((m) => {
    if (!m || m.action !== 'NUTTLE_RUN') return;
    if (!host.isConnected) { show(); chrome.storage.local.remove(hideKey).catch(() => {}); return; }
    run();
  });

  // 节流不防抖：页面一直在动（视频、计时器）时防抖会让扫描永远排不上
  let t = 0;
  const later = () => { if (!t) t = setTimeout(() => { t = 0; scan(); }, 500); };
  const mo = new MutationObserver(later);
  mo.observe(document.documentElement, { childList: true, subtree: true, characterData: true });
  addEventListener('resize', later);
  // shadow DOM 里的变化（B 站评论区）MutationObserver 看不到，这类网站另外每 2 秒看一眼
  if (NUTTLE_ACTIONS.some((a) => a.deep)) setInterval(later, 2000);

  root.querySelector('.x').addEventListener('click', () => {
    host.remove();
    chrome.storage.local.set({ [hideKey]: 1 }).catch(() => {});
  });
  function show() { document.documentElement.appendChild(host); scan(); }
  chrome.storage.local.get([hideKey, posKey]).then((r) => {
    if (r[posKey]) pos = { ...pos, ...r[posKey] };
    if (!r[hideKey]) show();
  }).catch(show);
}
