// ── 囤囤鼠 Bot 对话：时间线 = 原有产出 + 对话（新的在下）；工具调用只显示一行「已查：…」；会改动数据的就地批准 ──
let bc = null, bcBusy = false, bcExt = null, bcLlm = null, bcMore = null, bcRemote = false, bcRemoteT = 0;
let bcErr = '', bcGen = 0;   // 对话没读到的原因；一次没读到，已经画着的对话留着
let bcLimit = 200;   // 往上翻到头时可以再取更早的（对话记录一直留在本机）
let bcOlder = false;   // 「新对话」之前的记录默认不显示，点「更早的对话」才带出来
async function bcEarlier() { const at = feedAt($('bcFeed'), 1); if (!bcOlder) bcOlder = true; else bcLimit += 400; await bcLoad(); renderBots(); feedTo($('bcFeed'), at); }
let bcPend = null;
// quick：定时看后端忙完没有，只取对话（插件、模型不会自己变）
async function bcLoad(quick) {
  const sample = smp, generation = teamPageGeneration;
  let why = '';
  const data = await Promise.all(['/api/bot/chat?limit=' + bcLimit, ...(quick && bcMore ? [] : ['/api/mcp-servers', '/api/llm', '/api/llm/more'])].map((u, i) => req(u).catch(e => { if (!i) why = e.message; return null; })));
  if (smp !== sample || generation !== teamPageGeneration) return;
  bc = data[0] || (bcGen === generation ? bc : null); bcGen = generation; bcErr = why;
  if (data.length > 1) { bcExt = data[1] || bcExt; bcLlm = data[2] || bcLlm; bcMore = data[3] || bcMore; }
  // 别处发起的（另一个窗口、手机、接口）：界面只看不管，每 3 秒问一次，后端忙完就关掉「正在囤…」；自己发的由发送流程开关
  // 自己刚发、后端还没存下的那句：这次取回来的记录里没有就补上（从首页「交给 Bot」过来时，进页面的取数会把先画的这句盖掉）
  if (bcPend && bc?.items && !bc.items.some(x => x.role === 'user' && x.at >= bcPend.at - 2 && x.msg?.content === bcPend.msg.content)) bc.items.push(bcPend);
  if (bc?.busy && !bcBusy) bcRemote = true;
  if (bc?.busy) { bcBusy = true; if (bcRemote) { clearTimeout(bcRemoteT); bcRemoteT = setTimeout(() => view === 'bot' && bcLoad(true).then(renderBots), 3000); } }
  else if (bcRemote) { bcRemote = false; bcBusy = false; }
  if (!sk) skLoad().then(() => view === 'bot' && renderBots());   // 技能名（回答上的标签、「/」列表）
}
// 回答：简易 Markdown + 链接（nuttle: 打开详情，http(s) 打开原网页）
// 「| a | b |」连续的行渲染成表格；只有数字（含 万 / w / k / %）的列右对齐
function bcTable(lines) {
  const rows = bcRows(lines);
  if (!rows.length) return '';
  const [head, ...body] = rows;
  const num = head.map((_, i) => body.length && body.every(r => /^[\d.,\s]*(万|w|W|k|K|%)?$/.test(r[i] || '') && (r[i] || '').trim()));
  // 列宽跟着字走（1.1 = 右边留白）：最长那格不到 9 个字就不让它折行，更长的由浏览器按比例分。
  // 列多、合起来超过正文宽（48 个字）时，长的那几列一起收窄；旁边开着侧栏、正文更窄时再按实际宽度收（cqw）。收到 6 个字还放不下才横着滚
  const wide = head.map((h, i) => 1.1 + Math.max(...rows.map(r => [...(r[i] || '').replace(/\*\*|`/g, '')].reduce((n, c) => n + (c > '\u2e80' ? 1 : .6), 0))));
  let cap = 9;
  while (cap > 6 && wide.reduce((n, w) => n + Math.min(cap, w), 0) > 48) cap -= .5;
  // 只写着「达标 / 通过 / 未达标…」的格子：前面一格颜色，一眼看出哪几项没过
  const st = c => c.length < 12 && (/^(达标|通过|已上线|已完成|完成|成功|是|✅.*|pass(ed)?|done|yes)$/i.test(c) ? 'run' : /^(部分.*|待定|待确认|进行中|⏰.*|partial|pending|in progress)$/i.test(c) ? 'wait' : /^(未达标|未通过|失败|否|❌.*|fail(ed)?|no)$/i.test(c) ? 'bad' : '');
  const td = (c, i, tag) => tag === 'td' && st(c) ? `<td><span class="td-st"><i class="sq ${st(c)}"></i>${bcInl(c.replace(/^[✅❌⏰]\s*/, ''))}</span></td>` : `<${tag}${num[i] ? ' class="num"' : ''}${tag === 'th' ? ` style="min-width:clamp(${Math.min(6, wide[i]).toFixed(1)}em,${(100 / head.length).toFixed(1)}cqw,${Math.min(cap, wide[i]).toFixed(1)}em)"` : ''}>${bcCell(c, tag === 'td' ? head[i] : '')}</${tag}>`;
  return `<div class="bc-tw"><table class="bc-tbl"><thead><tr>${head.map((c, i) => td(c, i, 'th')).join('')}</tr></thead><tbody>${body.map(r => `<tr>${head.map((_, i) => td(r[i] || '', i, 'td')).join('')}</tr>`).join('')}</tbody></table></div>`;
}
// 回答排版第六版（与手机 mobile/src/app/md.ts 同一套写法）：「## 组 · 22 条」「### 话题 · 9 条 · @你」标题右边一列与小标
const BC_WHEN = /^(\d{1,2}:\d{2}([–-]\d{1,2}:\d{2})?|\d{1,2}-\d{1,2}( \d{1,2}:\d{2})?|今天|昨天)( 前后)?$/, BC_CNT = /^\d+ ?(条|人发言|人|个|次|项)$/;
const bcInl = s => mdInl(esc(s));
// 「> 张三：原话」画成谁说的；「> 说明：…」这类冒号前是个标签，按普通引用
const BC_LB = /^(说明|注|备注|注意|提示|提醒|结论|原因|建议|示例|例|例如|重要|警告|来源|参考|总结|补充|https?|note|tip|warning|important|example)$/i;
function bcV6Head(lv, s) {
  const [t, ...p] = s.split(/\s+·\s+/);
  const tags = [], right = [], rest = [];
  for (const x of p) (x === '@你' || x === '关注的人' ? tags : BC_WHEN.test(x) || BC_CNT.test(x) ? right : rest).push(x);
  return `<div class="${lv === 2 ? 'v6-g' : 'v6-i'}"><span class="v6-t">${bcInl(t)}${tags.map(x => `<em class="v6-tag">${esc(x)}</em>`).join('')}${rest.map(x => `<em class="v6-chip">${esc(x)}</em>`).join('')}</span><span class="v6-r">${esc(right.join(' · '))}</span></div>`;
}
function bcMd(s) {
  const parts = [], cards = [];
  let buf = [], tbl = [], at = null;
  const fen = mdFence();
  const flushTxt = () => { if (tbl.length) parts.push(bcTable(tbl)); if (buf.length) parts.push(mdLite(buf.join('\n'))); tbl = []; buf = []; };
  // 「@你」块：程序拼的「**@你 · N · 群名**」+「- 谁 · 几点 · 原话」，缩进的「- 你 … 回：」= 你回过（整行变淡、带你回的那句）
  const flushAt = () => {
    if (!at) return;
    parts.push(`<div class="v6-at"><div class="v6-ath"><b>${L(['@你', '@you'])}</b> ${esc(at.n)}${at.where ? ` · ${esc(at.where)}` : ''}</div>${at.rows.map(r => `<div class="v6-atr${r.re ? ' done' : ''}"><span class="v6-who">${esc(r.who)}</span><span class="v6-said">${bcInl(r.said)}</span><span class="v6-r">${esc(r.when)}</span>${r.re ? `<div class="v6-re">${bcInl(r.re)}</div>` : ''}</div>`).join('')}</div>`);
    at = null;
  };
  const flush = () => { flushAt(); flushTxt(); };
  for (const line of bcLay(String(s || ''), cards).split('\n')) {
    const t = line.trim();
    let m;
    if (line[0] === '\x01') { flush(); const c = cards[+line.slice(1)]; parts.push(typeof c === 'string' ? c : bcShelf(c)); continue; }
    // 代码块里的行原样留给 mdLite（原来块里的「### 标题」「> 引用」「| 表格 |」会被当成正文，把一个代码块拆成几截，复制按钮只拿得到第一截）
    const k = fen(line);
    if (k) { if (k === 1) { flushAt(); if (tbl.length) { parts.push(bcTable(tbl)); tbl = []; } } buf.push(line); continue; }
    if ((m = t.match(/^\*{0,2}@你 · (\d+)(?: · (.+?))?\*{0,2}$/))) { flush(); at = { n: m[1], where: m[2] || '', rows: [] }; continue; }
    if (at && /^-\s/.test(t)) {
      const x = t.replace(/^-\s+/, '');
      if (/^\s{2,}-/.test(line) && /^你/.test(x) && at.rows.length) { at.rows[at.rows.length - 1].re = x; continue; }
      const [who, when, ...said] = x.split(/\s+·\s+/);
      at.rows.push(said.length ? { who, when, said: said.join(' · ') } : { who: '', when: '', said: x });
      continue;
    }
    flushAt();
    if ((m = t.match(/^(#{2,3})\s+(.+)$/))) { flushTxt(); parts.push(bcV6Head(m[1].length, m[2])); continue; }
    if ((m = t.match(/^>\s*([^：:「」*\s]{1,12})[：:]\s*(.+)$/)) && !BC_LB.test(m[1])) { flushTxt(); parts.push(`<div class="v6-q"><i class="v6-av">${esc([...m[1]][0])}</i><span><b class="v6-who">${esc(m[1])}</b>${bcInl(m[2])}</span></div>`); continue; }
    if ((m = t.match(/^—{1,2}\s*(.+)$/))) { flushTxt(); parts.push(`<div class="v6-by">${bcInl(m[1])}</div>`); continue; }
    if (/^(已查 \d+ \S+ · 截至|Checked \d+ \S+ · as of)/i.test(t)) { flushTxt(); parts.push(`<div class="v6-done">${esc(t)}</div>`); continue; }
    if (/^\s*\|.*\|\s*$/.test(line)) { if (buf.length) { parts.push(mdLite(buf.join('\n'))); buf = []; } tbl.push(line); }
    else { if (tbl.length) { parts.push(bcTable(tbl)); tbl = []; } buf.push(line); }
  }
  flush();
  // 代码照原样：命令里的网址要能整段复制，不换成「原文 ↗」
  const code = [];
  const html = parts.join('').replace(/<(pre|code)\b[\s\S]*?<\/\1>/g, x => `\x03${code.push(x) - 1}\x03`).replace(/\[([^\]]+)\]\(((?:nuttle(?:@[0-9a-f]+)?:|https?:\/\/)[^)\s]+)\)/g, (_, t, u) => {
    if (u.startsWith('nuttle')) {
      // nuttle@<设备>:… 是另一台电脑上的（AI 经设备互访查回来的），点了去那台读
      const dv = u.match(/^nuttle@([0-9a-f]+):/)?.[1], [p, k, ...id] = u.slice(u.indexOf(':') + 1).split('/');
      // 只认本机的平台 / 类型写法；模型给外部内容编的 nuttle: 链接（如「nuttle:生财有术/帖子/…」）点了也打不开，按普通文字显示
      if (!/^[a-z0-9-]+$/.test(p) || !/^[a-z_-]+$/.test(k) || !id.length) return t;
      return `<a onclick='citeOpen();openThread(${esc(JSON.stringify({ platform: p, kind: k, id: id.join('/'), ...(dv ? { device: dv } : {}) }))})'>${t}</a>`;
    }
    return extLink(u.replace(/&amp;/g, '&'), t);
  // 没写成 [标题](地址) 的裸网址也能点：显示成「原文 ↗」，悬停看完整地址（正文已整体转义过，& 先还原）
  }).replace(/(^|[\s（(：:，,]|<p>|<li[^>]*>)(https?:\/\/[^\s<）)，,]+)/g, (_, pre, u) => pre + extLink(u.replace(/&amp;/g, '&'), L(['原文 ↗', 'Source ↗'])))
    // 本机文件 [名字](file:///… 或 盘符 / 目录路径)：正文已整体转义过，先还原再取路径
    .replace(/!?\[([^\]\n]*)\]\(((?:file:\/\/|[A-Za-z]:[\\/]|~?\/|\.{1,2}\/)[^)\n]*|[^)\s:]+\.[A-Za-z0-9]{1,8}(?::\d+)*)\)/g, (_, t, u) => { const p = bcPath(u.replace(/&lt;/g, '<').replace(/&quot;/g, '"').replace(/&amp;/g, '&')); t = t || esc(p.split(/[\\/]/).pop()); return bcAudio(p, t) || bcFile(p, t); })
    .replace(/\x03(\d+)\x03/g, (_, i) => code[i])
  // 成品编号点了打开那一篇：表格「成品」一列和「成品 #385、#386」里出现过的编号，这条回复里再提到也能点（标签里的、已经是链接的不动）
  const ids = new Set([...html.matchAll(/pcGo\((\d+)\)/g)].map(m => m[1]));
  for (const m of html.matchAll(/成品\s?((?:[、,，/和与\s]*#\d{1,6}(?!\d))+)/g)) m[1].match(/\d+/g).forEach(x => ids.add(x));
  return ids.size ? html.replace(/(<a[\s>][\s\S]*?<\/a>|<[^>]*>)|#(\d{1,6})(?!\d)/g, (x, tag, id) => tag || (ids.has(id) ? `<a onclick="pcGo(${id})">${x}</a>` : x)) : html;
}
// 回复里指到本机的音频直接能放（图片和视频在 chat-media.js）；只认带盘符或 / 开头的完整路径，读不到就退回文件名
const bcAudio = (p, t) => bcAbs(p) && BC_MEDIA.audio.test(p) ? `<audio class="bc-media" src="${bcMediaUrl(p)}" title="${esc(p)}" data-t="${t}" controls preload="none" onerror="bcOff(this)"></audio>` : '';
// 定时任务（target = sub:编号）每次交回一条（bot_chat::reply_text 的写法）：
// 做好了：末行「标题 · 定时任务 #编号」，收成一张卡，点开是报告（report.js）；没做成：「**「标题」未完成**（任务 #编号）：原因」一行，原因里的技术报错不上这一行
function btAuto(text, at) {
  const ok = text.match(/\n\n([^\n]+) · ([^\n]+) #(\d+)$/), bad = !ok && text.match(/^\*\*「(.+?)」(?:没做成|未完成)\*\*（任务 #(\d+)）：([\s\S]*)$/);
  const id = ok ? +ok[3] : bad ? +bad[2] : 0, c = id && (tk?.items || []).find(t => t.id === id);
  if (ok && (ok[2] === '定时任务' || String(c?.target || '').startsWith('sub:'))) return rpCard(id, ok[1], text, at, c?.result_ref?.text);   // 对话里存的是短清单，全文在任务里（适合度只有全文才有）
  if (!bad || !String(c?.target || '').startsWith('sub:')) return '';
  const why = bad[3].replace(/[:：]?\s*error sending request[\s\S]*/i, '').replace(/(返回错误)[:：][\s\S]*/, '$1').replace(/\(?\s*https?:\/\/\S+\)?/g, '').trim() || L(['请求失败', 'request failed']);
  return `<button type="button" class="rp-card bad" onclick="tkOpen().then(()=>tkDetail(${id}))"><span class="rp-h">${ndsIcon('alert')}<b translate="no">${esc(bad[1])}</b><span class="rp-w" translate="no">${esc(L([`未完成：${why}`, `Not finished: ${why}`]))}</span><time class="num">${new Date(at * 1000).toTimeString().slice(0, 5)}</time></span></button>`;
}
// 对话：你说的右边绿色气泡，囤囤鼠左边浅灰气泡带「囤」头像；会改数据的就地批准卡也在气泡里；
// 自动做的事每天一行居中小灰字（点开才列），邮件简报、分析各一行；未配置模型也可编辑提问，连接后单独发送
function bcHtml() {
  const msgs = (bc?.items || []).filter(m => bcOlder || m.id > (bc.since || 0)), ready = !!sdkData?.config?.nativeModel||inCanRun(bcLlm);
  // 系统行：自动 / 你点的任务按天合成一行；邮件简报、分析各一行；等你决定的（「这类以后自动做吗？」）带两个链接
  const sys = [], days = new Map();
  for (const c of tk?.items || []) {
    if (c.origin === 'chat') continue;
    const at = c.ended || c.started || c.created;
    if (c.status === 'waiting') { sys.push({ at, html: `<div class="bt-sys">${esc(c.question || c.title)} <a class="f-go" onclick="tkAnswer(${c.id},'auto',this)" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['以后自动做', 'Automate'])}</a> <a class="f-go" onclick="tkAnswer(${c.id},'off',this)" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['不用', 'No'])}</a></div>` }); continue; }
    if (!['done', 'failed'].includes(c.status) || c.kind === 'mail') continue;
    const d = fuDay0(new Date(at * 1000)) / 1000;
    if (!days.has(d)) days.set(d, { at: 0, list: [] });
    const g = days.get(d); g.at = Math.max(g.at, at); g.list.push(c);
  }
  for (const [d, g] of days) {
    const kinds = Object.entries(g.list.reduce((m, c) => (m[L([c.kind_name || c.kind, c.kind_name_en || c.kind])] = (m[L([c.kind_name || c.kind, c.kind_name_en || c.kind])] || 0) + 1, m), {})).map(([k, n]) => n > 1 ? L([`${k} ${n} 次`, `${k} ×${n}`]) : k).join(W('、', ', '));
    const bad = g.list.filter(c => c.status === 'failed').length;
    sys.push({ at: g.at, html: `<details class="bt-sys"><summary>${fuRel(d).replace(/\d$/,'$& ')}${L(['自动执行 ', ' ran ']) }<b>${g.list.length}</b>${L([' 项：', ' tasks: '])}${esc(kinds)}${bad ? `<span class="bt-bad">${L([`，${bad} 项未完成`, `, ${bad} failed`])}</span>` : ''} <span class="f-go">${L(['查看 ›', 'View ›'])}</span></summary>`
      + `<div>${g.list.map(c => `<a onclick="tkOpen().then(()=>tkDetail(${c.id}))" translate="no" role="button" tabindex="0" onkeydown="keyAct(event,this)">${esc(c.title)}<span>${esc(tkRes(c))}</span></a>`).join('')}</div></details>` });
  }
  for (const r of mb?.briefs || []) {
    const w = r.awaiting || 0, n = Object.values(r.counts || {}).reduce((a, x) => a + (+x || 0), 0);
    sys.push({ at: r.created, html: `<div class="bt-sys">${fuRel(r.created, true)} ${L(['邮件简报', 'mail brief'])}${W('：', ': ')}${L([`${n} 封`, `${n} emails`])}${w ? `${W('，', ', ')}<b>${L([`${w} 封等你回`, `${w} awaiting reply`])}</b>` : ''} <a class="f-go" onclick="mbOpen(${r.id})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['打开 ›', 'Open ›'])}</a></div>` });
  }
  for (const j of (bots?.jobs || []).filter(j => j.updated > Date.now() / 1000 - 14 * 86400))
    sys.push({ at: j.updated, html: ndsAssistant('bc', `<div class="bc-a" translate="no">${esc(j.headline || (j.status === 'done' ? L([`${j.items} 条结论`, `${j.items} findings`]) : L(['等你的 AI 处理', 'Waiting for your AI'])))}</div>` + asPcs([{ title: `${L(['分析', 'Analysis'])} · ${j.title}` }], () => `openIn(${j.id})`), null, { foot: `<time>${new Date(j.updated * 1000).toTimeString().slice(0, 5)}</time>` }) });
  const tl = [...sys.filter(s => bcOlder || s.at > (bc?.since_at || 0)).map(s => ({ at: s.at, s })), ...msgs.map(m => ({ at: m.at, m }))].sort((x, y) => x.at - y.at || (x.m?.id || 0) - (y.m?.id || 0));
  const bm = (inner, id, o) => ndsAssistant('bc', inner, id, o), hm = x => new Date(x * 1000).toTimeString().slice(0, 5);
  const ask = (t, foot, o, at = '') => bm(`<section class="as-ask bc-ask"${at}><header><i class="sq wait"></i><b translate="no">${esc(t)}</b></header><footer>${foot}</footer></section>`, null, o);
  const btn = (ok, t) => `<button class="bt${ok ? ' pri' : ''}" onclick="bcDecide(${ok},this)">${t}</button>`;
  const row = ({ m }, o) => {
    const g = m.msg;
    if (m.role === 'user') {
      if (!Array.isArray(g.content)) return `<div class="bc-u" data-ev="${m.id}" translate="no">${esc(g.content || '')}${m.local?.length ? `<div class="bc-imgs">${m.local.map(u => `<img src="${u}" alt="" onclick="bcPic(this)">`).join('')}</div>` : ''}</div>${bcErrorHtml(m)}`;
      const imgs = g.content.filter(x => x.type === 'image_url').map(x => (x.image_url?.url || '').replace(/^file:/, ''));
      return `<div class="bc-u" data-ev="${m.id}" translate="no">${esc(g.content.filter(x => x.type === 'text').map(x => x.text).join('\n'))}
        ${imgs.length ? `<div class="bc-imgs">${imgs.map(n => `<img src="/api/bot/file?n=${encodeURIComponent(n)}" alt="" loading="lazy" onclick="bcPic(this)">`).join('')}</div>` : ''}</div>${bcErrorHtml(m)}`;
    }
    // 装技能 / 打开技能：确认卡列出每一项、可取消勾选；关着的技能「启用并继续」
    if (m.pending?.name === 'nuttle__install_skills') return bm(skAskHtml(m.pending), null, o);
    if (m.pending?.name === 'nuttle__enable_skill') return ask(L([`「${skName(m.pending.args?.name)}」关着`, `“${skName(m.pending.args?.name)}” is off`]), btn(true, L(['启用并继续', 'Turn on and continue'])) + btn(false, L(['不用了', 'Never mind'])), o);
    // 参数是给服务的技术字段（entityId 之类），不铺在卡片上，悬停可看；一句话说清要改什么，主按钮是「批准」
    if (m.pending) return ask(L(['要改动：', 'Wants to change: ']) + (m.pending.label || m.pending.name), btn(true, L(['批准', 'Approve'])) + btn(false, L(['驳回', 'Reject'])), o, ` title="${esc(JSON.stringify(m.pending.args || {}))}"`);
    return '';
  };
  // 这一轮走了几步写在回答的脚注里，点了在旁边那一栏逐条列出
  const out = [];
  let used = [], lastDay = null, skUsed = [], prevBot = false, asked = 0;
  bcUsed.clear();
  const foot = (at, key) => {
    const n = used.length, sk = [...new Set(skUsed)].map(skName).join(W('、', ', ')), s = asked ? at - asked : 0;
    if (n) bcUsed.set(key, used);
    used = []; skUsed = [];
    return { foot: `<time>${hm(at)}</time>${n ? bcStepsBtn(key, n, s) : ''}${sk ? `<span class="cut" translate="no">${esc(sk)}</span>` : ''}` };
  };
  for (const x of tl) {
    const d = fuDay0(new Date(x.at * 1000)) / 1000;
    if (d !== lastDay && !(x.m?.role === 'tool')) { out.push(`<div class="bt-day">${fuRel(d)}</div>`); lastDay = d; }
    if (x.s) { out.push(x.s.html); continue; }
    if (x.m.role === 'assistant') {
      const calls = (x.m.msg.tool_calls || []).map(c => c.function);
      skUsed.push(...calls.filter(c => c.name === 'nuttle__use_skill').map(c => { try { return JSON.parse(c.arguments).name; } catch { return ''; } }).filter(Boolean));
      used.push(...calls.filter(c => c.name !== 'load_tools' && !SK_TOOLS.includes(c.name)).map(c => ({ name: c.name, args: c.arguments || '' })));
      if (x.m.msg.content) {
        const o = foot(x.at, String(x.m.id));
        out.push(btAuto(x.m.msg.content, x.at) || bm(`<div class="bc-a" translate="no">${bcMd(x.m.msg.content)}</div>${planBar(x.m.msg.plan)}${asPcs((x.m.msg.pieces || []).map(p => ({ ...p, new: true })), p => `pcGo(${+p.id})`)}`, x.m.id, o));
        prevBot = true;
      }
    } else if (x.m.role === 'tool' && !x.m.pending) continue;
    else {
      const user = x.m.role === 'user', o = used.length ? foot(x.at, 't' + x.at) : {};
      if (user && o.foot) out.push(bm('', null, o));   // 停在半路、没有回答的那几步
      out.push(row(x, { ...o, same: prevBot }));       // 紧跟在 Bot 那句话后面的确认卡不再画一次标记
      prevBot = false;
      if (user) asked = x.at;
      // 「/命令」点名的技能：这一问的回答上同样写明（程序把全文放进提示，不经 use_skill）
      const cmd = user && typeof x.m.msg.content === 'string' && (x.m.msg.content.match(/^\s*\/([^\s:：]+)/) || [])[1];
      skUsed = cmd && (sk?.items || []).some(i => !i.builtin && i.cmd === cmd) ? [cmd] : [];
    }
  }
  if (used.length && !bcBusy) out.push(bm('', null, foot(tl.at(-1).at, 'end')));
  // 能点的选项 / 追问（同手机）：只跟在最新那条回答后面；多于 3 个是「挑一个」，一列「名字 · 时间」，点了发名字
  const last = msgs[msgs.length - 1], sgg = !bcBusy && last?.role === 'assistant' && !last.pending ? last.sugg || [] : [];
  if (sgg.length) out.push(sgg.length > 3
    ? `<div class="v6-pick">${sgg.map(q => { const [n, ...w] = q.split(' · '); return `<button onclick="bcAsk(${esc(JSON.stringify(n))})"><span translate="no">${esc(n)}</span><span class="v6-r">${esc(w.join(' · '))}</span><span class="v6-ch">›</span></button>`; }).join('')}</div>`
    : `<div class="bc-ex">${sgg.map(q => `<button class="mini" onclick="bcAsk(${esc(JSON.stringify(q))})">${esc(q)}</button>`).join('')}</div>`);
  return `<div class="bc-feed" id="bcFeed" onscroll="bcDownFit()">${(bc?.items || []).length >= bcLimit || (!bcOlder && (bc?.items || []).some(m => m.id <= (bc.since || 0))) ? `<button type="button" class="mini bc-earlier" onclick="bcEarlier()">${L(['更早的对话', 'Earlier messages'])}</button>` : ''}${!bc && bcErr ? dsErr(bcErr, 'bcLoad().then(renderBots)') : out.join('') || (bcBusy ? '' : ndsWelcome(ready))}
      ${bcBusy ? bm(`<div class="bc-a" id="bcLive" translate="no">${bcMd(bcRun()?.stream_text || '')}</div>`, null, { foot: `<span id="bcSteps">${bcStepsHtml()}</span>` }) : ''}</div>
    <div class="as-foot"><div id="bcPlan">${planBar(bcRun()?.plan, true)}</div><div class="bc-ap" id="bcAp">${bcApHtml()}</div>${bcPrefHtml()}${chatIn({ k: 'bc', tx: 'bcIn', file: 'bcFile', clipOff: bcBusy, fresh: !out.length, ph: bcBusy ? L(['追加一句', 'Add a note']) : L(['问囤囤鼠', 'Ask Nuttle']), att: bcAttHtml(), tools: ready ? bcModelMenu() + bcUse() : !bcLlm ? '' : `<button type="button" class="bc-tl" onclick="llmOpen()">${L(['连接模型','Connect model'])}</button>`, busy: bcBusy, send: 'bcAsk()', stop: 'bcStop()', draft: bcBusy ? localStorage[CHAT.bc.dk()] : chatDraft(CHAT.bc.dk()) })}</div>`;
}
// Bot model and reasoning share one compact picker. Configuration remains in Settings.
let bcModelBusy=false;
const bcEffortName=v=>({auto:L(['默认','Default']),off:L(['关闭思考','Thinking off']),minimal:L(['最低','Minimal']),low:L(['低','Low']),medium:L(['中','Medium']),high:L(['高','High']),xhigh:L(['很高','Very high']),max:L(['最高','Max'])})[v]||v;
function bcModelAvailable(m){return !!m.available;}
function bcModelMenu(){
 if(bcLlm?.managed)return `<span class="bc-tl bc-model-picker" translate="no">${esc(bcLlm.managed)}</span>`;
 const items=bcMore?.items||[],cur=items.find(m=>m.id===bcMore.bot)||items[0],at=items.indexOf(cur),lv=cur?.reasoning_levels||[],ef=cur?.reasoning_effort||'auto';
 return `<details class="more bc-mdl bc-model-picker" ontoggle="this.open||bcModelRefreshPicker()"><summary translate="no"><span>${esc(cur?.model||L(['选择模型','Choose model']))}${lv.length?' · '+esc(bcEffortName(ef)):''}</span>${ndsIcon('down')}</summary><div class="more-pop">`
  +(items.length?`<div class="gh">${L(['模型','Model'])}</div><div class="mds">${items.map((m,i)=>`<button type="button" class="ghost${i===at?' act':''}" aria-pressed="${i===at}" onclick="bcModelPick(${i})"${!bcModelBusy&&bcModelAvailable(m)?'':' disabled'}><span translate="no">${esc(m.model||L(['默认模型','Default model']))}</span>${bcModelAvailable(m)?'':`<small class="sub">${L(['未配置','Not configured'])}</small>`}${i===at?ndsIcon('check'):''}</button>`).join('')}</div>`:'')
  +(lv.length?`<div class="gh">${L(['思考强度','Effort'])}</div><div class="efs">${lv.map(v=>`<button type="button" aria-pressed="${v===ef}" onclick="bcModelPick(${at},'${v}')"${bcModelBusy?' disabled':''}>${esc(bcEffortName(v))}</button>`).join('')}</div>`:'')
  +`<button type="button" class="ghost" onclick="llmOpen('chat')">${ndsIcon('sliders')}<span>${L(['配置模型…','Configure models…'])}</span></button></div></details>`;
}
// 展开着不换（没操作菜单自己关上——Pi 状态轮询每轮都在这里整块重画）；关上时再补一次
// Bot 等你批准：主 Bot 与执行任务的 Pi 工具 / 脚本批准都排在输入框正上方，随 sdkPoll 两秒一刷
function bcApHtml(){
 const list=sdkData?.approvals||[],now=Date.now()/1000;if(!list.length)return '';
 return list.map(a=>{const v=a.payload||{},task=v.task_id>0?(tk?.items||[]).find(t=>t.id===v.task_id):null,who=v.task_id>0?L([`执行任务「${task?.title||'#'+v.task_id}」`,`Task “${task?.title||'#'+v.task_id}”`]):'Bot';
  const what=a.action==='pi_script'?L([`${who} 要运行技能脚本 ${v.skill||''} · ${v.script||''}`,`${who} wants to run skill script ${v.skill||''} · ${v.script||''}`]):L([`${who} 要执行 ${v.toolName||''}`,`${who} wants to run ${v.toolName||''}`]);
  const arg=a.action==='pi_script'?JSON.stringify(v.args||[]):v.arguments==null?'':JSON.stringify(v.arguments),left=Math.max(0,Math.ceil(((v.expires||0)-now)/60));
  const say=[v.reason,...(Array.isArray(v.inputs)?v.inputs:[]).map(x=>x?.name),arg].filter(Boolean).join('\n'),b=(ok,t,mode='',cls='',tip='')=>`<button class="bt${cls}" onclick="bcApDecide(${a.id},${ok},this${mode?`,'${mode}'`:''})"${tip?` title="${tip}"`:''} translate="no">${t}</button>`;
  return `<section class="as-ask bc-apr" role="alert"><header><i class="sq wait"></i><b translate="no">${esc(what)}</b><span class="num">${L([`${left} 分钟后自动拒绝`,`auto-rejects in ${left} min`])}</span></header>${say?`<pre translate="no">${esc(say)}</pre>`:''}<footer class="bc-apb">${b(true,L(['批准本次','Approve once']),'',' pri')}${a.action==='pi_native'?b(true,L([`以后 ${esc(v.toolName||'')} 都允许`,`Always allow ${esc(v.toolName||'')}`]),'always','',L([`以后 ${esc(v.toolName||'')} 类操作不再询问，不论具体命令`,`Never ask again for ${esc(v.toolName||'')}, whatever the command`]))+b(true,L(['全部放行','Allow everything']),'all','',L(['Bot 执行工具一律不再询问；「设置 → AI → AI 权限策略」可改回','Bot tools never ask; change under Settings → AI → AI permissions'])):''}<span class="grow"></span>${b(false,L(['拒绝','Reject']))}</footer></section>`;}).join('');
}
// 过程反馈：主 Bot 这一轮每调一个工具就记一行——进行中 / 成 / 败（带原因），等批准的那步写明；找工具这类内部步骤只在失败时露出
// 扩展比应用内置的旧才算「需要更新」；扩展更新（开发时先刷新了扩展）不提醒
function extOld(v, latest) { const n = x => String(x || '0').split('.').map(Number), a = n(v), b = n(latest); for (let i = 0; i < 3; i++) if ((a[i] || 0) !== (b[i] || 0)) return (a[i] || 0) < (b[i] || 0); return false; }
function bcPlanHtml(plan,live){return plan?.length?`<ol class="bc-plan${live?' live':''}">${plan.map(p=>`<li class="${esc(p.status)}"${p.status==='doing'?' aria-current="step"':''}><i aria-hidden="true">${live&&p.status==='doing'?'':{done:'✓',doing:'…',cancelled:'–',failed:'✗'}[p.status]||''}</i><span>${esc(p.text)}</span></li>`).join('')}</ol>`:'';}
// 每次回答走了哪几步（回答的编号 → 步骤），画对话时重算；'0' = 正在做的这一轮，从 Pi 的事件里现取
const bcUsed=new Map(),bcRun=()=>bcBusy?(sdkData?.list||[]).find(r=>r.active&&r.task_id===0):null,bcStepName=x=>x.name.replace(/^nuttle__/,'').replace(/__/g,' · ');
const bcStepsBtn=(id,n,s)=>`<button type="button" data-pane="steps${id}" aria-expanded="${btSide?.k==='steps'&&btSide.id===id}" onclick="bcStepsGo('${id}')">${L([`${n} 步`,n>1?`${n} steps`:'1 step'])}${s>0?' · '+asSpan(s):''}</button>`;
function bcSteps(id){
 if(id!=='0')return bcUsed.get(id)||[];
 const rows=[];
 for(const e of bcRun()?.events||[]){if(e.type==='tool_start')rows.push({name:e.name,args:e.args||'',st:'run'});else if(e.type==='tool'){const r=[...rows].reverse().find(x=>x.name===e.name&&x.st==='run');const err=e.ok?'':(()=>{try{return JSON.parse(e.sum).map(b=>b.text||'').join(' ')}catch{return e.sum||''}})().replace(/\s+/g,' ').slice(0,120);if(r)Object.assign(r,{st:e.ok?'ok':'fail',err});else rows.push({name:e.name,args:e.args||'',st:e.ok?'ok':'fail',err});}}
 return rows.filter(r=>r.st==='fail'||!['load_tools','tool_search','update_plan'].includes(r.name));
}
function bcStepsHtml(){
 const run=bcRun(),rows=run?bcSteps('0'):[],last=rows.at(-1),wait=!!run&&(sdkData?.approvals||[]).some(a=>a.payload?.run_id===run.run_id||(a.payload?.task_id===0&&a.payload?.callId));
 return `<span class="as-on"><i class="sq ${wait?'wait':'run'}"></i><span class="cut" translate="no">${esc(wait?L(['等你批准','Waiting for your approval']):last?.st==='run'&&!bcEngInit()?bcStepName(last)+(last.args?' · '+last.args:''):bcWaitText())}</span></span>${rows.length?bcStepsBtn('0',rows.length):''}`;
}
// 两秒一次：正在写的字、走到哪一步、待办、等你批准的；演示也走这里
function bcLiveSync(){
 const run=bcRun(),set=(id,h)=>{if($(id))put($(id),h);};
 set('bcLive',bcMd(run?.stream_text||''));set('bcSteps',bcStepsHtml());set('bcPlan',planBar(run?.plan,true));set('bcAp',bcApHtml());
 if(view==='bot'&&btSide?.k==='steps'&&btSide.id==='0')btTkRender();
}
// always = 以后这个工具不再问；all = 审批规则「Bot 执行工具」改成直接执行（设置 → AI 权限可改回）
async function bcApDecide(id,approve,btn,mode){const card=btn.closest('.bc-apr');card.querySelectorAll('button').forEach(b=>b.disabled=true);
 if(!mode){await apDecide(id,approve,btn);return sdkPoll();}
 try{if(mode==='all'){const p=await post('/api/approvals/policy',{pi_native:'auto'});if(p.error)throw Error(p.error);}
  const r=await post('/api/approvals/decide',{id,approve:true,always:mode==='always'});if(r.error)throw Error(r.error);
  toast(mode==='all'?L(['已全部放行：Bot 执行工具不再逐次询问，可在「设置 → AI → AI 权限策略」改回','Everything allowed: Bot tools no longer ask; change it under Settings → AI → AI permissions']):L(['已批准，该工具以后不再询问','Approved; this tool will not ask again']));}
 catch(e){toast(e.message);card.querySelectorAll('button').forEach(b=>b.disabled=false);}
 await sdkPoll();}
