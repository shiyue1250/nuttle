// 攒批往本地服务发。服务没起时留在队列里，起来后自动补发。
const BASE = 'http://127.0.0.1:8787';
const MAX_QUEUE = 500;   // 服务一直没起也不至于把内存吃光
// 一批的体积上限（按字符数算）：服务端 /ingest 收 64MB 字节，中文一个字 3 字节，再加 JSON 转义，16M 字符才不会超
const MAX_QUEUE_BYTES = 16 * 1024 * 1024;
const STORE_KEY = 'pending';   // 发不出去的先落 storage.local：SW 随时被回收，只放内存的话服务没起期间采的全丢
const CFG_KEY = 'config';      // 上次拉到的配置：浏览器先于应用启动时，靠它判断该收哪些平台，不至于把这段采集全丢
let retryAt = 0;               // 发失败后的退避：期间不再每来一条就整队重发
let persisted = false;
let dirty = false;             // 上次落盘后队列有没有进新数据；没有就不再整队重写

let queue = [];
let total = 0;
let config = { paused: false, platforms: [] };
let lastMatches = null;
// 注入自报：控制台靠它区分「插件在线」和「真的注入了」。
// null = 还没注册完：插件更新后 Chrome 会清掉动态注册，第一次心跳时还是 0，先不报，免得控制台误报「未注入任何平台」
let regInfo = null;

// 控制台上的暂停/白名单/平台开关靠这里生效；同一个请求把注入状态报上去
async function pullConfig() {
  try {
    // v：插件版本，控制台据此提示「插件需要更新」
    const q = new URLSearchParams({ v: chrome.runtime.getManifest().version, tabs: await openSites() });
    if (regInfo) { q.set('scripts', String(regInfo.n)); q.set('err', regInfo.err); }
    const r = await fetch(`${BASE}/config?${q}`);
    if (r.ok) {
      config = await r.json();
      const cmds = config.cmds || []; delete config.cmds;
      for (const c of cmds) runCmd(c);
      sweepBotTabs().catch(() => {});
      chrome.storage.local.set({ [CFG_KEY]: config }).catch(() => {});
      await syncScripts();
      syncX().catch(() => {});
      await reloadIfOutdated(config.ext_latest);
    }
  } catch {
    // 服务没起，沿用上次配置
  }
}

// 应用升级后会把新版插件写回插件目录：版本对不上就把手上的数据发完、重新加载自己读新文件。
// 每个版本只试一次——从别的目录加载的插件重载后还是旧版，不能反复重载
async function reloadIfOutdated(latest) {
  if (!latest || latest === chrome.runtime.getManifest().version) return;
  const { reloadedFor } = await chrome.storage.local.get('reloadedFor');
  if (reloadedFor === latest) return;
  await chrome.storage.local.set({ reloadedFor: latest });
  await flush();
  if (queue.length) await chrome.storage.local.set({ [STORE_KEY]: queue });
  chrome.runtime.reload();
}

// 浏览器里开着的网站（去重后的 host + 标题），控制台据此列出来让人勾选要采哪个平台。
// 只报域名和标题，不报完整网址。host_permissions 已是 <all_urls>，读 tab.url 不用另加 tabs 权限
async function openSites() {
  const seen = new Map();
  try {
    for (const t of await chrome.tabs.query({})) {
      let u;
      try { u = new URL(t.url || ''); } catch { continue; }
      if (!/^https?:$/.test(u.protocol) || seen.has(u.hostname)) continue;
      seen.set(u.hostname, { host: u.hostname, title: (t.title || '').slice(0, 60) });
    }
  } catch { /* 读不到就报空 */ }
  return JSON.stringify([...seen.values()].slice(0, 100));
}

// 悬浮按钮只放在有功能的网站上：评论「展开回复」（float.js 的 NUTTLE_ACTIONS）。
// 其它网站显示一个点了没反应的按钮只会让人懵，还白白一直扫描页面。给别的平台加了功能，把「平台 id: 主域名」加到这里。
// 按开着的平台 id（配置里的 on）放：YouTube 这类只走本机代理的平台没有网页域名，不在 platforms 里
const FLOAT_SITES = { xiaohongshu: 'xiaohongshu.com', bilibili: 'bilibili.com', youtube: 'youtube.com', tiktok: 'tiktok.com', douyin: 'douyin.com', instagram: 'instagram.com' };
const floatOf = (matches) => {
  const hosts = config.on ? config.on.map((id) => FLOAT_SITES[id]).filter(Boolean)
    : Object.values(FLOAT_SITES).filter((h) => matches.some((m) => m === `*://${h}/*` || m.endsWith(`.${h}/*`))); // 老版应用不发 on
  return hosts.flatMap((h) => [`*://${h}/*`, `*://*.${h}/*`]);
};

// 按集合比：顺序、重复不算变化；采集脚本和悬浮按钮各自一套
const matchKey = (m, f) => JSON.stringify([[...new Set(m)].sort(), [...new Set(f)].sort()]);
const IDS = ['ld-main', 'ld-iso', 'ld-float'];
const liveKey = (live) => {
  const by = Object.fromEntries(live.map((s) => [s.id, s.matches || []]));
  return by['ld-main'] || by['ld-float'] ? { key: matchKey(by['ld-main'] || [], by['ld-float'] || []), main: by['ld-main'] || [], float: by['ld-float'] || [] } : null;
};

// SW 被挂起后再唤醒（空闲约 30 秒就会挂起），内存里的注册状态全没了，但 Chrome 里的注册还在（persistAcrossSessions）。
// 先按实际注册的情况接上：上报的「已注入平台数」不再从 0 开始——以前控制台每次都在这时误报「扩展没有注入任何平台」；
// 注册与当前平台一致时也不再整套重注册、往所有标签页补注入
async function adoptRegistered() {
  try {
    const l = liveKey(await chrome.scripting.getRegisteredContentScripts({ ids: IDS }));
    if (!l) return;
    lastMatches = l.key;
    regInfo = { n: l.main.length, err: '' };
  } catch { /* 读不到就按没注册处理，pullConfig 会重注册 */ }
}

// 平台层：只在控制台开了开关的域名上注入采集脚本，其它网站零开销。
// 用 scripting API 动态注册，控制台改了列表 2 秒内生效；注册项跨浏览器重启保留。
// 拉配置的 interval 和 alarm 可能同时触发：两次注册并发时后一次报 duplicate id，控制台会一直误报注入失败。同一时间只跑一次
let syncing = null;
function syncScripts() {
  if (!syncing) syncing = doSyncScripts().finally(() => { syncing = null; });
  return syncing;
}

async function doSyncScripts() {
  const matches = [...new Set((config.platforms || []).map((h) => `*://${h}/*`))];
  const floats = floatOf(matches);
  const key = matchKey(matches, floats);
  if (key === lastMatches) return;
  try {
    // 以 Chrome 里实际注册的为准（SW 重启后内存里的记录没了）：一样就不动；不一样时只给新加的网站补注入，
    // 已经注入过的标签页不再重跑一遍（用户反馈开新页面时所有窗口都被「刷」一遍、内存涨一次）
    const registered = await chrome.scripting.getRegisteredContentScripts({ ids: IDS }).catch(() => []);
    const had = liveKey(registered);
    const hadMatches = had ? had.main : [];
    if (had && had.key === key) {
      regInfo = { n: matches.length, err: '' };
      lastMatches = key;
      return;
    }
    // 只注销确实注册着的那几个：ids 里有一个没注册，Chrome 会整批拒绝、一个都不注销，随后注册就报
    // 「Duplicate script ID 'ld-main'」，新开的平台永远注入不上、控制台一直挂「扩展注入报错」（真机：悬浮按钮没注册时必现）
    if (registered.length) await chrome.scripting.unregisterContentScripts({ ids: registered.map((s) => s.id) });
    const scripts = [
      ...(matches.length ? [
        { id: 'ld-main', js: ['inject.js'], matches, runAt: 'document_start',
          allFrames: true, world: 'MAIN', persistAcrossSessions: true },
        { id: 'ld-iso', js: ['content.js'], matches, runAt: 'document_start',
          allFrames: true, world: 'ISOLATED', persistAcrossSessions: true },
      ] : []),
      // 悬浮按钮只放顶层页面，等页面加载完再出现；YouTube 这类没有采集域名的平台也要放
      ...(floats.length ? [{ id: 'ld-float', js: ['float.js'], matches: floats, runAt: 'document_idle',
        allFrames: false, world: 'ISOLATED', persistAcrossSessions: true }] : []),
    ];
    if (scripts.length) await chrome.scripting.registerContentScripts(scripts);
    // 报实际注册成功的条数，不是我们以为的条数
    const live = await chrome.scripting.getRegisteredContentScripts({ ids: ['ld-main', 'ld-iso'] });
    regInfo = { n: live.length ? matches.length : 0, err: '' };
    lastMatches = key;
    const added = matches.filter((m) => !hadMatches.includes(m));
    await injectOpenTabs(added, floats.filter((m) => !(had?.float || []).includes(m)));
  } catch (e) {
    regInfo = { n: 0, err: String((e && e.message) || e).slice(0, 200) };
    console.warn('[Nuttle] 注册采集脚本失败', e);
  }
}

// 动态注册只对「之后新加载的页面」生效。刚加的平台上已经开着的标签页补注入一次，
// 省得用户手动刷新；两个脚本都有幂等标记，重复注入不会重复上报。悬浮按钮只补到有功能的网站、只放顶层页面
async function injectOpenTabs(matches, floats) {
  const run = async (m, file, world, allFrames) => {
    if (!m.length) return;
    let tabs = [];
    try { tabs = await chrome.tabs.query({ url: m }); } catch { return; }
    for (const t of tabs) {
      if (t.id) chrome.scripting.executeScript({ target: { tabId: t.id, allFrames }, files: [file], world }).catch(() => {});
    }
  };
  await run(matches, 'inject.js', 'MAIN', true);
  await run(matches, 'content.js', 'ISOLATED', true);
  await run(floats, 'float.js', 'ISOLATED', false);
}

// 页面是在平台被关掉之前打开的话，脚本还在跑，这里再拦一道。
// 返回命中的平台，多个命中取最具体的（*.weixin.qq.com 优先于 *.qq.com）
function platformOf(url) {
  let host;
  try { host = new URL(url).hostname; } catch { return null; }
  const hit = (config.platforms || []).filter((p) => {
    const base = p.startsWith('*.') ? p.slice(2) : p;
    return host === base || (p.startsWith('*.') && host.endsWith('.' + base));
  });
  return hit.sort((a, b) => b.length - a.length)[0] || null;
}

