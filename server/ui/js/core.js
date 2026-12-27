const $ = id => document.getElementById(id);
// v19：窗口不滚，页面在内容区 #mainSc 里滚——读写「整页滚到哪」都走这两个
const pgY = () => $('mainSc').scrollTop, pgTo = (x, y) => $('mainSc').scrollTo(typeof x === 'object' ? x : { top: y });
// 自定义下拉（v19 §5.4）：全应用不用原生 select。<nt-select> 的写法、取值、事件和原生一样——里面照常放 <option>（可带 <optgroup>），
// 读写 .value / .selectedIndex / .options / .selectedOptions / .disabled，选了发 input、change；
// 样子是胶囊按钮 + 顶层弹出的菜单（popover：点外面或 Esc 关、开一个关其余；placeMenu 管靠下翻上、靠右对齐）
class NtSelect extends HTMLElement {
  static sheet = (() => { const c = new CSSStyleSheet(); c.replaceSync(`
    :host{position:relative;border:0!important;padding:0!important;background:none!important;box-shadow:none!important}
    .t{box-sizing:border-box;width:100%;align-self:stretch;min-height:var(--select-height,32px);padding:0 var(--select-pad,12px);border:1px solid var(--select-line,var(--line-2));border-radius:var(--nds-round,var(--r-pill));background:var(--select-bg,var(--surface));color:var(--ink);
      font:inherit;font-weight:500;display:inline-flex;align-items:center;justify-content:space-between;gap:var(--select-gap,7px);white-space:nowrap;cursor:pointer;
      transition:border-color var(--t-fast) var(--ease),box-shadow var(--t-fast) var(--ease)}
    .t span{min-width:0;overflow:hidden;text-overflow:ellipsis}
    .t:hover,:host([open]) .t{border-color:var(--brand);box-shadow:0 0 0 3px var(--brand-soft)}
    .t:focus-visible{outline:none;box-shadow:var(--focus)}
    .t:disabled{opacity:.45;cursor:not-allowed;box-shadow:none;border-color:var(--line-2)}
    svg{flex:none;width:13px;height:13px;opacity:.65;transition:transform var(--t-fast) var(--ease)}
    :host([open]) svg{transform:rotate(180deg);opacity:1;color:var(--brand)}
    :host([data-on]) .t{background:var(--brand-soft);border-color:var(--brand);color:var(--brand);font-weight:700}
    .m{position:fixed;inset:auto;margin:0;box-sizing:border-box;min-width:200px;max-width:min(420px,calc(100vw - 16px));max-height:360px;overflow-y:auto;padding:6px;
      border:0;border-radius:var(--r-md);background:var(--surface);color:var(--ink);box-shadow:var(--shadow-float);flex-direction:column;gap:2px;font:inherit;font-size:13px}
    .m:popover-open{display:flex}
    .g{padding:7px 10px 4px;font-size:11px;font-weight:700;color:var(--ink-3);letter-spacing:.02em}
    .o{flex:none;width:100%;box-sizing:border-box;border:0;background:transparent;color:inherit;text-align:left;padding:8px 10px;border-radius:var(--r-sm);font:inherit;font-weight:550;
      display:flex;align-items:center;justify-content:space-between;gap:10px;cursor:pointer}
    .o span{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
    .o:hover,.o:focus-visible,.o.act{outline:none;background:var(--brand-soft);color:var(--brand)}
    .o.act{font-weight:700}
    .o:disabled{opacity:.45;cursor:not-allowed}
    .o i{flex:none;font-style:normal;font-size:12px;font-weight:800;opacity:0}.o.act i{opacity:1}`); return c; })();
  constructor() {
    super();
    const r = this.attachShadow({ mode: 'open' });
    r.adoptedStyleSheets = [NtSelect.sheet];
    r.innerHTML = '<button type="button" class="t" aria-haspopup="listbox"><span></span><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg></button><div class="m" popover="auto" role="listbox"></div>';
    this._b = r.firstChild; this._m = r.lastChild; this._none = false; this._int = this.attachInternals();
    this._b.onclick = () => this._m.togglePopover();
    this._b.onkeydown = e => { if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); this._m.showPopover(); } };
    this._m.addEventListener('beforetoggle', e => { if (e.newState === 'open') this._menu(); });
    this._m.addEventListener('toggle', e => {
      this.toggleAttribute('open', e.newState === 'open');
      if (e.newState !== 'open') return;
      this._m.style.minWidth = Math.max(200, this.offsetWidth) + 'px';
      placeMenu(this._m, this._b);
      (this._m.querySelector('.act') || this._m.querySelector('.o'))?.focus({ preventScroll: true });
      this._m.querySelector('.act')?.scrollIntoView({ block: 'nearest' });
    });
    this._m.onclick = e => { const o = e.target.closest('.o'); if (o) this._pick(+o.dataset.i); };
    this._m.onkeydown = e => {
      if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
      e.preventDefault();
      const all = [...this._m.querySelectorAll('.o:not(:disabled)')], i = all.indexOf(this.shadowRoot.activeElement);
      all[(i + (e.key === 'ArrowDown' ? 1 : all.length - 1)) % all.length]?.focus();
    };
    new MutationObserver(() => { this._none = false; this._sync(); }).observe(this, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ['selected', 'label', 'hidden'] });
  }
  connectedCallback() { this._sync(); }
  static formAssociated = true;   // 带 name 的进表单数据（FormData）、required 进表单校验、reset 回到默认项
  static observedAttributes = ['disabled', 'required'];
  attributeChangedCallback() { this._b.disabled = this.disabled; this._sync(); }
  formResetCallback() { this.options.forEach(o => o.selected = o.defaultSelected); this._none = false; this._sync(); }
  formDisabledCallback(d) { this._b.disabled = d || this.disabled; }
  get form() { return this._int.form; }
  get name() { return this.getAttribute('name') || ''; }
  checkValidity() { return this._int.checkValidity(); }
  reportValidity() { return this._int.reportValidity(); }
  get options() { return [...this.querySelectorAll('option')]; }
  get selectedIndex() {
    if (this._none) return -1;
    const o = this.options, i = o.findLastIndex(x => x.selected);
    return i >= 0 ? i : o.findIndex(x => !x.disabled);
  }
  set selectedIndex(i) { this.options.forEach((o, k) => o.selected = k === i); this._none = i < 0; this._sync(); }
  get selectedOptions() { const o = this.options[this.selectedIndex]; return o ? [o] : []; }
  get value() { return this.options[this.selectedIndex]?.value ?? ''; }
  set value(v) { this.selectedIndex = this.options.findIndex(o => o.value === String(v)); }
  get disabled() { return this.hasAttribute('disabled'); }
  set disabled(v) { this.toggleAttribute('disabled', !!v); }
  get type() { return 'select-one'; }
  add(o) { this.append(o); }
  focus(o) { this._b.focus(o); }
  _sync() {
    const o = this.options[this.selectedIndex]; this._b.firstChild.textContent = o ? o.label || o.textContent : '';
    this._int.setFormValue(this.value);
    this.hasAttribute('required') && !this.value ? this._int.setValidity({ valueMissing: true }, document.documentElement.lang === 'en' ? 'Please pick one' : '需选择一项', this._b) : this._int.setValidity({});
  }
  _menu() {
    const cur = this.selectedIndex, opts = this.options;
    let grp = null, h = '';
    opts.forEach((o, i) => {
      if (o.hidden) return;
      const g = o.parentElement.tagName === 'OPTGROUP' ? o.parentElement : null;
      if (g !== grp) { grp = g; if (g) h += `<div class="g">${esc(g.label)}</div>`; }
      h += `<button type="button" class="o${i === cur ? ' act' : ''}" role="option" data-i="${i}"${o.disabled ? ' disabled' : ''}><span>${esc(o.label || o.textContent)}</span><i>✓</i></button>`;
    });
    this._m.innerHTML = h;
  }
  _pick(i) {
    this._m.hidePopover(); this._b.focus({ preventScroll: true });
    if (i === this.selectedIndex) return;
    this.selectedIndex = i;
    this.dispatchEvent(new Event('input', { bubbles: true }));
    this.dispatchEvent(new Event('change', { bubbles: true }));
  }
}
customElements.define('nt-select', NtSelect);
// 只在 Nuttle 桌面窗口里（有 Tauri IPC）才显示自绘的标题栏按钮
if (window.__TAURI_INTERNALS__) document.documentElement.classList.add('tauri');
if (/Mac/.test(navigator.platform)) {
  const root = document.documentElement, d = document.body.appendChild(document.createElement('div'));
  root.classList.add('mac');
  // 滚动条占多宽：macOS 平时浮在内容上、不占位置，接了鼠标或设成一直显示时占。样式里的 --sb 跟着变，不写时按 10px 算
  d.style.cssText = 'position:fixed;visibility:hidden;width:50px;height:50px;overflow-y:scroll';
  new ResizeObserver(() => root.style.setProperty('--sb', d.offsetWidth - d.clientWidth + 'px')).observe(d);
}
// macOS 的系统 WebKit 没有这个
window.requestIdleCallback ??= f => setTimeout(f, 200);
// 快捷键提示按系统写：Mac 是 ⌘K（按键处理两种都认）
const MODK = /Mac/.test(navigator.platform) ? '⌘K' : 'Ctrl K';
document.querySelectorAll('kbd.kp-k').forEach(k => k.textContent = MODK);
document.querySelectorAll('kbd.modk').forEach(k => k.textContent = MODK.replace(/\s?K$/, ''));
const win = cmd => window.__TAURI_INTERNALS__?.invoke('plugin:window|' + cmd, { label: 'main' })
  .catch(e => toast('窗口操作失败：' + e));
