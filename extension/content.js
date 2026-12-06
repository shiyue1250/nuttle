// ISOLATED world：两件事。
// 1) 把 MAIN world（inject.js）拦到的 fetch / XHR 响应转给 background。
// 2) DOM 内嵌 JSON 采集：服务端渲染的页面（Amazon 前台是典型）数据不走 XHR，而是
//    直接写在 <script> 里。这里把它们抠出来，按同一条通道上报。
//    记录的 url 写成  {origin}{pathname}/_dom/{键名}  —— 服务端按路径聚合接口，
//    这样同一页面的不同内嵌块能分开看，也能被「关注的接口」用 _dom/ 前缀命中。

// 顶层一律 var：补注入与静态注册落到同一页面时，脚本会在同一个隔离世界里再跑一遍，
// const 重复声明会直接抛 SyntaxError（扩展页里堆一串错误），var 则能走到下面的幂等判断
var MIN_BYTES = 100;
var MAX_BYTES = 2 * 1024 * 1024;

// 幂等：静态注册 + 补注入可能都落到同一个页面，装两次监听会重复上报
var DB_DUP = typeof window !== 'undefined' && window.__DB_RELAY__;
if (typeof window !== 'undefined') window.__DB_RELAY__ = 1;

// ── 1) XHR / fetch 转发 ──
if (typeof window !== 'undefined' && !DB_DUP) {
  window.addEventListener('message', (e) => {
    if (e.source !== window || !e.data || e.data.source !== 'NUTTLE_SNIFF') return;
    capture({ source: 'extension', url: e.data.url, body: e.data.body, ts: e.data.ts });
  });
}

function capture(record) {
  try {
    chrome.runtime.sendMessage({ action: 'CAPTURE', record }).catch(() => {});
  } catch {
    // 扩展被重载会走到这里，刷新页面即可恢复
  }
}