// 两层过滤：平台 → 接口。某平台下没关注接口 = 该平台全收（方便先找到目标接口）；
// 有关注的就只收关注的。没归属平台的老关注（global）对全部平台生效
// 与服务端 split_url 同一切法：去协议、去 ? 和 # 之后，得到 host+path
function endpointKey(url) {
  const rest = (url.split('://')[1] || '').split(/[?#]/)[0];
  return rest.includes('/') ? rest : rest + '/';
}

function wanted(url) {
  if (config.paused) return false;
  const p = platformOf(url);
  if (!p) return false;
  return !(config.muted || []).includes(endpointKey(url));   // 控制台关掉的接口不存
}

// 只留最新的：条数和字节都封顶
function trimQueue() {
  let bytes = 0, i = queue.length;
  while (i > 0 && queue.length - i < MAX_QUEUE) {
    bytes += (queue[i - 1].body || '').length;
    if (bytes > MAX_QUEUE_BYTES) break;
    i--;
  }
  if (i > 0) queue = queue.slice(i);
}

// SW 被回收后由消息唤醒时 config 是空的，wanted() 全返回 false：等首次拉到配置再判断，否则首屏数据全丢。
// 顺带把上次没发出去、落了盘的接回队首
// 先用上次存下的配置兜底（应用没开时 pullConfig 拉不到），再去拉最新的
const ready = chrome.storage.local.get([STORE_KEY, CFG_KEY]).then((o) => {
  if (o[CFG_KEY]) config = o[CFG_KEY];
  const saved = o[STORE_KEY] || [];
  if (saved.length) { persisted = true; queue = saved.concat(queue); trimQueue(); }
}).catch(() => {}).then(adoptRegistered).then(reportLost).then(pullConfig);
// 记录要和发来它的页面同属一个平台：原来不看来源，开着采集的页面里任何脚本都能 postMessage
// 冒充别的平台的数据。不能直接比域名——页面常调别的域名的接口（小红书页面调 edith.xiaohongshu.com），
// 所以按应用下发的「域名规则 → 平台」比；老版应用不下发 groups 就不比
function sameSite(pageUrl, url) {
  const g = config.groups;
  if (!g) return true;
  const a = platformOf(pageUrl), b = platformOf(url);
  return !!a && !!b && (g[a] || a) === (g[b] || b);
}

// X 页面上的帖子标记（xbadge.js）。X 走本机代理采集、不注入采集脚本，所以单独注册这一个；X 平台开着才放
const X_PAGES = ['*://x.com/*', '*://twitter.com/*'];
let xOn = null;
async function syncX() {
  const on = !!config.on?.includes('x') && !config.paused;
  if (on === xOn) return;
  const had = await chrome.scripting.getRegisteredContentScripts({ ids: ['ld-x'] }).catch(() => []);
  if (on && !had.length) {
    await chrome.scripting.registerContentScripts([{ id: 'ld-x', js: ['xbadge.js'], matches: X_PAGES, runAt: 'document_idle', allFrames: false, world: 'ISOLATED', persistAcrossSessions: true }]);
    for (const t of await chrome.tabs.query({ url: X_PAGES }).catch(() => [])) chrome.scripting.executeScript({ target: { tabId: t.id }, files: ['xbadge.js'] }).catch(() => {});
  }
  if (!on && had.length) await chrome.scripting.unregisterContentScripts({ ids: ['ld-x'] });
  xOn = on;
}
chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  if (msg?.action !== 'X_LOOKUP' && msg?.action !== 'X_PICK') return;
  if (!/^https:\/\/(x|twitter)\.com\//.test(sender.url || sender.tab?.url || '')) return;
  const call = (method, path, body) => fetch(BASE + path, { method, headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) }).then((r) => (r.ok ? r.json() : null)).catch(() => null);
  (msg.action === 'X_LOOKUP'
    ? call('POST', '/api/entity/lookup', { platform: 'x', kind: 'post', ids: (msg.ids || []).map(String).slice(0, 100) })
    : call(msg.on ? 'POST' : 'DELETE', '/api/entity/tag', { platform: 'x', kind: 'post', id: String(msg.id), tag: '收藏' })
  ).then(reply);
  return true;   // 异步回话
});

// 小红书页面上专辑的「下载」（float.js）：各专辑下到哪了、下载一个、打开它的文件夹。只收小红书页面发来的
chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  const path = { ALBUM_LIST: '/api/downloads?state=album', ALBUM_GET: '/api/downloads/link', ALBUM_OPEN: '/api/downloads/open' }[msg?.action];
  if (!path || !/^https:\/\/www\.xiaohongshu\.com\//.test(sender.url || sender.tab?.url || '')) return;
  const body = msg.action === 'ALBUM_GET' ? { url: `${XHS}/board/${msg.id}`, title: String(msg.title || '') } : { id: msg.id };
  fetch(BASE + path, msg.action === 'ALBUM_LIST' ? {} : { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })
    .then((r) => r.json()).then((r) => reply(msg.action !== 'ALBUM_LIST' || r.state === 'album' ? r : null)).catch(() => reply(null));   // 旧应用不认得 album，会给出全部下载
  return true;   // 异步回话
});

chrome.runtime.onMessage.addListener((msg, sender) => {
  if (msg?.action !== 'CAPTURE') return;
  ready.then(() => {
    if (!wanted(msg.record.url) || !sameSite(sender.url || sender.tab?.url || '', msg.record.url)) return;
    queue.push(msg.record);
    dirty = true;
    trimQueue();
    if (queue.length >= 20) flush();   // service worker 随时可能被回收，攒够就走（失败退避期间 flush 自己会跳过）
  });
});

// 同一时间只发一批：原来两次 flush 交错时，先成功的那次会删掉后失败那次刚存下的队列（SW 被回收就丢了），且顺序会乱
let flushing = null;
function flush() {
  if (!flushing) flushing = flushOnce().finally(() => { flushing = null; });
  return flushing;
}

async function flushOnce() {
  if (!queue.length) {
    badge(config.paused ? '||' : String(total), config.paused ? '#b45309' : '#2e7d32');
    return;
  }
  if (Date.now() < retryAt) return;
  const batch = queue;
  queue = [];
  try {
    const res = await fetch(`${BASE}/ingest`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(batch),
    });
    if (!res.ok) throw new Error(res.status);
    total += batch.length;
    retryAt = 0;
    if (persisted) { persisted = false; chrome.storage.local.remove(STORE_KEY).catch(() => {}); }
    badge(String(total), '#2e7d32');
  } catch {
    queue = batch.concat(queue);   // 发失败，放回去下次再试
    trimQueue();
    retryAt = Date.now() + 5000;
    // 离线时每几秒就失败一次：队列没进新数据就不再整队重写（可能几十 MB）
    if (dirty || !persisted) {
      persisted = true;
      dirty = false;
      chrome.storage.local.set({ [STORE_KEY]: queue }).catch(() => {});
    }
    badge('OFF', '#c62828');
  }
}

function badge(text, color) {
  chrome.action.setBadgeText({ text });
  chrome.action.setBadgeBackgroundColor({ color });
}

// SW 活着时靠 setInterval，被回收后靠 alarms 唤醒补发（alarms 最小周期 1 分钟）
// 等启动时的接注册 / 读缓存走完再发心跳：闹钟唤醒 SW 时会立刻 tick，抢在前面就又报「注入 0 个平台」
const tick = () => ready.then(() => { pullConfig(); flush(); });
setInterval(tick, 2000);
chrome.alarms.create('flush', { periodInMinutes: 1 });
chrome.alarms.onAlarm.addListener(tick);
ready.then(flush);

// ── Bot 用这个浏览器看网页、做操作 ──
// 应用下发指令（打开 / 读 / 点 / 填 / 滚动 / 关），结果交回应用。页面里执行的只有下面写死的两个函数，不执行应用发来的代码；
// 只动 Bot 自己打开的标签页（编号 → { at 最近一次用到的时间, ref 元素编号发到几了 }，记在 storage.session，SW 被回收也不丢）；
// 用户自己的标签页要 Bot 明说接管（take，记 taken）才动：接管来的不替用户关（close / 5 分钟没用到 = 交还），工具栏图标在那个标签页上挂「AI」
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// 所有指令共用同一份记录（同一个 Map 对象）：原来每条指令各读一份、改完整份写回，几条指令同时跑时后写的会把先写的覆盖掉——
// 实测：标签页的「最近用到时间」被改回旧值，还在用的标签页被 5 分钟自动关闭误关
let botTabsP = null;
const botTabs = () => (botTabsP ||= chrome.storage.session.get('botTabs2').then((r) => new Map(Object.entries(r.botTabs2 || {}).map(([k, v]) => [Number(k), v]))));
const saveBotTabs = (m) => chrome.storage.session.set({ botTabs2: Object.fromEntries(m) });
const BOT_IDLE = 5 * 60 * 1000;
// Bot 忘了关的标签页：5 分钟没再用到就关掉（它说「已关」不算数，这里兜底）
// 不再用一个标签页：自己开的关掉；接管来的只交还（摘掉标记），页面留给用户
const dropTab = (mine, id) => { const v = mine.get(id); mine.delete(id); return v?.taken ? chrome.action.setBadgeText({ tabId: id, text: '' }).catch(() => {}) : chrome.tabs.remove(id).catch(() => {}); };
async function sweepBotTabs() {
  const mine = await botTabs(); let changed = false;
  for (const [id, v] of mine) if (Date.now() - (typeof v === 'number' ? v : v.at) > BOT_IDLE) { changed = true; dropTab(mine, id); }
  if (changed) await saveBotTabs(mine);
}
// 每个 frame 各跑一遍，结果带 frameId；页面正在跳转时个别 frame 会失败，整体不算失败
// injectImmediately：默认要等页面「空闲」才注入，后台标签页里加载慢的页面会让每一次调用都干等（实测一组两步用了 78 秒）
const inFrames = (tabId, func, args = [], frameIds) =>
  chrome.scripting.executeScript({ target: frameIds ? { tabId, frameIds } : { tabId, allFrames: true }, func, args, injectImmediately: true });