function bcModelRefreshPicker(){ndsModelControl();const el=document.querySelector('#bcIn')?.parentNode?.querySelector('.bc-model-picker');if(el&&!el.open)el.outerHTML=bcModelMenu();}
async function bcModel(id,effort){
 if(bcModelBusy)return;const selected=bcMore?.items.find(m=>m.id===id);if(!selected||!bcModelAvailable(selected))return;
 bcModelBusy=true;bcModelRefreshPicker();
 try{await postJ('/api/bot/model',{id,...(effort===undefined?{}:{effort})});const fresh=await req('/api/llm/more');bcMore=fresh;}
 catch(e){toast(e.message);}finally{bcModelBusy=false;bcModelRefreshPicker();}
}
function bcModelPick(index,effort){const m=bcMore?.items[index];document.querySelectorAll('.bc-model-picker[open]').forEach(d=>d.open=false);if(m)return bcModel(m.id,effort);}
function bcScroll() { const f = $('bcFeed'); if (f) f.scrollTop = f.scrollHeight; bcDownFit(); }
// 往上翻看历史时，输入区上方浮一个「回到底部」
function bcDownFit() { const f = $('bcFeed'); if (f) feedFit(f); }
// 失败回复说人话（DESIGN §16；审查：真实记录里直接露出「Error: 400: {"message":…}」）：剥掉状态码和 JSON 外壳，常见的几类换成一句原因 + 怎么办
function bcErrText(raw){
 let t=String(raw||'').replace(/^Error:\s*/i,'');const code=(t.match(/^(\d{3}):\s*/)||[])[1];if(code)t=t.slice(code.length+1).trim();
 try{const j=JSON.parse(t);t=j.message||j.error?.message||j.error||t;}catch{}
 t=String(t);
 // 模型服务自己的报错包在「模型服务返回 402：{…}」里：取出状态码和里面那句话再判断
 const up=t.match(/^模型服务返回 (\d{3})：([\s\S]*)$/),st=up?up[1]:'';if(up){t=up[2];try{const j=JSON.parse(t);t=String(j.error?.message||j.message||t);}catch{}}
 if(st==='402'||/insufficient.?balance|余额不足/i.test(t))return L(['模型服务的账户余额不足，充值或在输入框右下更换模型后，点击「重试」','The model account is out of balance; top up or pick another model at the bottom right, then retry']);
 if(/context_length_exceeded|上下文预算|context window|maximum context/i.test(t))return L(['本轮内容超出模型的上下文上限。可精简内容后重试。','This turn exceeds the model’s context limit. Shorten the input and retry.']);
 if(/调用预算/.test(t))return L(['本轮调用次数已用完（旧版本的上限，现已取消），点击「重试」继续','This turn ran out of calls (an old limit, now removed); retry to continue']);
 if(st==='401'||/401|invalid.*key|api key|Unauthorized/i.test(t)&&!/[一-鿿]/.test(t))return L(['模型服务拒绝该密钥。在「设置 → AI → 配置模型」中核对后重试。','The model service rejected the key. Check it under Settings → AI → Set up a model, then retry.']);
 if(st==='429'||/429|rate limit|too many requests/i.test(t)&&!/[一-鿿]/.test(t))return L(['模型服务繁忙（限流），稍后点击「重试」','The model service is rate-limiting. Wait a moment, then retry.']);
 if(/timed? ?out|ETIMEDOUT|ECONN|fetch failed|error sending request/i.test(t)&&!/[一-鿿]/.test(t))return L(['无法连接模型服务（网络或代理问题），检查网络后点击「重试」','Could not reach the model service (network or proxy). Check, then retry.']);
 return t;
}
function bcErrorHtml(m){if(m.pending?.kind!=='chat_error')return '';const latest=(bc?.items||[]).filter(v=>v.role==='user').at(-1)?.id===m.id,acts=(latest?`<button class="bt" onclick="bcRetry(${m.id})" ${bcBusy?'disabled':''}>${L(['重试','Retry'])}</button>`:'')+(Number.isSafeInteger(m.id)&&dsContext('bc')?`<button class="bt" onclick="dsOpen('bc','recover',{id:${m.id},chat:true})">${W('核对后接续','Check before retrying')}</button>`:'');
 return ndsAssistant('bc',`<div class="bc-a"><p class="err">${esc(wfSecret(m.pending.message)?dsSafeTip(m.pending.message):bcErrText(m.pending.message))}</p></div>${acts?`<div class="as-acts">${acts}</div>`:''}`);}
