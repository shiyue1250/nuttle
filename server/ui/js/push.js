// ── Webhook 推送：设置页一行一个地址；新进来的数据由后台按范围推过去 ──
let push = null, pushId = null;
const PUSH_FMT = { json: ['通用 JSON', 'JSON'], wecom: ['企业微信群机器人', 'WeCom bot'], dingtalk: ['钉钉群机器人', 'DingTalk bot'], feishu: ['飞书群机器人', 'Feishu bot'], bark: ['Bark', 'Bark'], ntfy: ['ntfy', 'ntfy'], feishu_bitable: ['飞书多维表格', 'Feishu Base'] };
const PUSH_URL_K = { wecom: ['群机器人地址（Webhook）', 'Bot webhook URL'], dingtalk: ['群机器人地址（Webhook）', 'Bot webhook URL'], feishu: ['群机器人地址（Webhook）', 'Bot webhook URL'], bark: ['Bark 地址（App 内复制，含 key）', 'Bark URL (with key)'], ntfy: ['主题地址（如 https://ntfy.sh/主题）', 'Topic URL (e.g. https://ntfy.sh/topic)'], feishu_bitable: ['多维表格链接', 'Base table link'], json: ['地址', 'URL'] };
const psFmtHint = () => {
  const f = $('psFormat').value;
  $('psBtHint').hidden = f !== 'feishu_bitable';
  $('psAdv').hidden = f !== 'json' && f !== 'feishu';   // 签名密钥：自建服务；飞书群机器人开了签名校验时也要
  $('psUrlK').textContent = L(PUSH_URL_K[f] || PUSH_URL_K.json);
};
// 平台范围（设置页第二批：原生单选改分段器）
const psScopeV = () => $('psScope').querySelector('.act')?.dataset.v || 'all';
function psScopeShow(v) { $('psScope').querySelectorAll('button').forEach(b => b.classList.toggle('act', b.dataset.v === v)); $('psPlats').hidden = v !== 'some'; }
function psScopeSet(v) { drDirty('drPush'); psScopeShow(v); }
function pushView(v) {
  const form = v === 'form';
  $('psListView').hidden = form; $('psFormView').hidden = !form; $('psFormFt').hidden = !form; $('psListFt').hidden = form; $('psBack').hidden = !form;
  if (!form) { drDirtySet.delete('drPush'); $('psTitle').textContent = L(['推送', 'Push']); }
}
const hostOf = u => { try { return new URL(u).host; } catch { return u; } };
async function loadPush() {
  const got = await req('/api/push').catch(e => { if (!push) put($('pushList'), errBar(L(['无法读取推送设置', 'Couldn’t load push settings']), e.message, 'loadPush()')); });
  if (!got) return;
  push = got;
  const ts = push.targets;
  // 设置页第二批：行照邮箱账户 / 我的设备——头像 + 两行字 + 开关，次要操作在 ⋯
  put($('pushList'), ts.length ? `<div class="dr-grp">${ts.map(t => `<div class="ml-row"><span class="fl-av" style="--h:${flHue(t.name)}" aria-hidden="true" translate="no">${esc(flInit(t.name))}</span>
      <div class="ml-main"><b translate="no">${esc(t.name)}</b>
        <span class="sub">${esc(hostOf(t.url))} · ${L(PUSH_FMT[t.format] || [t.format, t.format])} · ${t.contents ? (t.platforms.length ? esc(t.platforms.map(platName).join(W('、', ', '))) : L(['全部平台', 'All platforms'])) + (t.comments ? L([' · 含评论', ' · with comments']) : '') : L(['不推新内容', 'No new content'])}${t.insights ? L([' · 含 AI 结论', ' · with AI findings']) : ''}${t.follows ? L([' · 含关注的更新', ' · with follow updates']) : ''}${t.failed ? ` · <span class="stt bad">${L(['失败', 'failed'])} ${t.failed}</span>` : ''}</span></div>
      <span class="track${t.enabled ? ' on' : ''}" role="switch" aria-checked="${t.enabled}" tabindex="0" title="${t.enabled ? '已开启，点击关闭' : '已关闭，点击开启'}"
          onclick="pushToggle(${t.id})" onkeydown="if(event.key===' '||event.key==='Enter'){event.preventDefault();this.click()}"><span class="knob"></span></span>
        ${wkMore(`<button class="ghost" onclick="pushTest(${t.id},this)">${L(['测试', 'Test'])}</button><button class="ghost" onclick="pushEdit(${t.id})">${L(['编辑', 'Edit'])}</button><hr class="wk-hr"><button class="ghost danger-t" onclick="pushDel(${t.id})">${L(['删除', 'Delete'])}</button>`)}</div>`).join('')}</div>`
    : `<span class="sub">${L(['暂无推送地址', 'No push targets yet'])}</span>`);
  // 设置「推送」一行的摘要：几个地址、最近一次推出去是什么时候、有没有失败
  const off = ts.filter(t => !t.enabled).length, fail = ts.reduce((n, t) => n + (t.failed || 0), 0), last = push.log.find(q => q.state === 'sent');
  put($('pushSum'), ts.length ? `${L([`${ts.length} 个地址`, `${ts.length} target${ts.length > 1 ? 's' : ''}`])}${off ? `<span class="sub">${L([`${off} 个停用`, `${off} off`])}</span>` : ''}${last ? `<span class="sub">${L(['最近一次推送 ', 'last sent '])}${fmtAgo(last.sent_at || last.created)}</span>` : ''}${fail ? `<span class="stt bad">${L([`失败 ${fail}`, `${fail} failed`])}</span>` : ''}`
    : `<span class="sub">${L(['暂无推送地址', 'No push targets yet'])}</span>`);
  const name = id => push.targets.find(t => t.id === id)?.name || '#' + id;
  put($('pushLogBody'), push.log.length ? `<div class="mini-list">${push.log.map(q => `<div class="it"><div style="min-width:0">
      <div class="tt" translate="no">${esc(name(q.target_id))} · <span class="sub">${esc(q.ref)}</span></div>
      <div class="mt">${q.state === 'sent' ? `<span class="stt on">${L(['已发', 'Sent'])}</span>` : q.state === 'failed' ? `<span class="stt bad" title="${esc(oneLang(q.last_error) || '')}">${L(['失败', 'Failed'])}</span> <span class="sub">${esc(oneLang(q.last_error) || '')}</span>`
        : `<span class="stt">${L(['待发', 'Pending'])}</span>${q.attempts ? ` <span class="sub">${L([`已重试 ${q.attempts} 次`, `retried ${q.attempts}×`])}${W('：', ': ')}${esc(oneLang(q.last_error) || '')}</span>` : ''}`} · ${fmtAgo(q.sent_at || q.created)}</div></div></div>`).join('')}</div>`
    : '<span class="sub">暂无发送记录</span>');
}
let psForm = 0;   // 每打开一次表单换一个编号：两张都是「新建」时 pushId 都是 null，靠它分清迟到的结果属于哪张（81A）
function pushEdit(id) {
  const t = push?.targets.find(x => x.id === id);
  pushId = t ? t.id : null; psForm++;
  if (!$('drPush').open) drOpen('drPush');
  $('psTitle').textContent = t ? L(['编辑推送地址', 'Edit push target']) : L(['添加推送地址', 'Add a push target']);
  $('psName').value = t?.name || ''; $('psUrl').value = t?.url || ''; $('psFormat').value = t?.format || 'wecom'; psFmtHint();
  $('psNote').textContent = '';
  $('psSecret').value = ''; $('psSecret').placeholder = t?.has_secret ? L(['已保存，留空则不修改', 'Saved; leave blank to keep']) : L(['选填', 'Optional']);
  $('psAdv').open = !!t?.has_secret;
  $('psContents').checked = t ? t.contents : true; $('psComments').checked = !!t?.comments; $('psInsights').checked = t ? t.insights : true; $('psFollows').checked = !!t?.follows;
  const sel = new Set(t?.platforms || []);
  psScopeShow(sel.size ? 'some' : 'all');
  // 只列连上了的平台（没连的推不出东西）；以前选过、现在没连的也列上，免得保存时被悄悄丢掉
  const ps = CATALOG.filter(c => sel.has(c.id) || PLATS?.platforms.some(x => x.id === c.id && x.installed));
  put($('psPlats'), ps.map(c => `<label><input type="checkbox" value="${esc(c.id)}"${sel.has(c.id) ? ' checked' : ''} onchange="drDirty('drPush')"> <span translate="no">${esc(L(c.name))}</span></label>`).join(''));
  $('psPlats').hidden = !sel.size;
  pushView('form');
  drDirtySet.delete('drPush');
  setTimeout(() => $('psUrl').focus(), 30);
}
// 推送表单此刻的样子（81A）：提交时记下，回来时比——一样才算存上的就是现在这版
const psSig = () => JSON.stringify([...$('psFormView').querySelectorAll('input,nt-select')].map(e => e.type === 'checkbox' || e.type === 'radio' ? e.checked : e.value));
// 保存：进行中不再受理；新建存上就把返回的编号接到这张表单上，再存是改同一个地址；
// 只有回来时表单还是提交时那版才回列表，期间又改了就留在表单、标「上次提交已保存，当前更改尚未保存」；期间换了目标 / 关了表单，迟到结果不动它
async function pushSave(btn = $('psFormFt').querySelector('button.pri')) {
  if (btn?.getAttribute('aria-busy')) return;
  btn?.setAttribute('aria-busy', 'true');
  try { await pushSave0(); } finally { btn?.removeAttribute('aria-busy'); }
}
async function pushSave0() {
  const t = push?.targets.find(x => x.id === pushId), sec = $('psSecret').value.trim(), f = $('psFormat').value;
  const some = psScopeV() === 'some';
  const body = { name: $('psName').value.trim() || $('psFormat').selectedOptions[0].textContent, url: $('psUrl').value, format: f, contents: $('psContents').checked, comments: $('psComments').checked, insights: $('psInsights').checked, follows: $('psFollows').checked,
    platforms: some ? [...$('psPlats').querySelectorAll('input:checked')].map(i => i.value) : [], enabled: t ? t.enabled : true };
  if (some && !body.platforms.length) return toast(L(['至少选一个平台', 'Pick at least one platform']));
  if (pushId) body.id = pushId;
  if (sec && (f === 'json' || f === 'feishu')) body.secret = sec;
  const form = psForm, sig = psSig(), note = t => { $('psNote').textContent = t; };
  note('');
  let r;
  try { r = await post('/api/push', body); } catch (e) { r = { error: e.message }; }
  const gone = $('psFormView').hidden || psForm !== form;   // 已经离开这张表单（回了列表或开了另一张）
  if (r.error) { if (gone) return toast(L([`上一个推送地址没有保存：${r.error}`, `The previous push target wasn’t saved: ${r.error}`])); return note(L([`没有保存：${r.error}`, `Not saved: ${r.error}`])); }   // 输入照旧留着，可再点保存
  loadPush();
  if (gone) return toast(L(['已保存', 'Saved']));   // 不动后来打开的表单
  pushId = r.id ?? pushId;   // 新建的接上返回的编号，再存是改同一个
  $('psTitle').textContent = L(['编辑推送地址', 'Edit push target']);
  if (psSig() !== sig) return note(L(['上次提交已保存，当前更改尚未保存', 'The last submit was saved; your newer changes aren’t']));   // 留在表单，未存保护照旧
  pushView('list'); toast(L(['已保存', 'Saved']));
}
async function pushToggle(id) {
  const t = push.targets.find(x => x.id === id);
  const r = await post('/api/push', { ...t, enabled: !t.enabled });
  if (r.error) toast(r.error);
  loadPush();
}
async function pushTest(id, btn) {
  btn.disabled = true;
  const r = await post('/api/push/test', { id });
  btn.disabled = false;
  toast(r.error || L([`测试成功`, `Test sent`]));
}
async function pushDel(id) {
  const t = push.targets.find(x => x.id === id);
  if (await askPop(document.activeElement, { title: `删除推送地址「${t.name}」？`, msg: L(['待发内容与发送记录一并删除', 'Pending items and history are deleted too']), input: false, ok: '删除', danger: true }) === null) return;
  const r = await fetch('/api/push?id=' + id, { method: 'DELETE' }).then(r => r.json()).catch(e => ({ error: e.message }));
  if (r.error) toast(r.error);
  loadPush();
}