// 页面里的定时器在后台标签页会被浏览器放慢（久了一分钟才走一次），所以页面内的等待一律由扩展这边限时
const within = (promise, ms, fallback) => Promise.race([promise, sleep(ms).then(() => fallback)]);
function pageState() { return [document.readyState, location.href]; }
// 等页面能读：结构出来了（不必等所有图片、广告加载完）。before = 动作前的网址，用来分清读到的是不是旧页面
async function pageReady(tab, ms, before, t0 = Date.now()) {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(250)) {
    const t = await chrome.tabs.get(tab);
    if (t.status === 'complete') return;
    // 网址是个文件：标签页永远加载不出页面，下载已经开始就不用再等（实测原来要干等 25 秒）
    if (Date.now() - t0 > 1200 && (grabbed.length || (chrome.downloads && (await chrome.downloads.search({ startedAfter: new Date(t0 - 300).toISOString() }).catch(() => [])).length))) return;
    const st = await within(inFrames(tab, pageState, [], [0]).then((r) => r[0]?.result).catch(() => null), 1500, null);
    if (st && st[0] !== 'loading' && st[1] !== before) return;
  }
}
// 页面结构：一棵缩进的树（标题、可操作的元素、文字），默认只取当前这一屏。可操作的元素带编号 [ref=N]：
// 编号在同一个标签页里只增不减（start 由扩展按标签页记着），页面换了旧编号就查不到，不会点到别的东西上。
// 页面里的函数必须自包含（executeScript 只把函数本身送进页面）
function pageSnap(full, start) {
  const R = (window.__nuttleRefs ||= { ids: new WeakMap(), els: new Map(), next: 0 });
  R.next = Math.max(R.next, start);
  const vw = innerWidth, vh = innerHeight, lines = [];
  // 窗口最小化 / 被压得很小时没有「当前一屏」可言（实测：只读出 nav 或 main 一行）：改读整页，并在末尾说明
  const tiny = !full && (vw < 200 || vh < 200);
  if (tiny) full = true;
  // 网页组件把内容关在影子根里（小红书发布页底部的「暂存离开 / 发布」）：页面脚本看不见，扩展能打开
  const shadow = (e) => { try { return chrome.dom?.openOrClosedShadowRoot?.(e) || e.shadowRoot; } catch { return e.shadowRoot; } };
  const ownText = (e) => [...e.childNodes].some((n) => n.nodeType === 3 && n.nodeValue.trim().length > 1);
  let chars = 0, cut = false;
  const clean = (s, n) => String(s || '').replace(/\s+/g, ' ').trim().slice(0, n);
  const put = (depth, s) => { if (cut) return; if (chars > 20000) { cut = true; return; } lines.push('  '.repeat(Math.min(depth, 8)) + s); chars += s.length + depth * 2 + 1; };
  const refOf = (e) => { let n = R.ids.get(e); if (!n) { n = ++R.next; R.ids.set(e, n); R.els.set(n, new WeakRef(e)); } return n; };
  const ROLE = { A: 'link', BUTTON: 'button', TEXTAREA: 'textbox', SELECT: 'combobox', SUMMARY: 'button' };
  const ACT = new Set(['button', 'link', 'tab', 'menuitem', 'option', 'checkbox', 'radio', 'switch', 'textbox', 'combobox', 'searchbox']);
  const BOX = { DIALOG: 'dialog', FORM: 'form', NAV: 'nav', MAIN: 'main', LI: '-', TR: 'row' };
  const CTL = 'a[href],button,input,select,textarea,[role=button],[role=link],[role=checkbox],[role=switch]';
  const roleOf = (e) => {
    const r = e.getAttribute('role'); if (r && ACT.has(r)) return r;
    if (e.tagName === 'A') return e.hasAttribute('href') ? 'link' : '';
    if (e.tagName === 'INPUT') { const t = e.type; return t === 'hidden' ? '' : t === 'checkbox' || t === 'radio' ? t : ['button', 'submit', 'reset', 'image'].includes(t) ? 'button' : 'textbox'; }
    if (e.isContentEditable && !e.parentElement?.isContentEditable) return 'textbox';
    return ROLE[e.tagName] || '';
  };
  const near = (e) => { for (let a = e.parentElement, i = 0; a && i < 3; a = a.parentElement, i++) { const t = clean(a.innerText, 40); if (t && t.length <= 30) return t; } return ''; };
  const nameOf = (e) => clean(e.getAttribute('aria-label') || e.labels?.[0]?.innerText || (e.tagName === 'INPUT' || e.tagName === 'TEXTAREA' ? e.placeholder || e.name : e.innerText) || e.getAttribute('title') || e.querySelector?.('img[alt]')?.alt || e.value, 120);
  // 只有图标、没有字的可点元素叫什么：先看 aria-label / title / svg 里的 title，再按类名里的词猜；猜不出就带上类名
  const ICON = [[/close|cancel|dismiss|guanbi/, '关闭'], [/delete|remove|trash/, '删除'], [/search/, '搜索'], [/more|ellipsis|dots/, '更多'], [/back|return|arrow-?left|prev/, '返回'], [/next|arrow-?right/, '下一个'], [/add|plus|create/, '添加'], [/edit|pencil/, '编辑'], [/setting|config|gear/, '设置'], [/emoji|emotion/, '表情'], [/upload/, '上传'], [/download/, '下载'], [/play/, '播放'], [/like|heart|thumb/, '点赞'], [/collect|star|favor/, '收藏'], [/share|forward/, '分享'], [/comment|chat|reply/, '评论'], [/expand|unfold|down/, '展开'], [/fold|collapse|up/, '收起']];
  const iconName = (e) => {
    const lab = clean(e.getAttribute('aria-label') || e.getAttribute('title') || e.querySelector?.('[aria-label]')?.getAttribute('aria-label') || e.querySelector?.('[title]')?.getAttribute('title') || e.querySelector?.('svg title')?.textContent || e.querySelector?.('img[alt]')?.alt, 60);
    if (lab) return lab;
    const hint = [e, ...(e.querySelectorAll ? [...e.querySelectorAll('*')].slice(0, 6) : [])].map((x) => `${typeof x.className === 'string' ? x.className : x.getAttribute?.('class') || ''} ${x.id || ''} ${x.getAttribute?.('data-testid') || ''} ${x.tagName === 'use' ? x.getAttribute('href') || x.getAttribute('xlink:href') || '' : ''}`).join(' ').toLowerCase();
    const hit = ICON.find(([re]) => re.test(hint));
    const cls = clean(typeof e.className === 'string' ? e.className : e.getAttribute?.('class'), 30);
    return hit ? `${hit[1]}（图标）` : `图标按钮${cls ? `（${cls}）` : ''}`;
  };
  const pointer = (e) => getComputedStyle(e).cursor === 'pointer' && getComputedStyle(e.parentElement || e).cursor !== 'pointer';
  let done = null;
  const walk = (node, depth, split) => {
    if (cut) return;
    if (node.nodeType === 3) { const t = clean(node.nodeValue, 600); if (t.length > 1) put(depth, t); return; }
    if (node.nodeType !== 1) return;
    const e = node, tag = e.tagName;
    if (done?.has(e)) return;   // 已经在最前面作为弹层列过了
    // 手形光标直接落在 svg 上的图标（下面会整棵跳过 svg）
    if ((tag === 'svg' || tag === 'SVG') && pointer(e)) { const r0 = e.getBoundingClientRect(); if (r0.width > 0 && r0.height > 0 && (full || !(r0.bottom <= 0 || r0.top >= vh))) put(depth, `clickable "${iconName(e)}" [ref=§${refOf(e)}]`); return; }
    if (['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'SVG', 'svg', 'HEAD', 'LINK', 'META'].includes(tag)) return;   // 不看 aria-hidden：那是说给读屏器的，弹窗打开时组件库会给页面其余部分整块加上，人眼照样看得见
    const r = e.getBoundingClientRect(), sized = r.width > 0 && r.height > 0;
    if (sized) {
      const s = getComputedStyle(e); if (s.display === 'none') return;
      // 自己藏着（visibility:hidden）不等于里面都藏着：子元素可以单独设回可见（实测 Fluent UI 的弹窗外层 .ms-Layer 就是这样，整个弹窗因此读不到）
      if (s.visibility === 'hidden') { for (const c of (shadow(e) || e).children) walk(c, depth, split); return; }
      if (!full && e !== document.body && (r.bottom <= 0 || r.top >= vh || r.right <= 0 || r.left >= vw)) {
        // 不在这一屏里。但外框不在不等于里面的东西不在：高度定死一屏的 body / 外层容器，内容溢出在外面，页面一滚它自己就「出屏」了
        // （实测 Fluent UI 文档站往下滚一屏后整页读成空）。只有会裁掉溢出内容的、或没有子元素的才整块跳过，其余只跳过它自己、接着看里面
        if (!e.firstElementChild || s.overflowX !== 'visible' || s.overflowY !== 'visible') return;
        for (const c of (shadow(e) || e).children) walk(c, depth, split);
        return;
      }
    } else if (getComputedStyle(e).display === 'none') return;
    let role = roleOf(e), inp = null;
    const cls = typeof e.className === 'string' ? e.className : '';
    // 组件库自己画的下拉框：最外层那个带 select 字样的块算一个下拉，名字用它显示的字（占位或当前值）；里面藏着的 input 不再单列
    if (!role && sized && /(^|[\s_-])select(?!ed|ion|able|or)/i.test(cls) && !/(^|[\s_-])select(?!ed|ion|able|or)/i.test(typeof e.parentElement?.className === 'string' ? e.parentElement.className : '') && !e.querySelector('button,a[href],textarea')
      && !/dropdown|popup|popover|popper|positioner|portal|overlay|menu|list|option|panel/i.test(cls) && !e.matches('[role=listbox],[role=menu]') && !e.querySelector('[role=option],[role=listbox],[role=menuitem],[role=menu]')) {
      put(depth, `combobox "${clean(e.innerText, 60) || nameOf(e.querySelector('input') || e)}" [ref=§${refOf(e)}] 自定义下拉，点开后选项会列出来`); return;
    }
    // 自己画的开关
    if (!role && sized && /(^|[\s_-])(switch|toggle)(?![-_](icon|label|text|title|desc|wrap|card|item|group|list))(\b|[-_])/i.test(cls) && r.width <= 120 && r.height <= 60 && clean(e.innerText, 3).length <= 1 && !e.querySelector('button,a[href],input:not([type=checkbox]),textarea')) {
      const on = /checked|active|(^|[\s_-])on(\b|[-_])|open/i.test(cls) || e.getAttribute('aria-checked') === 'true' || !!e.querySelector('input:checked');
      put(depth, `switch "${clean(e.getAttribute('aria-label') || e.innerText || e.parentElement?.innerText, 40)}" [ref=§${refOf(e)}] ${on ? 'checked' : 'unchecked'}`); return;
    }
    // 没有标签也没有 role 说明「能点」的元素（用 div / label 拼的选项，真正的 input 藏着）：鼠标指上去是手形的最外层那个算可点；
    // 里面还有看得见的控件就不算（编号给里面的）。
    // ponytail: 选没选中从藏着的 input 读，读不到就看类名里有没有 checked / selected / active，网站换个叫法就认不出
    if (!role && sized && (tag === 'LABEL' || (getComputedStyle(e).cursor === 'pointer' && getComputedStyle(e.parentElement || e).cursor !== 'pointer'))
      && ![...e.querySelectorAll('a[href],button,input,textarea,select,[role],[contenteditable]')].some((x) => x.getBoundingClientRect().width > 0 && roleOf(x))) {
      inp = e.querySelector('input[type=radio],input[type=checkbox]') || e.control;
      // 里面有 3 项以上各自带字的块：是一组菜单项，不是一个按钮——往里走，每一项单独可点
      if (!inp && tag !== 'LABEL' && [...e.querySelectorAll('*')].filter((x) => ownText(x) && x.getBoundingClientRect().width > 0).length >= 3) split = true;
      else role = inp?.type === 'radio' || inp?.type === 'checkbox' ? inp.type : clean(e.innerText, 1) || e.querySelector('svg,img,i,[class*=icon]') ? 'clickable' : '';
    } else if (!role && sized && split && ownText(e) && !e.querySelector('a[href],button,input,textarea,select,[role],[contenteditable]')) role = 'clickable';
    if (role && sized) {
      let s = `${role} "${nameOf(e) || (role === 'button' || role === 'clickable' || role === 'link' ? iconName(e) : role === 'textbox' || role === 'checkbox' || role === 'radio' ? near(e) : '')}" [ref=§${refOf(e)}]`;
      if (role === 'link') s += ' ' + String(e.href || '').slice(0, 100);
      // 原生下拉框：名字不拿全部选项拼；写出当前选的是哪项、有哪些可选（type 按选项文字选）
      if (tag === 'SELECT') s = `combobox "${clean(e.getAttribute('aria-label') || e.labels?.[0]?.innerText || e.name || near(e), 60)}" [ref=§${refOf(e)}] value="${clean(e.selectedOptions[0]?.text, 60)}" options: ${clean([...e.options].map((o) => o.text.trim()).filter(Boolean).join(' / '), 300)}`;
      else if (role === 'textbox' || role === 'combobox' || role === 'searchbox') s += ` value="${clean(e.value ?? e.innerText, 80)}"`;
      if (role === 'checkbox' || role === 'radio' || role === 'switch') s += (inp || e).checked || e.getAttribute('aria-checked') === 'true' ? ' checked' : ' unchecked';
      if (role === 'clickable' && (e.matches('[class*=checked],[class*=selected],[class*=active]') || e.querySelector('[class*=checked],[class*=selected],[class*=active]'))) s += ' selected';
      if (e.disabled || e.getAttribute('aria-disabled') === 'true') s += ' disabled';
      put(depth, s);
      // 名字已经带上里面的文字，不再往里走；套在卡片链接、标签里的按钮除外（专辑卡片上的「下载」、标签上的 ×），不单独列就点不到。同名的只是链接包着按钮，不重复列
      if (['link', 'button', 'tab', 'option', 'menuitem'].includes(role)) for (const x of e.querySelectorAll(CTL)) {
        const up = x.parentElement.closest(CTL);
        if ((up === e || !e.contains(up)) && (nameOf(x) || iconName(x)) !== nameOf(e)) walk(x, depth + 1);
      }
      return;
    }
    if (/^H[1-6]$/.test(tag)) { put(depth, `heading "${clean(e.innerText, 200)}"`); return; }
    if (tag === 'IMG') { const a = clean(e.alt, 100); if (a) put(depth, `image "${a}"`); return; }
    if (tag === 'IFRAME' || tag === 'FRAME') { put(depth, 'iframe（里面的内容列在后面）'); return; }
    const box = e.getAttribute('role') === 'dialog' || e.getAttribute('aria-modal') === 'true' ? 'dialog' : BOX[tag];
    if (box) { put(depth, box === 'dialog' ? `dialog "${clean(e.getAttribute('aria-label') || e.querySelector('h1,h2,h3')?.innerText, 80)}"` : box); depth++; }
    for (const c of (shadow(e) || e).childNodes) walk(c, depth, split);
  };
  // 盖在页面上面的弹层（笔记详情、发布确认……）先列出来：它才是用户眼前的东西，页面太长时不能排在最后被截掉
  const lay = (e) => { const r = e.getBoundingClientRect(), s = getComputedStyle(e); return r.width > 0 && r.height > 0 && s.display !== 'none' && s.visibility !== 'hidden'; };
  const dw = Math.max(document.documentElement.clientWidth, vw, 1), dh = Math.max(document.documentElement.clientHeight, vh, 1);
  const overs = document.body ? [...document.body.querySelectorAll('dialog[open],[role=dialog],[aria-modal="true"],[class*=mask i],[class*=modal i],[class*=overlay i],[class*=drawer i],[class*=popup i],[class*=dialog i]')].filter((e) => {
    // 弹窗的外壳自己可以没有高度（里面那层才是定位出来的）：看它或它的直接子元素有没有画出来
    if (!lay(e) && !(e.matches('dialog[open],[role=dialog],[aria-modal="true"]') && [...e.children].some(lay))) return false;
    if (e.matches('dialog[open],[role=dialog],[aria-modal="true"]')) return true;
    const r = e.getBoundingClientRect(), s = getComputedStyle(e);
    return (s.position === 'fixed' || s.position === 'absolute') && r.width * r.height >= dw * dh * 0.3 && clean(e.innerText, 1);
  }) : [];
  const tops = overs.filter((e) => !overs.some((o) => o !== e && o.contains(e)));
  for (const e of tops) { put(0, '【弹层（盖在页面上面）】'); for (const c of (shadow(e) || e).childNodes) walk(c, 1, false); }
  done = new Set(tops);
  if (tops.length) put(0, '【页面本身】');
  if (document.body) walk(document.body, 0, false);
  const d = document.documentElement, below = Math.round((d.scrollHeight - scrollY - vh) / Math.max(vh, 1) * 10) / 10;
  if (!full && scrollY > 40) lines.unshift('[上面还有内容]');
  if (tiny) lines.push(`[浏览器窗口最小化或很小（${vw}×${vh}），没有「当前一屏」：这里给的是整页；要按屏看带 show=true]`);
  if (cut) lines.push('[内容太长，后面的没列出：往下 scroll 再读]');
  else if (!full && below > 0.1) lines.push(`[下面还有约 ${below} 屏：scroll 往下翻；要一次看整页用 read 加 full=true]`);
  return { url: location.href, title: document.title, hidden: document.hidden, tree: lines.join('\n'), next: R.next, w: vw, h: vh };
}
// 点 / 填：先等元素可以操作（最多 3 秒），不行就说清楚是哪一种不行，不闷头点
// upload 的一块文件放进页面（和 pageAct 同一个隔离环境，pageAct 再拼成文件）
function pagePut(key, i, b64) {
  const s = atob(b64), u = new Uint8Array(s.length);
  for (let k = 0; k < s.length; k++) u[k] = s.charCodeAt(k);
  const w = (globalThis.__nuttleUp ||= {});
  ((w[key] ||= [])[i] ||= []).push(u);
  return true;
}
async function pageAct(action, n, text, enter, files, append) {
  const e = n ? window.__nuttleRefs?.els.get(n)?.deref() : null;
  if (n && (!e || !e.isConnected)) return { error: `编号 ${n} 已经失效（页面变了或这块内容被换掉了）：先 read 取最新的页面，再用新编号` };
  if (action === 'scroll') {
    // 给了 ref 就滚它所在的滚动区；没给先滚整页，整页滚不动（内容在一个局部滚动区里）就滚屏幕上最大的那个
    const can = (x) => x && x.scrollHeight > x.clientHeight + 20 && /(auto|scroll)/.test(getComputedStyle(x).overflowY);
    let t = e; while (t && !can(t)) t = t.parentElement;
    const page = document.scrollingElement || document.documentElement;
    if (!t && page.scrollHeight <= innerHeight + 20) t = [...document.querySelectorAll('div,section,main,ul,ol,article,aside')].filter(can).sort((a, b) => b.clientHeight * b.clientWidth - a.clientHeight * a.clientWidth)[0];
    const box = t || page, before = box.scrollTop;
    if (t) t.scrollBy(0, t.clientHeight * 0.9); else window.scrollBy(0, innerHeight * 0.9);
    return Math.abs(box.scrollTop - before) < 2 ? { note: '已经到底了，没有再往下滚' } : {};
  }
  if (action === 'key') {
    // 模拟按键：发给指定元素，没指定就发给当前有焦点的元素。浏览器认得出这不是真键盘——网页自己监听按键的（关浮层、选下拉、快捷键）会响应；
    // 浏览器自带的行为（Tab 换焦点、在输入框里打字）不会发生，打字用 type
    const CODE = { Escape: 27, Enter: 13, Tab: 9, Backspace: 8, Delete: 46, ArrowUp: 38, ArrowDown: 40, ArrowLeft: 37, ArrowRight: 39, ' ': 32, Home: 36, End: 35, PageUp: 33, PageDown: 34 };
    const key = text === 'Esc' ? 'Escape' : text === 'Space' ? ' ' : text;
    if (!key || (!(key in CODE) && key.length !== 1)) return { error: 'key 要给键名：Escape / Enter / Tab / Backspace / Delete / ArrowUp / ArrowDown / ArrowLeft / ArrowRight / Space，或单个字符' };
    const t = e || (document.activeElement && document.activeElement !== document.body ? document.activeElement : document.body);
    const init = { key, code: key.length === 1 && key !== ' ' ? `Key${key.toUpperCase()}` : key === ' ' ? 'Space' : key, keyCode: CODE[key] || key.toUpperCase().charCodeAt(0), which: CODE[key] || key.toUpperCase().charCodeAt(0), bubbles: true, cancelable: true, composed: true };
    for (const ev of ['keydown', 'keyup']) t.dispatchEvent(new KeyboardEvent(ev, init));
    return { key: init.key, code: init.code, vk: init.keyCode };
  }
  if (!e) return { error: '要给 ref' };
  if (action === 'upload') {
    // 上传：不弹系统的选文件框——把文件直接放进这个上传区的 <input type=file>（从 ref 往上一层层找最近的）；页面没有这种输入框（只收粘贴 / 拖入）就按粘贴交过去
    // 文件内容已由 pagePut 分块放进这个页面（不再整个塞进指令，原来每个文件限 20MB）；拼好后清掉
    const dt = new DataTransfer(), up = globalThis.__nuttleUp || {};
    for (const f of files || []) dt.items.add(new File(up[f.key]?.[f.i] || [], f.name, { type: f.type }));
    for (const f of files || []) delete up[f.key];
    if (!dt.files.length) return { error: '没有收到文件' };
    let inp = e.matches?.('input[type=file]') ? e : null;
    for (let p = e; !inp && p && p !== document.documentElement; p = p.parentElement) inp = p.querySelector('input[type=file]');
    const cnt = dt.files.length;   // 页面的 change 处理常把输入框清空，连带这份列表也空了：数量先记下
    if (inp) { inp.files = dt.files; for (const t of ['input', 'change']) inp.dispatchEvent(new Event(t, { bubbles: true })); return { note: `已放进上传框 ${cnt} 个文件：read 确认页面显示了它们` }; }
    for (const t of ['mouseenter', 'mouseover']) e.dispatchEvent(new MouseEvent(t, { bubbles: true }));
    e.dispatchEvent(new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true }));
    return { note: '页面没有文件输入框，已按粘贴交给这个区域：read 确认页面显示了文件，没有就 handoff 交给用户' };
  }
  const label = (x) => `${x.tagName.toLowerCase()}${typeof x.className === 'string' && x.className.trim() ? '.' + x.className.trim().split(/\s+/).slice(0, 2).join('.') : ''} "${String(x.getAttribute('aria-label') || x.innerText || '').replace(/\s+/g, ' ').trim().slice(0, 40)}"`;
  const check = () => {
    const s = getComputedStyle(e), r0 = e.getBoundingClientRect();
    if (r0.width <= 0 || r0.height <= 0 || s.visibility === 'hidden' || s.display === 'none') return '这个元素现在不可见（可能收起来了，或要先点开上一级）';
    if (e.disabled || e.closest('[aria-disabled="true"],fieldset:disabled')) return '这个元素是禁用状态，现在不能操作（通常要先填完别的项）';
    e.scrollIntoView({ block: 'center', inline: 'center' });
    if (action !== 'click') return '';   // 输入框上面常盖着一层占位文字，不做遮挡判断
    const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
    let top = document.elementFromPoint(x, y);
    const sr = (el) => { try { return chrome.dom?.openOrClosedShadowRoot?.(el) || el.shadowRoot; } catch { return el.shadowRoot; } };
    while (sr(top)) { const t = sr(top).elementFromPoint(x, y); if (!t || t === top) break; top = t; }
    if (!top || top === e || e.contains(top) || top.contains(e) || top.closest('label')?.control === e || e.getRootNode() !== top.getRootNode() && e.getRootNode().host?.contains?.(top)) return '';
    for (let a = e.parentElement, i = 0; a && i < 3; a = a.parentElement, i++) if (a.contains(top) && !top.closest('a[href],button,input,textarea,select,[role=button],[role=dialog]')) return '';
    const dlg = top.closest('dialog,[role=dialog],[aria-modal=true]');
    return dlg ? `被弹窗挡住了：${label(dlg)}。先处理这个弹窗（在里面操作或关掉它）` : `被别的元素挡住了：${label(top)}`;
  };
  let why = '';
  for (const end = Date.now() + 3000; ;) { why = check(); if (!why || Date.now() > end) break; await new Promise((r) => setTimeout(r, 100)); }
  if (why) return { error: why };
  if (action === 'click') {
    // 链接要开新窗口（target=_blank）：页面里代点没有「用户点过」这个身份，浏览器当弹窗拦掉、什么都不发生（实测百度搜索结果）——把网址交回扩展，由扩展来开
    // 点的是套在链接里的按钮就不算点链接
    const a = e.closest('a[href],button,input,select,textarea,[role=button]'), tg = a?.matches('a[href]') && (a.target || document.querySelector('base[target]')?.target);
    if (tg === '_blank' && /^https?:/.test(a.href)) return { open: a.href };
    // 按真人点一下的顺序发全套事件，落在鼠标实际会点到的那个最里层元素上：组件库的下拉、开关多半听的是按下（mousedown / pointerdown），
    // 只发一个 click 没反应（实测小红书发布页的「公开可见」「允许正文复制」）
    const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
    let hit = document.elementFromPoint(x, y);
    for (let i = 0; hit && i < 5; i++) { let sr = null; try { sr = chrome.dom?.openOrClosedShadowRoot?.(hit) || hit.shadowRoot; } catch {} const t = sr?.elementFromPoint(x, y); if (!t || t === hit) break; hit = t; }
    const t = hit && (e.contains(hit) || e.getRootNode() !== hit.getRootNode()) && !hit.closest('a[href]') ? hit : e;
    const o = { bubbles: true, cancelable: true, composed: true, view: window, clientX: x, clientY: y, button: 0 };
    t.dispatchEvent(new PointerEvent('pointerdown', { ...o, pointerId: 1, pointerType: 'mouse', isPrimary: true, buttons: 1 }));
    t.dispatchEvent(new MouseEvent('mousedown', { ...o, buttons: 1 }));
    t.dispatchEvent(new PointerEvent('pointerup', { ...o, pointerId: 1, pointerType: 'mouse', isPrimary: true }));
    t.dispatchEvent(new MouseEvent('mouseup', o));
    // svg 元素没有 click()：直接发 click 事件（实测弹窗右上角的关闭图标，原来这里抛错、点击没发出去）
    if (typeof t.click === 'function') t.click(); else t.dispatchEvent(new MouseEvent('click', o));
    return { x, y };
  }
  if (action !== 'type') return { error: '不支持的操作' };
  // 原生下拉框：按选项的文字或值选中（走原生 setter 再发 input / change，React 表单才收得到；直接写 value 它不认）
  if (e.tagName === 'SELECT') {
    const want = String(text || '').trim().toLowerCase(), os = [...e.options], tx = (o) => o.text.replace(/\s+/g, ' ').trim();
    const o = os.find((x) => tx(x).toLowerCase() === want || x.value.toLowerCase() === want) || os.find((x) => want && tx(x).toLowerCase().includes(want));
    if (!o) return { error: `下拉框里没有「${text}」这一项。现有：${os.map(tx).filter(Boolean).slice(0, 30).join(' / ')}` };
    Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set.call(e, o.value);
    for (const t of ['input', 'change']) e.dispatchEvent(new Event(t, { bubbles: true }));
    return { note: `已选「${tx(o)}」` };
  }
  // 填：先按「用户在键盘上输入」的方式（各种框架和富文本编辑器都认），不行再直接写值；填完读回来核对
  const field = 'value' in e, read = () => String(field ? e.value : e.innerText || '').replace(/ /g, ' ');
  const same = (a, b) => a.replace(/\s+/g, ' ').trim() === b.replace(/\s+/g, ' ').trim();
  // append：接在原有内容后面写（光标放到末尾），不清掉原来的
  const before = append ? String(field ? e.value : e.innerText || '').replace(/\u00a0/g, ' ') : '';
  if (append) text = before + text;
  const typed = () => { e.focus(); if (field) e.select?.(); else { const r = document.createRange(); r.selectNodeContents(e); const g = getSelection(); g.removeAllRanges(); g.addRange(r); } return document.execCommand('insertText', false, text); };
  const setter = () => {
    const set = Object.getOwnPropertyDescriptor(e.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype, 'value')?.set;
    if (set && field) set.call(e, text); else e.textContent = text;   // 走原生 setter，React 这类框架才认
    for (const t of ['input', 'change']) e.dispatchEvent(new Event(t, { bubbles: true }));
  };
  // 富文本编辑器（X 的 Draft.js 等）里写多段文字：insertText 带换行会丢段、叠字，按「粘贴」交给编辑器自己分段
  const pasted = async () => {
    e.focus(); const r = document.createRange(); r.selectNodeContents(e); const g = getSelection(); g.removeAllRanges(); g.addRange(r);
    const dt = new DataTransfer(); dt.setData('text/plain', text);
    const ev = new ClipboardEvent('paste', { clipboardData: dt, bubbles: true, cancelable: true, composed: true });
    e.dispatchEvent(ev);
    await new Promise((f) => setTimeout(f, 300));
    return ev.defaultPrevented;   // 编辑器接手了粘贴：结果以它为准，不再用 insertText 叠一遍
  };
  let ok = false, viaPaste = false;
  if (!field && text.includes('\n')) { try { viaPaste = await pasted(); ok = viaPaste && same(read(), text); } catch { viaPaste = false; } }
  if (!viaPaste) try { ok = typed() && same(read(), text); } catch { ok = false; }
  if (!ok && !viaPaste) { setter(); ok = same(read(), text); }
  if (!ok && !viaPaste) { e.click(); try { ok = typed() && same(read(), text); } catch { ok = false; } }   // 有的输入框要先点一下才进入编辑状态
  let note = '';
  if (!ok) {
    const got = read();
    if (!got.trim() && text.trim()) return { error: '没填进去：这个输入框不接受直接写入（现在还是空的）。先 click 它，再 type 一次；还不行就交给用户（handoff）' };
    note = `填进去之后页面把内容改成了「${got.slice(0, 80)}」（和要填的不完全一样，可能是它自己的格式化）`;
  }
  if (enter) {
    for (const t of ['keydown', 'keypress', 'keyup']) e.dispatchEvent(new KeyboardEvent(t, { key: 'Enter', code: 'Enter', keyCode: 13, which: 13, bubbles: true }));
    e.form?.requestSubmit?.();
  }
  return note ? { note } : {};
}
// 页面自己弹的确认框 / 提示框会把整个页面卡住，扩展又点不了它：换成不卡页面的版本，按「确定」处理，并记下来告诉模型弹过什么。
// 跑在页面自己的环境里（MAIN world）；页面一加载就弹的那种拦不到
function pageDialogs(take) {
  const L = (window.__nuttleDialogs ||= []);
  if (!window.__nuttleDialogsOn) {
    window.__nuttleDialogsOn = true;
    window.alert = (m) => { L.push({ type: 'alert', message: String(m ?? '').slice(0, 300) }); };
    window.confirm = (m) => { L.push({ type: 'confirm', message: String(m ?? '').slice(0, 300), answered: '确定' }); return true; };
    window.prompt = (m, d) => { L.push({ type: 'prompt', message: String(m ?? '').slice(0, 300), answered: String(d ?? '') }); return d ?? ''; };
    // 页面用脚本开新窗口被浏览器拦了：记下网址，由扩展来开
    const open0 = window.open;
    window.open = function (u, ...r) { const w = open0.call(this, u, ...r); if (!w && u) { try { const x = new URL(u, location.href); if (/^https?:$/.test(x.protocol)) L.push({ type: 'open', url: x.href }); } catch {} } return w; };
  }
  return take ? L.splice(0) : [];
}
// 页面安静下来（半秒没有改动）就算这一步做完了，最多等 max 毫秒
function pageSettle(max) {
  return new Promise((done) => {
    let t = setTimeout(fin, 500); const hard = setTimeout(fin, max);
    const mo = new MutationObserver(() => { clearTimeout(t); t = setTimeout(fin, 500); });
    function fin() { clearTimeout(t); clearTimeout(hard); mo.disconnect(); done(true); }
    mo.observe(document.documentElement, { childList: true, subtree: true, attributes: true, characterData: true });
  });
}
// 页面的粗略指纹：元素个数 + 文字长度 + 有焦点的元素 + 网址。只用来判断「点了之后有没有变化」
function pageSig() { const a = document.activeElement; return `${location.href}|${document.querySelectorAll('*').length}|${(document.body?.innerText || '').length}|${a ? a.tagName + (a.id || '') + (a.value ?? '').length : ''}|${document.querySelectorAll('[class*=active],[class*=selected],[class*=checked],[aria-selected=true],:checked').length}`; }
function pageHas(text, url) {
  if (url && !location.href.includes(url)) return false;
  if (!text || (document.body?.innerText || '').includes(text)) return true;
  // 网页组件影子根里的字 innerText 读不到：逐个打开看
  const sr = (el) => { try { return chrome.dom?.openOrClosedShadowRoot?.(el) || el.shadowRoot; } catch { return el.shadowRoot; } };
  const has = (root) => [...root.querySelectorAll('*')].some((el) => { const r = sr(el); return r && ((r.textContent || '').includes(text) || has(r)); });
  return !!document.body && has(document.body);
}

