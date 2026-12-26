// 多端同步（界面名、去口语化）：
// 关注、平台开关、主题、行业、AI 权限、简报设置、语言；端到端加密，钥匙由电脑之间自动递交，不用记同步码
let cy = null;
let cyRequest=0;
async function cyLoad() {
  let why='';
  const token=++cyRequest, data=await req('/api/carry').catch(e=>{why=e.message;});
  if(token!==cyRequest || $('cyBox').hidden)return;
  if(data){cy=data;cyRender();}
  else if(!cy)cyBad(why,'cyLoad()');
}
const cyBad=(why,js)=>put($('cyBox'),`<span class="set-k">${L(['我的设备','My devices'])}</span><span class="set-v sub">${errTiny(why,js)}</span>`);
// 账号卡一行：名字 · 现状 · 同步中的电脑列表；开着时一个「立即同步」图标；开关（去掉 ⋯、关闭按钮与备用同步码）
// 账号卡一行只有：名字、上次同步、同步按钮、管理、开关
function cyRender() {
  const el = $('cyBox');
  if (!el || !cy) return;
  // 85-01：开关管的是「账号同步」——关着也写明，管理入口常驻（关闭后从这里重新开启）
  const sub = !cy.on ? (cy.removed ? L(['已被其他设备移出同步', 'Removed by another device']) : L(['账号同步已关闭', 'Account sync is off'])) : cy.err ? `<span style="color:var(--danger)">${L(['同步失败：', 'Sync failed: '])}${esc(oneLang(cy.err))}</span>`
    : cy.flaky ? `<span style="color:var(--warn)">${L(['连接不稳定', 'Unstable'])}</span>`
    : cy.wait ? `<button class="wx-link" onclick="cyPairSkip=cyPairShown='';cyPair(state.carry_pair)">${L(['配对中 · 查看', 'Pairing · view'])}</button>` : cy.last ? L([`${(cy.list || []).length} 台设备 · 上次同步 ${fmtAgo(cy.last)}`, `${(cy.list || []).length} devices · synced ${fmtAgo(cy.last)}`]) : '';
  // 改名「我的设备」（同步什么 + 谁能访问这台），
  put(el, `<span class="set-k">${L(['我的设备', 'My devices'])}</span><span class="set-v sub"><span>${sub}</span>${cy.on ? `<button class="cy-now" onclick="cyNow(this)">${L(['立即同步', 'Sync now'])}</button>` : ''}</span>
    <button class="mini" onclick="cyManage()">${L(['管理', 'Manage'])}</button>`);
  if ($('drCy').open) cyDrRender();
}
// 管理抽屉：可同步的各项（各一个开关）+ 设备列表
// 平台开关不在这里：采集跟着设备走，不跨设备同步（另一台的列表曾把这台 11 个模块静默关掉）
const CY_ITEMS = { follows: ['关注', 'Follows'], topics: ['知识主题', 'Knowledge topics'], claims: ['知识方案', 'Knowledge solutions'],
  favs: ['收藏', 'Favorites'], pieces: ['成品', 'Pieces'], skills: ['Bot 技能', 'Bot skills'], industry: ['行业', 'Industry'], digest: ['简报设置', 'Briefing settings'], lang: ['界面语言', 'Language'] };
// 同步内容分三组；说明只写名字说不清的（依据 carry.rs 实际带的字段）
const CY_GRP = [[['关注', 'Follows'], ['follows']], [['整理结果', 'What you’ve organised'], ['favs', 'topics', 'claims', 'pieces']], [['偏好', 'Preferences'], ['skills', 'industry', 'digest', 'lang']]];
const CY_DESC = { follows: ['关注的作者、关键词和检查频率', 'Followed authors, keywords and check interval'], favs: ['标记与备注（不含原内容）', 'Marks and notes (not the content)'],
  topics: ['主题名、需求与关键词', 'Topic names, needs and keywords'], claims: ['当前方案与出处；微信原话只留出处', 'Current solutions and sources; WeChat quotes keep only the source'],
  pieces: ['标题、正文与状态', 'Title, body and status'], digest: ['开关、频率、时间、关键词与平台', 'On/off, frequency, time, keywords and platforms'],
  skills: ['已安装的技能及其开关、分类与说明；来自 GitHub 的技能由另一台电脑自行下载', 'Which ones, on/off, category and summary; GitHub ones download on the other computer'] };