// ── 2) DOM 内嵌 JSON ──
// 纯函数：输入 script 节点的 {type,id,text}，输出 [{key, body}]。便于单测，不碰 DOM。
function extractEmbeddedJson(scripts) {
  const out = [];
  for (const s of scripts) {
    const type = (s.type || '').toLowerCase();
    const text = (s.text || '').trim();
    if (!text || text.length < MIN_BYTES || text.length > MAX_BYTES) continue;
    let key = null, body = null;
    if (type === 'application/json' || type === 'application/ld+json') {
      key = s.id || (type === 'application/ld+json' ? 'ld+json' : 'json');
      body = text;
    } else if (type === 'a-state') {
      // Amazon：<script type="a-state" data-a-state='{"key":"xxx"}'>{...}</script>
      key = 'a-state:' + (s.stateKey || 'unknown');
      body = text;
    } else if (type === '' || type === 'text/javascript' || type === 'module') {
      // window.__INITIAL_STATE__ = {...}; / window.__NEXT_DATA__ = {...}; 这类全局状态
      // 按花括号配对取到对象结束（字符串里的不算）：B站 视频页对象后面还跟着一段 JS。与 proxy.rs 的 global_state 同义
      const m = text.match(/^\s*(?:window\.)?(__[A-Z_]{3,40}__)\s*=\s*(?=\{)/);
      if (m) { key = m[1]; body = objectAt(text, m[0].length); }
    }
    if (!key || !body) continue;
    if (body[0] !== '{' && body[0] !== '[') continue;
    try { JSON.parse(body); } catch {
      // 全局状态是 JS 对象字面量，常带 undefined、new Map（如小红书的 __INITIAL_STATE__），转成 JSON 再试
      const fixed = jsToJson(body);
      if (fixed === null) continue;
      try { JSON.parse(fixed); body = fixed; } catch { continue; }
    }
    out.push({ key, body });
  }
  return out;
}

// 从 i 处的 { 开始按花括号配对，返回到对应 } 为止的一段；配不上返回 null
function objectAt(s, i) {
  var depth = 0, inStr = false;
  for (var j = i; j < s.length; j++) {
    var c = s[j];
    if (inStr) {
      if (c === '\\') j++;
      else if (c === '"') inStr = false;
      continue;
    }
    if (c === '"') inStr = true;
    else if (c === '{') depth++;
    else if (c === '}' && --depth === 0) return s.slice(i, j + 1);
  }
  return null;
}

// 全局状态是 JS 对象字面量：字符串之外独立成词的 undefined 换成 null，new Map([...]) / new Set([...]) 只留里面的数组
// （JSON 不会在字符串外出现括号，字符串外的 ) 都是这层外壳的结尾）。没有可换的返回 null。与 proxy.rs 的 js_to_json 同义
function jsToJson(s) {
  var ident = /[A-Za-z0-9_$]/, out = '', last = 0, inStr = false, hit = false;
  for (var i = 0; i < s.length; i++) {
    var c = s[i];
    if (inStr) {
      if (c === '\\') i++;
      else if (c === '"') inStr = false;
      continue;
    }
    if (c === '"') { inStr = true; continue; }
    if (ident.test(s[i - 1] || '')) continue;
    var skip = 0, rep = '';
    if (c === ')') skip = 1;
    else if (s.startsWith('new Map(', i) || s.startsWith('new Set(', i)) skip = 8;
    else if (s.startsWith('undefined', i) && !ident.test(s[i + 9] || '')) { skip = 9; rep = 'null'; }
    if (!skip) continue;
    out += s.slice(last, i) + rep;
    i += skip - 1;
    last = i + 1;
    hit = true;
  }
  return hit ? out + s.slice(last) : null;
}

var seenDom = seenDom || new Set(); // 再跑一遍时沿用第一份的去重集合，不清空
// SPA 换页后 <script> 节点还是首屏那个、内容没变：不能换个地址再报一次（会把上一页的快照记到新页面下）。
// 节点被替换或内容变了才算新的（Next.js 换页会换掉 __NEXT_DATA__ 节点）；活的全局状态由 inject.js 换页时读
var seenNodes = seenNodes || new WeakMap();
// list：只扫这几个节点（插入当时就读，见下面的 MutationObserver）；不给就扫整页
function scanDom(list) {
  const nodes = Array.from(list || document.querySelectorAll('script')).filter((n) => {
    const len = (n.textContent || '').length;
    if (seenNodes.get(n) === len) return false;
    seenNodes.set(n, len);
    return true;
  }).map((n) => ({
    type: n.getAttribute('type') || '',
    id: n.id || '',
    text: n.textContent || '',
    stateKey: (() => {
      try { return JSON.parse(n.getAttribute('data-a-state') || 'null')?.key || ''; } catch { return ''; }
    })(),
  }));
  const base = location.origin + location.pathname.replace(/\/$/, '');
  const ts = Math.floor(Date.now() / 1000);
  for (const { key, body } of extractEmbeddedJson(nodes)) {
    // 带上页面路径：SPA 切到另一个商品页时，长度相同的 __NEXT_DATA__ 不能被当成重复丢掉
    const sig = base + '|' + key + ':' + body.length;
    if (seenDom.has(sig)) continue;
    seenDom.add(sig);
    if (seenDom.size > 300) seenDom.delete(seenDom.values().next().value);
    capture({ source: 'dom', url: `${base}/_dom/${key}`, body, ts });
  }
}

// 首屏一次，随后对新插入的 <script> 再扫（SPA 路由切换、懒加载模块）
if (typeof document !== 'undefined' && !DB_DUP) {
  const kick = () => { scanDom(); setTimeout(scanDom, 1500); };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', kick);
  else kick();
  let pending = null;
  new MutationObserver((recs) => {
    // 新插入的 <script> 当场读：B 站视频页的 window.__INITIAL_STATE__= 执行完就把节点删了，
    // 等到 DOMContentLoaded 或 800ms 后再扫整页就不在了（走查：新装的浏览器首条采不到视频）
    const added = [];
    for (const r of recs) for (const n of r.addedNodes) {
      if (n.nodeName === 'SCRIPT') added.push(n);
      else if (n.querySelectorAll) added.push(...n.querySelectorAll('script'));
    }
    if (added.length) scanDom(added);
    if (pending) return;
    pending = setTimeout(() => { pending = null; scanDom(); }, 800);
  }).observe(document.documentElement, { childList: true, subtree: true });
}

// 让 node 单测能 require 这个文件
if (typeof module !== 'undefined') module.exports = { extractEmbeddedJson, jsToJson };