async function bcRetry(id){if(bcBusy)return;bcBusy=true;renderBots();try{await postJ('/api/bot/chat',{retry_id:id,lang:LANG})}catch(e){toast(e.message)}finally{bcBusy=false;await bcLoad();renderBots()}}
async function bcStop(){try{await postJ('/api/bot/cancel',{});toast(L(['正在停止','Stopping']))}catch(e){toast(e.message)}}
// Keep a durable copy until the server replies. New typing belongs to a separate draft.
// Keep the durable marker for a reload, but do not ask to reconcile a live request.
const chatInFlight=new Set();
function chatPendingRows(key){
  try {
    const rows=JSON.parse(localStorage[key+':pending']||'[]');
    return Array.isArray(rows)?rows.filter(r=>typeof r?.text==='string'&&!chatInFlight.has(r.token)):[];
  } catch {return []}
}
function chatReceiptRows(key){
  return chatPendingRows(key).filter(r=>r.receipt&&r.receipt.namespace===teamPageScope?.namespace);
}
function chatReceipts(k){
  const n=resumeAllowed()?chatReceiptRows(CHAT[k].dk()).length:0;
  return n?`<div class="ds-row" id="${k}Receipts"><button class="mini" type="button" onclick="chatCheckPending('${k}',this)">${W('核对发送','Check delivery')} · ${n}</button></div>`:'';
}
async function chatReadReceipt(r){
  if(!r||!resumeAllowed()||r.namespace!==teamPageScope?.namespace)return;
  const gen=teamPageGeneration;
  const v=await postJ('/api/bot/desk',{action:'chat.check',op:r.op,kind:r.kind,session:r.session,project:r.project,namespace:r.namespace,epoch:teamPageScope.epoch});
  if(gen===teamPageGeneration&&resumeAllowed()&&r.namespace===teamPageScope?.namespace&&v.op===r.op&&v.kind===r.kind)return v;
}
async function chatCheckPending(k,button){
  const key=CHAT[k].dk(),gen=teamPageGeneration;
  const rows=chatReceiptRows(key);
  button.disabled=true;
  try{
    if(!rows.length){button.parentElement?.remove();return}
    for(const row of rows){
      const v=await chatReadReceipt(row.receipt).catch(()=>null);
      if(!button.isConnected||key!==CHAT[k].dk()||gen!==teamPageGeneration||!resumeAllowed())return;
      if(v?.state!=='accepted')continue;
      const label=row.text.trim().slice(0,100)||W('含附件的消息','Message with attachments');
      if(!(await askOk(W('服务端已受理以下发送。移除待核对提示？草稿和附件将保留。','The server accepted this message. Dismiss the notice? Your draft and attachments will stay.')+'\n\n'+label,W('移除','Dismiss'))))return;
      const name=key+':pending';
      const kept=JSON.parse(localStorage[name]||'[]').filter(x=>x.token!==row.token);
      if(kept.length)localStorage[name]=JSON.stringify(kept);else localStorage.removeItem(name);
      const left=chatReceiptRows(key).length;
      if(left)button.textContent=W('核对发送','Check delivery')+' · '+left;
      else button.parentElement?.remove();
      return;
    }
    toast(W('尚未收到受理回执，需核对原会话。未重新发送。','Delivery is unconfirmed. Check the original chat. Nothing was resent.'));
  }catch{toast(W('核对未完成，需保留原稿','Check incomplete. Keep your draft.'))}
  finally{button.disabled=false}
}
async function chatPost(url,body,done){
  const r=done.receipt;
  if(!r)return postJ(url,body);
  if(r.namespace!==teamPageScope?.namespace||r.epoch!==teamPageScope?.epoch||!resumeAllowed())throw Error(W('身份已改变','Identity changed'));
  try{return await postJ(url,{...body,client_receipt:{op:r.op,namespace:r.namespace,epoch:r.epoch}})}
  catch(e){
    if(!e.status||e.status>=500){
      const v=await chatReadReceipt(r).catch(()=>null);
      if(v?.state==='accepted'){
        toast(W('已核对发送回执，没有重复发送','Delivery confirmed without resending'));
        return v;
      }
    }
    throw e;
  }
}
function chatBegin(key, el, external = false, files = [], use, destination) {
  if (smp) {
    if (!external) smp.drafts.delete(key);
    el.value = '';
    return () => {};
  }
  const pending = key + ':pending', text = el.value, token = crypto.randomUUID?.() || Date.now() + '-' + String(Math.random()).slice(2);
  const receipt=destination&&resumeAllowed()&&teamPageScope?.namespace?{...destination,op:token,namespace:teamPageScope.namespace,epoch:teamPageScope.epoch}:undefined;
  const read = () => JSON.parse(localStorage[pending] || '[]');
  try {
    const prior = read();
    if (prior.some(x => x.text.trim() === text.trim()) && !confirm(L(['上一条消息是否送达仍待核对。查看对话记录后仍要发送吗？', 'Delivery is uncertain. Check the conversation first. Send anyway?']))) return;
    localStorage[pending] = JSON.stringify([...prior.filter(x => x.text.trim() !== text.trim()), {token,text,receipt}]);
    if (!external) localStorage.removeItem(key);
  } catch { toast(L(['无法保存草稿，需检查本机存储', 'Cannot save draft. Check local storage.'])); return; }
  el.value = '';
  const generation = teamPageGeneration;
  const state = draftMedia.get(key);
  if (state && files.length) state.sending = files;
  const done = (err, current) => {
    chatInFlight.delete(token);
    use?.finish(!err);
    if (state && files.length && draftMedia.get(key) === state) {
      state.sending = null;
      const items = key === CHAT.bc.dk() ? bcAtt : asRender.imageKey === key ? ses.imgs : resumeImages.get(key) || [];
      if (!err) mediaSave(key,items);
    }
    const uncertain = err && !err.rejected;
    try {
      const all = read();
      if (!all.some(x => x.token === token)) return;
      const newer = localStorage[key];
      if (err && !newer) localStorage[key] = text;
      const rest = all.filter(x => x.token !== token);
      if (uncertain || (err && newer)) rest.push({token,text,receipt});
      if (rest.length) localStorage[pending] = JSON.stringify(rest);
      else localStorage.removeItem(pending);
    } catch { toast(L(['检查本机存储', 'Check local storage'])); }
    if (generation !== teamPageGeneration || !err) return;
    if (current && !current.value) current.value = text;
    toast(uncertain ? L(['发送结果未确认，先核对对话记录', 'Delivery uncertain. Check the conversation first.']) : err.error);
  };
  chatInFlight.add(token);
  done.receipt=receipt;
  return done;
}
const chatError = e => ({ error:e.message, rejected:e.status >= 400 && e.status < 500 });
function chatDraft(key) {
  if (smp) return smp.drafts.get(key) || '';
  try { return localStorage[key] || chatPendingRows(key).at(-1)?.text || ''; }
  catch { return ''; }
}
async function bcAsk(q) {
  const sample = smp;
  if (q == null && mediaBusy('bc')) return;
  if(!bcBusy&&!smp&&!sdkData?.config?.nativeModel&&!inCanRun(bcLlm)&&!(q==null&&$('bcIn')?.value.trimStart().startsWith('@'))) {
    if(q!=null)ndsPrompt(q);
    if(q!=null||$('bcIn')?.value.trim()||bcAtt.length)llmOpen();
    return;
  }
  if(q==null&&$('bcIn')?.value.trimStart().startsWith('@')&&await dsIntercept('bc',$('bcIn').value))return;
  if(!bcBusy&&!smp&&!sdkData?.config?.nativeModel&&!inCanRun(bcLlm)){llmOpen();return;}
  let text = (q ?? $('bcIn')?.value ?? '').trim();
  // Bot 正在做事时再发一句 = 插话，进同一轮
  if (bcBusy && (q != null || !text || bcAtt.length)) {
    if (q != null) toast(L(['Bot 正在处理上一条，稍后再发','Bot is busy. Try again later.']));
    return;
  }
  const att = q == null ? bcAtt.slice() : [];
  if (!text && !att.length) return;
  if (att.some(a => a.kind === 'doc') && att.some(a => a.kind !== 'doc')) { toast(L(['文件与图片 / 视频需分开发送', 'Send documents separately from images or videos'])); return; }
  let use;
  if(q==null && localStorage[CHAT.bc.dk()+':skill']) {
    use=await abilityPrepare('bc',text);
    if(!use)return;
    text=use.content;
  }
  const done = chatBegin(CHAT.bc.dk(), q == null ? $('bcIn') : {value:text}, q != null, att, use, {kind:att.some(a=>a.kind==='doc')?'files':'bot'});
  if (!done) return;
  const generation = teamPageGeneration;
  const checkScope = () => {
    if (generation !== teamPageGeneration) throw new Error(L(['身份已改变','Identity changed']));
  };
  const restore = () => { if (generation === teamPageGeneration) bcAtt.unshift(...att); };
  if (bcBusy) {
    const note = { id: 1e12 + 1, role: 'user', msg: { role: 'user', content: text }, at: Math.floor(Date.now() / 1000) };
    (bc ||= { items: [] }).items.push(note);
    $('botPane')._end = 1; renderBots();
    const r = await chatPost('/api/bot/chat', { text, lang: LANG },done).catch(chatError);
    if (r.error && bc) bc.items = bc.items.filter(x => x !== note);
    done(r.error ? r : null, $('bcIn')); renderBots(); return;
  }
  if (q == null) bcAtt.splice(0);
  if (q == null) sgSent(text);   // 点过顶上的建议再发：记一次发出
  bcBusy = true;
  if (!bcEngineCurrent?.installed) bcEngineRefresh();   // 运行环境还没装：发问时现装，等待气泡跟着显示进度
  (bc ||= { items: [] }).items.push(bcPend = { id: 1e12, role: 'user', msg: { role: 'user', content: text || L(['（附件）', '(attachments)']) }, local: att.filter(a => a.kind === 'img').map(a => a.url), at: Math.floor(Date.now() / 1000) });
  $('botPane')._end = 1; renderBots();
  if (att.some(a => a.kind === 'doc')) {
    try {
      for (const a of att) {
        checkScope();
        if (!a.inputId) { const v = await req('/api/bot/inputs?name=' + encodeURIComponent(a.name), {method:'POST', body:a.file}); a.inputId = v.id; }
      }
      checkScope();
      const r = await chatPost('/api/bot/files/task', {text, input_ids:att.map(a => a.inputId), lang:LANG},done);
      if (r.error) throw new Error(r.error);
      done(null);
    } catch (e) { restore(); done(chatError(e), $('bcIn')); }
    finally { bcBusy = false; bcPend = null; await bcLoad(); renderBots(); }
    return;
  }
  // 视频：本机切镜头取关键帧（最多 8 张）+ 转写台词，变成图片与文字（模型不收视频）
  const images = [];
  try {
    for (const a of att) {
      if (a.kind === 'img') { images.push(a.url); continue; }
      const v = await bcVideo(a.file, checkScope);
      checkScope();
      images.push(...v.frames);
      text += (text ? '\n\n' : '') + v.text;
    }
  } catch (e) { bcBusy = false; bcPend = null; restore(); done({error:e.message,rejected:true}, $('bcIn')); await bcLoad(); return renderBots(); }
  const r = await chatPost('/api/bot/chat', { text, images: images.slice(0, 9), lang: LANG },done).catch(chatError);
  if (sample && sample !== smp) return;
  if (r.error) restore();
  done(r.error ? r : null, $('bcIn'));
  bcBusy = false; bcPend = null;
  await bcLoad();
  if (sample !== smp) return;
  renderBots();
  if (!r.error && view === 'bot' && btTab === 'chat') $('bcIn')?.focus();
}
// 待发附件：图片当场缩到长边 1280 的 JPEG；视频先留着文件，发送时再处理
// Only a marker goes into localStorage. IndexedDB clones File objects without base64 expansion.
const draftMedia = new Map();
let mediaDB;
function mediaStore(key, value) {
  mediaDB ||= new Promise((resolve,reject) => {
    const open = indexedDB.open('nuttle-draft-media', 1);
    open.onupgradeneeded = () => open.result.createObjectStore('drafts');
    open.onerror = () => reject(open.error);
    open.onsuccess = () => resolve(open.result);
  }).catch(err => { mediaDB = null; throw err; });
  return mediaDB.then(db => new Promise((resolve,reject) => {
    const tx = db.transaction('drafts', value ? 'readwrite' : 'readonly'), store = tx.objectStore('drafts');
    const op = !value ? store.get(key) : value.length ? store.put(value,key) : store.delete(key);
    tx.oncomplete = () => resolve(op.result);
    tx.onabort = () => reject(tx.error);
  }));
}
function mediaWarning() {
  toast(L(['附件未能保存在本机，需保留原文件','Attachments could not be saved locally. Keep the originals.']));
}
function mediaSave(key, items) {
  if (!key.startsWith('chat:') || !teamPageScope || smp) return;
  const state = draftMedia.get(key) || {};
  draftMedia.set(key,state);
  const files = [...(state.sending || []), ...items];
  try {
    if (files.length) localStorage[key+':media'] = '1';
    else localStorage.removeItem(key+':media');
  } catch { mediaWarning(); }
  return mediaStore(key,files).catch(mediaWarning);
}
function mediaLoad(k) {
  const key = CHAT[k].dk();
  if (!teamPageScope || smp || !resumeAllowed() || draftMedia.has(key) || !localStorage[key+':media']) return;
  const state = {loading:true};
  draftMedia.set(key,state);
  mediaStore(key).then(files => {
    if (draftMedia.get(key) !== state) return;
    if (!files?.length) throw new Error('Missing draft');
    if (k === 'bc') {
      if (CHAT.bc.dk() !== key) { draftMedia.delete(key); return; }
      bcAtt = files;
    }
    else if (asRender.imageKey === key && CHAT.as.dk() === key) ses.imgs = files;
    else { resumeImages.set(key,files); return; }
    if ($(k+'Att')) put($(k+'Att'), k === 'bc' ? bcAttHtml() : asAttHtml());
  }).catch(mediaWarning).finally(() => { state.loading = false; });
}
function mediaBusy(k) {
  mediaLoad(k);
  if (!draftMedia.get(CHAT[k].dk())?.loading) return false;
  toast(L(['正在恢复附件，稍后重试','Restoring attachments. Try again shortly.']));
  return true;
}
let bcAtt = [];
function bcAttHtml() {
  mediaLoad('bc');
  return bcAtt.map((a, i) => `<span title="${esc(a.name)}"${a.kind === 'img' ? '' : ' class="f"'}>${a.kind === 'img' ? `<img src="${esc(a.url)}" alt="" onclick="bcPic(this)">` : a.kind === 'doc' ? `📎 ${esc(a.name)}` : `🎬 ${L(['视频', 'Video'])}`}<button class="ghost" onclick="bcAtt.splice(${i},1);mediaSave(CHAT.bc.dk(),bcAtt);renderBots()" title="${L(['移除', 'Remove'])}" aria-label="${L(['移除', 'Remove'])}">${ndsIcon('close')}</button></span>`).join('');
}
async function bcAddFiles(list) {
  if (smp || mediaBusy('bc')) return;
  const generation = teamPageGeneration, key = CHAT.bc.dk();
  for (const f of [...list || []]) {
    if (f.type.startsWith('video/')) {
      if (bcAtt.some(a => a.kind === 'video')) { toast(L(['一次发一个视频', 'One video at a time'])); continue; }
      bcAtt.push({ kind: 'video', file: f, name: f.name });
    } else if (/\.(csv|tsv|json|xlsx|txt|md|pdf|docx|pptx)$/i.test(f.name)) {
      if (f.size > 10 * 1024 * 1024 || bcAtt.filter(a => a.kind === 'doc').length >= 4) { toast(L(['最多4个文件，每个不超过10MB', 'Up to 4 files, 10MB each'])); continue; }
      bcAtt.push({kind:'doc',file:f,name:f.name});
    } else if (f.type.startsWith('image/')) {
      if (bcAtt.filter(a => a.kind === 'img').length >= 8) { toast(L(['一次最多 8 张图', 'Up to 8 images at a time'])); break; }
      const url = await bcShrink(f);
      if (generation !== teamPageGeneration || key !== CHAT.bc.dk()) return;
      bcAtt.push({ kind: 'img', url, name: f.name });
    }
  }
  mediaSave(key,bcAtt);
  renderBots(); $('bcIn')?.focus();
}
async function bcShrink(f) {
  const img = await createImageBitmap(f);
  const k = Math.min(1, 1280 / Math.max(img.width, img.height));
  const c = Object.assign(document.createElement('canvas'), { width: Math.round(img.width * k), height: Math.round(img.height * k) });
  c.getContext('2d').drawImage(img, 0, 0, c.width, c.height);
  return c.toDataURL('image/jpeg', 0.85);
}
// 视频 → 关键帧 + 台词：切镜头与拆镜头同一套（应用自带浏览器解码），台词走本机或在线转写（没配就只发画面）
async function bcVideo(file, checkScope) {
  const url = URL.createObjectURL(file);
  try {
    const cut = await shotCut(url, () => {});
    checkScope();
    const n = cut.list.length, pick = n <= 8 ? cut.list : Array.from({ length: 8 }, (_, i) => cut.list[Math.floor(i * n / 8)]);
    let said = '', bad = '';
    if (await asrGate(L(['只发画面', 'Send frames only'])) === 'ready') {
      const wav = await tpWav(url).catch(() => null);
      checkScope();
      if (wav) said = (await req('/api/asr/transcribe', { method: 'POST', headers: { 'content-type': 'audio/wav' }, body: wav }).catch(e => { bad = e.message; return {}; })).text || '';
    }
    const head = L([`【视频：${file.name}，${fmtDur(cut.dur)}，${n} 个镜头，附 ${pick.length} 张关键帧（按时间先后）】`, `[Video: ${file.name}, ${fmtDur(cut.dur)}, ${n} shots, ${pick.length} keyframes in order]`]);
    return { frames: pick.map(s => s.img), text: head + (said ? L([`\n台词：${said}`, `\nSpeech: ${said}`]) : bad ? L([`\n（语音转写失败：${bad}）`, `\n(speech-to-text failed: ${bad})`]) : L(['\n（无台词或未配置语音转写）', '\n(no speech, or speech-to-text not set up)'])) };
  } finally { URL.revokeObjectURL(url); }
}
async function bcDecide(ok, btn) {
  btn.closest('.bc-ask').querySelectorAll('button').forEach(b => b.disabled = true);
  bcBusy = true; renderBots();
  const r = await postJ('/api/bot/chat/decide', { ok, lang: LANG }).catch(e => ({ error: e.message }));
  bcBusy = false;
  await bcLoad(); renderBots();
  if (r.error) toast(r.error);
}