// 弹窗的遮罩盖住了顶部拖动区：弹窗标题栏也能拖动窗口，否则窗口有一截在屏幕外时关不掉弹窗、也挪不回来
if (window.__TAURI_INTERNALS__) document.querySelectorAll('dialog .dhd').forEach(h =>
  [h, ...h.children].filter(c => !c.matches('button,input,nt-select,a,.seg')).forEach(c => c.setAttribute('data-tauri-drag-region', '')));
// 按住哪里一拖都能移动窗口：顶部整条、左栏、按钮、空白处。拖开 8 像素才算，点一下照旧是点；最大化时只认顶部那一条，免得碰一下就还原。
// 按住拖动本来有别的用处的不抢（winKeep）。控件自己接管这次按住（inGrip、slideDrag）时把 winGrab 置空
let winGrab = null, winMoved = false;
function winKeep({ target: t, clientX: x, clientY: y }) {
  if (t.hasAttribute('data-tauri-drag-region') || t.closest('input,textarea,select,video,audio,[contenteditable],[draggable=true]')) return true;
  if (y > 56 && innerWidth >= screen.availWidth - 2 && innerHeight >= screen.availHeight - 2) return true;
  // 滚动条：占位置的在内容外面；macOS 平时浮在内容上，贴边 16 像素算它的
  const b = t.getBoundingClientRect(), f = /Mac/.test(navigator.platform) && /auto|scroll/.test(getComputedStyle(t).overflow) ? 16 : 0;
  if (t.clientWidth && (t.scrollHeight > t.clientHeight && x > b.left + t.clientLeft + t.clientWidth - f || t.scrollWidth > t.clientWidth && y > b.top + t.clientTop + t.clientHeight - f)) return true;
  if (t.closest('button,.side,.win-bar,[data-bar],.dhd,.fc-hd') || getComputedStyle(t).cursor === 'pointer') return false;   // 能点的东西上，字和图标只是标签
  if (t.tagName === 'IMG') return true;   // 图片能拖到别的程序里
  const r = document.caretRangeFromPoint(x, y), n = r?.startContainer;   // 正文的字留给选中，四周放宽一点：选字常从字的边上按下去
  if (n?.nodeType !== 3 || !n.data.trim() || getComputedStyle(n.parentElement).webkitUserSelect === 'none') return false;
  r.selectNodeContents(n);
  return [...r.getClientRects()].some(q => x > q.left - 12 && x < q.right + 12 && y > q.top - 8 && y < q.bottom + 8);
}
if (window.__TAURI_INTERNALS__) {
  const on = (k, f) => addEventListener(k, f, true);
  on('pointerdown', e => { winMoved = false; winGrab = e.button || e.pointerType !== 'mouse' || winKeep(e) ? null : e; });
  on('pointermove', e => {
    if (!winGrab) return;
    if (e.buttons !== 1) winGrab = null;
    else if (Math.hypot(e.clientX - winGrab.clientX, e.clientY - winGrab.clientY) >= 8) { winGrab = null; winMoved = true; win('start_dragging'); }
  });
  on('pointerup', () => { winGrab = null; });
  for (const k of ['selectstart', 'dragstart']) on(k, e => { if (winGrab) e.preventDefault(); });
  on('click', e => { if (winMoved && e.detail) { winMoved = false; e.preventDefault(); e.stopImmediatePropagation(); } });   // 键盘触发的点击 detail 是 0，不拦
}
// 扩展心跳：后台脚本活着时每 2 秒一次；闲置约 30 秒被 Chrome 挂起后只靠每分钟一次的闹钟（background.js）。
// 按 10 秒判断会在用户停下来不浏览时误报「已断开」，所以按闹钟周期 + 余量
const EXT_ALIVE = 75;
const PORT = location.port || 8787, URLMCP = `http://127.0.0.1:${PORT}/mcp`;
let state = null, view = 'ov', products = [], order = 'commission', plat = 'claude-code';
let PAGE = (() => { try { return +localStorage.getItem('pageSize') || 50; } catch { return 50; } })(), pageEp = 1, pagePr = 1;   // 长表格每页 50 条，筛选变化回第 1 页
// 实体/商品表走服务端分页，总数由接口给；接口表（ep）仍是客户端切片
let prTotal = 0;
let kind = 'product', columns = [], colLabels = null, colTypes = {}, prThread = false, prDownloadable = false;
const prSel = new Set(), prChosen = new Map();
let prAnchor = null, prReviewSeq = 0;
function prKey(r) {
  return r.__platform && r.__kind && r.__id != null && kind === 'record' ? JSON.stringify([r.__platform,r.__kind,String(r.__id)]) : r.__rid;
}
function prMediaIds() { return [...prSel].map(k => prChosen.get(k)?.__rid).filter(Boolean); }
let prMultiple=false;
function prMultiMode(on){
  prMultiple=on;
  if(!on){prResetSelection();render();}
  prSelLabel();
  if(on)$('prList').querySelector('.chk-btn:not(:disabled)')?.focus({preventScroll:true});
}
function prResetSelection() {
  prMultiple=false;
  prSel.clear(); prChosen.clear(); prAnchor = null; ++prReviewSeq;
  $('prReview').close(); put($('prPreview'),'');
}

