// 应用内弹窗 —— 不用浏览器原生的 prompt/confirm，那个在桌面窗口里很出戏
// 确认与输入统一走居中问话框（原来 #dlgAsk 是另一套样子的弹窗，同类问题两种框，约 30 处对 60 多处）
function ask({ title, msg = '', value = '', placeholder = '', input = true, ok = L(['确定', 'OK']), danger = false }) {
  return askPop(null, { title, msg, value, placeholder, input, ok, danger });
}

let toastT;
// act = {label, run}：可撤销的操作直接做、提示条里给「撤销」，这时多停一会儿（方案 6.3 铁律②）
function toast(msg, act) {
  const t = $('toast');
  // 挂进最上面那个开着的模态弹窗：模态弹窗以外的东西都点不到，原来抽屉、详情开着时「撤销」点不了（同 qmPop）
  const host = [...document.querySelectorAll('dialog[open]')].filter(d => d.matches(':modal')).pop() || document.body;
  if (t.parentElement !== host) host.append(t);
  // 每次重新 show，保证压在最新打开的弹框之上（顶层按打开先后叠放）
  try { t.hidePopover(); t.showPopover(); } catch {}
  t.textContent = msg;
  // act 可以是一个或几个按钮（「花了多久」给几个选项）
  for (const a of [].concat(act || [])) {
    const b = document.createElement('button');
    b.className = 'toast-act'; b.textContent = a.label;
    b.onclick = () => { t.classList.remove('show'); a.run(); };
    t.append(b);
  }
  t.classList.add('show');
  clearTimeout(toastT); toastT = setTimeout(()=>$('toast').classList.remove('show'), Array.isArray(act) ? 12000 : act ? 6000 : 3200);
}
// 弹窗关了，提示条跟着回到页面上，没到点的照常显示（close 不冒泡，在捕获阶段接）
document.addEventListener('close', e => {
  const t = $('toast');
  if (e.target.tagName === 'DIALOG' && e.target.contains(t)) { document.body.append(t); try { t.showPopover(); } catch {} }
}, true);
// 贴边小弹层：在 anchor 旁边问一个词，回车或点按钮确定；点外面 / Esc 收起算取消
let paRes = null;
// input:false 是不可撤销的单项确认（方案 6.3 决策树第二步），确定返回 ''；danger 时确定按钮是红的
// options = [[值, 显示的字]]：换成一个下拉（选主题 / 选在做），确定返回选中的值
// 要人拍板的一律用 actions：
// 每个决定一个按钮，主要的用主按钮色、会删东西的用红色。从一批里挑用 options：[值, 名字, { icon, sub }]，一行一个；
// pick 点一下就定（能改回来、或后面还有一步的）；many 能挑几个，返回数组；都不写的是单选加「确定」
// html：调用方已转义好的说明（链接、引用块）；msg 是纯文字
const PA_FT = () => `<button class="mini" onclick="paDone(null)">${L(['取消', 'Cancel'])}</button><button class="mini pri" id="paOk" onclick="paDone()">${L(['确定', 'OK'])}</button>`;
// 应用内的「确定 / 取消」（替代浏览器原生 confirm：原生框不跟主题、挡住整个窗口、样式和其他确认不一致）
// 第一行是问题（标题），换行之后的是正文；ok 是按钮上的动作名（放弃、替换、结束…），必须写
const askOk = (msg, ok) => { const [title, ...rest] = String(msg).split('\n'); return askPop(null, { title, msg: rest.join('\n').trim(), input: false, ok }).then(v => v !== null); };
function askPop(anchor, { title, msg = '', html = '', value = '', placeholder = '', ok = L(['确定', 'OK']), input = true, danger = false, options = null, pick = false, many = false, password = false, actions = null, area = false }) {
  return new Promise(res => {
    if (paRes) paRes(null);
    paRes = res;
    $('paTitle').textContent = title;
    if (html) $('paMsg').innerHTML = html; else $('paMsg').textContent = msg;
    $('paMsg').hidden = !msg && !html;
    // html 内容自带结构：不按 pre-line 把模板里的换行缩进显示成空行；内容多，弹窗放宽
    $('paMsg').style.whiteSpace = html ? 'normal' : 'pre-line'; $('popAsk').classList.toggle('wide', !!html);
    $('paFt').innerHTML = actions ? actions.map(([v, n, kind = '']) => `<button class="mini ${kind}" data-v="${esc(String(v))}" onclick="paDone(this.dataset.v, true)">${esc(n)}</button>`).join('') : PA_FT();
    if (actions) { input = false; options = null; }
    // 要写一段话的（area）和已有内容一行放不下的用多行框；后一种仍是一行文字：回车确认，粘进来的换行换成空格
    const long = input && !options && !password && (area || value.length > 28), box = $(long ? 'paArea' : 'paInput');
    box.value = value; box.placeholder = placeholder; $('paArea').hidden = !long; $('paArea').dataset.multi = area ? '1' : ''; $('paInput').hidden = !input || !!options || long;
    $('paInput').type = password ? 'password' : 'text';   // 密钥、密码用密码框
    $('paSel').hidden = !options; $('paSel').dataset.many = many ? '1' : '';
    if (options) $('paSel').innerHTML = paRows(options.map(([v, n, x]) => ({ id: v, text: n, on: !many && value !== '' && String(v) === String(value), ...x })), pick ? '' : many ? 'checkbox' : 'radio');
    if (!actions) { $('paOk').textContent = ok; $('paOk').className = 'mini ' + (danger ? 'danger' : 'pri'); $('paOk').hidden = !!options && pick; $('paOk').dataset.ok = ok; if (options) paTick(); }
    // 屏幕居中的模态框：showModal 进最上层，抽屉、别的对话框开着时也压在上面；anchor 不再用来定位（参数留着，调用处不用改）
    const p = $('popAsk');
    if (!p.open) p.showModal();
    // 会删东西的确认默认停在「取消」上（回车不会误删）；几个按钮的拍板停在主按钮上，没有主按钮就停在第一个不删东西的上
    setTimeout(() => {
      const ft = $('paFt'), safe = ft.querySelector('.pri') || [...ft.children].find(b => !b.classList.contains('danger'));
      if (actions) safe?.focus(); else if (options) (['input[type=search]', 'input:checked', '.pa-list :is(input,button)', '.pa-list>button'].map(s => $('paSel').querySelector(s)).find(Boolean) || $('paOk')).focus(); else if (input) { box.focus(); area ? box.setSelectionRange(value.length, value.length) : box.select(); } else (danger ? ft.firstElementChild : $('paOk')).focus();
    }, 20);
  });
}
// 选择框里的一行行：kind 是 checkbox / radio，空着是点一下就定的按钮；已选的在前
const paRows = (rows, kind, attr = 'data-pa') => `${rows.length > 8 ? `<input type="search" placeholder="${L(['搜索', 'Search'])}" aria-label="${L(['搜索', 'Search'])}" oninput="paFilter(this)" onkeydown="if(event.key==='Enter'&&!event.isComposing){event.preventDefault();[...this.nextElementSibling.children].find(x=>!x.hidden)?.click()}">` : ''}<div class="pa-list">${(rows.length > 8 || kind === 'checkbox' ? [...rows.filter(x => x.on), ...rows.filter(x => !x.on)] : rows).map(x => {
  const v = esc(String(x.id)), t = `${x.icon || ''}<span translate="no"><b>${esc(x.text)}</b>${x.sub ? `<small>${esc(x.sub)}</small>` : ''}</span>${x.on && !kind ? ndsIcon('check') : ''}`;
  return kind ? `<label title="${esc(x.text)}"><input type="${kind}" name="paSel" ${attr}="${v}"${x.on ? ' checked' : ''} onchange="paTick()">${t}</label>` : `<button type="button" title="${esc(x.text)}" ${attr}="${v}" onclick="paDone(this.dataset.pa,true)">${t}</button>`;
}).join('')}</div>`;
const paPick = (rows, attr) => paRows(rows, 'checkbox', attr);
$('paSel').addEventListener('keydown', e => { if (e.key !== 'Enter' || e.isComposing || e.repeat || !e.target.matches('[type=radio],[type=checkbox]')) return; e.preventDefault(); if (!$('paOk').disabled) paDone(); });
const paOn = () => [...$('paSel').querySelectorAll('input:checked')].map(x => x.dataset.pa);
// 能挑几个的，按钮上写几个；一个没挑时按不了
function paTick() {
  const b = $('paOk');
  if (!b || $('paSel').hidden) return;
  const n = paOn().length; b.disabled = !n;
  if ($('paSel').dataset.many) b.textContent = b.dataset.ok + (n > 1 ? L([` ${n} 个`, ` ${n}`]) : '');
}
function paFilter(q) { const k = q.value.trim().toLowerCase(); for (const x of q.nextElementSibling.children) x.hidden = !x.textContent.toLowerCase().includes(k); }
// 用户群二维码：图放在官网，点开才取、不缓存（微信群码 7 天过期，换图只要重新部署官网，不用发版）；取不到给官网链接
const GRP_IMG = 'https://nuttle.dev/img/group-qr.png';
function grpOpen(btn) {
  const p = $('grpPop'), img = $('grpImg');
  img.hidden = false; $('grpMsg').textContent = L(['微信扫码加入', 'Scan with WeChat to join']);
  img.onerror = () => { img.hidden = true; put($('grpMsg'), W('二维码暂时无法加载，','The code could not load. ') + extLink(GRP_IMG, W('打开官网查看','Open it on the website'))); };
  img.src = GRP_IMG + '?t=' + Date.now();
  p.showPopover();
  placeMenu(p, btn);
}
// 下拉菜单与贴着按钮的弹层统一定位：
// 原来一律右对齐、往下开，左边的按钮伸出去盖住侧栏、靠底的被裁，逐个打补丁。现在贴着触发点：触发点在屏幕右半边就右边对齐往左展开，
// 左半边就左边对齐往右；下面放不下翻到上面，都放不下放空间大的一边并限高可滚；四边留 8px；fixed 定位，不被卡片、列表的 overflow 裁掉
function placeMenu(pop, trig) {
  const r = trig.getBoundingClientRect(), m = 8, g = 6, W = innerWidth, H = innerHeight;
  Object.assign(pop.style, { position: 'fixed', left: '0px', top: '0px', right: 'auto', bottom: 'auto', maxHeight: '', overflowY: '' });
  const w = pop.offsetWidth, h = pop.offsetHeight;
  // data-side：一列竖排的「⋯」（项目列表每行一个）往按钮左边开、顶对齐，不盖住下一行的「⋯」
  const side = !!trig.closest?.('[data-side]'), right = side || (r.left + r.right) / 2 > W / 2;
  const x = Math.max(m, Math.min(side ? r.left - g - w : right ? r.right - w : r.left, W - w - m));
  let y = side ? r.top : r.bottom + g;
  if (y + h > H - m) {
    if (r.top - g - h >= m) y = r.top - g - h;
    else if (r.top > H - r.bottom) { y = m; pop.style.maxHeight = (r.top - g - m) + 'px'; pop.style.overflowY = 'auto'; }
    else { pop.style.maxHeight = (H - m - y) + 'px'; pop.style.overflowY = 'auto'; }
  }
  // 祖先带 transform / 绘制约束（长列表行的 content-visibility）时 fixed 不按视口算：用一个不带动效的零尺寸探针量出偏移再扣掉
  // （直接量弹层自己会把出场动效的位移也算进去）
  const probe = document.createElement('i');
  probe.style.cssText = 'position:fixed;left:0;top:0;width:0;height:0';
  pop.parentNode.append(probe);
  const o = probe.getBoundingClientRect();
  probe.remove();
  pop.style.left = (x - o.left) + 'px'; pop.style.top = (y - o.top) + 'px';
  const up = y < r.top;
  pop.style.transformOrigin = (right ? 'right ' : 'left ') + (up ? 'bottom' : 'top'); pop.style.setProperty('--pop-y', up ? '4px' : '-4px');
}
// details 下拉（⋯、筛选、行业切换、＋关注）：点开后画出来之前定好位置（不等 toggle，免得先在旧位置闪一下）；程序里直接设 open 的由 toggle 补；
// 页面滚动、窗口变大小时跟着触发点走（菜单自己里面滚动不算）
const MENU_POP = ':scope>.more-pop,:scope>.fl-menu,:scope>.flt-pop';
const menuPlace = (d, enter) => { const pop = d.open && d.querySelector(MENU_POP), s = d.querySelector(':scope>summary'); if (!pop || !s) return; placeMenu(pop, s);
  // 每次打开重放一次出场：新内核里 details 的内容靠 content-visibility 显示、不重新生成盒子，CSS 动画只在加载时跑过一次（实测）
  if (enter && !d._entered) { d._entered = true; pop.style.animation = 'none'; void pop.offsetWidth; pop.style.animation = ''; } };
