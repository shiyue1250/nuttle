// 完整导出：一个 ZIP，每张表一份 JSON Lines
async function exportAll(btn) {
  btn.disabled = true; const t = btn.textContent; btn.textContent = L(['导出中…', 'Exporting…']);
  const r = await post('/api/export/all', {});
  btn.disabled = false; btn.textContent = t;
  if (r.error) return toast(r.error);
  toast(L([`已导出 ${r.counts.entities} 条内容 → ${r.file}`, `Exported ${r.counts.entities} items → ${r.file}`]));
  openExports();
}
// 审批规则：每类 AI 申请要我批 / 直接做
const POLICY = [['install', ['连接平台', 'Connect a platform']], ['uninstall', ['卸载平台', 'Uninstall a platform']], ['part_on', ['开启平台功能', 'Turn on a platform feature']],
  ['part_off', ['关闭平台功能', 'Turn off a platform feature']], ['visit', ['打开网页供你查看', 'Open a page for you']],
  ['follow_keyword', ['关注关键词', 'Follow a keyword']], ['follow_author', ['关注作者', 'Follow an author']],
  ['wechat_read', ['读入关注的微信会话', 'Import a followed WeChat chat']], ['discover', ['记录新网站', 'Record a new site']],
  ['capture', ['暂停 / 恢复采集', 'Pause / resume capture']], ['pi_native', ['Bot 执行工具（命令、文件、外部服务）', 'Bot tools (commands, files, external services)']]];
