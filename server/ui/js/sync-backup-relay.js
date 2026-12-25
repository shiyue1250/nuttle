// 多设备同步第一期：几台电脑选同一个文件夹（NAS、网盘同步目录），各自写出新采到的、读入别的电脑的；同步来的不再推送，媒体文件不同步
let sy = null, syErr = '', sySeq = 0, syNameNote = '';
// 读取：首次读取写「正在读取」，失败写原因 + 重试；有上次读到的就留着并标「未更新」；迟到的旧结果不覆盖新一轮
async function syLoad() {
  const seq = ++sySeq;
  syRender();
  let r, e = '';
  try { r = await req('/api/sync'); } catch (x) { e = x.message || String(x); }
  if (seq !== sySeq) return;
  if (r && !r.error) { sy = r; syErr = ''; } else syErr = e || r?.error || L(['读取失败', 'Failed']);
  syRender();
}
async function syOpen() { drOpen('drSync'); await syLoad(); }
async function sySet(b) { try { sy = await postJ('/api/sync', b); } catch (e) { return toast(e.message); } syRender(); }
async function syPick() {
  let p = null;
  try { p = (await postJ('/api/files/pick', { save: true })).path; } catch { p = await askPop($('syPickBtn'), { title: L(['同步文件夹路径', 'Sync folder path']), placeholder: '/Volumes/NAS/nuttle 或 D:\\网盘\\nuttle', ok: L(['保存', 'Save']) }); }
  if (p) sySet({ dir: p });
}
async function syRun(btn) {
  btn.disabled = true;
  try { const r = await postJ('/api/sync/run', {}); sy = r.view; toast(r.last.error || L([`已同步：写出 ${r.last.sent} 条，读入 ${r.last.received} 条`, `Synced: ${r.last.sent} out, ${r.last.received} in`])); } catch (e) { toast(e.message); }
  btn.disabled = false; syRender();
}
// 设备名（81B）：单独保存，只确认发出去的那版；失败把输入留着、就地标「未保存 · 重试」并算未存（关抽屉会问）
async function syNameSave(inp) {
  const v = inp.value;
  if (v === (sy?.name || '')) { syNameNote = ''; drDirtySet.delete('drSync'); return syRender(); }
  let r;
  try { r = await postJ('/api/sync', { name: v }); } catch (e) { syNameNote = L([`名称未保存：${e.message} · `, `Name not saved: ${e.message} · `]); drDirtySet.add('drSync'); return syRender(); }
  sy = r;
  const cur = $('syName')?.value ?? v;
  syNameNote = cur === v ? '' : L(['上次提交已保存，当前更改尚未保存', 'The last submit was saved; your newer changes aren’t']);
  if (cur === v) drDirtySet.delete('drSync');
  syRender();
}
function syRender() {
  const el = $('syBody');
  if (!el) return;
  const retry = `<a class="olink" role="button" tabindex="0" onclick="syLoad()" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a>`;
  // 还没读到过：要么正在读，要么就地写原因 + 重试；依赖状态的「开启 / 立即同步」先藏起来
  if (!sy) { $('syOn').hidden = $('syRunB').hidden = true; return put(el, syErr ? `<div class="wk-err" role="alert">${L(['无法读取同步设置：', 'Couldn’t load sync settings: '])}${esc(syErr)} · ${retry}</div>` : `<p class="sub" aria-busy="true">${L(['正在读取同步设置…', 'Loading sync settings…'])}</p>`); }
  $('syOn').hidden = false;
  const live = $('syName') && { v: $('syName').value, f: document.activeElement === $('syName') };   // 正在改 / 没存上的名字不被重画冲掉
  $('syOn').textContent = sy.on ? L(['关闭同步', 'Turn off']) : L(['开启同步', 'Turn on']);
  $('syOn').className = sy.on ? '' : 'pri'; $('syRunB').hidden = !sy.on;
  // 没选文件夹不能开启
  $('syOn').disabled = !sy.on && !sy.dir; $('syOn').title = $('syOn').disabled ? L(['先选择同步文件夹', 'Choose a sync folder first']) : '';
  // 没开、也没选文件夹时不挂上一次的结果（原来关掉后还一直红字写着几天前的「写不进」）
  const last = sy.last && (sy.on || sy.dir) ? (sy.last.error ? `<span style="color:var(--danger)">${esc(sy.last.error)}</span>` : L([`上次 ${fmtAgo(sy.last.at)}：写出 ${sy.last.sent} 条、读入 ${sy.last.received} 条`, `Last ${fmtAgo(sy.last.at)}: ${sy.last.sent} out, ${sy.last.received} in`])) : L(['尚未同步', 'Not synced']);
  put(el, `
    <div class="dr-sec">${L(['同步文件夹', 'Sync folder'])}</div>
    <div style="display:flex;gap:8px;align-items:center"><span class="sub" style="flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis" translate="no">${esc(sy.dir || L(['未选择', 'Not chosen']))}</span><button class="mini" id="syPickBtn" onclick="syPick()">${sy.dir ? L(['更换', 'Change']) : L(['选择', 'Choose'])}</button></div>
    <div class="dr-sec">${L(['这台设备', 'This device'])}</div>
    <div style="display:flex;gap:8px;align-items:center"><input id="syName" value="${esc(sy.name || '')}" placeholder="${L(['名称，如「办公室电脑」', 'Name, e.g. Office PC'])}" style="flex:1" onchange="syNameSave(this)"><span class="sub" translate="no">${esc(sy.device)}</span></div>
    ${syNameNote ? `<p class="sub" role="status" style="margin:0;color:var(--warn)">${esc(syNameNote)}${/· $/.test(syNameNote) ? `<a class="olink" role="button" tabindex="0" onclick="syNameSave($('syName'))" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a>` : ''}</p>` : ''}
    <p class="sub" style="margin:0">${last}</p>
    <div class="dr-sec">${L(['其他设备', 'Other devices'])}</div>
    ${sy.others.length ? sy.others.map(o => `<div class="sub">${esc(o.name || o.device)} · ${L([`${o.files} 个文件`, `${o.files} files`])}${o.at ? ' · ' + fmtAgo(o.at) : ''}</div>`).join('') : `<p class="sub" style="margin:0">${L(['暂无', 'None'])}</p>`}`);
  if (syErr) { el.insertAdjacentHTML('afterbegin', `<div class="wk-err" role="alert">${L(['未能更新：', 'Couldn’t update: '])}${esc(syErr)}${L(['，以下是上次读到的', ' — showing the last copy'])} · ${retry}</div>`); el._h = null; }   // 有旧内容时刷新失败
  if (live && live.v !== (sy.name || '') && drDirtySet.has('drSync')) { $('syName').value = live.v; if (live.f) $('syName').focus(); }   // 没存上的名字留在框里
}
// 主库备份：每周一份压缩后的主库，放在自选的文件夹。设置行是状态与开关；位置、份数、恢复在抽屉
let bk = null, bkErr = '', bkSeq = 0, bkT = 0;
async function bkLoad() {
  const seq = ++bkSeq;
  let r, e = '';
  try { r = await req('/api/backup'); } catch (x) { e = x.message || String(x); }
  if (seq !== bkSeq) return;
  if (r) bk = r;
  bkErr = e;
  bkRender();
}
function bkOpen() { drOpen('drBk'); bkLoad(); }
async function bkPost(u, b) {
  ++bkSeq;   // 还在路上的旧读数不盖掉这次的结果
  try { bk = await postJ('/api/backup' + u, b); bkErr = ''; } catch (e) { toast(e.message); }
  bkRender();
}
const bkRun = () => bkPost('/run');
const bkOn = on => on && !bk.dir ? bkPick(true) : bkPost('', { on });   // 没选过位置：先选，选好就开
async function bkPick(on) {
  let dir = null;
  try { dir = (await postJ('/api/files/pick', { save: true })).path; } catch { dir = await askPop(null, { title: L(['备份位置', 'Backup location']), placeholder: L(['D:\\备份', 'D:\\Backup']), ok: L(['保存', 'Save']) }); }
  if (dir) bkPost('', on ? { dir, on } : { dir });
}
async function bkRestore(i) {
  const x = bk.list[i], at = dsTime(x.at);
  if (await askPop(null, { title: x.before ? L([`换回 ${at} 的主库？`, `Switch back to the database of ${at}?`]) : L([`恢复到 ${at}？`, `Restore to ${at}?`]), input: false, danger: true, ok: x.before ? L(['换回', 'Switch back']) : L(['恢复', 'Restore']),
    msg: L(['当前主库会保留，可以换回；应用将重启，进行中的会话会停止', 'The current database is kept, so you can switch back; Nuttle restarts and running sessions stop']) }) === null) return;
  const p = postJ('/api/backup/restore', { name: x.name });
  bkT = setTimeout(bkLoad, 300);   // 解压要几十秒，进度照常显示
  try { await p; toast(L(['正在重启…', 'Restarting…'])); } catch (e) { toast(e.message); bkLoad(); }
}
async function bkForget(i) {
  const { name } = bk.list[i];
  if (await askPop(null, { title: L(['删除恢复前的主库？', 'Delete the database from before the restore?']), msg: L(['删除后无法换回', 'You can’t switch back afterwards']), input: false, danger: true, ok: L(['删除', 'Delete']) }) !== null) bkPost('/forget', { name });
}
function bkRender() {
  clearTimeout(bkT);
  const link = (t, js) => `<a class="olink" role="button" tabindex="0" onclick="${js}" onkeydown="keyAct(event,this)">${t}</a>`, again = L(['重试', 'Retry']);
  if (!bk) {
    if (!bkErr) return;
    put($('bkSum'), `<span class="stt bad" title="${esc(bkErr)}">${L(['读取失败', 'Couldn’t load'])}</span> ${link(again, 'bkLoad()')}`); put($('bkAct'), '');
    return put($('bkBody'), `<div class="wk-err" role="alert">${L(['无法读取备份设置：', 'Couldn’t load backup settings: '])}${esc(bkErr)} · ${link(again, 'bkLoad()')}</div>`);
  }
  if (bk.run && !bkErr) bkT = setTimeout(bkLoad, 1000);
  const p = bk.run?.p, now = bk.run && L({ check: ['正在检查主库', 'Checking the database'], write: [`正在写入 ${p}%`, `Writing ${p}%`], verify: [`正在核对 ${p}%`, `Verifying ${p}%`], restore: [`正在恢复 ${p}%`, `Restoring ${p}%`] }[bk.run.k]);
  const last = bk.last, bad = !bk.run && last?.error && oneLang(last.error);
  put($('bkSum'), bkErr ? `<span class="stt warn" title="${esc(bkErr)}">${L(['状态未更新', 'Status not refreshed'])}</span> ${link(again, 'bkLoad()')}`
    : now ? `<span class="stt on busy">${now}</span>` : bk.on && bad ? `<span class="stt bad" title="${esc(bad)}">${L(['备份失败', 'Backup failed'])}</span> ${link(again, 'bkRun()')}`
    : `<span class="sub">${bk.on && last?.bytes ? L([`上次 ${fmtAgo(last.at)} · ${fmtBytes(last.bytes)}`, `Last ${fmtAgo(last.at)} · ${fmtBytes(last.bytes)}`]) : L([`预计占用 ${fmtBytes(bk.est * bk.keep)}`, `Takes about ${fmtBytes(bk.est * bk.keep)}`])}</span>`);
  put($('bkAct'), `<button class="mini" onclick="bkOpen()">${L(['管理', 'Manage'])}</button>${dvaSw(bk.on, `bkOn(${!bk.on})`).replace('role="switch"', `role="switch" aria-label="${L(['主库备份', 'Database backup'])}"`)}`);
  $('bkNow').disabled = !!bk.run || !bk.dir; $('bkNow').textContent = now || L(['立即备份', 'Back up now']);
  put($('bkBody'), `${bad ? `<div class="wk-err" role="alert">${esc(bad)}</div>` : ''}<div class="dr-grp">
    <div class="ml-row"><div class="ml-main"><b translate="no" style="white-space:normal;overflow-wrap:anywhere">${bk.dir ? esc(bk.dir) : L(['未选择位置', 'No location chosen'])}</b>${bk.free == null ? '' : `<span class="sub">${L([`可用 ${fmtBytes(bk.free)}`, `${fmtBytes(bk.free)} free`])}${bk.same ? ` · <span style="color:var(--warn)">${L(['与主库在同一个盘', 'same disk as the database'])}</span>` : ''}</span>`}</div><button class="mini" onclick="bkPick()">${bk.dir ? L(['更改', 'Change']) : L(['选择', 'Choose'])}</button></div>
    <div class="set-row"><span class="set-k">${L(['保留份数', 'Copies kept'])}</span><span class="set-v sub">${L([`共约 ${fmtBytes(bk.est * bk.keep)}`, `about ${fmtBytes(bk.est * bk.keep)} in total`])}</span><span class="seg" translate="no">${[1, 2, 4, 8].map(n => `<button class="${n === bk.keep ? 'act' : ''}" aria-pressed="${n === bk.keep}" onclick="bkPost('',{keep:${n}})">${n}</button>`).join('')}</span></div></div>
    <div class="dr-sec">${L(['已有备份', 'Existing copies'])}</div>
    <div class="ml-list">${bk.list.map((x, i) => `<div class="ml-row"><div class="ml-main"><b>${x.before ? L(['恢复前的主库', 'Database before the restore']) : dsTime(x.at)}</b><span class="sub">${x.before ? dsTime(x.at) + ' · ' : ''}${fmtBytes(x.bytes)}${x.before || x.own ? '' : x.away ? L([' · 其他电脑', ' · another computer']) : L([' · 本机其他安装', ' · another install on this computer'])}</span></div>
      ${x.before ? `<button class="mini danger-t" ${bk.run ? 'disabled' : ''} onclick="bkForget(${i})">${L(['删除', 'Delete'])}</button>` : ''}<button class="mini" ${bk.run ? 'disabled' : ''} onclick="bkRestore(${i})">${x.before ? L(['换回', 'Switch back']) : L(['恢复', 'Restore'])}</button></div>`).join('') || `<p class="sub" style="margin:0">${L(['暂无', 'None yet'])}</p>`}</div>`);
}
// 云端 AI 的本地数据中继：云端的 AI 够不着这台电脑，打开后囤囤鼠主动连到官网中继，云端 AI 用地址 + 密钥经中继读本机 MCP
let rl = null, rlErr = '', rlSeq = 0;
// 读取：失败不再空白、也不再静默留着旧的「在线」；迟到的旧一轮不覆盖
async function rlLoad() {
  const seq = ++rlSeq;
  let r, e = '';
  try { r = await req('/api/relay'); } catch (x) { e = x.message || String(x); }
  if (seq !== rlSeq) return;
  if (r && !r.error) { rl = r; rlErr = ''; } else rlErr = e || r?.error || L(['读取失败', 'Failed']);
  rlRender();
}
async function rlRenew() {
  if (await askPop(null, { title: L(['更换地址与密钥？', 'Change the address and key?']), msg: L(['旧地址与密钥立即失效，所有云端 AI 需重填', 'The old address and key stop working; every cloud AI must be updated']), input: false, danger: true, ok: L(['更换', 'Change']) }) !== null) rlSet({ on: true, renew: true });
}
async function rlSet(b) {
  try { rl = await postJ('/api/relay', b); } catch (e) { return toast(e.message); }
  rlRender();
  if (rl.on) setTimeout(rlLoad, 2500);   // 连上要一两秒
}
function rlRender() {
  const retry = `<a class="olink" role="button" tabindex="0" onclick="rlLoad()" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a>`;
  if (!rl) {   // 从没读到过：设置行与抽屉都写原因 + 重试，不画开关（不知道开没开）
    if (!rlErr) return;
    put($('rlSum'), `<span class="stt bad" title="${esc(rlErr)}">${L(['读取失败', 'Couldn’t load'])}</span> ${retry}`); put($('rlAct'), '');
    return put($('rlBody'), `<div class="wk-err" role="alert">${L(['无法读取云端 AI 设置：', 'Couldn’t load cloud AI settings: '])}${esc(rlErr)} · ${retry}</div>`);
  }
  const st = rlErr ? `<span class="stt warn" title="${esc(rlErr)}">${L(['状态未更新', 'Status not refreshed'])}</span> ${retry}`   // 有旧值但刷新失败：不把缓存的「在线」当现在的事实
    : !rl.on ? `<span class="sub">${L(['未开启', 'Off'])}</span>` : rl.flaky ? `<span class="stt warn">${L(['连接不稳定', 'Unstable'])}</span>` : rl.online ? `<span class="stt on">${L(['在线', 'Online'])}</span>`
    : rl.error?.includes('登录') ? `<button class="mini" onclick="loginPop().then(() => setTimeout(rlLoad, 2500))">${L(['登录', 'Sign in'])}</button>`
    : rl.error ? `<span class="stt bad" title="${esc(rl.error)}">${L(['未连接', 'Not connected'])}</span>` : `<span class="stt warn">${L(['连接中…', 'Connecting…'])}</span>`;
  put($('rlSum'), st);
  put($('rlAct'), `${rl.on ? `<button class="mini" onclick="drOpen('drRelay')">${L(['管理', 'Manage'])}</button>` : ''}
    <span class="track${rl.on ? ' on' : ''}" role="switch" aria-checked="${rl.on}" tabindex="0" onclick="rlSet({on:${!rl.on}})" onkeydown="if(event.key===' '||event.key==='Enter'){event.preventDefault();this.click()}"><span class="knob"></span></span>`);
  if (!rl.on) { if ($('drRelay').open) drClose('drRelay'); return; }
  // 一小时断开 ≥ 4 次（relay.rs FLAKY）：多半是 Clash 等代理把 nuttle.dev 分到了海外节点，给出直连规则（本机实测，改直连后恢复）
  put($('rlBody'), `${rlErr ? `<div class="wk-err" role="alert">${L(['未能更新：', 'Couldn’t update: '])}${esc(rlErr)}${L(['，以下是上次读到的', ' — showing the last copy'])} · ${retry}</div>` : ''}${rl.error && !rl.online ? `<p class="sub" style="margin:0;color:var(--danger)">${esc(rl.error)}</p>` : ''}
    ${rl.flaky ? `<p class="sub" style="margin:0;color:var(--warn)">${L([`1 小时内断开 ${rl.drops} 次；用 Clash 等代理时，将 nuttle.dev 设为直连：`, `Dropped ${rl.drops}× in an hour. With a proxy like Clash, send nuttle.dev direct:`])}</p>
    <div class="snip"><pre id="rlRule" translate="no">DOMAIN-SUFFIX,nuttle.dev,DIRECT</pre><button class="mini" onclick="cp('rlRule',this)">${L(['复制', 'Copy'])}</button></div>` : ''}
    <div class="dr-grp"><div class="dr-kv"><span class="sub">${L(['MCP 地址', 'MCP URL'])} <button type="button" class="qm" data-tip="${esc(L(['填入云端 AI 的「远程 MCP / 连接器」', 'Paste into the cloud AI’s remote MCP / connector']))}">?</button></span>
    <div class="snip"><pre id="rlUrl">${esc(rl.url)}</pre><button class="mini" onclick="cp('rlUrl',this)">${L(['复制', 'Copy'])}</button></div></div>
    <div class="dr-acts"><button class="mini" onclick="rlRenew()">${L(['更换地址与密钥', 'New URL and key'])}</button></div></div>
    ${rl.old_relay ? `<p class="sub" style="margin:0;color:var(--warn)">${L(['官网中继待升级：新加的云端 AI 暂不可用', 'The relay needs an update: new cloud AIs can’t connect yet'])}</p>` : ''}
    ${(rl.clients || []).map(rlClient).join('')}
    <div class="dr-acts"><button class="mini" onclick="rlAdd()">${L(['＋ 添加云端 AI', '+ Add a cloud AI'])}</button></div>`);
}
// 每个云端 AI 一把密钥：各自的档位、范围、最近访问；默认那把不能删（「更换地址与密钥」连它一起换）
const rlShown = new Set();
function rlClient(c) {
  const q = `'${esc(c.id)}'`, show = rlShown.has(c.id);
  const seg = (k, opts) => `<div class="seg" style="justify-self:start;align-self:flex-start">${opts.map(([v, t]) => `<button class="${c[k] === v ? 'act' : ''}" onclick="rlSet({client:${q},${k}:'${v}'})">${t}</button>`).join('')}</div>`;
  return `<div class="dr-sec">${c.id ? esc(c.name) : L(['默认', 'Default'])}</div><div class="dr-grp"><div class="dr-kv">
    <span class="sub">${L(['密钥', 'Key'])} <button type="button" class="qm" data-tip="${esc(L(['放在请求头 Authorization: Bearer <密钥>；地址相同，以密钥区分云端 AI', 'Send as header Authorization: Bearer <key>; the URL is shared and the key tells which cloud AI it is']))}">?</button></span>
    <div class="snip"><pre>${show ? esc(c.key) : '•'.repeat(24)}</pre><button class="mini" onclick="rlShown.has(${q})?rlShown.delete(${q}):rlShown.add(${q});rlRender()">${show ? L(['隐藏', 'Hide']) : L(['显示', 'Show'])}</button><button class="mini" onclick="navigator.clipboard.writeText(rl.clients.find(x=>x.id===${q}).key).then(()=>okMark(this,L(['已复制','Copied'])))">${L(['复制', 'Copy'])}</button></div></div>
    <div class="dr-kv" style="flex-flow:row wrap;align-items:center">${seg('level', [['pieces', L(['读 + 写成品', 'Read + pieces'])], ['full', L(['完全信任', 'Full trust'])]])}<button type="button" class="qm" data-tip="成品：左侧「成品」页中的报告、草稿与文章。读 + 写成品＝可读取数据，并可在成品中新建内容、修改由其创建的成品；不能修改你撰写的成品与其他数据" data-tip-en="Pieces: the reports, drafts and articles on the Pieces page. Read + pieces = read everything, plus create pieces and edit the ones it created; can't touch yours or other data">?</button>${c.level === 'full' ? `<span class="sub">${L(['可改成品、映射卡等；下载与导出仅限本机', 'Can change pieces, mappings…; downloads and exports stay local'])}</span>` : ''}</div>
    <div class="ml-row"><div class="ml-main"><b>${L(['包含微信聊天', 'Include WeChat chats'])}</b><span class="sub">${c.scope === 'all' ? L(['经官网服务器转发', 'Relayed via nuttle.dev']) : L(['关闭后无法读取微信聊天及其项目条目', 'Off: no WeChat chats or their projects'])}</span></div>${dvaSw(c.scope === 'all', `rlSet({client:${q},scope:'${c.scope === 'all' ? 'no_wechat' : 'all'}'})`)}</div>
    <div class="ml-row" style="flex-direction:column;align-items:stretch;gap:6px"><span class="sub">${L(['最近访问', 'Recent access'])}</span>
    ${c.calls?.length ? c.calls.slice(0, 5).map(x => `<div class="sub" style="display:flex;gap:8px"><span style="flex:none">${fmtAgo(x.ts)}</span><code translate="no" style="flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis">${esc(x.tool)}</code>${x.ok ? '' : `<span style="color:var(--danger)" title="${esc(x.err || '')}">${L(['被挡 / 出错', 'Blocked / failed'])}</span>`}</div>`).join('') : `<p class="sub" style="margin:0">${L(['暂无', 'None yet'])}</p>`}</div>
    ${c.id ? `<div class="dr-acts"><button class="mini" onclick="rlDrop(${q},true)">${L(['换密钥', 'New key'])}</button><button class="mini danger-t" onclick="rlDrop(${q},false)">${L(['删除', 'Remove'])}</button></div>` : ''}</div>`;
}
// 添加云端 AI：失败不丢名字——同一个弹窗带着原名和原因再打开，可直接重试；成功才算完。
// 每次添加各自编号：在途时又开了一次添加，旧结果只提示、不在新弹窗上弹回来
let rlAddSeq = 0;
async function rlAdd(name = '', err = '') {
  const seq = ++rlAddSeq;
  const n = await ask({ title: L(['添加云端 AI', 'Add a cloud AI']), msg: (err ? L([`未添加：${err}。可直接重试。\n`, `Not added: ${err}. Try again.\n`]) : '') + L(['默认只读、不含微信聊天', 'Read-only by default; no WeChat chats']),
    value: name, placeholder: L(['名字，如「云端开发机」「Grok Bot」', 'A name, e.g. Cloud dev box']), ok: err ? L(['重试', 'Retry']) : L(['添加', 'Add']) });
  if (!n?.trim()) return;   // 取消 / 空名不提交
  let r;
  try { r = await postJ('/api/relay', { add: n.trim() }); } catch (e) { return seq === rlAddSeq ? rlAdd(n, e.message) : toast(L([`「${n.trim()}」未添加：${e.message}`, `“${n.trim()}” wasn’t added: ${e.message}`])); }
  rl = r; rlErr = ''; rlRender();
  if (seq !== rlAddSeq) toast(L([`已添加「${n.trim()}」`, `Added “${n.trim()}”`]));
  if (rl.on) setTimeout(rlLoad, 2500);
}
async function rlDrop(id, renew) {
  const r = await ask({ danger: true, title: renew ? L(['更换密钥？', 'Change the key?']) : L(['删除该云端 AI？', 'Remove this cloud AI?']), msg: renew ? L(['旧密钥立即失效，需在该 AI 填入新密钥', 'The old key stops working; put the new one into that AI']) : L(['它的密钥立即失效', 'Its key stops working at once']), input: false, ok: renew ? L(['换一把', 'New key']) : L(['删除', 'Remove']) });
  if (r !== null) rlSet(renew ? { renew_client: id } : { remove: id });
}