// 表头筛选：[{field, op: like|eq|gte|lte, value, text}]；排序 {field, desc}；只看收藏
let prFilters = [], prSort = null, prFav = false, prPj = '';   // prPj：按项目筛（项目的成品引用过的内容）
function prPjSet(v) { if (v && [...$('src').options].some(o => o.value === '*')) $('src').value = '*'; prPj = v; prFocus = null; pagePr = 1;  loadPr(); }
let prSeq = 0;     // 数据页请求序号：只认最后发出的那次
let prBusy = null; // 正在路上的数据页请求（同样的请求不重复发）
let prSrcs = [];  // 数据页最近一次的来源列表（平台按钮用）
let prWant = '*';  // 首页点进来时要打开的来源；第一次打开先看「全部内容」（v19 设计稿），只有一种来源时服务端自己落到它
let prFocus = null, prFocusScroll = false;
let sideSources = [], sideAt = 0;
let prShown = '';  // 数据表当前显示的是哪一批（变了才淡入）  // 侧栏「我的数据」  // 首页点进来的那一条：高亮，首次渲染滚到它
let hits = {}, hitsKw = '', searchT;   // 内容搜索：接口 key -> {hits, snippet}
let market = null;   // 映射市场状态

const PROD_COLS = [
  { c: 'short_title', label: '商品', cls: 'ell' },
  { c: 'shop', label: '店铺', cls: 'muted ell' },
  { c: 'price', label: '到手价', r: 1, sort: 1 },
  { c: 'commission', label: '预计收益', r: 1, sort: 1, cls: 'strong' },
  { c: 'commission_rate', label: '佣金率', r: 1, sort: 1, fmt: v => v + '%' },
  { c: 'month_sales', label: '月销', r: 1, sort: 1, fmt: v => v.toLocaleString() },
  { c: 'cumulative_sales', label: '总销', r: 1, sort: 1, cls: 'muted',
    fmt: v => v.toLocaleString() },
  { c: 'shop_rating', label: '店评', r: 1, sort: 1, cls: 'muted' },
];

