// ── 外部服务：接入其他产品的 MCP 服务。设置 → AI 一行摘要，抽屉里一服务一行，点行展开能力 ──
let ext = null, extCur = '';
// 能力的中文名：服务在说明开头写的【…】，没有用标题，再没有用说明的第一句（过长截断）；工具名在悬停里
const extCap = t => {
  const d = (t.desc || '').trim(), m = d.match(/^【([^】]+)】/);
  const f = m ? m[1] : t.title || d.split(/[，。；,;（(]/)[0].trim();
  return f ? (f.length > 16 ? f.slice(0, 15) + '…' : f) : t.name;
};
// 读取：失败不把缓存清成 null（原来重新连接后列表再读失败就访问空对象报错）；从没读到过才是 null，旧列表标「未更新」；迟到的旧一轮不算
let extErr = '', extSeq = 0, extFormN = 0, extEditId = '';
async function extLoad() {
  const seq = ++extSeq;
  let r, e = '';
  try { r = await req('/api/mcp-servers'); } catch (x) { e = x.message || String(x); }
  if (seq === extSeq) { if (r && !r.error) { ext = r; extErr = ''; } else extErr = e || r?.error || L(['读取失败', 'Failed']); }
  const l = ext?.items || [];
  put($('extSum'), !ext ? `<span class="sub">${errTiny(extErr, 'extLoad()')}</span>` : extErr ? esc(l.map(x => x.name).join(W('、', ', '))) + ` <span class="sub">${L(['（未更新）', ' (not refreshed)'])}</span>`
    : !l.length ? `<span class="sub">${L(['未接入', 'None'])}</span>`
    : esc(l.map(x => x.name).join(W('、', ', '))) + (l.some(x => x.need_auth) ? ` <span class="sub" style="color:var(--danger)">${L(['· 需要重新授权', '· Sign-in needed'])}</span>` : l.some(x => x.last && !x.last.ok) ? ` <span class="sub" style="color:var(--danger)">${L(['· 连接失败', '· Connection failed'])}</span>` : ''));
  scAiDemoSync();
  return ext;
}
function scAiDemoSync() { const b = $('scAiDemo'); if (b) b.hidden = !!smp || !!state?.use?.mcp || !!ext?.items?.length; }
async function extOpen() {
  const owner=ndsManaged?.el===$('drExt')?ndsManaged:null;
  await extLoad();   // 读不到也打开：抽屉里写原因 + 重试（原来只弹一下提示）
  if(owner&&(owner!==ndsManaged||!abilityLive(owner.d)))return;
  extForm(!owner&&!!ext&&!ext.items.length);
  extRender();
  drOpen('drExt');
}
async function extReload() { await extLoad(); extRender(); }
// GitHub 官方 MCP 的只读地址：令牌在 GitHub 设置里生成，只给读仓库内容的权限
function extGithub() {
  $('extName').value = 'GitHub'; $('extUrl').value = 'https://api.githubcopilot.com/mcp/readonly';
  $('extTok').placeholder = L(['GitHub 设置 → Developer settings → Personal access tokens，只勾读权限', 'GitHub Settings → Developer settings → Personal access tokens, read-only']);
  $('extTok').focus();
}
function extForm(on) {
  $('extForm').hidden = $('extFormFt').hidden = !on; $('extList').hidden = $('extListFt').hidden = on;
  $('extBack').hidden = !on || (!ext?.items.length&&ndsManaged?.el!==$('drExt'));
  $('extTitle').textContent = on ? L(['添加外部服务', 'Add a service']) : L(['外部服务', 'External services']);
  if (on) { drDirtySet.delete('drExt'); extFormN++; extEditId = ''; $('extNote').textContent = ''; $('extName').focus(); }   // 每打开一次表单换编号（83A）
}
function extRender() {
  const retry = `<a class="olink" role="button" tabindex="0" onclick="extReload()" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a>`;
  if (!ext) return put($('extList'), `<div class="wk-err" role="alert">${L(['无法读取外部服务：', 'Couldn’t load external services: '])}${esc(extErr)} · ${retry}</div>`);
  if(!ext.items.length&&!extErr&&ndsManaged?.el===$('drExt'))return put($('extList'),`<div class="nds-empty">${ndsIcon('boxes')}<strong>${W('尚未连接外部服务','No services connected')}</strong><span>${W('添加服务地址后，可以检查可用工具和访问权限','Add a service to review its tools and access permissions')}</span></div>`);
  const fx = document.activeElement?.closest?.('#extList [data-xid]')?.dataset.xid;   // 重画后焦点回同一个服务（83C）
  put($('extList'), (extErr ? `<div class="wk-err" role="alert">${L(['未能更新：', 'Couldn’t update: '])}${esc(extErr)}${L(['，以下是上次读到的', ' — showing the last copy'])} · ${retry}</div>` : '') + ext.items.map(x => {
    const t = x.tools || [], ask = t.filter(c => !c.read_only).length, open = x.id === extCur;
    // 改数据的能力：AI 权限「Bot 执行工具」设为需要批准时才真的先批准；默认直接执行（platforms.rs POLICY_DEFAULT），不说成「需批准」
    const askOn = polOk?.pi_native === 'ask', wl = askOn ? L(['需要批准', 'Need approval']) : L(['会改动数据', 'Change data']);
    // 授权过期：一句话 + 就地「重新授权」，不铺原始报错
    const sub = x.need_auth ? `<span style="color:var(--danger)">${L(['授权已过期', 'Sign-in expired'])}</span>`   // 「重新授权」放到按钮外（不嵌套可点的）
      : x.last && !x.last.ok ? `<span style="color:var(--danger)">${L(['连接失败：', 'Connection failed: '])}${esc(oneLang(x.last.err) || '')}</span>`
      : t.length ? (ask ? (askOn ? L([`${t.length} 项能力 · ${ask} 项需批准`, `${t.length} capabilities · ${ask} need approval`]) : L([`${t.length} 项能力 · ${ask} 项会改动数据`, `${t.length} capabilities · ${ask} change data`])) : L([`${t.length} 项能力`, `${t.length} capabilities`]))
      : L(['尚未连接', 'Not connected']);
    const chips = l => l.map(c => `<span class="chip${c.read_only ? '' : ' w'}" title="${esc(c.name)}">${esc(extCap(c))}</span>`).join('');
    // 行主体是原生按钮（83C：原来 div 能聚焦但回车不展开），aria-expanded 跟着展开状态；菜单是它的兄弟
    return `<div class="ml-row ext-row${open ? ' open' : ''}"><button type="button" class="ml-hit" data-xid="${esc(x.id)}" aria-expanded="${open}" onclick="extPick(${jsq(x.id)})"><span class="ml-main"><b translate="no">${esc(x.name)}</b><span class="sub">${sub}</span></span><span class="ext-chev" aria-hidden="true">›</span></button>${x.need_auth ? `<a class="olink" role="button" tabindex="0" onclick="extAuth(${jsq(x.id)})" onkeydown="keyAct(event,this)">${L(['重新授权', 'Sign in again'])}</a>` : ''}
      <details class="more" onclick="event.stopPropagation()"><summary aria-label="${L(['更多操作', 'More'])}">⋯</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false">
        <button class="ghost" onclick="extRefresh(${jsq(x.id)})">${L(['重新连接', 'Reconnect'])}</button>
        ${x.need_auth ? '' : `<button class="ghost" onclick="extAuth(${jsq(x.id)})">${x.oauth ? L(['重新授权', 'Sign in again']) : L(['用浏览器授权', 'Sign in with browser'])}</button>`}
        <button class="ghost danger-t" onclick="extRemove(${jsq(x.id)}, this)">${L(['删除', 'Remove'])}</button></div></details></div>
      ${open && t.length ? `<div class="ext-caps"><span class="sub">${L(['直接调用', 'Called directly'])}</span><div class="chips">${chips(t.filter(c => c.read_only))}</div>
        ${ask ? `<span class="sub">${wl}</span><div class="chips">${chips(t.filter(c => !c.read_only))}</div>` : ''}${extCollect(x)}</div>` : ''}`;
  }).join('') || dsNone('boxes', L(['尚未连接外部服务', 'No services connected'])));
  if (fx != null) $('extList').querySelector(`[data-xid="${CSS.escape(fx)}"]`)?.focus();
}
function extPick(id) { extCur = extCur === id ? '' : id; extRender(); }
// 自动囤：只读、不用填参数的工具按间隔调用，结果进原始记录；有映射卡的（如生财有术「我看过的帖子」）在数据页里成为内容
function extCollect(x) {
  // 只列「我的…」类（我的帖子足迹、我的划线…）：搜索类不填关键词定时调没有意义（定时调用选定的「我的数据」类工具）
  const mine = c => (/My[A-Z]|^my[A-Z_]|_my_/.test(c.name) && !/search/i.test(c.name)) || /^我的/.test(c.title || '');
  const free = (x.tools || []).filter(c => c.read_only && mine(c) && !(c.schema?.required || []).some(k => !['page', 'pageSize', 'page_size', 'limit', 'size', 'count', 'cursor'].includes(k)));
  if (!free.length) return '';
  const co = x.collect || {}, on = free.filter(c => co[c.name]).length;
  const opt = (c, v, t) => `<option value="${v}"${(co[c.name]?.every || 0) === v ? ' selected' : ''}>${t}</option>`;
  const st = c => { const l = co[c.name]?.last; return !co[c.name] ? '' : !l?.at ? L(['即将获取', 'Fetching soon']) : l.ok ? L([`上次 ${fmtAgo(l.at)} · ${l.n ?? 0} 条`, `Last ${fmtAgo(l.at)} · ${l.n ?? 0}`]) : `<span style="color:var(--danger)">${esc(oneLang(l.err) || '')}</span>`; };
  return `<details class="ext-col" data-nodirty${on ? ' open' : ''}><summary class="sub">${L(['自动囤', 'Auto-collect'])}${on ? ` · ${on}` : ''}</summary>
    ${free.map(c => `<div class="ml-row" onclick="event.stopPropagation()"><div class="ml-main"><b title="${esc(c.name)}">${esc(extCap(c))}</b><span class="sub">${st(c)}</span></div>
      <nt-select onchange="extCol(${jsq(x.id)},${jsq(c.name)},+this.value)">${opt(c, 0, L(['关', 'Off']))}${opt(c, 1, L(['每小时', 'Hourly']))}${opt(c, 6, L(['每 6 小时', 'Every 6 h']))}${opt(c, 24, L(['每天', 'Daily']))}</nt-select></div>`).join('')}</details>`;
}
async function extCol(id, tool, every) {
  try { ext = await postJ('/api/mcp-servers/collect', { id, tool, every }); } catch (e) { toast(e.message); }
  extRender();
}
// 保存：按提交那一刻的名字 / 地址 / 令牌发出并确认；回来时还是这张表单、且没再改才清空回列表，
// 期间又改了就留在表单标「上次提交已保存，当前更改尚未保存」，并接上返回编号（再存是改同一项）；要不要去浏览器授权按提交时的令牌判断
async function extSave(btn) {
  if (btn.disabled) return;
  btn.disabled = true;
  const form = extFormN, sent = { name: $('extName').value, url: $('extUrl').value, token: $('extTok').value }, note = t => { $('extNote').textContent = t; };
  note('');
  let r;
  try { r = await postJ('/api/mcp-servers', { ...sent, ...(extEditId ? { id: extEditId } : {}) }); } catch (e) { btn.disabled = false; return note(L([`没有保存：${e.message}`, `Not saved: ${e.message}`])); }   // 输入留着
  btn.disabled = false;
  const msg = r.error ? L(['已保存，连接失败：', 'Saved; connection failed: ']) + r.error : L([`已连接，可调用 ${r.tools} 项能力`, `Connected, ${r.tools} capabilities`]);
  if ($('extForm').hidden || extFormN !== form) { toast(msg); return extReload(); }   // 已经离开这张表单：不动后来的
  extEditId = r.id;
  const same = ['name', 'url', 'token'].every(k => $({ name: 'extName', url: 'extUrl', token: 'extTok' }[k]).value === sent[k]);
  if (!same) { note(L(['上次提交已保存，当前更改尚未保存', 'The last submit was saved; your newer changes aren’t'])); return extLoad(); }   // 新输入留着，未存保护照旧
  ['extName', 'extUrl', 'extTok'].forEach(k => $(k).value = '');
  drDirtySet.delete('drExt');
  extCur = r.id;
  // 没填令牌、对方要授权：直接去浏览器授权，不让人再找按钮
  if (r.need_auth && !sent.token.trim()) { await extLoad(); extForm(false); extRender(); return extAuth(r.id); }
  toast(msg);
  await extLoad(); extForm(false); extRender();
}
async function extRefresh(id) {
  try { const r = await postJ('/api/mcp-servers/refresh', { id }); toast(L([`已连接，可调用 ${r.tools} 项能力`, `Connected, ${r.tools} capabilities`])); } catch (e) { toast(L(['连接失败：', 'Connection failed: ']) + e.message); }
  await extLoad(); extRender();
}
// 浏览器授权（OAuth）：后台注册客户端并打开授权页；授权页跳回囤囤鼠后自动连上，这里每 2 秒看一次，最多 3 分钟
let extAuthT = 0;
async function extAuth(id) {
  let r;
  try { r = await postJ('/api/mcp-servers/oauth', { id }); } catch (e) { return toast(L(['无法授权：', 'Cannot sign in: ']) + e.message); }
  if (!r.opened) openUrl(r.url);
  toast(L(['已在浏览器打开授权页，确认后自动连接', 'Sign-in page opened in your browser; it connects once you confirm']));
  const t0 = Math.floor(Date.now() / 1000) - 5, run = ++extAuthT;
  for (let i = 0; i < 90 && run === extAuthT; i++) {
    await new Promise(f => setTimeout(f, 2000));
    const x = (await extLoad())?.items?.find(s => s.id === id);
    if (x?.oauth && !x.need_auth && x.last?.ok && x.last.at >= t0) {
      toast(L([`已授权，可调用 ${(x.tools || []).length} 项能力`, `Signed in, ${(x.tools || []).length} capabilities`]));
      if ($('drExt').open) extRender();
      return;
    }
  }
}
// 删除不可撤销（令牌一并删除）：按 §14 单项不可撤销，贴边小弹层确认
async function extRemove(id, el) {
  if (!await askPop(el.closest('.ext-row'), { title: L(['删除该服务？', 'Remove this service?']), msg: L(['令牌一并删除', 'Its token is deleted too']), input: false, danger: true, ok: L(['删除', 'Remove']) })) return;
  await postJ('/api/mcp-servers', { id, remove: true }).catch(e => toast(e.message));
  if (extCur === id) extCur = '';
  await extLoad(); extRender();
}