// 权限只显示「已确认」的值：读成功或写成功才更新 polOk；写失败下拉回到已确认值、就地写原因 + 重试；
// 每项各自编号，迟到结果不覆盖后来的选择；读不到时抽屉里自己写原因 + 重试（原来一直「读取中…」、错误在背后的设置行）
let polOk = null, polErr = '', polRow = {}, polSeq = {}, polLoadSeq = 0, polBulk = null;
const POL_V = v => v === 'auto' ? L(['直接执行', 'Just do it']) : L(['需要批准', 'Ask me']);
async function loadPolicy() {
  const seq = ++polLoadSeq;
  let p, e = '';
  try { p = await req('/api/approvals/policy'); } catch (x) { e = x.message || String(x); }
  if (seq !== polLoadSeq) return;   // 迟到的旧一轮不算
  if (p && !p.error) { polOk = p; polErr = ''; } else polErr = e || p?.error || L(['读取失败', 'Failed']);
  polRender();
}
function polRender() {
  const box = $('polList'), retry = `<a class="olink" role="button" tabindex="0" onclick="loadPolicy()" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a>`;
  if (!polOk) {   // 从来没读到过：不知道就不画下拉（不把未知回填成「需要批准」冒充服务器值）
    put($('polSum'), polErr ? `<span class="sub">${L(['无法读取', 'Couldn’t load'])}</span>` : '');
    return put(box, polErr ? `<div class="wk-err" role="alert">${L(['无法读取 AI 权限：', 'Couldn’t load AI permissions: '])}${esc(polErr)} · ${retry}</div>` : `<span class="sub">${L(['读取中…', 'Loading…'])}</span>`);
  }
  const p = polOk, auto = k => k !== 'wechat_read' && p[k] === 'auto';   // 读入本机微信会话后端始终要人批（platforms.rs auto_ok），这里不给改
  const ask = POLICY.filter(([k]) => !auto(k)).length;
  put($('polSum'), (ask === POLICY.length ? L(['全部需要批准', 'Everything asks you first']) : L([`${ask} 类需要批准，${POLICY.length - ask} 类直接执行`, `${ask} ask you first, ${POLICY.length - ask} just happen`]))
    + (polErr ? `<span class="sub">${L(['（未更新）', ' (not refreshed)'])}</span>` : ''));
  const fk = document.activeElement?.closest?.('#polList [data-k]')?.dataset.k;
  box._h = null;   // 下拉的显示值要按已确认值重画（HTML 没变时 put 会跳过，下拉就停在没存上的选择上）
  put(box, (polErr ? `<div class="wk-err" role="alert">${L(['未能更新：', 'Couldn’t update: '])}${esc(polErr)}${L(['，以下是上次读到的', ' — showing the last copy'])} · ${retry}</div>` : '')
    + (polBulk ? `<div class="wk-err" role="alert">${L([`未全部改为「${POL_V(polBulk.v)}」`, `Couldn’t set all to “${POL_V(polBulk.v)}”`])}${W('：', ': ')}${esc(polBulk.err)} · <a class="olink" role="button" tabindex="0" onclick="setPolicyAll(${jsq(polBulk.v)}, this)" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a></div>` : '')
    + POLICY.map(([k, n]) => { const r = polRow[k], v = r?.busy ? r.want : auto(k) ? 'auto' : 'ask';
      // 设置页第二批：二选一的下拉改分段器，行收进一个分组容器
      const off = k === 'wechat_read' || r?.busy ? ' disabled' : '';
      return `<div class="pol-r"><span>${esc(L(n))}</span>
    <div class="seg" data-k="${k}"${r?.busy ? ' aria-busy="true"' : ''}>${[['ask', L(['需要批准', 'Ask me'])], ['auto', L(['直接执行', 'Just do it'])]].map(([o, s]) => `<button type="button" class="${v === o ? 'act' : ''}"${off} onclick="${v === o ? '' : `setPolicy(${jsq(k)}, '${o}')`}">${s}</button>`).join('')}</div></div>`
      + (r?.err ? `<div class="wk-err" role="alert">${L([`未改为「${POL_V(r.want)}」`, `Not changed to “${POL_V(r.want)}”`])}${W('：', ': ')}${esc(r.err)} · <a class="olink" role="button" tabindex="0" onclick="setPolicy(${jsq(k)}, ${jsq(r.want)})" onkeydown="keyAct(event,this)">${L(['重试', 'Retry'])}</a></div>` : ''); }).join(''));
  if (fk) box.querySelector(`[data-k="${fk}"] .act`)?.focus();
  if ($('drExt')?.open && ext) extRender();   // 外部服务里「需要批准 / 会改动数据」跟着这里的设置
}
async function setPolicyAll(v, at) {
  // 批量放开先确认，列出会改的；全部收紧不用确认。放开要按真实现状列：读不到就不列（82B）
  if (v === 'auto') {
    let p;
    try { p = await req('/api/approvals/policy'); if (p?.error) throw new Error(p.error); } catch (e) { polErr = e.message; polRender(); return toast(L([`无法读取当前权限，不能确定更改范围：${e.message}`, `Couldn’t read the current permissions: ${e.message}`])); }
    const l = POLICY.filter(([k]) => k !== 'wechat_read' && p[k] !== 'auto');
    if (!l.length) return toast(L(['已经全部直接执行', 'Everything already just happens']));
    const ok = await askPop(at, { title: L(['全部改为直接执行？', 'Let everything just happen?']), msg: L([`以下 ${l.length} 项不再事先询问，AI 可直接操作：`, `These ${l.length} will no longer ask you first: `]) + l.map(([, n]) => L(n)).join(L(['、', ', '])),
      actions: [['', L(['取消', 'Cancel']), 'pri'], ['go', L(['全部直接执行', 'Let them all happen']), 'danger']] });
    if (ok !== 'go') return;
  }
  // 全部赋同一个值（绝对赋值，读不到现状也能收紧）；失败就地写、可重试，成功才算已确认
  const body = Object.fromEntries(POLICY.filter(([k]) => k !== 'wechat_read').map(([k]) => [k, v]));
  const r = await post('/api/approvals/policy', body).catch(e => ({ error: e.message }));
  if (r.error) { polBulk = { v, err: r.error }; return polRender(); }
  polBulk = null; polRow = {}; Object.keys(polSeq).forEach(k => polSeq[k]++);   // 之前单项还没回来的结果作废
  if (polOk) polOk = { ...polOk, ...body };
  polRender(); toast(L(['已保存', 'Saved']));
  loadPolicy();
}
async function setPolicy(k, v) {
  const seq = polSeq[k] = (polSeq[k] || 0) + 1;
  polRow[k] = { want: v, busy: true }; polRender();
  const r = await post('/api/approvals/policy', { [k]: v }).catch(e => ({ error: e.message }));
  if (polSeq[k] !== seq) return;   // 之后又选了 / 批量改了：这次结果不算
  if (r.error) { polRow[k] = { want: v, err: r.error }; return polRender(); }   // 下拉回到已确认值，就地写原因 + 重试
  delete polRow[k]; polOk = { ...polOk, [k]: v };   // 写成功才算已确认
  polRender(); toast(L(['已保存', 'Saved']));
  loadPolicy();
}
// 定期整理（每天 / 每周 / 每月）：关注范围 = 平台 + 关键词；到点建任务，能用模型就自动处理
let digest = null, digestReadSeq = 0;
async function loadDigest() {
  const seq=++digestReadSeq, generation=teamPageGeneration;
  digestP=null;
  const next=await digestRead();
  if(seq!==digestReadSeq||generation!==teamPageGeneration)return;
  const changed=digest?.enabled!==next?.enabled;
  digest=next;
  if (!digest) return;
  if(changed&&inBriefEmpty()){
    const refocus=$('inRes').contains(document.activeElement);
    renderInRes();
    if(refocus)$('inRes').querySelector('button')?.focus({preventScroll:true});
  }
  // 简报页顶上的胶囊：开着写频率与时间，关着写「关」；点开是下面的设置卡
  const fq = { day: ['每天', 'daily'], week: ['每周', 'weekly'], month: ['每月', 'monthly'] };
  put($('inDgBtn'), `${ndsIcon('sliders')}<span>${L(['简报：', 'Brief: '])}${digest.enabled
    ? `${digest.freqs.map(f => L(fq[f] || [f, f])).join(L(['、', ', ']))} ${esc(digest.time)}` : L(['关', 'off'])}</span>`);
  $('dgTrial').hidden=!dsContext('bc');
  ndsBriefState();
  $('dgTrial').textContent=W('预览与投递记录','Preview and receipts');
  $('dgOn').className = 'track' + (digest.enabled ? ' on' : '');
  { const nx = digestNext(digest); $('dgNext').textContent = nx ? nx.toLocaleString(LANG === 'en' ? 'en' : 'zh-CN', { month: 'short', day: 'numeric', weekday: 'short', hour: '2-digit', minute: '2-digit' }) : L(['已暂停', 'Paused']); }
  $('dgOn').setAttribute('aria-checked', digest.enabled);
  if (document.activeElement !== $('dgTime')) $('dgTime').value = digest.time;
  // 频率：每天 / 每周 / 每月可以同时开，各记各的上次
  $('dgFreq').querySelectorAll('input').forEach(i => { i.checked = digest.freqs.includes(i.value); });
  const last = [['last_run', ['每天', 'daily']], ['last_week', ['每周', 'weekly']], ['last_month', ['每月', 'monthly']]].filter(([k]) => digest[k]).map(([k, n]) => `${L(n)} ${fmtAgo(digest[k])}`);
  $('dgNote').textContent = Object.keys(digest.pending || {}).length ? L(['正在更新知识，完成后生成简报', 'Updating knowledge; the brief comes right after'])
    : last.length ? L(['上次：', 'Last: ']) + last.join(' · ') : '';
}
const dgBody = () => ({ time: $('dgTime').value || '08:00', freqs: [...$('dgFreq').querySelectorAll('input:checked')].map(i => i.value) });
async function dgSave() {
  const r = await post('/api/digest', dgBody());
  toast(r.error || L(['已保存', 'Saved']));
  loadDigest();
}
async function dgToggle() {
  if(!digest?.enabled&&dsContext('bc'))return dgTrial(true);
  const r = await post('/api/digest', digest?.enabled?{enabled:false}:{...dgBody(), enabled:true});
  if (r.error) toast(r.error);
  loadDigest();
}
async function dgRun(btn) {
  btn.disabled = true;
  let r;
  try{
    await postJ('/api/digest', dgBody());
    r=await postJ('/api/digest/run',{});
  }catch(e){return toast(e.message)}
  finally{btn.disabled=false}
  // 知识要先更新的，更新完自动出（waiting）；出好了直接选中那一份
  toast(r.error || (r.created ? L(['简报已生成', 'Your brief is ready']) : r.waiting ? L(['先更新知识，随后生成', 'Updating knowledge; the brief follows'])
    : L(['无变化，未生成', 'Nothing changed'])));
  if (r.created) inSel = r.job_id;
  loadDigest(); loadInsights();
}