const PLATFORMS = {
  'claude-code': { name: 'Claude Code',
    code: `claude mcp add --transport http nuttle ${URLMCP}`,
    note: '或在终端执行下方命令',
    act: '添加到 Claude Code' },
  'cursor': { name: 'Cursor',
    code: `{
  "mcpServers": {
    "nuttle": {
      "url": "${URLMCP}"
    }
  }
}`,
    note: '或将下方内容写入 ~/.cursor/mcp.json（Windows：%USERPROFILE%\\.cursor\\mcp.json）',
    act: '添加到 Cursor' },
  'codex': { name: 'Codex',
    code: `# ~/.codex/config.toml\n[mcp_servers.nuttle]\nurl = "${URLMCP}"`,
    note: '写入 ~/.codex/config.toml，或项目内的 .codex/config.toml。进入会话后用 /mcp 确认已连接。' },
  // 不用 Claude Code 的人常用的桌面客户端：都在本机，填网址就能连 127.0.0.1
  'cherry': { name: 'Cherry Studio',
    code: `{
  "mcpServers": {
    "nuttle": {
      "type": "streamableHttp",
      "baseUrl": "${URLMCP}"
    }
  }
}`,
    note: (LANG === 'en' ? 'Settings → MCP Servers → Import from JSON; if it won’t connect, use Add Server, type streamableHttp, URL ' : '设置 → MCP 服务器 → 从 JSON 导入；连不上时改「添加服务器」，类型选 streamableHttp，地址 ') + URLMCP },
  'workbuddy': { name: 'WorkBuddy',
    code: URLMCP,
    note: '设置 → MCP → Add MCP Server，地址填写上方地址，无需认证信息' },
  'json': { name: '通用 JSON',
    code: `{\n  "mcpServers": {\n    "nuttle": {\n      "type": "http",\n      "url": "${URLMCP}"\n    }\n  }\n}`,
    note: 'Claude Desktop、Cursor、Windsurf 等使用此格式，写入各自的 MCP 配置文件' },
};

