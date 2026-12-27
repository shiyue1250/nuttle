// 手机：生成配对二维码 → 手机扫码打开官网上的对话页 → 两边显示同一个 4 位核对码；
// Claude Code 带开发标志启动后，手机发的话进会话、回复回到手机
let phT = 0;
// 读取：保留上次读到的设备列表；从没读到过才写失败 + 重试，有旧列表标「未更新」；迟到旧一轮不算
let ph = null, phErr = '', phSeq = 0;
async function phLoad() {
  const seq = ++phSeq;
  let x, e = '';
  try { x = await req('/api/phone'); if (x?.error) throw new Error(x.error); } catch (y) { e = y.message || String(y); }
  if (seq === phSeq) { if (e) phErr = e; else { ph = x; phErr = ''; } }
  const r = ph, n = r && (r.phones || []).length;
  put($('phSum'), !r ? `<span class="sub">${errTiny(phErr, 'phLoad()')}</span>` : phErr ? `<span class="sub">${L(['未更新', 'Not refreshed'])}</span>` : n ? esc(L([`App 已配 ${n} 部`, `App: ${n} paired`]))
    : r.pairing ? `<span class="sub">${L(['等手机扫码', 'Waiting for the phone'])}</span>` : `<span class="sub">${L(['未开', 'Off'])}</span>`);
  if ($('drPhone').open) phRender(r);
  return r;
}
// 手机 App：配一部 → 二维码（10 分钟）→ App 扫码 → 每部一行，刚配上时显示核对码
function phApp(r) {
  // 上一次没配上的原因（版本对不上）
  const err = r.pair_err ? `<p class="sub danger-t" style="margin:0">${esc(r.pair_err)}</p>` : '';
  return err + phAppBody(r);
}
function phAppBody(r) {
  if (r.pairing) {
    const left = Math.max(0, r.pairing.expires - Date.now() / 1000), mm = Math.floor(left / 60), ss = String(Math.floor(left % 60)).padStart(2, '0');
    return `<div class="ph-qr">${r.pairing.qr || ''}</div><p class="sub" style="margin:0">${L([`用囤囤鼠 App 扫码，10 分钟内有效 · 还剩 ${mm}:${ss}`, `Scan with the Nuttle app within 10 minutes · ${mm}:${ss} left`])}</p>
      <div><button class="mini" onclick="phPairCancel(this)">${L(['取消', 'Cancel'])}</button></div>`;
  }
  const os = { ios: 'iOS', android: L(['安卓', 'Android']) };
  const rows = (r.phones || []).map(p => `<div class="ml-row"><div class="ml-main"><b>${esc(p.name)}</b><span class="sub">${esc([os[p.platform] || p.platform, p.on ? L(['在线', 'Online']) : p.seen ? L([fmtAgoCn(p.seen, '在线'), `Seen ${fmtAgo(p.seen)}`]) : '', p.code ? L([`核对码 ${p.code}`, `Code ${p.code}`]) : ''].filter(Boolean).join(' · '))}</span></div>
      <details class="more"><summary aria-label="${L(['更多操作', 'More'])}">⋯</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false"><button class="ghost danger-t" onclick="phRevoke(${jsq(p.id)}, ${jsq(p.name)}, this)">${L(['收回', 'Revoke'])}</button></div></details></div>`).join('');
  if (rows) return rows + `<div style="margin-top:10px"><button class="pj-add" onclick="phPair(this)">${L(['＋ 配对手机', '+ Pair a phone'])}</button></div>`;
  return `<p class="sub" style="margin:0">${L(['用囤囤鼠 App 在手机上开会话、看进度、批准操作', 'Use the Nuttle app to start chats, follow progress and approve actions from your phone'])}</p>
    <div><button class="mini pri" onclick="phPair(this)">${L(['配对手机', 'Pair a phone'])}</button></div>`;
}
function phRender(r) {
  clearTimeout(phT);
  const retry = `<a class="olink" role="button" tabindex="0" onclick="phLoad()" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a>`;
  if (!r) return put($('phBody'), phErr ? `<div class="wk-err" role="alert">${L(['无法读取手机设置：', 'Couldn’t load phone settings: '])}${esc(phErr)} · ${retry}</div>` : tmLoadingState());
  phT = setTimeout(phLoad, r.pairing ? 3000 : 15000);
  put($('phBody'), (phErr ? `<div class="wk-err" role="alert">${L(['未能更新：', 'Couldn’t update: '])}${esc(phErr)}${L(['，以下是上次读到的', ' — showing the last copy'])} · ${retry}</div>` : '') + phApp(r));
}
async function phOpen() { drOpen('drPhone'); phRender(await phLoad()); }
// 项目会话：登记项目 → 手机上在这些目录里开 Claude Code / Codex；电脑上答请求、接着干
let agData = null;
const AG_NAME = { pi: 'Pi', claude: 'Claude Code', codex: 'Codex' };
// 装了的各家（别家走 ACP、可自定义），名字以后端给的为准
const agName = id => ((agData && agData.agents) || []).find(a => a.id === id)?.name || AG_NAME[id] || id;
const agShort = id => agName(id).replace(/\s*[（(].*$/, '');   // 「Gemini（Antigravity）」并排选时只写前半
const agMore = items => `<details class="more"><summary aria-label="${L(['更多操作', 'More'])}">⋯</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false">${items}</div></details>`;
const agSet = r => {
  agData = r; sesAt = Date.now(); sideRender();
  // 停在项目页、看板时，那里的会话状态也跟着变（正在拖卡片时不动它）
  if (view === 'pj' && pj) pjRender(); else if (view === 'wk' && bdPg[wkCur] && !['done', 'rp'].includes(bdMode[wkCur]) && !bdEl()?.classList.contains('drag')) bdRender(bdEl(), wkCur);
  return r;
};
const agSetFrom = async () => agSet(await req('/api/agent'));
const agLoad = () => agSetFrom().catch(() => agData);   // 没读到就留着上一份
const agPj = id => agData?.projects?.find(p => p.id === id)?.name || '';   // 目录登记的编号 → 项目名
// 各家 AI 用它们自己的标志（图形在 shell.html 顶上）；认不出的一家写名字的头一个字
const agMark = (id, size = 16) => {
  const k = id === 'antigravity' || /gemini/i.test(agName(id)) ? 'gemini' : id;
  return ['claude', 'codex', 'gemini', 'pi'].includes(k) ? `<svg class="px" width="${size}" height="${size}" aria-hidden="true"><use href="#ag-${k}"/></svg>` : `<b class="px px-l" style="--s:${size}px" aria-hidden="true">${esc([...String(agName(id) || '?')][0].toUpperCase())}</b>`;
};
// 囤囤鼠 Bot 自己的标志：像素橡果，每个字符一格（c 帽、n 果）
const nutMark = size => `<svg class="px" width="${size}" height="${size}" viewBox="0 0 7 7" shape-rendering="crispEdges" aria-hidden="true">${['...c...', '.ccccc.', 'ccccccc', '.nnnnn.', '.nnnnn.', '..nnn..', '...n...'].map((l, y) => l.replace(/([cn])\1*|\.+/g, (m, c, x) => c ? `<rect x="${x}" y="${y}" width="${m.length}" height="1" fill="var(--${c === 'c' ? 'cap' : 'nut'})"/>` : '')).join('')}</svg>`;