async function cyManage() {
  try { cy ||= await req('/api/carry'); } catch (e) { return toast(L([`设备读取失败：${e.message}`, `Cannot load devices: ${e.message}`])); }
  cyDev = null; cyDrRender(); drOpen('drCy'); dvaLoad(); Promise.all([phLoad().catch(() => {}), syLoad().catch(() => {})]).then(() => { if ($('drCy').open && !cyDev) cyDrRender(); }); }
// 手机与文件夹同步并进「我的设备」：沿用电脑那一种行；点一行进原来各自的抽屉。原来分在设置的三处
function cyExtra() {
  const row = (av, name, sub, js) => `<div class="ml-row pick" role="button" tabindex="0" onclick="${js}" onkeydown="keyAct(event,this)"><span class="cy-av">${av}</span><div class="ml-main"><b translate="no">${esc(name)}</b><span class="sub">${esc(sub)}</span></div><span class="sub" aria-hidden="true">›</span></div>`;
  const ps = ph?.phones || [];
  return `<p class="cy-grp">${L(['手机', 'Phones'])}</p><div class="ml-list">${ps.map(p => row(ndsIcon('phone'), p.name || L(['手机', 'Phone']), (p.platform === 'ios' ? 'iOS' : L(['安卓', 'Android'])) + ' · ' + (p.on ? L(['在线', 'online']) : fmtAgo(p.seen)), 'phOpen()')).join('')}${row(ndsIcon('add'), L(['配对手机', 'Pair a phone']), '', 'phOpen()')}</div>`
    + `<p class="cy-grp">${L(['文件夹同步', 'Folder sync'])}</p><div class="ml-list">${row(ndsIcon('folders'), L(['经 NAS 或网盘文件夹', 'Via a NAS or cloud folder']), sy ? (sy.on ? L(['已开启', 'On']) : L(['未开启', 'Off'])) : '', 'syOpen()')}</div>`;
}
// 「我的设备」抽屉（～M102；设备名重复一次、名字挤成三行、两层选择平铺——改成两个页签 + 列表点进详情）：
// 「设备」页签只列电脑，每台一行（名字截断），灰字说它能不能读本机；点进去是它的详情。「同步内容」页签是原来的 9 个开关。访问表只存本机、不同步；云端 AI 在「设置 → AI」
let dva = null, cyTab = 'dev', cyDev = null;
async function dvaLoad() { dva = await req('/api/devices/access').catch(() => dva); if ($('drCy').open) cyDrRender(); }
async function dvaSet(id, b) {
  try { dva = await postJ('/api/devices/access', { id, ...b }); } catch (e) { return toast(e.message); }
  cyDrRender();
  dvaLoad();
}
// 权限：档位一个下拉（不允许 / 只读 / 完全信任），含不含微信聊天单独一个开关；方向写清——都是「它读本机」
const DVA_LV = [['none', ['不允许', 'Not allowed']], ['read', ['只读', 'Read only']], ['full', ['完全信任', 'Full trust']]];
const dvaLv = v => L(DVA_LV.find(o => o[0] === v)?.[1] || [v, v]);
const dvaSw = (on, js) => `<span class="track${on ? ' on' : ''}" role="switch" aria-checked="${on}" tabindex="0" onclick="${js}" onkeydown="if(event.key===' '||event.key==='Enter'){event.preventDefault();this.click()}"><span class="knob"></span></span>`;
// 「设备」页签：图标头像 + 主机名 + 次行系统与状态 + 一个权限标记；
// 本机单独一组。设备名是各台上报的「系统 · 主机名」，这里只拆开显示，不改数据
const cyName = c => { const n = c?.name || '', i = n.indexOf(' · '); return i > 0 ? { os: n.slice(0, i), host: n.slice(i + 3) } : { os: '', host: n || L(['未命名设备', 'Unnamed device']) }; };
const CY_MON = '<svg viewBox="0 0 24 24" aria-hidden="true"><rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/></svg>';
const cyAv = (c, d, big) => `<span class="cy-av${c.me ? ' me' : ''}${big ? ' big' : ''}">${CY_MON}${d?.online === true ? `<i title="${L(['在线', 'Online'])}"></i>` : ''}</span>`;
function cyMeta(c, d, long) {
  const n = cyName(c);
  if (c.me) return [n.os, L([`保持唤醒：${dva?.keep_awake ? '开' : '关'}`, `Stay awake: ${dva?.keep_awake ? 'on' : 'off'}`])].filter(Boolean).join(' · ');
  const st = d?.online === true ? L(['在线', 'Online']) : d?.online === false ? L(['离线', 'Offline']) + (d.seen ? L([` · 上次同步 ${fmtAgo(d.seen)}`, ` · synced ${fmtAgo(d.seen)}`]) : '') : '';
  const rd = d?.last ? L([fmtAgoCn(d.last, `来读过${long ? '本机' : ''}`), `read ${long ? 'this computer ' : ''}${fmtAgo(d.last)}`]) : '';
  return [n.os, st, rd].filter(Boolean).join(' · ');
}
function cyList() {
  const list = cy.list || [];
  const row = c => {
    const d = dva?.devices?.find(x => x.id === c.id), n = cyName(c);
    const tag = c.me ? '' : (d?.asking ? `<span class="chip w">${L(['请求读取', 'Asking'])}</span>` : '') + (d ? `<span class="cy-lv-t ${esc(d.level)}">${esc(dvaLv(d.level))}</span>` : '');
    return `<div class="ml-row pick" role="button" tabindex="0" data-cy="${esc(c.id)}" onclick="cyGo(${jsq(c.id)})" onkeydown="keyAct(event,this)">${cyAv(c, d)}
      <div class="ml-main"><b translate="no" title="${esc(n.host)}">${esc(n.host)}</b><span class="sub">${esc(cyMeta(c, d))}</span></div>${tag}<span class="sub" aria-hidden="true">›</span></div>`;
  };
  const me = list.filter(c => c.me), oth = list.filter(c => !c.me);
  return `<p class="cy-grp">${L(['本机', 'This computer'])}</p><div class="ml-list">${me.map(row).join('')}</div>`
    + (oth.length ? `<p class="cy-grp">${L(['其他设备 · 访问本机的权限', 'Other devices · access to this computer'])}</p><div class="ml-list">${oth.map(row).join('')}</div>` : '');
}
// 一台的详情：顶部图标、名字、状态；本机是保持唤醒；别的电脑是访问本机的权限（三行选项，每档写后果）、微信聊天、移除（低频，文字链接，保留确认）
const DVA_WHAT = { none: ['它来读时，「此刻」的「等你拍板」会出现申请', 'When it tries, a request appears under Needs you'], read: ['能看，不能改动', 'Can look, changes nothing'],
  full: ['可读可改（成品、映射卡等），下载与导出仅限本机', 'Can read and change data (pieces, mappings…); downloads and exports stay local'] };
