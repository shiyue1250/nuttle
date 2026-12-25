// ── 邮箱 Bot：等你回 + 每日邮件简报。只读邮箱，「不用回」只记在囤囤鼠里
let mb = null;
const mbDay = r => { const d = new Date(r.created * 1000); return LANG === 'en' ? d.toLocaleDateString('en', { month: 'short', day: 'numeric' }) : `${d.getMonth() + 1}-${String(d.getDate()).padStart(2, '0')}`; };
const mbAge = at => { const d = Math.floor((Date.now() / 1000 - at) / 86400); return d < 1 ? L(['今天', 'Today']) : d < 2 ? L(['昨天', 'Yesterday']) : L([`${d} 天`, `${d} days`]); };
const mbOpenMail = id => openThread({ platform: 'mail', kind: 'mail', id });
async function mbDismiss(id) {
  const r = await post('/api/mailbot/dismiss', { id });
  if (r.error) return toast('✗ ' + r.error);
  mb.awaiting = mb.awaiting.filter(m => m.id !== id);
  renderBots(); fuLoad(true);
}
async function mbRun(btn) {
  btn.disabled = true;
  const r = await post('/api/mailbot/run', {});
  btn.disabled = false;
  if (r.error) return toast('✗ ' + r.error);
  if (!r.created) return toast(L(['暂无新邮件', 'No new mail']));
  await loadBots();
  mbOpen(r.id);
}
// 邮箱简报与等你回（原型 renderL2Mail）：一页 = 四个数字 + 左「等你回」+ 右这一期简报与附件；从 Bot 里的「打开 ›」、首页卡片、任务进来
let mbB = null, mbQ = '';
async function mbOpen(id) {
  const b = await req('/api/mailbot/brief?id=' + id).catch(e => (toast(e.message), null));
  if (!b) return;
  mbB = b; mbQ = '';
  nwSubGo('mail');
}
function mailRender() {
  const b = mbB, it = (js, t, n) => `<button class="ghost" onclick="${js}">${t}${n ? `<small class="num">${n}</small>` : ''}</button>`;
  $('scT').textContent = L(['邮件简报', 'Mail brief']); $('scS').textContent = b ? mbDay(b) : '';
  put($('scR'), agMore(it("pfGo('mail')", L(['邮箱账户', 'Mail accounts']), b?.accounts) + it('mbSettings(this)', L(['推送到…', 'Push to…']))) + `<button class="btn-ok" onclick="mbRun(this)">${L(['立即出简报', 'Make a brief now'])}</button>`);
  if (!b) return put($('scMail'), dsNone('inbox', L(['暂无邮件简报', 'No mail brief yet'])));
  const c = b.counts || {}, q = mbQ.trim().toLowerCase(), h = (t, n, end = '') => `<h3 class="lk-h">${t}<span class="num">${n || ''}</span>${end}</h3>`;
  const wait = b.awaiting.filter(m => !q || ((m.from_name || '') + ' ' + (m.subject || '') + ' ' + (m.ai || '')).toLowerCase().includes(q));
  const row = (id, t, s, end = '') => `<div class="lk-ln"><button type="button" class="lk-x" onclick="mbOpenMail(${jsq(id)})" translate="no"><b>${esc(t)}</b>${s ? `<small>${esc(s)}</small>` : ''}</button>${end}</div>`;
  put($('scMail'), `<div class="nw-two"><section>${h(L(['等你回', 'Awaiting reply']), b.awaiting.length, b.awaiting.length > 8 ? `<input id="mbQIn" type="search" value="${esc(mbQ)}" placeholder="${L(['搜索发件人、主题…', 'Search sender, subject…'])}" oninput="mbQ=this.value;const p=this.selectionStart;$('scMail')._h=null;mailRender();const i=$('mbQIn');i.focus();i.setSelectionRange(p,p)">` : '')}`
    + (wait.map(m => row(m.id, m.subject || m.from_name || '', [m.from_name, m.ai].filter(Boolean).join(' · '), `<span class="lk-hv mb-do"><button type="button" class="lk-more" onclick="botAskFromK(${jsq(L(['起草回复《', 'Draft a reply to “']) + (m.subject || '') + L(['》的邮件', '”']))})">${L(['起草回复', 'Draft reply'])}</button><button type="button" class="lk-more" onclick="mbDismiss(${jsq(m.id)}).then(()=>mbOpen(${b.id}))">${L(['不用回', 'No reply needed'])}</button></span><time>${mbAge(m.at)}</time>`)).join('')
      || `<p class="lk-none">${q ? L(['未找到', 'Nothing found']) : L(['无待回邮件', 'Nothing awaiting reply'])}</p>`)
    + `</section><section>${h(L(['往来', 'Conversations']), b.active.length, `<small>${L([`共 ${b.total} 封 · 通知 ${c.notification || 0} · 订阅 ${c.subscription || 0} · 广告 ${c.ad || 0}`, `${b.total} emails · ${c.notification || 0} notices · ${c.subscription || 0} subs · ${c.ad || 0} ads`])}</small>`)}`
    + (b.active.map(m => row(m.id, m.subject || m.from_name || '', [m.from_name, m.ai].filter(Boolean).join(' · '), `<span class="lk-r">${L([`${m.count} 封`, `${m.count}`])}</span>`)).join('') || `<p class="lk-none">${L(['暂无往来动态', 'No conversations'])}</p>`)
    + (b.attachments.length ? h(L(['附件', 'Attachments']), b.attachments.length) + b.attachments.map(x => row(x.mail, x.name, x.from_name, `<span class="lk-r">${fmtBytes(x.size || 0)}</span>`)).join('') : '') + `</section></div>`);
}
// 简报设置：推送到哪个地址，默认不推（给这个能力，怎么用客户自己定）。每天 08:00 出，时间暂不在界面上改
async function mbSettings(btn) {
  const pt = (await req('/api/push').catch(() => ({}))).targets?.filter(t => t.format !== 'feishu_bitable') || [];
  if (!pt.length) return toast(L(['暂无推送地址', 'No push targets yet']), { label: L(['添加', 'Add']), run: () => drOpen('drPush') });
  const anchor = btn.closest('details') || btn;
  const p = askPop(anchor, { title: L(['推送到', 'Push to']), msg: L([`每天 ${mb.config.time} 生成`, `Daily at ${mb.config.time}`]), ok: L(['保存', 'Save']),
    options: [['', L(['不推送', 'Do not push'])], ...pt.map(t => [t.id, t.name])] });
  $('paSel').value = String(mb.config.push[0] ?? '');
  const v = await p;
  if (v === null) return;
  const r = await post('/api/mailbot', { push: v ? [+v] : [] });
  if (r.error) return toast('✗ ' + r.error);
  mb.config = r; toast(L(['已保存', 'Saved']));
}

