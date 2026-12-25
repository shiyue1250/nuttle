// 视频号直播：右栏顶部录音播放器（固定元素，不随刷新重画），页签「口播 / 评论 / 总结」
const isLiveThread = r => r?.kind === 'live' && ['weixin', 'wechat-miniapp', 'douyin'].includes(r.platform);
let lvSum = { id: '', text: null, busy: false };
function thLive(r) {
  const kids = k => (r.children || []).find(c => c.kind === k) || { items: [] };
  const allSpeech = kids('live_speech').items, replay = r.platform === 'wechat-miniapp' && !!r.item?.replay;
  const sp = allSpeech.filter(x => replay ? (thTab === 'live' ? x.origin !== 'replay' : x.origin === 'replay') : x.origin !== 'replay'), cm = kids('live_comment').items, mb = kids('live_member').items, gd = Array.isArray((r.item || {}).products) ? r.item.products : [];
  const replayFiles = replay && thTab !== 'live';
  const au = $('thLiveAu'), src = '/api/live/audio?id=' + encodeURIComponent(r.id) + (replayFiles ? '&replay=1' : '');
  // 刚开始记录时录音文件还是空的，播放器报「错误」后不会自己重试：出错了就换个地址再取
  const noAudio = lvFiles.id === r.id && !!lvFiles.replay === replayFiles && lvFiles.v && !lvFiles.v.audio;
  if (noAudio) { au.pause(); au.removeAttribute('src'); au.hidden = true; }
  else if (au.hidden || !au.src.split('&t=')[0].endsWith(src) || au.error) { au.src = src + (au.error ? '&t=' + Date.now() : ''); au.hidden = false; au.dataset.at = Date.now(); }
  // 录音一直在变长，播放器只认打开时的长度（停在 0:00 / 8:01）：在录、没在放时隔 20 秒重新取一次
  else if (lvFiles.v?.recording && au.paused && Date.now() - (+au.dataset.at || 0) > 20000) { au.src = src + '&t=' + Date.now(); au.dataset.at = Date.now(); }
  if (!(r.platform === 'wechat-miniapp' ? ['sp', 'cm', 'sum', ...(replay ? ['live'] : [])] : r.platform === 'douyin' ? ['sp', 'cm', 'mb', 'gd', 'sum'] : ['sp', 'cm', 'gd', 'sum']).includes(thTab)) thTab = 'sp';
  lvFilesShow(r.id, replayFiles);
  if (replayFiles && !lvFiles.v?.audio) au.hidden = true;
  if (lvSum.id !== r.id || (replay && r.item.replay.complete && !lvSum.text)) { lvSum = { id: r.id, text: null, busy: false }; fetch('/api/live/summary?id=' + encodeURIComponent(r.id)).then(x => x.json()).then(x => { if (lvSum.id === r.id && (x.text || x.moments)) { lvSum.text = x.text || null; lvSum.mo = x.moments; lvSum.rep = x.report || null; renderThread(); } }); }
  $('thTabs').hidden = false; $('thSort').hidden = true; $('thCount').textContent = '';
  put($('thTabs'), `<button data-t="sp" onclick="thTabSet('sp')">${L(['口播', 'Speech'])} ${sp.length}</button><button data-t="cm" onclick="thTabSet('cm')">${L(['评论', 'Comments'])} ${kids('live_comment').captured ?? cm.length}</button>${r.platform === 'douyin' ? `<button data-t="mb" onclick="thTabSet('mb')">${L(['进场', 'Arrivals'])} ${kids('live_member').captured ?? mb.length}</button>` : ''}<button data-t="gd" onclick="thTabSet('gd')">${L(['商品', 'Products'])} ${gd.length}</button><button data-t="sum" onclick="thTabSet('sum')">${L(['总结', 'Summary'])}</button>`);
  if (r.platform === 'wechat-miniapp') $('thTabs').querySelectorAll('[data-t=gd]').forEach(b => b.remove());
  if (replay && allSpeech.some(x => x.origin !== 'replay')) $('thTabs').insertAdjacentHTML('beforeend', `<button data-t="live" onclick="thTabSet('live')">${L(['直播片段', 'Live excerpts'])}</button>`);
  document.querySelectorAll('#thTabs button').forEach(b => b.classList.toggle('act', b.dataset.t === thTab));
  // 实时转写：这一分钟还没入库的句子和没说完的半句，跟着 /api/state 每 3 秒更新（liveRec）
  const tail = liveRecNow?.id === r.id ? liveRecNow.tail : null;
  lvTailAt = tail?.offset;
  // 在录：带动效的状态（实时转写是跳动的声波，每分钟一段是呼吸点）；详情里也能开始 / 暂停（和侧栏同一个按钮逻辑）
  const rec = !(r.item || {}).recording ? '' : tail ? `<span class="lv-on"><i class="wave"><b></b><b></b><b></b></i>${L(['实时转写中', 'Transcribing live'])}</span>`
    : `<span class="lv-on"><i class="dot"></i>${L(['记录中', 'Recording'])}</span>`;
  const here = liveRecNow?.id === r.id ? liveRecNow : null;
  const replayError = replay ? ((here?.recording ? here.error : here?.error || r.item.replay.error) || '') : '';
  const replayStage = replay ? (here?.stage || r.item.replay.state || '') : '';
  // 评论取完之后（下载、转写、总结）不再用到微信里那个回放窗口：告诉用户可以关掉（我没必要看完，也没必要同步播放着）
  const replayFree = replay && !replayError && /^(下载回放|转写回放口播|生成回放总结)/.test(replayStage);
  const replayBusy = replay && !replayError && !!here?.recording;   // 正在处理：状态前带跳动的声波，看得出在干活
  const emptySpeech = replayError || (replay ? replayStage || L(['尚未开始转写，点击“处理回放”', 'Start processing to transcribe this replay']) : L(['暂无口播文字，开始记录后自动转写', 'No speech yet; recording transcribes automatically']));
  const tot = +here?.total || 0, done = Math.min(+here?.done || 0, tot);
  $('thNote').title = replayError || replayStage;
  $('thNote').innerHTML = replayBusy ? `<span class="lv-on lv-go"><i class="wave"><b></b><b></b><b></b></i>${esc(replayStage)}</span>` + (tot > 0 && replayStage.startsWith('转写回放口播') ? `<span class="lv-bar"><progress max="${tot}" value="${done}"></progress>${lvClock(done)} / ${lvClock(tot)}</span>` : '') : replay ? esc(replayStage || (replayError ? L(['处理失败', 'Processing failed']) : '')) : rec;
  $('thLiveBtn').hidden = !here || (replay && thTab === 'live');
  $('thLiveVidSw').hidden = replay ? !replayFiles : !here;
  $('thLiveVidLabel').textContent = replay ? L(['保留画面', 'Keep video']) : L(['录画面', 'Record video']);
  $('thLiveVidSw').title = replay ? L(['关闭后，回放处理成功只保留音频；已保存画面可在右侧单独删除', 'When off, successful processing keeps only audio. Delete saved video separately on the right.']) : L(['约 500 MB/小时', 'About 500 MB/hour']);
  { const t = $('thLiveVidSw').firstElementChild; t.classList.toggle('on', liveVideoOn); t.setAttribute('aria-checked', liveVideoOn); }
  if (here) { $('thLiveBtn').textContent = here.recording ? L(['暂停', 'Pause']) : here.mode === 'replay' ? here.complete ? L(['查看总结', 'View summary']) : here.resume ? L(['继续处理', 'Resume processing']) : L(['处理回放', 'Process replay']) : here.resume ? L(['继续记录', 'Resume']) : L(['开始记录', 'Start recording']); $('thLiveBtn').classList.toggle('pri', !here.recording); }
  if (thTab === 'sp' || thTab === 'live') {
    return lvPut(sp.length || tail ? [...sp].sort((a, b) => (+a.offset || 0) - (+b.offset || 0)).map(x => `<div class="lv-seg"><button onclick="lvSeek(${+x.offset || 0})">${lvClock(+x.offset || 0)}</button><p>${esc(x.content || '')}</p></div>`).join('') + (tail ? `<div class="lv-seg" id="lvTail">${lvTail(tail)}</div>` : '')
      : `<div class="lv-wait">${replayBusy ? `<span class="lv-on lv-go"><i class="wave"><b></b><b></b><b></b></i>${esc(emptySpeech)}</span>` : `<span>${esc(emptySpeech)}</span>`}${replayFree ? `<small>${replayStage.startsWith('下载回放') ? L(['已取得回放视频，正在下载；可关闭微信中的回放，无需看完', 'Downloading the replay; you can close it in WeChat']) : L(['回放视频已下载，可关闭微信中的回放，无需看完', 'The replay video is downloaded. You can close the replay in WeChat'])}</small>` : ''}</div>`);
  }
  if (thTab === 'cm' || thTab === 'mb') {
    const rows = thTab === 'mb' ? mb.map(x => ({ ...x, content: L(['进入直播间', 'joined']) })) : cm;
    // 抖音：财富等级（菱形）、粉丝团等级（心形），和抖音页面上一样放在名字前；礼物行前加礼物图标
    const lv = c => `${+c.pay_level ? `<span class="tag" title="${L(['财富等级', 'Wealth level'])}">💎${+c.pay_level}</span>` : ''}${+c.fans_level ? `<span class="tag" title="${esc(L(['粉丝团', 'Fan club']) + (c.fans_club ? ' ' + c.fans_club : ''))}">♥${+c.fans_level}</span>` : ''}${c.type === 'gift' ? '🎁' : ''}`;
    // 评论前面是收到的钟点（录音里的位置暂停 / 重启后和钟点对不上，显示位置会被当成钟点）；
    // 有录音位置的点了从那里听，名字灰色加冒号，和说的话分开
    const hm = t => new Date(+t * 1000).toTimeString().slice(0, 8);
    return lvPut(rows.length ? [...rows].sort((a, b) => (+a.seq || 0) - (+b.seq || 0)).map(c => `<div class="lv-cm">${c.offset != null ? `<button class="at" onclick="lvSeek(${+c.offset})" title="${L([`从 ${lvClock(+c.offset)} 回听`, `Play from ${lvClock(+c.offset)}`])}">${c.create_time ? hm(c.create_time) : lvClock(+c.offset)}</button>` : c.create_time ? `<span class="at">${hm(c.create_time)}</span>` : ''}${+c.identity === 3 ? `<span class="tag">${L(['主播', 'Host'])}</span>` : ''}${lv(c)}<span class="who">${esc(c.nickname || '')}${L(['：', ': '])}</span>${wxEmo(esc(c.content || ''))}</div>`).join('')
      : `<div class="empty">${kids(thTab === 'mb' ? 'live_member' : 'live_comment').skipped ? L(['读取中…', 'Loading…']) : thTab === 'mb' ? L(['暂无进场', 'No arrivals yet']) : L(['暂无评论', 'No comments yet'])}</div>`);
  }
  // 商品：直播间商品卡推送记下的讲解时段（点时间跳录音）、下单次数；按第一次讲的先后，没讲过只被下单的在后
  if (thTab === 'gd') {
    const first = g => (g.spans || [])[0]?.[0] ?? Infinity;
    const yuan = n => '¥' + (+n).toFixed(2).replace(/\.00$/, '');
    return put($('thList'), gd.length ? [...gd].sort((a, b) => first(a) - first(b)).map(g => `<div class="lv-gd">${g.img ? `<img src="${esc(cimg(g.img))}" alt="" loading="lazy" style="cursor:zoom-in" onclick="picOpen(${esc(JSON.stringify([cimg(g.img)]))}, 0, ${esc(JSON.stringify([g.title || '']))})" onerror="this.style.visibility='hidden'">` : '<img alt="">'}<div>
      <div class="t">${g.list_no != null ? `<span class="tag">${esc(String(g.list_no))}${zu('号')}</span> ` : ''}${esc(g.title || L(['（打开购物袋后补全）', '(fills in once you open the bag)']))}</div>
      <div class="m">${[g.price != null ? `<b>${yuan(g.price)}</b>${g.market_price != null && +g.market_price > +g.price ? `<s>${yuan(g.market_price)}</s>` : ''}` : '', +g.orders ? `${L(['下单', 'Orders'])} ${+g.orders}` : '', +g.sold ? `${L(['已售', 'Sold'])} ${+g.sold}` : '', (g.spans || []).length ? '' : L(['未讲解', 'Not presented'])].filter(Boolean).join(' · ')}</div>
      ${(g.spans || []).length ? `<div class="w">${g.spans.map(x => `<button onclick="lvSeek(${+x[0] || 0})" title="${L(['回听', 'Play'])}">${lvClock(+x[0] || 0)}–${x[1] == null ? L(['在讲', 'now']) : lvClock(+x[1])}</button>`).join('')}</div>` : ''}
    </div></div>`).join('')
      : `<div class="empty">${L(['暂无商品', 'No products yet'])}</div>`);
  }
  if (lvSum.busy) $('thNote').innerHTML = `<span class="lv-on lv-go"><i class="wave"><b></b><b></b><b></b></i>${L(['总结中，约半分钟…', 'Summarizing, about half a minute…'])}</span>`;
  const fig = lvSum.rep || lvSum.mo?.minutes?.length ? `<iframe class="lv-rep" title="${L(['总结', 'Summary'])}" srcdoc="${esc(lvRepDoc(r))}" onload="lvRepFit(this)"></iframe>` : '', go = s => `<button class="mini${lvSum.text ? '' : ' pri'}" onclick="lvSummarize(${jsq(r.id)})"${lvSum.busy ? ' disabled' : ''}>${L(s)}</button>`;
  put($('thList'), lvSum.text ? fig + `${lvSum.rep ? '' : `<div class="lv-sum">${lvSumHtml(lvSum.text)}</div>`}<div style="margin-top:var(--sp-3)">${go(['重新总结', 'Summarize again'])} <button class="mini" onclick="lvShare(${jsq(r.id)}, this)">${L(['分享…', 'Share…'])}</button></div><div class="ob-sh" data-ref="${esc('live:' + r.id)}"></div>`
    : `<div class="empty">${L(['把口播和评论整理成时间线、商品、知识点', 'Turn speech and comments into a timeline, products and takeaways'])}<div style="margin-top:var(--sp-3)">${go(['生成总结', 'Summarize'])}</div></div>` + fig);
  if (lvSum.text) obShFill();   // 分享过的：按钮下一行「已分享 · 到期 · 复制链接 · 停止分享」（同主题 / 在做）
}
// 录像元素固定拿一次引用：它会被挪进左栏封面区，左栏重画时被换掉（脱离页面），按 id 就找不到了——
// 曾因此打开直播详情就报错、侧栏和通知都点不开
const LV_VID = document.getElementById('thLiveVid');
// 录音 / 录像占用与删除：30 秒内用上次取的；有录像就在左栏封面位置放第一段
let lvFiles = { id: '', at: 0, v: null };
function lvFilesShow(id, replay = false) {
  if (lvFiles.id !== id || !!lvFiles.replay !== replay || Date.now() - lvFiles.at > 10000) {
    lvFiles = { id, replay, at: Date.now(), v: lvFiles.id === id && !!lvFiles.replay === replay ? lvFiles.v : null };
    fetch('/api/live/files?id=' + encodeURIComponent(id) + (replay ? '&replay=1' : '')).then(x => x.json()).then(v => { if (lvFiles.id === id && !!lvFiles.replay === replay && !v.error) { lvFiles.v = v; lvFilesShow(id, replay); if (v.audio && $('thLiveAu').hidden && dlgThread.open && th?.id === id) renderThread(); } });
  }
  const v = lvFiles.v, el = $('thLiveFiles'), vd = LV_VID;
  const parts = v?.video || [], vb = parts.reduce((n, p) => n + (+p.bytes || 0), 0);
  el.hidden = !v || (!v.audio && !vb);
  // 多段都列出来：最新的在最前；每段的时长 = 下一段起点 − 这段起点，最后一段在录就标「在录」
  const curN = +(vd.src.match(/[?&]n=(\d+)/) || [])[1];
  const chips = parts.map((p, i) => ({ p, end: parts[i + 1]?.offset })).reverse().map(({ p, end }) => `<button class="mini${curN === p.n && !vd.hidden ? ' on' : ''}" onclick="lvPart(${p.n})">${L([`第 ${p.n} 段`, `Part ${p.n}`])} · ${lvClock(+p.offset || 0)}${end != null ? `–${lvClock(+end)}` : v.recording ? ` · ${L(['在录', 'live'])}` : ''}</button>`).join('');
  if (!el.hidden) {
    const row = (kind, label, bytes, extra = '') => `<span class="lv-file-row"><span class="lv-file-name">${label}</span><span>${fmtBytes(bytes)}</span>${v.recording || v.processing ? '' : `<button class="mini ghost danger-t" onclick="lvFilesDel(${jsq(id)}, '${kind}', this)">${L(['删除', 'Delete'])}</button>`}${extra}</span>`;
    put(el, (v.audio ? row('audio', L(['音频文件', 'Audio file']), v.audio) : '') + (vb ? row('video', L(['视频文件', 'Video file']), vb, parts.length > 1 ? `<span class="lv-parts">${chips}</span>` : '') : ''));
  }
  // 在录：放最新那一段并跟到末尾（——原来永远放第 1 段，
  // 中断回来续录的是新的一段，播放器还停在旧画面）；不在录：照旧从第 1 段回放
  const live = !!v?.recording, first = live ? parts[parts.length - 1] : parts[0], src = first ? `/api/live/video?id=${encodeURIComponent(id)}&n=${first.n}${lvFiles.replay ? '&replay=1' : ''}` : '';
  const slot = $('thLeft').querySelector('.th-media');
  if (v && !v.audio) { const au = $('thLiveAu'); au.pause(); au.removeAttribute('src'); au.hidden = true; }
  if (!first || !slot) { slot?.classList.remove('has-vid'); if (!vd.hidden) { vd.pause(); vd.hidden = true; vd.removeAttribute('src'); $('thMain').after(vd); } return; }
  if (vd.parentNode !== slot) { slot.append(vd); slot.classList.add('has-vid'); slot.style.setProperty('--ar', vd.videoWidth ? `${vd.videoWidth}/${vd.videoHeight}` : '9/16'); }
  // 换了一场才换回第一段；同一场已经在放（可能是点时间换到的别的段）不动——在录时出了新的一段，换到新的那段
  // 出了新的一段才自动换过去（你点了旧的一段在看，不会被拉回来）
  const same = vd.src.includes(`/api/live/video?id=${encodeURIComponent(id)}&`) && vd.src.includes('&replay=1') === !!lvFiles.replay;
  if (vd.hidden || !same || (live && +vd.dataset.top !== first.n)) {
    vd.dataset.top = first.n;
    lvPart(first.n, true);
  }
}
// 放某一段：在录的最新那段 = 跟直播（静音，视频号页面里已经在放声音，跟到末尾）；其余从头放、有声音
function lvPart(n, auto) {
  const vd = LV_VID, v = lvFiles.v, parts = v?.video || [];
  const live = !!v?.recording && parts[parts.length - 1]?.n === n;
  vd.src = `/api/live/video?id=${encodeURIComponent(lvFiles.id)}&n=${n}${lvFiles.replay ? '&replay=1' : ''}${auto ? '' : '&t=' + Date.now()}`;
  vd.hidden = false;
  if (live) { vd.dataset.live = '1'; vd.muted = true; } else { delete vd.dataset.live; vd.muted = false; }
  vd.addEventListener('loadedmetadata', () => { const box = vd.closest('.th-media'); if (box && vd.videoWidth) box.style.setProperty('--ar', `${vd.videoWidth}/${vd.videoHeight}`); vd.currentTime = live ? Math.max(0, vd.duration - 3) : 0; if (live || !auto) vd.play().catch(() => {}); }, { once: true });
  if (!auto) { $('thLiveAu').pause(); lvFilesShow(lvFiles.id, !!lvFiles.replay); }
}
// 口播 / 评论都往下加：切到这个页签、或者本来就在底部时，画完滚到底；往上翻着看旧的不拉回去
// 在录的跟到最新，已经结束的从头看
const lvOn = () => !!liveRecNow?.recording && liveRecNow.id === th?.id;
let lvSeen = '';
function lvPut(html) {
  const box = $('thList'), key = th.id + thTab;
  const first = lvSeen !== key, stick = lvOn() && (first || box.scrollHeight - box.scrollTop - box.clientHeight < 150);
  lvSeen = key;
  put(box, html);
  // 刚打开详情时弹窗可能还没显示出来，滚动设不上：显示出来后再补一次
  if (stick) { box.scrollTop = box.scrollHeight; setTimeout(() => { box.scrollTop = box.scrollHeight; }, 80); }
}
// 跟直播：在录的那一段文件一直在变长，播放器只认打开时的长度——播到头就重新取一次，从刚才停的位置接着放（落后直播几秒）
LV_VID.addEventListener('ended', () => {
  const vd = LV_VID;
  if (!vd.dataset.live || !lvFiles.v?.recording) return;
  const at = vd.currentTime;
  vd.src = vd.src.split('&t=')[0] + '&t=' + Date.now();
  vd.addEventListener('loadedmetadata', () => { vd.currentTime = Math.min(at, vd.duration); vd.play().catch(() => {}); }, { once: true });
});
async function lvFilesDel(id, kind, anchor) {
  if (!['audio', 'video'].includes(kind) || lvFiles.id !== id) return;
  const v = lvFiles.v || {}, replay = !!lvFiles.replay;
  if (v.recording || v.processing) return;
  const bytes = kind === 'audio' ? +v.audio || 0 : (v.video || []).reduce((n, p) => n + (+p.bytes || 0), 0);
  if (!bytes) return;
  const audio = kind === 'audio';
  const confirmed = await askPop(anchor, {
    title: audio ? L(['删除音频文件？', 'Delete audio file?']) : L(['删除视频文件？', 'Delete video file?']),
    msg: L([`释放 ${fmtBytes(bytes)}。口播文字、评论、商品和总结都会保留。${audio ? '保留的视频仍可播放。' : '保留的音频仍可按时间回听。'}`, `Frees ${fmtBytes(bytes)}. Transcript, comments, products and summary stay. ${audio ? 'Any saved video remains playable.' : 'Any saved audio remains available for timed playback.'}`]),
    input: false, danger: true, ok: L(['确认删除', 'Confirm delete'])
  });
  if (confirmed === null) return;
  try {
    const response = await fetch('/api/live/files', { method: 'DELETE', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ id, replay, kind }) });
    const text = await response.text();
    if (!response.ok) return toast('✗ ' + text);
    const fresh = await fetch('/api/live/files?id=' + encodeURIComponent(id) + (replay ? '&replay=1' : '')).then(x => x.json());
    if (lvFiles.id === id && !!lvFiles.replay === replay) {
      lvFiles = { id, replay, at: Date.now(), v: fresh };
      if (dlgThread.open && th?.id === id) renderThread();
    }
    toast(kind === 'audio' ? L(['已删除音频文件', 'Audio file deleted']) : L(['已删除视频文件', 'Video file deleted']));
  } catch { toast(L(['删除或刷新失败，可重试', 'Delete or refresh failed; try again'])); }
}
let lvTailAt;
const lvTail = t => `<button onclick="lvSeek(${+t.offset || 0})">${lvClock(+t.offset || 0)}</button><p>${esc(t.text || '')}<span class="sub">${esc(t.partial || '')}</span></p>`;
const lvClock = s => [Math.floor(s / 3600), Math.floor(s / 60) % 60, Math.floor(s % 60)].map(n => String(n).padStart(2, '0')).join(':');
// 还在录的录音会变长，播放器只知道打开时的长度：要跳的位置超出了就重新取一次录音再跳
function lvSeek(s) {
  // 点时间回听：不再跟直播，打开声音（跟直播时静音，视频号页面里已经在放声音）
  delete LV_VID.dataset.live; LV_VID.muted = false;
  // 有录像、这个位置在录像里：跳录像（各段按开始位置排，取最后一个不晚于 s 的；超出这段的长度就退回录音）
  const vd = LV_VID, parts = (lvFiles.v?.video || []).filter(p => +p.offset <= s), part = parts[parts.length - 1];
  if (part && !vd.hidden) {
    const src = `/api/live/video?id=${encodeURIComponent(lvFiles.id)}&n=${part.n}${lvFiles.replay ? '&replay=1' : ''}`;
    const go = () => { if (vd.duration > s - part.offset) { $('thLiveAu').pause(); vd.currentTime = s - part.offset; vd.play().catch(() => {}); } else lvSeekAudio(s); };
    if (!vd.src.split('&t=')[0].endsWith(src) || !(vd.duration > s - part.offset)) { vd.src = src + '&t=' + Date.now(); vd.addEventListener('loadedmetadata', go, { once: true }); return; }
    return go();
  }
  lvSeekAudio(s);
}
function lvSeekAudio(s) {
  const au = $('thLiveAu');
  if (lvFiles.v && !lvFiles.v.audio) return toast(L(['录音已删除，无法回听', 'Audio has been deleted']));
  LV_VID.pause();
  if (!(au.duration > s)) {
    au.src = au.src.split('&t=')[0] + '&t=' + Date.now();
    au.addEventListener('loadedmetadata', () => { au.currentTime = Math.min(s, au.duration || s); au.play().catch(() => {}); }, { once: true });
    return;
  }
  au.currentTime = s; au.play().catch(() => {});
}
async function lvSummarize(id) {
  lvSum.busy = true; renderThread();
  const r = await post('/api/live/summary', { id });
  lvSum.busy = false;
  if (r.error) { renderThread(); return toast('✗ ' + r.error); }
  if (lvSum.id === id) lvSum.text = r.text;
  renderThread();
  // 分享过这场：快照跟着换，分享页 10 分钟内跟上
  if ((obShares ||= (await req('/api/share-links').catch(() => null))?.items || []).some(x => x.obj === 'live:' + id && !x.expired)) setTimeout(() => lvShareSave(id), 1500);
  fetch('/api/live/summary?id=' + encodeURIComponent(id)).then(x => x.json()).then(x => { if (lvSum.id === id && x.moments) { lvSum.mo = x.moments; lvSum.rep = x.report || null; renderThread(); } }).catch(() => {});
}
// 只有文字的总结（模型没按结构给）：正文里的 [时:分:秒] 都能点着回听；数字与节奏图在上面的报告里
const lvSumHtml = text => bcMd(text).replace(/(<[^>]*>)|\[?(\d{1,2}):([0-5]\d):([0-5]\d)\]?/g, (x, tag, a, b, c) => tag || `<button class="at" onclick="lvSeek(${+a * 3600 + +b * 60 + +c})">${a}:${b}:${c}</button>`);
// 分享（要和囤囤鼠里看到的一样）：把总结页签当时的样子连同用到的样式存成快照，分享页原样显示。
// 分享页不跑脚本：去掉点击；商品图换回原图网址（本机的图片代理外面打不开）；颜色按当时的主题取成固定值
// 总结报告整页（live-report.js 的 lvReport）：界面 iframe 与分享页同一份
const LV_VARS = ['--panel', '--panel2', '--line', '--line2', '--fg', '--dim', '--mute', '--accent', '--accent-fg', '--accent-soft', '--tint', '--tint-fg', '--font'];
const lvRepDoc = (r, share) => {
  const it = r.item || {}, cs = getComputedStyle(document.documentElement);
  return lvReport({ rep: lvSum.rep, mo: lvSum.mo, live: { title: it.title, author: it.author, comments: r.children?.find(c => c.kind === 'live_comment')?.captured, secs: it.audio_secs || it.replay?.duration || Math.max(0, it.end_time - it.start_time) || 0 }, goods: it.products || [], share,
    vars: share ? '' : `--bg:${cs.getPropertyValue('--panel')};${LV_VARS.map(k => `${k}:${cs.getPropertyValue(k)}`).join(';')}`, dark: !share && document.documentElement.dataset.theme === 'night' });
};
function lvPic(u) { picOpen([cimg(u)], 0); }   // 报告在 iframe 里，够不着 cimg，点图走这里
// 报告有多高框就多高：窗口变窄、字体装好后内容会变高
function lvRepFit(f) { const b = f.contentDocument.body, fit = () => { f.style.height = b.offsetHeight + 'px'; }; fit(); new ResizeObserver(fit).observe(b); }
function lvShareHtml() {
  if (!th || !lvSum.text) return '';
  const doc = lvRepDoc(th, true), src = document.querySelector('#thList .lv-sum');
  if (!src) return doc;
  const box = src.cloneNode(true);
  box.querySelectorAll('*').forEach(e => { for (const a of [...e.attributes]) if (/^on/i.test(a.name)) e.removeAttribute(a.name); });
  box.querySelectorAll('img').forEach(i => { const u = new URL(i.getAttribute('src'), location.href).searchParams.get('u'); if (u) i.setAttribute('src', u); i.removeAttribute('loading'); });
  const wrap = document.createElement('div'); wrap.appendChild(box);
  let css = '';
  for (const sh of document.styleSheets) {
    let rules; try { rules = sh.cssRules; } catch { continue; }
    for (const r of [...rules].flatMap(r => r instanceof CSSLayerBlockRule ? [...r.cssRules] : r)) {
      if (!r.selectorText) continue;
      const hit = r.selectorText.split(/,(?![^(]*\))/).some(x => { try { const q = x.replace(/:{1,2}[\w-]+(\([^)]*\))?/g, '').trim(); return q && wrap.querySelector(q); } catch { return false; } });
      if (hit) css += r.cssText + '\n';
    }
  }
  const cs = getComputedStyle(document.documentElement), vars = [...new Set(css.match(/--[\w-]+/g) || [])];
  const root = vars.map(v => `${v}:${cs.getPropertyValue(v).trim()}`).filter(x => !x.endsWith(':')).join(';');
  return doc.replace('</main>', () => `<style>.nt-share{${root};background:var(--panel);color:var(--fg);font-size:var(--fs-sm);line-height:1.7}.nt-share :is(ul,ol){padding-left:1.6em}\n${css}</style><div class="nt-share card">${box.outerHTML}</div></main>`);
}
async function lvShareSave(id) {
  const html = lvShareHtml();
  if (!html) return false;
  const r = await post('/api/live/share-html', { id, html });
  if (r.error) { toast('✗ ' + r.error); return false; }
  return true;
}
async function lvShare(id, btn) {
  if (await lvShareSave(id)) obShare('live:' + id, btn);
}
// 侧栏「正在记录直播」
let liveRecNow = null, liveVideoOn = false;
async function liveVideoSet(on) {
  const r = await post('/api/live/video', { on });
  if (r.error) return toast('✗ ' + r.error);
  liveVideoOn = on;
  if (dlgThread.open && th?.kind === 'live') renderThread();
  const replay = dlgThread.open && th?.platform === 'wechat-miniapp' && !!th?.item?.replay;
  toast(replay ? (on ? L(['已开启保留画面，已删除的画面不会重新下载', 'Video retention on; deleted video is not downloaded again']) : L(['回放处理成功后只保留音频；已保存画面可单独删除', 'Successful processing keeps audio only; delete saved video separately'])) : on ? L(['已开启录画面', 'Video recording on']) : L(['已关闭录画面，仍录声音', 'Video off; audio continues']));
  if (!on) setTimeout(() => { lvFiles.at = 0; if (dlgThread.open && th?.kind === 'live') renderThread(); }, 1500);
}
// 重取正开着的这场直播；没取到留着上一份，下一次变化再取
const lvReload = (platform, id) => req(thApi({ platform, kind: 'live', id })).then(x => { if (th?.id === x.id) { th = lvKeep(x); renderThread(); } }).catch(e => console.warn('直播详情没取到', e));
function liveRec(v) {
  const was = liveRecNow;
  liveRecNow = v || null;
  if (was?.recording !== v?.recording || was?.stage !== v?.stage) lvFiles.at = 0;
  // 正开着这场直播的口播：这一分钟入库了（换了一分钟）或停了，重取详情；否则只更新最后一行，不打断滚动
  if (dlgThread.open && isLiveThread(th) && (th.id === v?.id || th.id === was?.id) && thTab === 'sp') {
    const t = v?.id === th.id ? v.tail : null, el = $('lvTail'), box = $('thList');
    if ((t?.offset ?? null) !== (lvTailAt ?? null) || !el !== !t) lvReload(th.platform, th.id);
    else if (el && t) {
      const end = box.scrollHeight - box.scrollTop - box.clientHeight < 40;
      el.innerHTML = lvTail(t);
      if (end) box.scrollTop = box.scrollHeight;
    }
  }
  // 开始 / 暂停 / 离开直播间：正开着这场的详情就重取（页签旁的按钮、「记录中」状态跟着变）
  if (dlgThread.open && isLiveThread(th) && (th.id === v?.id || th.id === was?.id) && (was?.recording !== v?.recording || !was !== !v)) lvReload(th.platform, th.id);
  const el = $('liveRec');
  el.hidden = !v;
  if (!v) return;
  el.classList.toggle('idle', !v.recording);
  const replay = v.mode === 'replay';
  const label = v.recording ? replay ? L(['正在处理直播回放', 'Processing replay']) : L(['正在记录直播', 'Recording live']) : replay ? L(['识别到直播回放', 'Replay detected']) : L(['识别到直播', 'Live stream detected']);
  const who = [v.platform === 'wechat-miniapp' ? L(['企业微信', 'WeCom']) : v.platform === 'douyin' ? L(['抖音', 'Douyin']) : L(['视频号', 'Channels']), v.anchor || v.title, v.error || (v.recording && replay ? [v.stage, v.done ? lvClock(v.done) + (v.total ? ' / ' + lvClock(v.total) : '') : ''].filter(Boolean).join(' · ') : '')].filter(Boolean).join(' · ');
  $('liveRecT').title = who;
  $('liveRecT').innerHTML = `<b class="live-rec-label">${esc(label)}</b><small class="live-rec-who">${esc(who)}</small>`;
  $('liveRecB').textContent = v.recording ? L(['暂停', 'Pause']) : replay ? v.complete ? L(['查看总结', 'View summary']) : v.resume ? L(['继续处理', 'Resume processing']) : L(['处理回放', 'Process replay']) : v.resume ? L(['继续记录', 'Resume']) : L(['开始记录', 'Start recording']);
  if (replay && dlgThread.open && isLiveThread(th) && th.id === v.id && (v.done !== was?.done || v.recording !== was?.recording || v.stage !== was?.stage)) {
    lvReload('wechat-miniapp', v.id);
    if (v.complete) req('/api/live/summary?id=' + encodeURIComponent(v.id)).then(r => { if (lvSum.id === v.id && r.text) { lvSum.text = r.text; renderThread(); } }).catch(e => console.warn('直播总结没取到', e));
  }
}
// 没在录时只有之前录过的才有详情可看
function liveRecOpen() { if (liveRecNow && (liveRecNow.recording || liveRecNow.resume)) openThread({ platform: liveRecNow.platform || 'weixin', kind: 'live', id: liveRecNow.id }); }
// 新直播进直播间不自动录，点「开始记录」才录；录的时候「暂停」，再点「继续记录」接着往后录。之前录过、上次不是点暂停停的，电脑自动接着录
async function liveRecBtn() {
  const v = liveRecNow;
  if (!v) return;
  if (v.mode === 'replay' && v.complete) { await openThread({ platform: 'wechat-miniapp', kind: 'live', id: v.id }); thTabSet('sum'); return; }
  // 没设语音转写：口播只留录音，先说一声；下好模型后的口播照常出字
  if (!v.recording) {
    const ready = await asrGate(v.mode === 'replay' ? L(['取消', 'Cancel']) : v.platform === 'wechat-miniapp' ? L(['只录音', 'Audio only']) : L(['只录音与评论', 'Audio and comments only']), v.mode !== 'replay');
    if (!ready || (v.mode === 'replay' && ready !== 'ready')) return;
  }
  const r = await post(v.recording ? '/api/live/stop' : '/api/live/start', { id: v.id });
  if (r.error) return toast('✗ ' + r.error);
  liveRec(v.recording ? { ...v, recording: false, resume: true, tail: null } : { ...v, recording: true });
  if (v.mode === 'replay' && !v.recording) { await openThread({ platform: 'wechat-miniapp', kind: 'live', id: v.id }); } else if (dlgThread.open && th?.kind === 'live' && th.id === v.id) renderThread();
  toast(v.recording ? L(['已暂停记录', 'Recording paused']) : L(['开始记录', 'Start recording']));
}
// 直播的口播 / 评论一直往下加：切过来停在底部（最新的那条）；其余页签照旧回到顶部
function thTabSet(t) {
  thTab = t;
  // 直播：切到评论 / 进场而那份还没取（只拿了条数）→ 先取再画
  // 取过的（stale）先照旧显示，马上补上离开期间新来的；从没取过的（skipped）整份取一次，显示「读取中…」
  const k = isLiveThread(th) && lvTabKind(), c = k && (th.children || []).find(c => c.kind === k);
  if (c?.stale) refreshThread();
  else if (c?.skipped) {
    const id = th.id, t0 = Math.floor(Date.now() / 1000);
    fetch(thApi({ platform: th.platform, kind: 'live', id })).then(x => x.json()).then(x => { if (!x.error && th?.id === id && thTab === t) { lvSince[id + k] = t0; th = lvKeep(x); renderThread(); } });
  }
  renderThread(); const box = $('thList'); box.scrollTop = lvOn() && ['sp', 'cm', 'mb'].includes(t) ? box.scrollHeight : 0; fadeIn(box); }