const fmtBytes = n => n >= 1073741824 ? (n/1073741824).toFixed(2)+' GB' : n >= 1048576 ? (n/1048576).toFixed(1)+' MB'
                    : n >= 1024 ? Math.round(n/1024)+' KB' : (n||0)+' B';
// 日期只有一套写法：日子 12-22，带钟点 12-22 16:02，一段 12-21 至 12-27；离今天超过 300 天才带年份。
// 横线后跟一个不占宽度的连接符，换行时不会从「12-」处断开
const fmtDay = t => { const d = new Date(t * 1000), s = `${String(d.getMonth() + 1).padStart(2, '0')}-\u2060${String(d.getDate()).padStart(2, '0')}`; return Math.abs(Date.now() / 1000 - t) > 300 * 86400 ? `${d.getFullYear()}-\u2060${s}` : s; };
const fmtYmd = s => /^\d{4}-\d\d-\d\d$/.test(s || '') ? fmtDay(new Date(s + 'T00:00:00') / 1000) : s || '';   // 存成「YYYY-MM-DD」的日子（截止日、每日记录）
const fmtAt = t => t ? `${fmtDay(t)}\u00a0${new Date(t * 1000).toTimeString().slice(0, 5)}` : '';   // 不换行空格：日期和钟点不拆成两行
const fmtSpan = (a, b) => fmtDay(a) + L([' 至 ', ' – ']) + fmtDay(b);
// 选中界面文字复制时去掉日期里的连接符，粘到别处才搜得到
document.addEventListener('copy', e => {
  const s = getSelection(), t = String(s);
  if (e.defaultPrevented || !t.includes('\u2060') || !s.rangeCount) return;
  const box = document.createElement('div'); box.append(s.getRangeAt(0).cloneContents());
  e.clipboardData.setData('text/plain', t.replaceAll('\u2060', '').replaceAll('\u00a0', ' ')); e.clipboardData.setData('text/html', box.innerHTML.replaceAll('\u2060', ''));
  e.preventDefault();
});
// 超过 30 天写日期（2015 年的收藏写成「4182 天前」没法读）
const fmtAgoCn = (ts, t) => fmtAgo(ts).replace(/(\d)$/, '$1 ') + t;   // 「3 天前来读过」；写成日期时和后面的字隔开
const fmtAgo = ts => { if (!ts) return '—';
  const s = Math.floor(Date.now()/1000) - ts;
  if (s >= 30 * 86400) return fmtDay(ts);
  if (s < 60) return L(['刚刚', 'just now']);
  if (LANG === 'en') return s < 3600 ? Math.floor(s/60)+'m ago'
       : s < 86400 ? Math.floor(s/3600)+'h ago' : Math.floor(s/86400)+'d ago';
  return s < 3600 ? Math.floor(s/60)+' 分钟前'
       : s < 86400 ? Math.floor(s/3600)+' 小时前' : Math.floor(s/86400)+' 天前'; };