document.addEventListener('click', e => { const d = e.target.closest?.('summary')?.parentElement; if (!(d instanceof HTMLDetailsElement)) return; if (d.querySelector(MENU_POP)) requestAnimationFrame(() => menuPlace(d, true)); else d._by = true; }, true);
document.addEventListener('toggle', e => { if (!(e.target instanceof HTMLDetailsElement)) return; if (e.target.open) menuPlace(e.target, true); else e.target._entered = false; }, true);
let menuRaf = 0;
const menuFollow = e => { if (e?.target?.closest?.('.more-pop,.fl-menu,.flt-pop') || menuRaf) return; menuRaf = requestAnimationFrame(() => { menuRaf = 0; document.querySelectorAll('details[open]').forEach(menuPlace); }); };
addEventListener('scroll', menuFollow, true);
addEventListener('resize', menuFollow);
function paDone(v, direct) {
  const r = paRes; paRes = null;
  $('popAsk').close();
  if (r) r(v === null ? null : direct ? v : !$('paSel').hidden ? $('paSel').dataset.many ? paOn() : paOn()[0] ?? null : !$('paArea').hidden ? $('paArea').dataset.multi ? $('paArea').value : $('paArea').value.replace(/\s*\n\s*/g, ' ') : $('paInput').hidden ? true : $('paInput').value);
}
// Esc、点蒙版收起算取消。点蒙版要按下与松开都在框外，免得在输入框里拖选文字拖到外面就关了
// 弹窗已经又开着：是紧接着的下一问，这个 close 是上一问迟到的，不算取消（验证：dialog 的 close 不像 popover 的 toggle 会合并，
// 「新建团队项目 → 选参与人」「选主题 → 确认共享」这类连问两句的，第二问一弹出就被当成取消，点什么都没反应）
$('popAsk').addEventListener('close', () => { if (paRes && !$('popAsk').open) { const r = paRes; paRes = null; r(null); } });
const dlgOff = e => {
  // 下拉菜单会伸到弹窗边界以外，只有遮罩上的按下和点击才算
  const d = e.target;
  if (!d.matches?.('#popAsk,dialog.drawer')) return null;
  const r = d.getBoundingClientRect();
  return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom ? d : null;
};
document.addEventListener('click', e => { if (e.target.type === 'date' && !e.target.disabled) e.target.showPicker(); });   // 日期框点哪里都弹日历
let dlgOut = null;
document.addEventListener('pointerdown', e => { dlgOut = dlgOff(e); });
document.addEventListener('click', e => { const d = dlgOut; dlgOut = null; if (d && dlgOff(e) === d) d.matches('#popAsk,.dw:not([data-guard])') ? d.close() : drClose(d.id); });
for(const el of [$('paInput'),$('paArea')])el.addEventListener('keydown',e=>{
  if(e.key!=='Enter'||e.isComposing||e.keyCode===229||ndsTyping()||el.dataset.multi&&!(e.ctrlKey||e.metaKey))return;
  e.preventDefault();e.stopPropagation();
  if(!e.repeat)paDone();
});