const refParts = (ref) => { const m = /^(?:f(\d+)-)?(\d+)$/.exec(String(ref ?? '')); return m ? { frame: Number(m[1] || 0), n: Number(m[2]) } : null; };
const armDialogs = (tab) => within(chrome.scripting.executeScript({ target: { tabId: tab }, world: 'MAIN', func: pageDialogs, args: [false], injectImmediately: true }).catch(() => {}), 1500);
async function settle(tab, before) {
  await within(inFrames(tab, pageSettle, [3000], [0]).catch(() => {}), 3500);   // 点完页面跳走了会失败，下面按加载状态等
  if ((await chrome.tabs.get(tab)).status === 'loading') { await pageReady(tab, 8000, before); await within(inFrames(tab, pageSettle, [2000], [0]).catch(() => {}), 2500); }
  await armDialogs(tab);   // 页面换过就要重新装
}
const openTab = async (url, from, mine, show) => { const t = await chrome.tabs.create({ url, active: !!show, openerTabId: from }).catch(() => null); if (t) mine.set(t.id, { at: Date.now(), ref: 0, fresh: true, from, by: mine.get(from)?.by }); };
// 每个使用者（囤囤鼠 Bot / 经 MCP 来的外部 agent）只看得到、只会「全部关闭」自己开的标签页；没记使用者的旧记录谁都算
const tabsOf = (mine, by) => [...mine].filter(([, v]) => !v.by || !by || v.by === by).map(([id]) => id);
async function snap(tab, mine, full, by) {
  const st = mine.get(tab) || {};
  // ponytail-fix: a tab that never committed a page (a file url that turned into a download) would hang each read for 8s x 3
  if (!/^(https?|file):/.test((await chrome.tabs.get(tab)).url || '')) throw new Error('no page in this tab');
  let rs = [];
  for (let i = 0; i < 3 && !rs.some((r) => r.frameId === 0 && r.result); i++) { rs = await within(inFrames(tab, pageSnap, [!!full, st.ref || 0]).catch(() => []), 8000, []); if (!rs.length) await sleep(500); }
  const top = rs.find((r) => r.frameId === 0)?.result;
  if (!top) throw new Error('这个页面读不了（浏览器内部页面、应用商店页，或还没加载出来）');
  let tree = top.tree.replaceAll('§', '');
  for (const r of rs) {
    if (r.frameId === 0 || !r.result?.tree || r.result.w < 50 || r.result.h < 50) continue;   // 太小的 frame 多半是统计、广告
    tree += `\n\niframe ${r.result.url.slice(0, 120)}\n` + r.result.tree.replaceAll('§', `f${r.frameId}-`).split('\n').map((l) => '  ' + l).join('\n');
  }
  mine.set(tab, { ...st, at: Math.max(st.at || 0, Date.now()), ref: Math.max(0, ...rs.map((r) => r.result?.next || 0)) });
  // 这一步带出来的东西：从 Bot 的标签页里新开出来的标签页（已经归 Bot 管，可以接着操作、要记得关）、页面弹过的确认框
  const said = await within(chrome.scripting.executeScript({ target: { tabId: tab }, world: 'MAIN', func: pageDialogs, args: [true], injectImmediately: true }).then((r) => r[0]?.result || []).catch(() => []), 1500, []);
  const dialogs = said.filter((d) => d.type !== 'open');
  for (const d of said.filter((d) => d.type === 'open').slice(0, 3)) await openTab(d.url, tab, mine);
  const fresh = [];
  for (const [id, v] of mine) if (v.fresh) { const t = await chrome.tabs.get(id).catch(() => null); if (t) fresh.push({ tab: id, url: (t.pendingUrl || t.url || '').slice(0, 200), opened_by: v.from }); mine.set(id, { ...v, fresh: false }); }
  await saveBotTabs(mine);
  const out = { tab, open_tabs: tabsOf(mine, by), url: top.url, title: top.title, hidden: top.hidden, tree: tree.slice(0, 40000) };
  if (fresh.length) out.new_tabs = fresh;
  if (dialogs.length) out.dialogs = dialogs;
  return out;
}
// 做一步，不取页面；返回它作用在哪个标签页上
async function act(c, mine, cur, notes = []) {
  if (c.action === 'open') {
    if (!/^https?:\/\//.test(c.url || '')) throw new Error('网址不对');
    // 带着自己开过的标签页编号来 = 在那个标签页里换网址，不再新开（否则每次都多一个它不知道的标签页）
    let id = mine.has(Number(c.tab ?? cur)) ? Number(c.tab ?? cur) : 0, before; const went = Date.now();
    if (id) { before = (await chrome.tabs.get(id).catch(() => ({}))).url; await chrome.tabs.update(id, { url: c.url, active: !!c.show }).catch(() => { id = 0; }); }
    if (!id) { before = undefined; id = (await chrome.tabs.create({ url: c.url, active: !!c.show })).id; }
    mine.set(id, { at: Date.now(), ref: mine.get(id)?.ref || 0, by: mine.get(id)?.by ?? c.by, taken: mine.get(id)?.taken }); await saveBotTabs(mine);
    for (let i = 0; i < 12; i++) { const t = await chrome.tabs.get(id); if (t.status === 'loading' || (t.url && t.url !== before)) break; await sleep(250); }   // 等它真的开始跳
    await pageReady(id, 25000, before, went); await within(inFrames(id, pageSettle, [2500], [0]).catch(() => {}), 3000);
    await armDialogs(id);
    return id;
  }
  if (c.action === 'take') {
    const id = Number(c.tab), t = await chrome.tabs.get(id).catch(() => null);
    if (!t || !/^https?:/.test(t.url || '')) throw new Error('没有这个标签页，或者它不是网页：先用 tabs 看用户开着哪些');
    if (!mine.has(id)) { mine.set(id, { at: Date.now(), ref: 0, by: c.by, taken: true }); await saveBotTabs(mine); chrome.action.setBadgeText({ tabId: id, text: 'AI' }).catch(() => {}); await armDialogs(id); }
    return id;
  }
  const tab = Number(c.tab ?? cur);
  if (!mine.has(tab)) throw new Error('这个标签页不是 Bot 打开的，或者已经关了（5 分钟没用到会自动关）；要看就重新 open，用户自己开的页面先 take');
  mine.set(tab, { ...mine.get(tab), at: Date.now() }); await saveBotTabs(mine);
  const ops = ['click', 'type', 'key', 'upload'].includes(c.action);
  // 操作类指令把标签页切到它那个窗口的前面：后台标签页不渲染，点了页面不动、弹窗关不掉；只切标签页，不抢焦点、不占键鼠
  if (c.show || ops) await chrome.tabs.update(tab, { active: true }).catch(() => {});
  // 窗口最小化着：还原出来但不抢焦点。最小化时页面可视区域是 0×0——读不出当前一屏、弹层排在整页最后被截掉（带 show 时），
  // 点 / 填 / 按键也落不到元素上、页面毫无反应（实测小红书发布页：同一个下拉，最小化时点不开，还原后就能点开），所以操作类指令一律先还原
  if (c.show || ops) {
    const w = await chrome.tabs.get(tab).then((t) => chrome.windows.get(t.windowId)).catch(() => null);
    if (w?.state === 'minimized') { await chrome.windows.update(w.id, { state: 'normal', focused: false }).catch(() => {}); await sleep(400); notes.push('浏览器窗口原来最小化着，已还原（不抢焦点）：最小化时页面点不动'); }
  }
  if (c.action === 'read') return tab;
  if (c.action === 'handoff') {
    // 交给用户：登录、验证码、要本人确认的页面。把标签页和窗口切到前面，半小时内不自动关
    const t = await chrome.tabs.update(tab, { active: true }).catch(() => null);
    // 用户正在别的程序里（比如囤囤鼠窗口）时，系统不一定让 Chrome 抢到前台（实测：Bot 说「已到你面前」，用户没看到）：最小化的先还原，任务栏闪烁提醒
    if (t?.windowId != null) { const w = await chrome.windows.get(t.windowId).catch(() => null); await chrome.windows.update(t.windowId, { focused: true, drawAttention: true, ...(w?.state === 'minimized' ? { state: 'normal' } : {}) }).catch(() => {}); }
    mine.set(tab, { ...mine.get(tab), at: Date.now() + 25 * 60 * 1000 }); await saveBotTabs(mine);
    notes.push(`已把这个标签页切成 Chrome 的当前标签页，并让 Chrome 窗口到前面（系统不一定放行，可能只是任务栏闪烁）。现在告诉用户：去 Chrome 里看标题是「${String(t?.title || '').slice(0, 40)}」的那个标签页，要他做什么（例如登录），完成后回一声；等他回了再 read 接着做。这个标签页半小时内不会自动关`);
    return tab;
  }
  if (c.action === 'wait') {
    const ms = Math.min(Math.max(Number(c.timeout) || 10, 1), 30) * 1000, text = String(c.text ?? ''), url = String(c.url ?? '');
    if (!text && !url) { await settle(tab); return tab; }
    // 先在扩展这边限时：页面没响应时一次查询不会卡住整个等待
    for (const end = Date.now() + ms; ; await sleep(300)) {
      const ok = await within(inFrames(tab, pageHas, [text, url], [0]).then((r) => r[0]?.result).catch(() => false), 2000, false);   // 跳转途中读不到，接着等
      if (ok) return tab;
      if (Date.now() > end) throw new Error(`等了 ${ms / 1000} 秒，${[text && `页面上还没出现「${text.slice(0, 40)}」`, url && `网址里还没有「${url.slice(0, 60)}」`].filter(Boolean).join('，')}`);
    }
  }
  const before = (await chrome.tabs.get(tab)).url;
  if (!['click', 'type', 'upload', 'scroll', 'key'].includes(c.action)) throw new Error('不支持的操作：' + c.action);
  const p = refParts(c.ref) || (c.action === 'scroll' || c.action === 'key' ? { frame: 0, n: 0 } : null);
  // 点 / 按键之后页面一点没变：多半是页面还没加载完、点到的不是真正的按钮，或浮层没接这个键——说出来，别让调用方以为做成了
  const sig = () => within(inFrames(tab, pageSig, [], [0]).then((r) => r[0]?.result || '').catch(() => ''), 1500, '');
  const sig0 = c.action === 'click' || c.action === 'key' ? await sig() : '';
  if (!p) throw new Error('要给 ref（页面里 [ref=…] 的编号）');
  if (c.action === 'upload') {
    // 文件按 8MB 一块从囤囤鼠取来、逐块放进页面（凭这条指令的编号取，只有它能取）
    const CH = 8 * 1024 * 1024;
    for (const [i, f] of (c.files || []).entries()) {
      for (let off = 0; off < (f.size || 0); off += CH) {
        c.at = `传第 ${i + 1} 个文件（${Math.round(off / 1048576)}/${Math.round(f.size / 1048576)}MB）`;
        const r = await fetch(`${BASE}/browser/part?id=${c.id}&i=${i}&off=${off}&len=${CH}`).catch(() => null);
        if (!r?.ok) throw new Error('取不到要上传的文件：囤囤鼠没有回应，或这条指令已经过时');
        const u = new Uint8Array(await r.arrayBuffer());
        let bin = '';
        for (let k = 0; k < u.length; k += 0x8000) bin += String.fromCharCode.apply(null, u.subarray(k, k + 0x8000));
        const ok = await inFrames(tab, pagePut, [c.id, i, btoa(bin)], [p.frame]).then((x) => x[0]?.result).catch(() => false);
        if (!ok) throw new Error('文件传不进这个页面（页面刷新了或 iframe 不在了）：先 read 取最新的页面再试');
      }
    }
  }
  const res = await within(inFrames(tab, pageAct, [c.action, p.n, String(c.text ?? ''), !!c.enter, c.files ? c.files.map((f, i) => ({ name: f.name, type: f.type, key: c.id, i })) : null, !!c.append], [p.frame]).then((r) => r[0]?.result || {})
    .catch(() => ({ error: '那个 iframe 已经不在了：先 read 取最新的页面' })), 8000, { error: '页面 8 秒没有响应（可能弹了系统对话框，或后台标签页被浏览器放慢了）：带 show=true 再试，还不行就 handoff 交给用户' });
  if (res.error) throw new Error(res.error);
  if (res.note) notes.push(res.note);
  if (res.open) { await openTab(res.open, tab, mine, c.show); await sleep(800); return tab; }
  await settle(tab, before);
  if (sig0 && (await sig()) === sig0) { await sleep(600); if ((await sig()) === sig0 && !(await real(tab, p, c.action === 'key' ? res : { click: true }, notes, sig0, sig, c.id))) notes.push(c.action === 'key' ? '按了键，但页面看起来没有变化（这个页面可能不认模拟按键）：read 确认' : '点了，但页面看起来没有变化（可能还没加载完，或点到的不是真正的按钮）：read 确认，必要时再点一次'); }
  return tab;
}
// 模拟的点击 / 按键页面没反应时的后备：请囤囤鼠主程序发一次系统级的鼠标 / 键盘输入（真实光标、真实按键，页面分不出和真人操作的区别）。
// 实测（小红书发布页）：组件库的下拉「公开可见」「添加地点」只认真实输入。
// 不借浏览器的调试接口（能力长在囤囤鼠自己身上，不要「正在调试此浏览器」的提示条、不多要权限）。
// 代价：这一下要占用用户的鼠标 / 键盘、浏览器窗口要在最前面——所以只在模拟的没反应时才用，主程序同时弹系统通知告诉用户。
// 落点怎么保证：先只移动不点，页面收到真实的移动事件后按它报的位置修正，再点；页面没收到（窗口被挡住）就不点，绝不盲点。
// ponytail: 只管顶层页面里的元素（iframe 里的坐标要加偏移）；只有 Windows 版主程序实现了系统输入；悬停 / 拖拽以后也从这里接
async function real(tab, p, res, notes, sig0, sig, id) {
  if (p.frame !== 0 || !id || (!res.click && !res.key)) return false;
  const post = (b) => fetch(`${BASE}/browser/input?id=${id}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(b) }).then((r) => r.json()).catch(() => ({ error: '囤囤鼠主程序没有回应' }));
  const must = (r) => { if (r?.error) throw new Error(r.error); };
  try {
    await chrome.tabs.update(tab, { active: true });
    await sleep(200);
    // 窗口提到最前面由主程序来做：扩展自己 chrome.windows.update({ focused }) 抢不到前台（Windows 不让后台程序抢）
    must(await post({ front: (await chrome.tabs.get(tab)).title || '' }));
    await sleep(300);
    const z = await chrome.tabs.getZoom(tab).catch(() => 1);
    const aim = (step) => inFrames(tab, pageAim, [p.n, z, step], [0]).then((r) => r[0]?.result).catch(() => null);
    if (res.key) {
      if (!(await aim('arm'))) throw new Error('页面没准备好');
      must(await post({ vk: res.vk }));
      await sleep(400);
      if (!(await aim('key'))?.seen) throw new Error('按键没有落到这个页面上（浏览器窗口没能切到最前面）');
    } else {
      const at = await aim('arm');
      if (!at) throw new Error('元素已经不在页面上');
      must(await post({ x: at.x, y: at.y }));
      await sleep(300);
      const fix = await aim('move');
      if (!fix?.seen) { await post({ back: true }); throw new Error('鼠标没有落到这个页面上（浏览器窗口被别的窗口挡住了，或不在主显示器上）：没有点'); }
      must(await post({ x: fix.x, y: fix.y, click: true }));
    }
    await sleep(600);
  } catch (e) { notes.push('模拟操作页面没反应，改用系统鼠标 / 键盘也没成：' + String(e?.message || e).slice(0, 100)); return true; }
  notes.push((await sig()) === sig0 ? '模拟操作和系统鼠标 / 键盘都试过了，页面看起来仍没有变化：read 确认' : '模拟操作页面没反应，已改用系统鼠标 / 键盘完成（占用了一下用户的鼠标 / 键盘）');
  return true;
}
// 系统输入的落点：arm = 估算元素中心在屏幕上的位置（物理像素）并开始听真实的鼠标移动 / 按键；move = 按页面实际收到的移动位置修正；key = 按键到没到
function pageAim(n, z, step) {
  const e = n ? window.__nuttleRefs?.els.get(n)?.deref() : document.body;
  if (!e?.isConnected) return null;
  const r = e.getBoundingClientRect(), cx = r.left + r.width / 2, cy = r.top + r.height / 2, k = devicePixelRatio;   // 页面像素 → 物理像素
  if (step === 'arm') {
    const a = window.__nuttleAim = { seen: false, key: false };
    const mv = (ev) => { if (ev.isTrusted) { a.seen = true; a.mx = ev.clientX; a.my = ev.clientY; } }, kd = (ev) => { if (ev.isTrusted) a.key = true; };
    addEventListener('mousemove', mv, true); addEventListener('keydown', kd, true);
    setTimeout(() => { removeEventListener('mousemove', mv, true); removeEventListener('keydown', kd, true); }, 5000);
    // 估算：窗口左上角 + 边框 / 工具栏 + 元素在页面里的位置。估不准没关系，下一步按真实移动事件修正
    const side = Math.max(0, (outerWidth - innerWidth * z) / 2), s = k / z;   // s = 系统缩放
    a.ex = Math.round((screenX + side) * s + cx * k); a.ey = Math.round((screenY + outerHeight - innerHeight * z - side) * s + cy * k);
    return { x: a.ex, y: a.ey };
  }
  const a = window.__nuttleAim;
  if (step === 'key') return { seen: !!a?.key };
  if (!a?.seen) return { seen: false };
  return { seen: true, x: Math.round(a.ex + (cx - a.mx) * k), y: Math.round(a.ey + (cy - a.my) * k) };
}
// read 带 ref：把那个元素的 HTML 也给出来（读成一行的控件点了没反应、看不懂是什么时用）
function pageHtml(n) {
  const e = window.__nuttleRefs?.els.get(n)?.deref(); if (!e?.isConnected) return '';
  const up = []; for (let a = e.parentElement, i = 0; a && i < 4; a = a.parentElement, i++) up.unshift(`${a.tagName.toLowerCase()}${typeof a.className === 'string' && a.className.trim() ? '.' + a.className.trim().split(/\s+/).join('.') : ''}`);
  return `${up.join(' > ')}
${e.outerHTML.replace(/\s+/g, ' ').slice(0, 3000)}`;
}
// 下载：这条指令执行期间开始的下载算它引起的，结果里用 downloads 告诉模型文件存到了哪；没下完的记着，后面的指令接着报
// ponytail: 按时间归因，用户同一时刻自己点的下载也会被列进来；记录只在内存里，扩展被回收后不再跟进没下完的
const dlWatch = new Set();
// ponytail: 整个文件先读进内存再交出去，上限 300MB；更大的留给用户自己在另存为对话框里点
async function saveViaApp(url, cmdId) {
  const r = await fetch(url, { credentials: 'include' });
  if (!r.ok) throw new Error('取文件失败 ' + r.status);
  if (Number(r.headers.get('content-length')) > 300 * 1024 * 1024) throw new Error('文件超过 300MB');
  const cd = r.headers.get('content-disposition') || '', m = /filename\*=(?:UTF-8'')?([^;]+)/i.exec(cd) || /filename="?([^";]+)"?/i.exec(cd);
  let name = m ? m[1] : new URL(r.url).pathname.split('/').pop(); try { name = decodeURIComponent(name); } catch {}
  const s = await fetch(`${BASE}/browser/file?id=${cmdId}&name=${encodeURIComponent(name || 'download')}`, { method: 'POST', body: await r.blob() });
  if (!s.ok) throw new Error('囤囤鼠没存下来 ' + s.status);
  return s.json();
}
async function botDownloads(t0, cmdId) {
  if (!chrome.downloads) return [];
  let out = [], fresh = false; const saved = [], stuck = new Map();
  for (let i = 0; i < 8; i++) {
    for (const d of await chrome.downloads.search({ startedAfter: new Date(t0 - 300).toISOString() }).catch(() => [])) if (!dlWatch.has(d.id)) { dlWatch.add(d.id); fresh = true; }
    out = (await Promise.all([...dlWatch].map((id) => chrome.downloads.search({ id }).then((r) => r[0]).catch(() => null)))).filter(Boolean);
    // 用户开着「下载前询问保存位置」时，下载会停在另存为对话框上等人点（实测；扩展自己发起的下载带 saveAs:false 也一样被问）：
    // 取消它，由扩展带着登录状态把文件取下来，交给囤囤鼠存进它的下载目录
    if (i === 2) for (const d of out) if (d.state === 'in_progress' && !d.filename && /^https?:/.test(d.finalUrl || d.url)) {
      const got = await saveViaApp(d.finalUrl || d.url, cmdId).catch((e) => ({ why: String((e && e.message) || e).slice(0, 120) }));
      if (!got.file) { stuck.set(d.id, got.why || ''); continue; }
      await chrome.downloads.cancel(d.id).catch(() => {}); await chrome.downloads.erase({ id: d.id }).catch(() => {}); dlWatch.delete(d.id);
      saved.push({ file: got.file, url: String(d.finalUrl || d.url).slice(0, 200), bytes: got.bytes, state: 'complete' });
    }
    out = out.filter((d) => dlWatch.has(d.id));
    if (!fresh || (i > 2 && !out.some((d) => d.state === 'in_progress'))) break;   // 这一步没引起新下载就不等；小文件等一下就完了，最多等 4 秒多
    await sleep(600);
  }
  for (const d of out) if (d.state !== 'in_progress') dlWatch.delete(d.id);
  return saved.concat(out.map((d) => ({ file: d.filename, url: String(d.finalUrl || d.url).slice(0, 200), bytes: d.fileSize > 0 ? d.fileSize : d.bytesReceived,
    state: d.state === 'complete' ? 'complete' : d.state === 'interrupted' ? 'failed: ' + d.error : d.filename ? 'downloading（还没下完，稍后 read 再看）' : `waiting（在等用户选保存位置${stuck.get(d.id) ? '，自动保存没成：' + stuck.get(d.id) : ''}：handoff 让用户点一下）` })));
}
// Bot 引起的下载在 Chrome 决定「存到哪」之前就接过来（这时另存为对话框还没弹）：取消 Chrome 自己的下载，由扩展取文件、交给囤囤鼠存进它的下载目录。
// 用户开没开「下载前询问保存位置」都走这一条，文件位置固定、不弹框。实测：等对话框弹出来之后再取消，对话框不会自己关
// ponytail: Bot 的指令执行期间（含结束后 3 秒）开始的下载都算它的，用户恰好同时自己点的下载也会被接走；blob: 这类取不回来的网址不接，照 Chrome 原样下
let botBusy = 0, botUntil = 0; const grabbed = [];
chrome.downloads?.onDeterminingFilename.addListener((d, suggest) => {
  const url = d.finalUrl || d.url;
  if ((botBusy > 0 || Date.now() < botUntil) && /^https?:/.test(url)) { grabbed.push(url); chrome.downloads.cancel(d.id).then(() => chrome.downloads.erase({ id: d.id })).catch(() => {}); }
  suggest();
});
async function takeGrabbed(cmdId) {
  const out = [];
  for (const url of grabbed.splice(0)) {
    const got = await saveViaApp(url, cmdId).catch((e) => ({ why: String((e && e.message) || e).slice(0, 120) }));
    if (got.file) { out.push({ file: got.file, url: url.slice(0, 200), bytes: got.bytes, state: 'complete' }); continue; }
    await chrome.downloads.download({ url }).catch(() => {});   // 接不下来（太大、取文件失败）：还给 Chrome 自己下
    out.push({ file: '', url: url.slice(0, 200), state: `handed back to Chrome（${got.why || ''}）：稍后 read 再看，停在另存为上就 handoff` });
  }
  return out;
}
async function doCmd(c) {
  const t0 = Date.now(); let out, err;
  botBusy++;
  c.at = '页面操作';
  try { out = await doCmd1(c); } catch (e) { err = e; }
  if (c.dead) return {};   // 已经按超时交回了（runCmd），botBusy 也在那边减过
  c.at = '接收这一步引起的下载';
  if (!grabbed.length && c.action !== 'close' && c.action !== 'read') await sleep(400);   // 点完到下载真的开始有一点延迟
  const downloads = (await takeGrabbed(c.id)).concat(await botDownloads(t0, c.id).catch(() => []));
  if (c.dead) return {};
  botBusy--; botUntil = Date.now() + 3000;
  if (!downloads.length) { if (err) throw err; return out; }
  // 直接打开一个文件网址：页面读不了，但下载已经开始——这不算失败
  return { ...(out || { open_tabs: tabsOf(await botTabs(), c.by), notes: ['这一步没有页面可读，但引起了下载'] }), downloads };
}
async function doCmd1(c) {
  const mine = await botTabs();
  for (const [k, v] of mine) if (typeof v === 'number') mine.set(k, { at: v, ref: 0 });   // 0.5.25 及之前只存了时间
  if (c.action === 'tabs') {
    const all = await chrome.tabs.query({});
    return { user_tabs: all.filter((t) => !mine.has(t.id) && /^https?:/.test(t.url || '')).slice(0, 60).map((t) => ({ tab: t.id, title: (t.title || '').slice(0, 80), url: t.url.slice(0, 200), active: t.active })), open_tabs: tabsOf(mine, c.by) };
  }
  if (c.action === 'close') {
    const ids = c.tab == null ? tabsOf(mine, c.by) : [Number(c.tab)];   // 不给编号 = 自己开的全部关掉
    if (c.tab != null && !mine.has(ids[0])) throw new Error('这个标签页不是 Bot 打开的，或者已经关了');
    for (const id of ids) await dropTab(mine, id);
    await saveBotTabs(mine);
    return { closed: ids.length, open_tabs: tabsOf(mine, c.by) };
  }
  const notes = [], withNotes = (o) => (notes.length ? { ...o, notes } : o);
  if (c.action === 'read' && c.ref) {
    const tab = await act(c, mine, null, notes), p = refParts(c.ref);
    const html = p ? await inFrames(tab, pageHtml, [p.n], [p.frame]).then((r) => r[0]?.result || '').catch(() => '') : '';
    return withNotes({ ...(await snap(tab, mine, c.full, c.by)), html: html || '编号已经失效：先 read 取最新的页面' });
  }
  if (c.action !== 'steps') return withNotes(await snap(await act(c, mine, null, notes), mine, c.full, c.by));
  // 一次做几步：中间不取页面，只在最后取一次；哪一步没做成就停在哪一步，并附上当时的页面
  const steps = Array.isArray(c.steps) ? c.steps.slice(0, 8) : [];
  if (!steps.length) throw new Error('steps 要给一组操作');
  let tab = c.tab != null ? Number(c.tab) : null, closed = false;
  for (let i = 0; i < steps.length; i++) {
    const s = steps[i] || {};
    try {
      if (s.action === 'close') { const id = Number(s.tab ?? tab); await dropTab(mine, id); await saveBotTabs(mine); closed = true; tab = null; continue; }
      tab = await act({ ...s, show: s.show ?? c.show, by: c.by, id: c.id }, mine, tab, notes);
    } catch (e) {
      const page = tab != null ? await snap(tab, mine, false, c.by).catch(() => ({})) : {};
      return withNotes({ ...page, open_tabs: tabsOf(mine, c.by), failed_step: i + 1, done_steps: i, error_at_step: `第 ${i + 1} 步（${s.action}）没做成：${String((e && e.message) || e).slice(0, 300)}` });
    }
  }
  if (tab == null) return { closed: closed ? 1 : 0, open_tabs: tabsOf(mine, c.by), done_steps: steps.length };
  return withNotes({ ...(await snap(tab, mine, c.full, c.by)), done_steps: steps.length });
}
// ── 小红书专辑下载（应用的 capture/xhs_album.rs 一步步来要，by = 'album'）──
// 在用户自己登录的 Chrome 里用一个后台标签页读：先读专辑里有哪些笔记，再一篇篇读。只读，不点不填；
// 要登录、要验证时把停在哪个网址原样交回，由应用停下。快慢也由应用管（每篇隔 8～15 秒）
const XHS = 'https://www.xiaohongshu.com';
async function xhsTab(url, old) {
  const mine = await botTabs();
  let id = mine.has(old) ? old : 0;
  if (id) await chrome.tabs.update(id, { url }).catch(() => { id = 0; });
  if (!id) id = (await chrome.tabs.create({ url, active: false })).id;
  mine.set(id, { at: Date.now(), ref: 0, by: 'album' }); await saveBotTabs(mine);
  return id;
}
const xhsRun = (tab, world, func, args, ms) => within(chrome.scripting.executeScript({ target: { tabId: tab }, world, func, args, injectImmediately: true }).then((r) => r[0]?.result).catch(() => null), ms, null);
// 专辑页自己的数据（页面起来后是 Vue 的响应式对象，要拆一层）
function pageBoard(id) {
  const un = (x) => x?._rawValue ?? x?._value ?? x?.value ?? x, s = window.__INITIAL_STATE__?.board;
  const d = un(s?.boardDetails) || {}, got = un(s?.boardFeedsMap)?.[id], f = got || {}, code = Number(un(s?.errorInfo)?.code) || 0;
  const notes = [...new Map((un(f.notes) || []).filter((n) => n?.noteId).map((n) => [n.noteId, { id: n.noteId, token: n.xsecToken || '', title: n.displayTitle || '', type: n.type || '', cover: n.cover?.urlDefault || '' }])).values()];
  return { page: location.href, name: d.name || '', owner: d.user?.nickname || '', total: d.total ?? null, more: !!un(f.hasMore), code, loaded: !!got, notes };
}
// 让页面去要下一页：调的是它自己翻到底时用的那个函数。不靠滚动——后台标签页不排版，滚了时灵时不灵（2026-12-22 用它的真脚本实测）。
// false = 页面脚本还没起来；小红书不给时带回它给的状态和错误码（300013 太频繁、461 要验证…）。
// 要验证时那个函数一直不回来（等人在弹出的框里点），所以另外盯着这个请求的状态码
function pageMore(id) {
  const s = document.querySelector('#app')?.__vue_app__?.config.globalProperties.$pinia?._s.get('board');
  if (!s?.getBoardFeeds) return false;
  return new Promise((ok) => {
    const o = new PerformanceObserver((l) => { for (const e of l.getEntries()) if (e.name.includes('/board/note?') && e.responseStatus >= 400) done({ status: e.responseStatus }); });
    const done = (r) => { o.disconnect(); ok(r); };
    o.observe({ type: 'resource' });
    s.getBoardFeeds(id).then(() => done({}), (e) => done({ status: Number(e?.status) || 0, code: Number(e?.code) || 0 }));
  });
}
// 笔记页的数据写在网页源码里：同一个网站内直接取，不用把页面整个打开（打开一篇要 30 个左右的请求）
async function pageFetchNote(url) {
  const r = await fetch(url), t = await r.text(), at = t.indexOf('window.__INITIAL_STATE__=');
  return { status: r.status, page: r.url, state: at < 0 ? '' : t.slice(at, t.indexOf('</script>', at)) };
}
function pageReadNote() {
  const s = [...document.scripts].find((x) => x.textContent.startsWith('window.__INITIAL_STATE__='));
  return { status: 200, page: location.href, state: s ? s.textContent : '' };
}
async function xhsCmd(c) {
  if (c.action === 'close') return doCmd1(c);
  const on = (page, id) => page.split('?')[0].includes(id);   // 还在原来那一页：被带去登录、验证、报错页时，原网址只在 ? 后面
  if (c.action === 'album') {
    const id = /\/board\/([0-9a-f]{24})$/.exec(c.url || '')?.[1];
    if (!id) throw new Error('专辑网址不对');
    const t0 = Date.now(), tab = await xhsTab(`${XHS}/board/${id}`);
    const read = () => xhsRun(tab, 'MAIN', pageBoard, [id], 15000);
    let b = null;
    while (Date.now() - t0 < 60000) {   // 电脑忙的时候，后台标签页要半分多钟才起来
      await sleep(1500);
      b = await read() || b;
      if (b && (b.loaded || b.code || !on(b.page, id))) break;   // 读到了（可能一篇都没有）/ 报错了 / 被带去别的页
    }
    if (!b) b = { page: (await chrome.tabs.get(tab)).url || '', notes: [] };
    // 一次 30 篇，每次隔 2～4 秒。连着 2 次没多出来、或 1 分钟页面还没起来就到此为止，more 留着告诉应用没读全
    for (let miss = 0, end = Date.now() + 60000; b.more && miss < 2 && Date.now() < end && Date.now() - t0 < 240000;) {
      const r = await xhsRun(tab, 'MAIN', pageMore, [id], 30000);
      if (r?.code || r?.status >= 400) { b = { ...b, ...r }; break; }
      await sleep(2000 + Math.random() * 2000);
      const next = await read();
      if (next && !on(next.page, id)) { b.page = next.page; break; }
      if (next && next.notes.length > b.notes.length) { b = next; miss = 0; end = Date.now() + 60000; } else if (r !== false) miss++;
    }
    return { tab, ...b };
  }
  const url = `${XHS}/explore/${c.ref}?xsec_token=${encodeURIComponent(c.text || '')}&xsec_source=pc_board`;
  const mine = await botTabs();
  let tab = mine.has(c.tab) ? c.tab : 0, r = null;
  if (tab) {
    mine.set(tab, { ...mine.get(tab), at: Date.now() }); await saveBotTabs(mine);
    r = await xhsRun(tab, 'ISOLATED', pageFetchNote, [url], 25000);
  }
  // 标签页没了，或直接取的没带数据、又没跳去别的页：在标签页里把这一篇打开来读
  if (!r || (!r.state && r.status === 200 && on(r.page, c.ref))) {
    tab = await xhsTab(url, tab);
    for (const end = Date.now() + 40000; Date.now() < end;) {
      await sleep(1000);
      const v = await xhsRun(tab, 'ISOLATED', pageReadNote, [], 10000);
      if (!v || v.page === 'about:blank') continue;
      r = v;
      if (v.state.includes(c.ref) || !on(v.page, c.ref)) break;
    }
  }
  return { tab, ...(r || { status: 200, page: '', state: '' }) };
}
// 点了一个会开新标签页的链接：新标签页也归 Bot（能接着操作、会被一起关掉），下一次结果里用 new_tabs 告诉模型
chrome.tabs.onCreated.addListener(async (t) => {
  if (t.openerTabId == null) return;
  const mine = await botTabs();
  if (!mine.has(t.openerTabId)) return;
  if (!mine.has(t.id)) mine.set(t.id, { at: Date.now(), ref: 0, fresh: true, from: t.openerTabId, by: mine.get(t.openerTabId)?.by }); await saveBotTabs(mine);
});
// 正在做的指令编号记在 storage.session（SW 被回收也在）：SW 中途被回收时指令和结果一起没了，应用那边要干等 90 秒；
// 重启后把留下的编号当失败马上交回（2026-12-13 两个项目里 24 次「迟迟没有交回结果」，连 tabs / close 都有）
const INFLIGHT = 'inflight';
// 读改写排成一串：几条指令同时开始 / 结束时各读一份再写回，后写的会把先写的盖掉（botTabs 吃过这个亏）
let inflightP = Promise.resolve();
const inflight = (fn) => (inflightP = inflightP.then(() => chrome.storage.session.get(INFLIGHT)).then((r) => chrome.storage.session.set({ [INFLIGHT]: fn(r[INFLIGHT] || []) })).catch(() => {}));
// 结果交不回去应用就干等，所以失败了重试两次
async function postResult(body) {
  for (const ms of [0, 1000, 3000]) {
    if (ms) await sleep(ms);
    try { if ((await fetch(`${BASE}/browser/result`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })).ok) return; } catch {}
  }
}
async function reportLost() {
  const r = await chrome.storage.session.get(INFLIGHT).catch(() => ({}));
  const ids = r[INFLIGHT] || [];
  if (!ids.length) return;
  await inflight(() => []);
  for (const id of ids) postResult({ id, ok: false, error: '做到一半浏览器扩展被 Chrome 回收重启了，这一步可能没做完：先 tabs / read 看现状再决定要不要重做' });
}

async function runCmd(c) {
  let out;
  await inflight((a) => a.concat(c.id));
  // 整条指令的总时限：里面有几处等浏览器的调用没有自己的时限，卡住时原来永远不交结果（实测 Dodo 验证页点开弹层后，
  // 调用方只等到一句 timed out），还让 botBusy 一直不归零、用户自己的下载被当成 Bot 的接走。比调用方的 60 秒短，报得出原因
  const limit = ['steps', 'upload', 'album'].includes(c.action) ? 280 : 50, album = c.by === 'album';
  try {
    const r = await within(album ? xhsCmd(c) : doCmd(c), limit * 1000, null);
    if (!r && album) throw new Error(`${limit} 秒没读完`);
    if (!r) { c.dead = true; botBusy = Math.max(0, botBusy - 1); botUntil = Date.now() + 3000; throw new Error(`${limit} 秒没做完，卡在「${c.at}」：页面或浏览器没有响应。先 tabs / read 看标签页还在不在，不行就 handoff 交给用户`); }
    out = { ok: true, ...r };
  } catch (e) { out = { ok: false, error: String((e && e.message) || e).slice(0, 300) }; }
  await postResult({ id: c.id, ...out });
  inflight((a) => a.filter((x) => x !== c.id));
}

// 工具栏图标 / Alt+Shift+E：交给页面上的悬浮按钮（float.js）执行它当前显示的功能；
// 悬浮按钮被隐藏过的话，这一下先把它恢复出来。没开采集的网站上没有悬浮按钮，什么也不做
function runFloat(tab) {
  if (tab?.id) chrome.tabs.sendMessage(tab.id, { action: 'NUTTLE_RUN' }).catch(() => {});
}
chrome.action.onClicked.addListener(runFloat);
chrome.commands.onCommand.addListener((cmd, tab) => { if (cmd === 'float-run') runFloat(tab); });