// 平台图片经本机缓存取（链接几天后过期也还能显示），见 src-tauri/src/imgcache.rs
const cimg = u => /^https?:\/\//.test(u || '') ? '/api/img?u=' + encodeURIComponent(u) : (u || '');
// 按钮语义的可点行（div / span / a 上 role="button"）：Enter 与空格都触发一次（键盘一致性，后续）。
// 只认焦点在这一行本身：行里嵌着的按钮按 Enter / 空格不连带触发整行；按住不放的自动重复不再触发；空格不滚屏。真正的 <a href> / <button> 用原生行为，不走这里
function keyAct(e, el) {
  if (e.target !== el || (e.key !== 'Enter' && e.key !== ' ')) return;
  e.preventDefault();
  if (!e.repeat) el.click();
}
// 状态行里的报错标红；之后再写普通文字（textContent）会整个换掉，不用另外还原颜色
const errIn = (el, msg) => { el.innerHTML = `<span class="danger-t">${esc(msg)}</span>`; };
// 控制字符一起去掉：别的程序发来的标题里会带，画出来是乱码
const esc = s => (s ?? '').toString().replace(/[&<>"'\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/g,
  c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c] || ''));
// 内联事件里的字符串参数：属性值先被 HTML 解码再当 JS 执行，'${esc(x)}' 里的 &#39; 会还原成 ' 截断字符串。
// 用 JSON 字面量再整体 esc，解码后正好是合法的 JS 字符串
const jsq = v => esc(JSON.stringify(String(v ?? '')));
// 外链一律交给系统浏览器（桌面窗口里 target=_blank 会开内嵌小窗）
const openUrl = u => postT('/api/open-url', { url: u });
// 没接 openUrl 的外链（成品正文是后端生成的 HTML，里面是普通 <a href>）：成品正文里的能嵌就在成品页里打开，
// 其他一律交给系统浏览器。主窗口本身不会被跳走（lib.rs on_navigation 兜底）
document.addEventListener('click', e => {
  if (e.defaultPrevented || e.button !== 0) return;
  const a = e.target.closest('a[href]');
  if (!a) return;
  let u;
  try { u = new URL(a.href); } catch { return; }
  if (!/^https?:$/.test(u.protocol) || ['127.0.0.1', 'localhost'].includes(u.hostname)) return;
  e.preventDefault();
  if (a.closest('#pcPv')) pcWeb(u.href); else openUrl(u.href);
});
async function pcWeb(u) {
  const r = await req('/api/url-frame?u=' + encodeURIComponent(u)).catch(() => null);
  if (!r?.frame) { openUrl(u); toast(L(['该网站不能在应用中打开，已在浏览器打开', 'This site can’t open inside the app; opened in your browser'])); return; }
  const w = $('pcWeb');
  w.innerHTML = `<div class="pc-web-hd"><button type="button" class="nds-icon" title="${L(['返回成品', 'Back to piece'])}" aria-label="${L(['返回成品', 'Back to piece'])}" onclick="pcWebClose()">${ndsIcon('back')}</button><span class="pc-web-u" translate="no" title="${esc(u)}">${esc(u)}</span><button class="ghost-pill" onclick="openUrl(${jsq(u)})">${L(['在浏览器打开', 'Open in browser'])}</button></div><iframe src="${esc(u)}" title="${esc(u)}" referrerpolicy="no-referrer" sandbox="allow-scripts allow-same-origin allow-forms allow-popups"></iframe>`;
  w.hidden = false;
}
function pcWebClose() { const w = $('pcWeb'); if (w && !w.hidden) { w.hidden = true; w.innerHTML = ''; } }
addEventListener('keydown', e => { if (e.key === 'Escape' && $('pcWeb') && !$('pcWeb').hidden) pcWebClose(); });
const extLink = (u, text, cls = 'olink', title = '') => `<a href="${esc(u)}" class="${cls}" title="${esc(title || u)}" onclick="event.preventDefault();event.stopPropagation();openUrl(this.href)">${text}</a>`;
// 连不上 / 回的不是 JSON 也回 {error}：调用处都按 r.error 处理，原来直接抛，没包 try 的地方成了未捕获异常（普查：记已读、在做自动更新）
// 后端的双语说明「中文 / English」只显示当前语言那一半
const oneLang = s => {
  const m = /^([^]*[\u4e00-\u9fff][^]*?) \/ ([A-Z][^\u4e00-\u9fff]*)$/.exec(s ?? '');
  return m ? m[LANG === 'en' ? 2 : 1] : LANG === 'en' && typeof s === 'string' && CJK.test(s) ? errTr(s.trim()) ?? tr(s) : s;
};
// 显示的报错随界面语言变，按内容判断是哪种错时用后端原文
const rawErr = e => e?.raw ?? e?.message ?? String(e ?? '');
const post = (u, b, method = 'POST') => fetch(u, { method,
  headers:{'content-type':'application/json'}, body:JSON.stringify(b||{}) }).then(r=>r.json()).then(r => { if (typeof r?.error === 'string') { r.raw = r.error; r.error = oneLang(r.error); } return r; }).catch(e => ({ error: L(['请求未发出：', 'Request failed: ']) + (e.message || e) }));
