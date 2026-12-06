// MAIN world：在页面上下文里 patch fetch / XHR，把 JSON 响应原样抛给 content.js。
// 广谱模式——不写死接口路径，先全收，由本地服务的 list_endpoints 反过来告诉我们
// 哪个接口有货，再决定要不要收窄。
(function () {
  // 幂等：静态注册 + 补注入可能都落到同一个页面，patch 两次会重复上报
  if (window.__DB_SNIFF__) return;
  window.__DB_SNIFF__ = 1;

  const MIN_BYTES = 100;              // 低于这个基本是 {"errcode":0} 之类的噪音
  const MAX_BYTES = 2 * 1024 * 1024;  // 超大响应不落库

  // 轻量去重：页面轮询接口会反复返回同样的东西
  const seen = new Set();
  const dedupe = (sig) => {
    if (seen.has(sig)) return true;
    seen.add(sig);
    if (seen.size > 300) seen.delete(seen.values().next().value);
    return false;
  };

  const send = (url, text) => {
    if (!text || text.length < MIN_BYTES || text.length > MAX_BYTES) return;
    if (text[0] !== '{' && text[0] !== '[') return;   // 先粗筛，省掉一次 parse
    try { JSON.parse(text); } catch { return; }
    const abs = new URL(url, location.href).href;
    if (dedupe(abs + ':' + text.length)) return;   // 完整 URL：分页 / cursor 请求长度恰好相同也不能被吞
    window.postMessage({ source: 'NUTTLE_SNIFF', url: abs, body: text, ts: Math.floor(Date.now() / 1000) }, '*');
  };

  const origFetch = window.fetch;
  window.fetch = function (...args) {
    const p = origFetch.apply(this, args);
    p.then((res) => {
      // 流式 / 二进制响应不碰：SSE 这类永不结束的流，clone().text() 会一直攒着不放，页面内存只涨不降
      const ct = res.headers.get('content-type') || '';
      if (/event-stream|octet-stream|^image\/|^video\/|^audio\/|^font\//.test(ct)) return;
      if (+(res.headers.get('content-length') || 0) > MAX_BYTES) return;
      const url = (typeof args[0] === 'string') ? args[0] : (args[0] && args[0].url) || res.url;
      res.clone().text().then((t) => send(url, t)).catch(() => {});
    }).catch(() => {});
    return p;
  };

  const origOpen = XMLHttpRequest.prototype.open;
  const origSend = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.open = function (method, url) {
    this.__ld_url = url;
    return origOpen.apply(this, arguments);
  };
  // 同一个 XHR 对象被反复 open/send 时只挂一次监听：以前每 send 一次多挂一个，load 一次上报 N 遍，靠去重才挡住
  function onLoad() {
    try {
      // 超大响应不碰：responseType=json 时要先整段 stringify 才知道多大，会卡主线程
      if (+(this.getResponseHeader('content-length') || 0) > MAX_BYTES) return;
      if (this.responseType === '' || this.responseType === 'text') {
        send(this.__ld_url, this.responseText);
      } else if (this.responseType === 'json' && this.response) {
        send(this.__ld_url, JSON.stringify(this.response));
      }
    } catch {}
  }
  XMLHttpRequest.prototype.send = function () {
    if (!this.__ld_hooked) {
      this.__ld_hooked = 1;
      this.addEventListener('load', onLoad);
    }
    return origSend.apply(this, arguments);
  };

  // SPA 换页：<script> 里的首屏快照不会变（content.js 只读得到它），挂在 window 上的全局状态对象却是活的
  // ——小红书在整页笔记里点下一篇，新笔记会补进 __INITIAL_STATE__.note.noteDetailMap（参考 LiveXHS 的做法）。
  // 地址变了就从活对象重新读一次，记在新地址下；新页面的数据是异步补进来的，过一会儿读、再读一次
  // 只取当前这条笔记，不序列化整个状态：整个 __INITIAL_STATE__ 含首页推荐流和本次看过的所有笔记，
  // 越逛越大，整段 JSON.stringify 会卡住页面主线程，正赶上笔记弹窗加载——小红书会判「网络较慢」直接关掉弹窗。
  // 发出去的结构仍是 {note:{noteDetailMap:{id:…}}}，映射卡路径 note.noteDetailMap.*.note 不用改
  let lastPath = location.pathname;
  const sendState = () => {
    const id = (location.pathname.match(/\/(?:explore|discovery\/item|item)\/([0-9a-f]{24})/) || [])[1];
    const map = id && window.__INITIAL_STATE__?.note?.noteDetailMap;
    if (!map) return;
    const one = typeof map.get === 'function' ? map.get(id) : map[id];
    if (!one || typeof one !== 'object') return;
    let text;
    try { text = JSON.stringify({ note: { noteDetailMap: { [id]: one } } }); } catch { return; }
    send(location.origin + location.pathname.replace(/\/$/, '') + '/_dom/__INITIAL_STATE__', text);
  };
  const onRoute = () => {
    if (location.pathname === lastPath) return;
    lastPath = location.pathname;
    setTimeout(sendState, 1500);
    setTimeout(sendState, 4000);
  };
  for (const m of ['pushState', 'replaceState']) {
    const orig = history[m];
    history[m] = function () { const r = orig.apply(this, arguments); onRoute(); return r; };
  }
  window.addEventListener('popstate', onRoute);

})();