function cyDetail(id) {
  const c = (cy.list || []).find(x => x.id === id), d = dva?.devices?.find(x => x.id === id);
  if (!c) { cyDev = null; return cyList(); }
  const n = cyName(c), hero = `<div class="cy-hero">${cyAv(c, d, true)}<div><b translate="no">${esc(n.host)}</b><small>${esc(cyMeta(c, d, true))}</small></div></div>`;
  if (c.me) return hero + `<div class="ml-list">
    <div class="ml-row"><div class="ml-main"><b>${L(['保持唤醒', 'Stay awake'])}</b><span class="sub" title="${esc(L(['合上笔记本盖子仍会休眠', 'Closing a laptop lid still sleeps']))}">${L(['接通电源时不休眠，供其他设备访问', 'Stays awake on power so other devices can reach it'])}</span></div>${dvaSw(!!dva?.keep_awake, `dvaSet('',{keep_awake:${!dva?.keep_awake}})`)}</div></div>`;
  const ask = d?.asking && d.ask_id ? `<div class="ml-row"><div class="ml-main"><b>${L(['请求读取本机', 'Asks to read this computer'])}</b><span class="sub">${L(['允许 = 只读', 'Allow = read only'])}</span></div>
      <button class="mini pri" onclick="dvaAsk(${d.ask_id},true)">${L(['允许', 'Allow'])}</button><button class="mini" onclick="dvaAsk(${d.ask_id},false)">${L(['拒绝', 'Reject'])}</button></div>` : '';
  const opts = d ? `<div role="radiogroup" aria-label="${L(['访问本机的权限', 'Access to this computer'])}">${DVA_LV.map(([v, t]) => `<button type="button" class="cy-opt" role="radio" aria-checked="${d.level === v}" onclick="dvaSet(${jsq(id)},{level:'${v}'})"><span class="rd" aria-hidden="true"></span><span><b>${esc(L(t))}</b><small>${esc(L(DVA_WHAT[v]))}</small></span></button>`).join('')}</div>`
    : tmLoadingState();
  const wx = d && d.level !== 'none' ? `<div class="ml-row"><div class="ml-main"><b>${L(['包含微信聊天', 'Include WeChat chats'])}</b><span class="sub">${L(['关闭后无法读取微信聊天及相关项目条目', 'Off: no WeChat chats or their project items'])}</span></div>${dvaSw(d.scope !== 'no_wechat', `dvaSet(${jsq(id)},{level:'${d.level}',scope:'${d.scope === 'no_wechat' ? 'all' : 'no_wechat'}'})`)}</div>` : '';
  return hero + ask + `<p class="cy-q">${L(['访问本机的权限', 'Access to this computer'])}</p>` + opts + wx
    + `<button type="button" class="cy-rm" onclick="cyRemove(${jsq(id)}, ${jsq(c.name || '')})">${L(['移除这台设备…', 'Remove this device…'])}</button>`;
}
async function dvaAsk(aid, ok) {
  try { await postJ('/api/approvals/decide', { id: aid, approve: ok }); } catch (e) { return toast(e.message); }
  await dvaLoad();
}
// 85-04：进详情焦点落「返回」，返回后焦点回到原设备行（原来重画后掉到页面上）
function cyGo(id) {
  const from = cyDev;
  cyDev = id; cyDrRender();
  (id ? $('cyBack') : $('cyDr').querySelector(`[data-cy="${CSS.escape(from || '')}"]`))?.focus();
}
// 重画（改档位后重读、定时刷新）不把焦点丢到页面上：原来在设备行就回那一行，在权限选项就回选中的那项
function cyDrRender() {
  const ae = document.activeElement, box = $('cyDr');
  const fk = box.contains(ae) ? (ae.dataset.cy ? `[data-cy="${CSS.escape(ae.dataset.cy)}"]` : ae.classList.contains('cy-opt') ? '.cy-opt[aria-checked="true"]' : '') : '';
  cyDrRender0();
  if (fk && !box.contains(document.activeElement)) box.querySelector(fk)?.focus();
}
function cyDrRender0() {
  const sw = (on, js) => `<span class="track${on ? ' on' : ''}" role="switch" aria-checked="${on}" tabindex="0" onclick="${js}" onkeydown="if(event.key===' '||event.key==='Enter'){event.preventDefault();this.click()}"><span class="knob"></span></span>`;
  const dev = cyDev && (cy.list || []).find(x => x.id === cyDev);
  $('cyBack').hidden = !dev;
  $('cyTitle').textContent = dev ? '' : L(['我的设备', 'My devices']);   // 详情的名字在正文顶部，不在标题栏重复
  if (dev) return put($('cyDr'), cyDetail(cyDev));
  // 85-01：关着时不列旧名册冒充当前，写明现状并给重新开启
  if (!cy.on) return put($('cyDr'), `<div class="ml-list"><div class="ml-row cy-lv"><b>${cy.removed ? L(['本机已被其他设备移出同步', 'This computer was removed by another device']) : L(['账号同步已关闭', 'Account sync is off'])}</b>
    <p class="sub">${L(['此设备尚未加入同步', 'This computer isn’t syncing yet'])}</p>
    <div><button class="mini pri" onclick="cySet({on:true})">${L(['开启账号同步', 'Turn on account sync'])}</button></div></div></div>`);
  const flaky = cy.flaky ? `<p class="sub" style="margin:0;color:var(--warn)">${L([`1 小时内断开 ${cy.drops} 次；用 Clash 等代理时，将 nuttle.dev 设为直连：`, `Dropped ${cy.drops}× in an hour. With a proxy like Clash, send nuttle.dev direct:`])}</p>
    <div class="snip"><pre id="cyRule" translate="no">DOMAIN-SUFFIX,nuttle.dev,DIRECT</pre><button class="mini" onclick="cp('cyRule',this)">${L(['复制', 'Copy'])}</button></div>` : '';
  const tabs = `<div class="fl-tabs" role="tablist">${[['dev', L(['设备', 'Devices'])], ['sync', L(['同步内容', 'What syncs'])]].map(([k, n]) => `<button role="tab" aria-selected="${cyTab === k}" class="${cyTab === k ? 'act' : ''}" onclick="cyTab='${k}';cyDrRender()">${n}</button>`).join('')}</div>`;
  const it = x => `<div class="ml-row"><div class="ml-main"><b>${L(CY_ITEMS[x.id] || [x.id, x.id])}</b>${CY_DESC[x.id] ? `<span class="sub">${L(CY_DESC[x.id])}</span>` : ''}</div>${sw(x.on, `cySet({item:'${x.id}',sync:${!x.on}})`).replace('role="switch"', `role="switch" aria-label="${esc(L(CY_ITEMS[x.id] || [x.id, x.id]))}"`)}</div>`;
  const items = cy.items || [], seen = new Set(CY_GRP.flatMap(g => g[1]));
  const grps = CY_GRP.map(([t, ids]) => [t, ids.map(id => items.find(x => x.id === id)).filter(Boolean)]).filter(g => g[1].length);
  const rest = items.filter(x => !seen.has(x.id));
  const sync = `<div class="ml-list"><div class="ml-row"><div class="ml-main"><b>${L(['账号同步', 'Account sync'])}</b><span class="sub">${L(['关闭后，本机退出同步设备列表', 'Off: this computer leaves the sync list'])}</span></div>${sw(true, 'cySet({on:false})').replace('role="switch"', `role="switch" aria-label="${L(['账号同步', 'Account sync'])}"`)}</div></div>`
    + grps.map(([t, xs]) => `<p class="cy-grp">${L(t)}</p><div class="ml-list">${xs.map(it).join('')}</div>`).join('')
    + (rest.length ? `<div class="ml-list">${rest.map(it).join('')}</div>` : '')
    + `<p class="cy-no"><b>${L(['不同步：', 'Not synced: '])}</b>${L(['原始采集内容、项目事项（出自微信聊天）、AI 权限规则（各电脑单独设置）', 'captured content, project items (from WeChat chats), AI permission rules (each computer sets its own)'])}</p>`;
  put($('cyDr'), flaky + tabs + (cyTab === 'sync' ? sync : cyList() + cyExtra()));
}
// 移除别的电脑：官网拉黑它，其余电脑换一把新钥匙；它想回来要重新打开同步、再核对一次数字
async function cyRemove(id, name) {
  if (await ask({ title: L([`移除「${name || '未命名设备'}」？`, `Remove "${name || 'Unnamed computer'}"?`]), input: false, ok: L(['移除', 'Remove']),
    msg: L(['该设备停止同步，其余设备更换密钥', 'It stops syncing; the others switch to a new key']) }) === null) return;
  cyDev = null;
  await cySet({ remove: id });
}
async function cySet(b) {
  try { cy = await postJ('/api/carry', b); } catch (e) { toast(e.message); await cyLoad(); return; }
  cyRender();
}
async function cyNow(btn) { btn.classList.add('busy'); await cySet({ now: true }); }
// 配对弹窗：/api/state 每 3 秒带上 carry_pair。有钥匙的这台：新电脑的验证码 + 允许 / 拒绝；等钥匙的这台：验证码 + 去哪台核对。
// 配对完成自动关；「稍后」只关这一次（同一个验证码不再弹）
let cyPairShown = '', cyPairSkip = '';
function cyPair(p) {
  // 新电脑一打开开关就弹：还没验证码时说清楚在等谁
  const dlg = $('dlgPair'), ask = p?.asks?.[0], key = ask ? 'a' + ask.id + ask.code : p?.code ? 'c' + p.code : p?.waiting ? 'w' + (p.online > 0 ? 1 : 0) : '';
  if (!key) {
    if (dlg.open) { dlg.close(); if (cyPairShown.startsWith('c')) toast(L(['配对完成', 'Paired'])); }
    cyPairShown = ''; if (view === 'sc' && !$('cyBox').hidden) cyLoad();   // 每 3 秒一轮，只有设置页看得到
    return;
  }
  if (key === cyPairShown || key === cyPairSkip) return;
  cyPairShown = key;
  if (!ask && !p.code) {
    $('pairT').textContent = L(['等待其他设备确认', 'Waiting for another device']);
    $('pairWho').textContent = ''; $('pairCode').textContent = '';
    $('pairMsg').textContent = p.online > 0 ? L(['验证码将在两台设备上同时出现', 'The code shows on both devices'])
      : L(['另一台设备未运行囤囤鼠，运行后出现验证码', 'The other device isn’t running Nuttle; the code shows once it is']);
    put($('pairBtns'), `<button onclick="cyPairSkip=cyPairShown;$('dlgPair').close()">${L(['稍后', 'Later'])}</button>`);
    if (!dlg.open) dlg.showModal();
    return;
  }
  $('pairT').textContent = ask ? L(['新设备请求同步', 'A new device asks to sync']) : L(['核对验证码', 'Check the code']);
  $('pairWho').textContent = ask ? ask.name : '';
  $('pairCode').textContent = ask ? ask.code : p.code;
  $('pairMsg').textContent = ask ? L(['与新设备上的验证码一致再允许', 'Allow if it matches the code on the new device'])
    : p.on ? L([`在「${p.on}」上核对一致后点「允许」`, `Check it on “${p.on}” and press Allow there`])
    : L(['在已开启同步的设备上核对一致后点「允许」', 'Check it on a device with sync on and press Allow there']);
  put($('pairBtns'), ask ? `<button onclick="cyDecide('${esc(ask.id)}',false)">${L(['拒绝', 'Deny'])}</button><button class="pri" onclick="cyDecide('${esc(ask.id)}',true)">${L(['允许', 'Allow'])}</button>`
    : `<button onclick="cyPairSkip=cyPairShown;$('dlgPair').close()">${L(['稍后', 'Later'])}</button>`);
  if (!dlg.open) dlg.showModal();
}
async function cyDecide(id, ok) {
  $('dlgPair').close(); cyPairSkip = cyPairShown;
  await cySet(ok ? { allow: id } : { deny: id });
  if (ok) toast(L(['已允许，几秒内完成同步', 'Allowed; syncing in a few seconds']));
}
async function acctLogout(btn) {
  // 退出不能撤销（登回来要重新收验证码），问一句（验证：从 ⋯ 里挪出来后一点就退，旁边就是邮箱）
  if (await askPop(btn, { title: L(['退出登录？', 'Sign out?']), input: false, ok: L(['退出登录', 'Sign out']) }) === null) return;
  try { await postJ('/api/account/logout', {}); } catch (e) { return toast(e.message); }
  toast(L(['已退出登录', 'Signed out'])); renderAccount(); loadHome();
}
async function acctDelete(btn) {
  if (await askPop(btn, { danger: true, input: false, title: L(['注销账号', 'Delete account']), ok: L(['注销', 'Delete']),
    msg: L(['账号、各设备的登录与同步设置将删除，本机数据保留', 'The account, sign-ins and synced settings go; local data stays']) }) === null) return;
  try { await postJ('/api/account/delete', {}); } catch (e) { return toast(e.message); }
  toast(L(['账号已注销', 'Account deleted'])); renderAccount(); loadHome();
}