// 别处不看结果的写操作（打开文件夹、撤销、停止…）用它：没成就把原因说出来
const postT = (u, b, method) => post(u, b, method).then(r => { if (r?.error) toast('✗ ' + r.error); return r; });
// 点下去当帧就有反馈：开关、星标先翻过去，之后照常按服务端的真实状态重画（没改成也就翻回来了）；
// 别的按钮发出的写请求没回来时标 aria-busy（样式见 button[aria-busy]），这次点击引出的写请求全部回来才恢复
let clickEl = null, clickOff = null, writes = 0, wseq = 0, wlast = 0, busyT = 0;
document.addEventListener('click', e => {
  const sw = e.target.closest('.track, button.fav');
  if (sw) {
    const on = sw.classList.toggle('on');
    if (sw.matches('.fav')) sw.textContent = on ? '★' : '☆';
    else sw.setAttribute('aria-checked', on);
    for (let p = sw; p; p = p.parentElement) p._h = null;   // put() 比的是上次写进去的 HTML：清掉，下次重画才会按真实状态改回来
  }
  // 点下去当下发出的请求（读、写都算）记在被点的元素上：按钮、表格行、卡片、链接（读请求原来没有任何反馈，点了像没反应）
  clickEl = e.target.closest('button, tr.clickrow, [role=button], a, [onclick]');
  clickOff = new Set(document.querySelectorAll(':disabled'));
  setTimeout(() => clickEl = null);
}, true);
