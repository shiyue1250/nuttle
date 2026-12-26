// 定时任务的报告：对话里是一张小卡（名字、时间、结论、前三条），点开是居中的弹窗，一条一块；同一个定时任务的前后几次能翻。
// 去序号时「4.9 元」「3 天内」这类开头的数字要留着；写法见 tasks.rs 的 REPORT：第一行结论 + 「## 标题」小节 + 「- **名称**：内容」；以前的两种写法（一条一行用 — 隔开、表格）也照样排
const RP_NUM = /(点赞|赞|评论|留言|阅读|浏览|播放|收藏|转发|Likes?|Comments?|Views?|Saves?|Shares?)\s*[:：]?\s*([\d.,]+\s*[万亿wWkKmM]?\+?)/g;
const RP_SRC = /^(原文|原帖|来源|链接|出处|Source|Original|Link)s?$/i, RP_KEY = /^(要点|一句话|摘要|概要|Key point|Summary|Gist)s?$/i, RP_STEP = /怎么开始|步骤|做法步骤|第一步|How to start|Steps?/i, RP_BY = /^(作者|发布者|Author|By)$/i, RP_AT = /时间|日期|^Time$|^Date$/i;
const rpLink = s => { const m = String(s).match(/\[((?:[^\[\]]|\[[^\[\]]*\])*)\]\((https?:\/\/[^\s)]+)\)/); return m ? { t: m[1].trim(), u: m[2], i: m.index, n: m[0].length } : null; };
const rpNums = s => [...String(s).matchAll(RP_NUM)].map(m => [m[1], m[2].replace(/\s+/g, '')]);
// 「作者 — 2026-12-25 14:33 — 点赞 1｜评论 0」：拆成作者、时间、数字，剩下的是说明
function rpMeta(it, text) {
  for (const p of String(text).split(/\s+[—–]+\s+|\s*——\s*/).map(x => x.replace(/^[\s—–\-·|｜]+|[\s—–\-·|｜]+$/g, '')).filter(Boolean)) {
    const nums = rpNums(p), left = p.replace(RP_NUM, '').replace(/[|｜·,，、\s]/g, '');
    if (nums.length && left.length < 3) it.nums.push(...nums);
    else if (/^\d{4}[-/年]\d{1,2}|^\d{1,2}[-/月]\d{1,2}|^\d{1,2}:\d{2}$/.test(p) && p.length < 24) it.at = p;
    else if (it.by == null && [...p].length <= 20 && !/[。；！？]/.test(p)) it.by = p;
    else it.lead = it.lead ? it.lead + '；' + p : p;
  }
}
const rpNew = (t = '', url = '') => ({ t, url, lead: '', rows: [], by: null, at: '', nums: [] });
function rpRow(it, k, v) {
  k = k.trim(); v = v.trim();
  if (!v || v === '—' || v === '-') return;
  if (RP_SRC.test(k)) {
    const l = rpLink(v);
    if (l) { it.url = l.u; if (!it.t) it.t = l.t; rpMeta(it, v.slice(0, l.i) + v.slice(l.i + l.n)); } else rpMeta(it, v);
  } else if (RP_KEY.test(k) && !it.lead) it.lead = v;
  else if (RP_BY.test(k)) it.by = v;
  else if (RP_AT.test(k) && v.length < 24) it.at = v;
  else if (rpNums(k + ' ' + v).length === 1 && /^[\d.,万亿wWkK+\s]+$/.test(v)) it.nums.push([k, v]);
  else it.rows.push([k, v]);
}
function rpParse(text) {
  const lines = String(text || '').replace(/\r/g, '').replace(/\n\n[^\n]+ · [^\n]+ #\d+\s*$/, '').split('\n'), hi = lines.findIndex(l => l.trim());
  const out = { head: hi < 0 ? '' : lines[hi].trim().replace(/^#{1,6}\s+/, ''), items: [], rest: [] }, body = lines.slice(hi + 1);
  if (body.some(l => /^#{2,4}\s+\S/.test(l.trim()))) {
    let it = null, code = false;
    for (const raw of body) {
      const l = raw.trim(), h = !code && l.match(/^#{2,4}\s+(.+)$/);
      if (/^```/.test(l)) code = !code;
      if (h) { const k = rpLink(h[1]); it = rpNew((k ? k.t : h[1]).replace(/^\d{1,2}(?:[、)）]|\.(?!\d))\s*/, '').replace(/\*\*/g, ''), k?.u); out.items.push(it); continue; }
      if (!it) { out.rest.push(raw); continue; }
      if (!l || /^-{3,}$/.test(l)) continue;
      const r = l.match(/^(?:[-*•]\s+)?\*\*([^*]{1,16}?)[:：]?\*\*\s*[:：]?\s*(.+)$/);
      if (r) rpRow(it, r[1], r[2]); else it.rows.push(['', l.replace(/^[-*•]\s+/, '')]);
    }
    return out;
  }
  for (let i = 0; i < body.length; i++) {
    const l = body[i].trim();
    // 表格：带链接的那一列是标题，其余列名就是项目名
    if (/^\|.*\|$/.test(l) && /^\|[\s:|-]+\|$/.test((body[i + 1] || '').trim())) {
      const cells = s => s.trim().replace(/^\||\|$/g, '').split(/(?<!\\)\|/).map(x => x.trim()), hd = cells(l);
      for (i += 2; i < body.length && /^\|.*\|$/.test(body[i].trim()); i++) {
        const c = cells(body[i]), it = rpNew(), at = c.findIndex(x => rpLink(x)), k = at < 0 ? null : rpLink(c[at]);
        it.t = k ? k.t : c[0]; it.url = k?.u || '';
        c.forEach((v, j) => { if (j !== (at < 0 ? 0 : at)) rpRow(it, hd[j] || '', v); });
        out.items.push(it);
      }
      i--; continue;
    }
    // 一条一行：「- [标题](网址) — 要点 — 作者 — 时间 — 点赞1｜评论0」
    const b = l.match(/^(?:[-*•]|\d{1,2}[.、)])\s+(.+)$/), k = b && rpLink(b[1]);
    if (k && k.i < 4) {
      const it = rpNew(k.t, k.u), ps = b[1].slice(k.i + k.n).split(/\s+[—–]+\s+/).map(x => x.trim()).filter(Boolean);
      // 第一段是要点，后面才是作者、时间、数字
      if (ps[0] && !rpNums(ps[0]).length && ps.length !== 1) it.lead = ps.shift();
      rpMeta(it, ps.join(' — ')); out.items.push(it);
    } else out.rest.push(body[i]);
  }
  return out;
}
const rpFit = it => { const i = it.rows.findIndex(([k]) => /适合度|推荐度|优先级|^Fit$|Priority/i.test(k)); if (i < 0) return null; const [k, v] = it.rows[i], m = v.match(/^\**(高|中|低|High|Medium|Low)\**\s*[。.，,；;：:—–-]*\s*/i); return m ? { i, k, lv: m[1], why: v.slice(m[0].length) } : null; };
function rpItem(it, i) {
  const f = rpFit(it), rows = it.rows.map((r, j) => f && j === f.i ? [L(['理由', 'Why']), f.why] : r).filter(r => r[1]);
  const steps = v => { const p = v.split(/\s*[；;]\s*/).filter(Boolean); return p.length > 1 ? `<ol>${p.map(x => `<li>${bcMd(x.replace(/^(?:第[一二三四五六七八九十]+步[.、：:]?|\d{1,2}(?:[、)）]|[.：:](?!\d)))\s*/, ''))}</li>`).join('')}</ol>` : bcMd(v); };
  const num = it.nums.filter(x => x[1] !== '0').map(([k, n]) => `<span class="num">${esc(k)} ${esc(n)}</span>`).join('');   // 0 不占地方
  const foot = [it.by && `<span translate="no">${esc(it.by)}</span>`, it.at && `<time class="num">${esc(it.at.replace(/^\d{4}[-/](?=\d{1,2}[-/])/, ''))}</time>`].filter(Boolean).join('');
  return `<article class="rp-it" translate="no"><i class="num">${i + 1}</i><div><h3 translate="no">${it.url ? extLink(it.url, esc(it.t)) : esc(it.t)}${f ? `<em class="${/高|High/i.test(f.lv) ? 'hi' : /低|Low/i.test(f.lv) ? 'lo' : ''}">${esc(f.k)} ${esc(f.lv)}</em>` : ''}</h3>
    ${it.lead ? `<p translate="no">${bcMd(it.lead)}</p>` : ''}${rows.length ? `<dl translate="no">${rows.map(([k, v]) => k ? `<dt>${esc(k)}</dt><dd>${RP_STEP.test(k) ? steps(v) : bcMd(v)}</dd>` : `<dd class="all">${bcMd(v)}</dd>`).join('')}</dl>` : ''}
    ${foot || num ? `<footer>${foot}<span class="grow"></span>${num}</footer>` : ''}</div></article>`;
}
const rpHtml = p => `<h2 translate="no">${bcMd(p.head)}</h2>${p.rest.some(l => l.trim()) && !p.items.length ? `<div class="bc-a" translate="no">${bcMd(p.rest.join('\n').trim())}</div>` : ''}${p.items.map(rpItem).join('')}${p.items.length && p.rest.some(l => l.trim()) ? `<div class="bc-a" translate="no">${bcMd(p.rest.join('\n').trim())}</div>` : ''}`;
// 任务名里的「：2 条新内容」单独当数字显示
const rpName = t => { const m = String(t).match(/^(.*?)[：:]\s*(\d+) 条新内容$/); return m ? [m[1], +m[2]] : [String(t), 0]; };

// 对话里的那张卡
function rpCard(id, title, text, at) {
  const p = rpParse(text), [name, n0] = rpName(title), more = +(text.match(/\n另有 (\d+) 条/) || [])[1] || 0, n = n0 || p.items.length + more;
  // 没分条的报告（如日报）：前三行要点
  const list = p.items.length ? p.items.map(x => x.t) : p.rest.map(l => l.match(/^\s*(?:\d{1,2}\.|[-*•])\s+(.+)$/)?.[1]).filter(Boolean).map(l => rpLink(l)?.t || l), dot = !p.items.length && !/^\s*\d{1,2}\./m.test(p.rest.join('\n'));
  return `<button type="button" class="rp-card" onclick="rpOpen(${id})"><span class="rp-h">${ndsIcon('timer')}<b translate="no">${esc(name)}</b>${n ? `<span class="num">${L([`${n} 条`, `${n} item${n > 1 ? 's' : ''}`])}</span>` : ''}<span class="grow"></span><time class="num">${new Date(at * 1000).toTimeString().slice(0, 5)}</time></span>
    <span class="rp-c" translate="no">${esc(tkPlain(p.head))}</span>${list.slice(0, 3).map((t, i) => `<span class="rp-l" translate="no"><i class="num">${dot ? '·' : i + 1}</i><span>${esc(tkPlain(t))}</span></span>`).join('')}</button>`;
}

// 弹窗：这个定时任务的历次报告，打开的是点的那一次
let rp = null;
async function rpOpen(id) {
  drOpen('drRep');
  const c = (tk?.items || []).find(x => x.id === id);
  rp = { list: c ? [c] : [], i: 0, id };
  rpShow();
  const sub = c ? 0 : (await req('/api/subs').catch(() => null))?.items?.find(s => s.last?.task === id)?.id, target = c?.target || (sub ? 'sub:' + sub : '');
  const r = target ? await tkReq('/api/tasks?limit=60&target=' + encodeURIComponent(target)).catch(() => null) : null;
  if (!rp || rp.id !== id || !$('drRep').open) return;
  const list = (r?.items || []).filter(x => x.status === 'done' && x.target === target), i = list.findIndex(x => x.id === id);
  if (i >= 0) rp = { list, i, id }; else if (!c) rp.miss = true;
  rpShow();
}
function rpShow() {
  const c = rp.list[rp.i], many = rp.list.length > 1, step = (d, t, on) => `<button type="button" class="nds-icon" onclick="rpGo(${d})"${on ? '' : ' disabled'} title="${t}" aria-label="${t}">${ndsIcon('next')}</button>`;
  $('rpT').textContent = c ? rpName(c.title)[0] : L(['报告', 'Report']);
  $('rpAt').textContent = c ? fuRel(c.ended || c.created, true) : '';
  // 旧的在左、新的在右
  put($('rpNav'), many ? step(1, L(['上一次', 'Previous']), rp.i < rp.list.length - 1) + `<span class="num">${rp.list.length - rp.i} / ${rp.list.length}</span>` + step(-1, L(['下一次', 'Next']), rp.i > 0) : '');
  $('rpFt').hidden = !c;
  put($('rpBody'), c ? rpHtml(rpParse(c.result_ref?.text || c.summary)) : rp.miss ? `<div class="empty">${L(['这份报告已不在记录里', 'This report is no longer on record'])}</div>` : `<div class="empty">${L(['读取中…', 'Loading…'])}</div>`);
}
function rpGo(d) { rp.i -= -d; rp.id = rp.list[rp.i].id; rpShow(); $('rpBody').scrollTop = 0; }
const rpText = () => { const c = rp.list[rp.i]; return c.result_ref?.text || c.summary; };
async function rpCopy(btn) { try { await navigator.clipboard.writeText(rpText()); okMark(btn, W('已复制', 'Copied')); } catch (e) { toast(e.message); } }
async function rpKeep(btn) {
  const c = rp.list[rp.i], d = new Date((c.ended || c.created) * 1000);
  btn.disabled = true;
  try {
    const r = await postJ('/api/pieces', { kind: 'report', title: `${rpName(c.title)[0]} ${d.getMonth() + 1}-${String(d.getDate()).padStart(2, '0')}`, body: rpText() });
    toast(W('已存入成品', 'Saved to pieces') + ' #' + r.id, { label: W('打开', 'Open'), run: () => { drClose('drRep'); pcGo(r.id); } });
  } catch (e) { toast(e.message); } finally { btn.disabled = false; }
}
// 继续问：回到 Bot 对话，输入框里带上这份报告的编号（Bot 用 task_status 读全文）
async function rpAsk() {
  const c = rp.list[rp.i]; await drClose('drRep');
  if (view !== 'bot') tab('bot');
  if (btTab !== 'chat') btTabSet('chat');
  ndsInsertPrompt('bc', L([`关于「${rpName(c.title)[0]}」的报告（定时任务 #${c.id}）：`, `About the report “${rpName(c.title)[0]}” (task #${c.id}): `]));
}
