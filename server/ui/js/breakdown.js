// ── 拆解：按拆解配方把这条内容拆成零件，每条带原话；默认只手动拆 ──
let tpData = null, tpBusy = '';
const tpKey = r => `${r.platform}/${r.kind}/${r.id}`;
async function tpLoad(r, force) {
  if (force || tpData?.key !== tpKey(r)) {
    const q = new URLSearchParams({ platform: r.platform, kind: r.kind, id: r.id });
    tpData = { key: tpKey(r), ...(await req('/api/parts?' + q).catch(() => ({ recipes: [], items: [], shots: [] }))) };
    if (tpData.shots?.length) tpLlmOk = await tpModelOk();
  }
  tpRender();
}
// 这条的视频资源（没有或是图片就是 null）；拆镜头要下载好的文件
const tpRes = () => { const s = th?.resource; return s && !s.live && !/image/.test(s.kind || '') ? s : null; };   // 实况图当图片看，不拆镜头
// 用哪份配方：视频（下载了或已经拆过）先拆镜头，否则拆正文
function tpRecipe() {
  const v = tpRes();
  return tpData.recipes.find(x => x.media === 'video' && (v || tpData.shots.length)) || tpData.recipes.find(x => x.media !== 'video');
}
const fmtDur = t => `${Math.floor(t / 60)}:${String(Math.floor(t % 60)).padStart(2, '0')}`;
// 花了多久（秒）：45 秒 / 3 分 20 秒 / 1 小时 5 分
const fmtTook = s => { s = Math.round(s); const h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60, x = s % 60; return h ? L([`${h} 小时${m ? ` ${m} 分` : ''}`, `${h} h${m ? ` ${m} min` : ''}`]) : m ? L([`${m} 分${x ? ` ${x} 秒` : ''}`, `${m} min${x ? ` ${x} s` : ''}`]) : L([`${x} 秒`, `${x} s`]); };
const tpAt = x => x.at.shot ? L([`第 ${x.at.shot} 镜 · ${fmtDur(x.at.t0)}–${fmtDur(x.at.t1)}`, `Shot ${x.at.shot} · ${fmtDur(x.at.t0)}–${fmtDur(x.at.t1)}`])
  : x.at.comment ? L([`第 ${x.at.comment} 条评论`, `Comment ${x.at.comment}`]) : L([`第 ${x.at.para} 段`, `Para ${x.at.para}`]);
let tpOpen = '';   // 展开着镜头列表的那一条：同一条来了新数据、左栏重画后照旧展开
function tpRender() {
  const el = $('thParts');
  if (!el || !th || tpData?.key !== tpKey(th)) return;
  const rc = tpRecipe();
  el.hidden = !rc && !tpData.items.length;
  if (el.hidden) { put($('thGo'), ''); return put(el, ''); }
  const rs = Object.fromEntries(tpData.recipes.map(x => [x.id, x]));
  const busy = tpBusy === tpData.key;
  const its = tpData.items, q = new URLSearchParams({ platform: th.platform, kind: th.kind, id: th.id });
  const vid = rc?.media === 'video';
  const nShot = its.filter(x => x.type === 'shot').length || tpData.shots.length, shot = x => vid && x.type === 'shot';
  put($('thGo'), (vid && (its.some(x => x.recipe === rc.id) || tpData.shots.length) ? `<button class="btn-ok" style="height:32px;padding:0 14px" onclick="sbOpen(th)">${L([`分镜表 (${nShot}) ›`, `Storyboard (${nShot}) ›`])}</button>` : ''));   // 聊天消息点开就直接进群聊页，所以这里不放「打开群聊」
  // 还没拆时按钮本身就叫「拆镜头」，标题旁不再重复写一遍；拆过才写「拆镜头 · N」说明结果来自哪种拆法（UX-G04）
  put(el, `<div class="tp-h"><b>${L(['拆解', 'Parts'])}</b><span class="sub">${its.length ? (rc ? esc(L([rc.name.zh, rc.name.en])) + ' · ' : '') + its.length : ''}</span><span class="grow"></span>
      ${rc ? `<button class="mini" ${busy ? 'disabled' : ''} title="${vid ? L(['切镜头，整理钩子与评论需求', 'Shots, hooks and comment asks']) : L(['拆成步骤、参数与判断', 'Steps, parameters, judgments'])}" onclick="tpRun()">${busy ? (tpProg || L(['拆解中…', 'Working…'])) : its.length ? L(['重拆', 'Redo']) : esc(L([rc.name.zh, rc.name.en]))}</button>
      ${its.length ? '' : `<button class="mini ghost" ${busy ? 'disabled' : ''} onclick="tpAgent()">${L(['交给我的 AI', 'Hand to my AI'])}</button>`}` : ''}
      ${its.length ? `<details class="more"><summary aria-label="${L(['更多操作', 'More'])}">⋯</summary><div class="more-pop" onclick="if(event.target.closest('button'))this.parentNode.open=false">${rc ? `<button class="ghost" ${busy ? 'disabled' : ''} onclick="tpAgent()">${L(['交给我的 AI', 'Hand to my AI'])}</button>` : ''}<button class="ghost" onclick="tpExport()">${L(['导出表格', 'Export'])}</button></div></details>` : ''}</div>
    ${vid && tpData.shots.length && !its.some(x => x.type === 'shot') ? tpCutRows(q) : its.length ? [false, true].map(want => { const list = its.map((x, i) => {
      if (shot(x) !== want) return '';
      const def = rs[x.recipe]?.types[x.type], cols = def?.cols || [];
      const main = x.fields[cols[0]?.id] || x.text, rest = cols.slice(1).map(c => x.fields[c.id] ? `${L([c.zh, c.en])}${W('：', ': ')}${x.fields[c.id]}` : '').filter(Boolean).join(' · ');
      return `<div class="tp" onclick="tpGo(${i})" role="button" tabindex="0" onkeydown="keyAct(event,this)">${x.at.shot && x.type === 'shot' ? `<img class="tp-f" loading="lazy" src="/api/parts/frame?${q}&n=${x.at.shot}" alt="">` : `<span class="tp-t">${esc(def ? L([def.name.zh, def.name.en]) : x.type)}</span>`}
        <div class="tp-b">${esc(main)}${rest ? `<small>${esc(rest)}</small>` : ''}<small>${tpAt(x)}${x.by === 'human' ? L([' · 已手改', ' · edited']) : ''}</small></div>
        <button class="tp-x" title="${L(['编辑', 'Edit'])}" onclick="event.stopPropagation();tpEdit(this,${i})">✎</button><button class="tp-x" title="${L(['删除', 'Delete'])}" onclick="event.stopPropagation();tpDel(${i})">✕</button></div>`;
    }).join(''); return want && list ? `<details class="tp-shots"${tpOpen === tpData.key ? ' open' : ''} ontoggle="tpOpen=this.open?tpData.key:''"><summary>${L([`镜头 ${nShot}`, `Shots ${nShot}`])}</summary>${list}</details>` : list; }).join('') : ''}
    ${tpData.cut && !vid ? `<div class="sub">${L(['只拆前 3 万字', 'Only the first 30,000 characters'])}</div>` : ''}`);
}
// 切好了、还没补全的镜头：截图、时间、转写出的台词，点一镜跳过去；上面一行说怎么补全画面 / 景别 / 作用
async function tpModelOk() { const c = await req('/api/llm').catch(() => null); return !c || !!(c.base_url && c.model); }   // 没读到不提示「配置模型」
function tpCutRows(q) {
  const hint = `<div class="sub" style="padding:6px 0">${L([`已切 ${tpData.shots.length} 镜，画面、景别、作用待补全`, `Cut into ${tpData.shots.length} shots; scene, size and purpose to fill in`])}
    ${tpLlmOk ? '' : ` · <a class="olink" onclick="llmOpen()" role="button" tabindex="0" onkeydown="keyAct(event,this)">${L(['配置支持图像的模型', 'Set up a vision model'])}</a>`}</div>`;
  return hint + tpData.shots.map((s, i) => `<div class="tp" onclick="tpSeek(${s.t0})" role="button" tabindex="0" onkeydown="keyAct(event,this)"><img class="tp-f" loading="lazy" src="/api/parts/frame?${q}&n=${i + 1}" alt="">
    <div class="tp-b">${s.speech ? esc(s.speech) : `<span class="sub">${L(['（无台词）', '(no lines)'])}</span>`}<small>${L([`第 ${i + 1} 镜 · ${fmtDur(s.t0)}–${fmtDur(s.t1)}`, `Shot ${i + 1} · ${fmtDur(s.t0)}–${fmtDur(s.t1)}`])}</small></div></div>`).join('');
}
let tpLlmOk = false;
function tpSeek(t) {
  const v = $('thLeft').querySelector('.th-media video');
  if (v) { v.currentTime = t; v.scrollIntoView({ block: 'nearest', behavior: 'smooth' }); }
}
// 拆镜头前先有底稿：没下载就先下载；有了就走队列排最前、等它做完（切过、转写过的不重做）
let tpProg = '';
// 视频的声音解成 16k 单声道 16 位 WAV（应用自带浏览器解码，不装 ffmpeg）；只取前 10 分钟
async function tpWav(url) {
  const buf = await (await fetch(url)).arrayBuffer();
  const a = await new OfflineAudioContext(1, 1, 16000).decodeAudioData(buf).catch(() => { throw new Error(L(['无声音或无法解码', 'No audio, or it can’t be decoded'])); });
  const rate = a.sampleRate, n = Math.min(a.length, rate * 600), chs = [...Array(a.numberOfChannels)].map((_, c) => a.getChannelData(c));
  const out = new DataView(new ArrayBuffer(44 + n * 2));
  const str = (o, t) => [...t].forEach((ch, i) => out.setUint8(o + i, ch.charCodeAt(0)));
  str(0, 'RIFF'); out.setUint32(4, 36 + n * 2, true); str(8, 'WAVEfmt '); out.setUint32(16, 16, true); out.setUint16(20, 1, true); out.setUint16(22, 1, true);
  out.setUint32(24, rate, true); out.setUint32(28, rate * 2, true); out.setUint16(32, 2, true); out.setUint16(34, 16, true); str(36, 'data'); out.setUint32(40, n * 2, true);
  for (let i = 0; i < n; i++) {
    let v = 0;
    for (const c of chs) v += c[i];
    out.setInt16(44 + i * 2, Math.max(-1, Math.min(1, v / chs.length)) * 32767, true);
  }
  return out.buffer;
}
async function tpShots(r) {
  const res = tpRes();
  if (!res?.file_url) {
    if (tpData.shots.length) return true;   // 视频文件不在了，切好的镜头还在
    if (res) thDownload(res.id); toast(L(['正在下载视频，完成后重新点击', 'Downloading the video first — press again when it is done'])); return false;
  }
  const err = await sqWait(r, res.id, r.item?.title || '');
  const q = new URLSearchParams({ platform: r.platform, kind: r.kind, id: r.id });
  const v = await req('/api/parts?' + q).catch(() => ({ shots: [] }));
  if (tpData?.key === tpKey(r)) tpData.shots = v.shots || [];
  // 台词或类型没做成不挡拆镜头；连镜头都没切好才算失败
  if (err) { if (!v.shots?.length) throw new Error(err); toast(err); }
  return true;
}
async function tpRun() {
  const r = th, k = tpKey(r), rc = tpRecipe();
  const vid = rc.media === 'video';
  // 视频：先切镜头（本机算，不用模型），切好了再看有没有能用的模型
  if (vid) {
    tpBusy = k; tpRender();
    const ok = await tpShots(r).catch(e => { toast(e.message); return false; });
    tpBusy = ''; tpProg = ''; tpRender();
    if (!ok) return;
    tpLlmOk = await tpModelOk();
    if (!tpLlmOk) { if (th && tpKey(th) === k) await tpLoad(th, true); return; }   // 没配模型：切好的镜头（连转写的台词）直接显示，上面一行提示怎么补全
  }
  const m = await kbModel(vid ? L(['该视频每个镜头的关键帧、标题和评论', 'Each shot\'s keyframe, the title and comments of this video']) : L(['该内容的正文', 'This item\'s text']));
  if (!m) return;
  tpBusy = k; tpRender();
  try {
    if (!vid || await tpShots(r)) {
      tpProg = ''; tpRender();
      const x = await postJ('/api/parts/run', { platform: r.platform, kind: r.kind, id: r.id, recipe: rc.id, ...m });
      toast(L([`拆出 ${x.saved} 条` + (x.dropped ? `，${x.dropped} 条原话不符已丢弃` : ''), `${x.saved} parts` + (x.dropped ? `, ${x.dropped} dropped (no match)` : '')]));
    }
  } catch (e) { toast(e.message); }
  tpBusy = ''; tpProg = '';
  if (th && tpKey(th) === k) tpLoad(th, true);
}
async function tpAgent() {
  const r = th, ref = 'nuttle:' + tpKey(r), rc = tpRecipe();
  if (rc.media === 'video') {
    tpBusy = tpKey(r);
    const ok = await tpShots(r).catch(e => { toast(e.message); return false; });
    tpBusy = ''; tpProg = ''; tpRender();
    if (!ok) return;
  }
  await navigator.clipboard.writeText(rc.media === 'video'
    ? L([`用囤囤鼠的 start_parts（recipe 填 shots）把 ${ref} 拆成镜头表，拆完用 submit_parts 交回`, `Use Nuttle's start_parts with recipe "shots" to turn ${ref} into a shot list, then hand it back with submit_parts`])
    : L([`用囤囤鼠的 start_parts 把 ${ref} 拆成要点，拆完用 submit_parts 交回`, `Use Nuttle's start_parts to break ${ref} into key points, then hand them back with submit_parts`]));
  toast(L(['已复制，可发送给你的 AI', 'Copied — paste it to your AI']));
}
async function tpExport() {
  const r = await post('/api/parts/export', { platform: th.platform, kind: th.kind, id: th.id });
  if (r.error) return toast(r.error);
  toast(L([`已导出 → ${r.file}`, `Exported → ${r.file}`]));
  openExports();
}
// 找切点（纯计算，便于测试）。feats：每 0.25 秒一帧 {t, h: 归一化的 64 格颜色直方图, l: 每点亮度 0~1}。
// ① 硬切：相邻两帧颜色分布或亮度变化大；② 渐变（淡入淡出、叠化、黑场过渡）：
//    和 1 秒 / 2 秒前比变化大，而这段开头和结尾的画面都稳住了（排除镜头内的持续运动），切点放在中间。
// 镜头最短 0.6 秒，挨得太近的只留变化最大的那个。返回 [{t, s}]
function shotCuts(feats) {
  const hd = (a, b) => { let s = 0; for (let k = 0; k < 64; k++) s += Math.abs(a.h[k] - b.h[k]); return s / 2; };
  const ld = (a, b) => { let s = 0; for (let k = 0; k < a.l.length; k++) s += Math.abs(a.l[k] - b.l[k]); return s / a.l.length; };
  const STILL = 0.08, cuts = [];
  const add = (t, s) => {
    if (t < 0.6) return;
    const near = cuts.find(c => Math.abs(c.t - t) < 0.6);
    if (!near) cuts.push({ t, s }); else if (s > near.s) Object.assign(near, { t, s });
  };
  for (let i = 1; i < feats.length; i++) {
    const a = feats[i - 1], b = feats[i], h1 = hd(a, b), l1 = ld(a, b);
    if (h1 > 0.35 || (l1 > 0.18 && h1 > 0.17)) { add(b.t, h1); continue; }
    for (const back of [4, 8]) {
      if (i - back - 1 < 0) continue;
      const s0 = feats[i - back - 1], f0 = feats[i - back];
      const hb = hd(f0, b);
      // 门槛按真实视频定：没有转场的情景剧上，0.45 / 亮度分支会把人物走进画面、边走边拍误切成两镜
      if (hb > 0.5 && hd(s0, f0) < STILL && h1 < STILL && !cuts.some(c => c.t > f0.t - 0.3 && c.t <= b.t)) {
        add(feats[i - Math.round(back / 2)].t, hb * 0.9);
        break;
      }
    }
  }
  return cuts.sort((a, b) => a.t - b.t);
}
// 切镜头：每 0.25 秒取一帧缩成 48×27，记下颜色分布（4×4×4 直方图）与亮度，交给 shotCuts 找切点；
// 再到每镜中间取一张 360 宽的关键帧。用应用自带的浏览器解码，不装 ffmpeg
async function shotCut(url, onp) {
  const v = Object.assign(document.createElement('video'), { muted: true, preload: 'auto', src: url });
  await new Promise((ok, no) => { v.onloadedmetadata = ok; v.onerror = () => no(new Error(L(['无法打开视频（本机不支持该编码）', 'Can’t open the video (not supported here)']))); });
  // 只解得出声音、解不出画面（Windows 上的 HEVC 视频，WebView2 要装微软的 HEVC 视频扩展）：不存黑帧
  if (!v.videoWidth) { v.removeAttribute('src'); v.load(); hevcHint(); throw new Error(L(/Mac/.test(navigator.platform) ? ['本机无法解码该视频画面（HEVC）', 'This computer can’t decode the video picture (HEVC)'] : ['无法解码 HEVC 画面，需安装微软商店「HEVC 视频扩展」', 'Can’t decode HEVC video; install “HEVC Video Extensions” from the Microsoft Store'])); }
  const seek = t => new Promise(ok => { v.onseeked = ok; v.currentTime = t; });
  const W = 48, H = 27, c = Object.assign(document.createElement('canvas'), { width: W, height: H }), x = c.getContext('2d', { willReadFrequently: true });
  const dur = v.duration, feats = [];
  for (let t = 0; t < dur - 0.05; t += 0.25) {
    await seek(t);
    x.drawImage(v, 0, 0, W, H);
    const d = x.getImageData(0, 0, W, H).data, h = new Float32Array(64), l = new Float32Array(W * H);
    for (let i = 0, j = 0; i < d.length; i += 4, j++) {
      h[(d[i] >> 6) * 16 + (d[i + 1] >> 6) * 4 + (d[i + 2] >> 6)]++;
      l[j] = (d[i] * 3 + d[i + 1] * 6 + d[i + 2]) / 2550;
    }
    for (let k = 0; k < 64; k++) h[k] /= W * H;
    feats.push({ t, h, l });
    onp(0.9 * t / dur);
  }
  const cuts = shotCuts(feats);
  // 太碎就只留变化最大的
  const keep = cuts.sort((a, b) => b.s - a.s).slice(0, 119).map(c => c.t).sort((a, b) => a - b);
  const bounds = [0, ...keep, dur], list = [];
  const k = Object.assign(document.createElement('canvas'), { width: 360, height: Math.round(360 * (v.videoHeight || 640) / (v.videoWidth || 360)) }), kx = k.getContext('2d');
  for (let i = 0; i + 1 < bounds.length; i++) {
    await seek((bounds[i] + bounds[i + 1]) / 2);
    kx.drawImage(v, 0, 0, k.width, k.height);
    list.push({ t0: bounds[i], t1: bounds[i + 1], img: k.toDataURL('image/jpeg', 0.7) });
    onp(0.9 + 0.1 * i / bounds.length);
  }
  v.removeAttribute('src'); v.load();
  return { dur, list };
}
// 按句切好的行：每行中间取一张关键帧；跟这一画面组第一张比，变了的面积超过 3/10 才算新画面——
// 门槛按真实视频定：黑板前挥手、一笔一笔画是 0.14～0.25，换场景是 0.44～0.73。换镜头一定是新画面；
// 一组最长 60 秒，长板书也能看到画到哪了。交给 /api/parts/rows，模型那边同一画面只看一张图
async function shotRows(ref, url, rows, onp) {
  const v = Object.assign(document.createElement('video'), { muted: true, preload: 'auto', src: url });
  await new Promise((ok, no) => { v.onloadedmetadata = ok; v.onerror = () => no(new Error(L(['无法打开视频（本机不支持该编码）', 'Can’t open the video (not supported here)']))); });
  // 只解得出声音、解不出画面（Windows 上的 HEVC 视频，WebView2 要装微软的 HEVC 视频扩展）：不存黑帧
  if (!v.videoWidth) { v.removeAttribute('src'); v.load(); hevcHint(); throw new Error(L(/Mac/.test(navigator.platform) ? ['本机无法解码该视频画面（HEVC）', 'This computer can’t decode the video picture (HEVC)'] : ['无法解码 HEVC 画面，需安装微软商店「HEVC 视频扩展」', 'Can’t decode HEVC video; install “HEVC Video Extensions” from the Microsoft Store'])); }
  const seek = t => new Promise(ok => { v.onseeked = ok; v.currentTime = t; });
  const W = 48, H = 27, c = Object.assign(document.createElement('canvas'), { width: W, height: H }), x = c.getContext('2d', { willReadFrequently: true });
  const k = Object.assign(document.createElement('canvas'), { width: 360, height: Math.round(360 * (v.videoHeight || 640) / (v.videoWidth || 360)) }), kx = k.getContext('2d');
  const frames = [], grp = [];
  let base = null, cam = null, g = 0, since = 0;
  for (const [i, r] of rows.entries()) {
    await seek((r.t0 + r.t1) / 2);
    kx.drawImage(v, 0, 0, k.width, k.height);
    frames.push(k.toDataURL('image/jpeg', 0.7));
    x.drawImage(v, 0, 0, W, H);
    const d = x.getImageData(0, 0, W, H).data, l = new Float32Array(W * H);
    for (let j = 0; j < l.length; j++) l[j] = (d[j * 4] * 3 + d[j * 4 + 1] * 6 + d[j * 4 + 2]) / 2550;
    const area = base ? l.reduce((n, y, j) => n + (Math.abs(y - base[j]) > 0.12), 0) / l.length : 1;
    if (r.cam !== cam || area > 0.3 || r.t1 - since > 60) { g++; base = l; cam = r.cam; since = r.t0; }
    grp.push(g);
    onp?.(i / rows.length);
  }
  v.removeAttribute('src'); v.load();
  return postJ('/api/parts/rows', { ...ref, frames, grp });
}
async function tpEdit(btn, i) {
  const x = tpData.items[i], col = tpData.recipes.find(r => r.id === x.recipe)?.types[x.type]?.cols[0];
  if (!col) return;
  const v = await askPop(btn, { title: L([col.zh, col.en]), value: x.fields[col.id] || '', area: true, ok: L(['保存', 'Save']) });
  if (v == null || !v.trim()) return;
  const r = await post('/api/parts/edit', { id: x.id, fields: { [col.id]: v } });
  if (r.error) return toast(r.error);
  tpLoad(th, true);
}
async function tpDel(i) {
  const r = await post('/api/parts/edit', { id: tpData.items[i].id, del: true });
  if (r.error) return toast(r.error);
  tpLoad(th, true);
}
// 在详情里找到原话那一句高亮并滚过去：拆自评论的先找评论，其余先找正文
function tpGo(i) {
  const at = tpData.items[i]?.at || {};
  // 镜头：视频跳到这一镜开头
  if (at.t0 != null) {
    const v = $('thLeft').querySelector('.th-media video');
    if (v) { v.currentTime = at.t0; v.scrollIntoView({ block: 'nearest', behavior: 'smooth' }); }
    return;
  }
  const q = (tpData.items[i]?.quote || '').replace(/\s+/g, '');
  if (!q) return;
  // 整个详情的文字连起来找（原话跨加粗 / 链接也找得到）；找整句，找不到再退到前 12 字；
  // 同一句出现多次时取位置最接近「第几段 / 总段数」的那一处
  for (const box of at.comment ? [$('thList'), $('thLeft'), $('thArt')] : [$('thArt'), $('thLeft'), $('thList')]) {
    const nodes = [], w = document.createTreeWalker(box, NodeFilter.SHOW_TEXT);
    let flat = '';
    for (let n; (n = w.nextNode());) for (let k = 0; k < n.textContent.length; k++) if (!/\s/.test(n.textContent[k])) { nodes.push([n, k]); flat += n.textContent[k]; }
    for (const needle of [q, q.slice(0, 12)]) {
      const hits = [];
      for (let x = flat.indexOf(needle); x >= 0; x = flat.indexOf(needle, x + 1)) hits.push(x);
      if (!hits.length) continue;
      const want = at.para && tpData.paras ? (at.para - 1) / tpData.paras * flat.length : 0;
      const x = hits.reduce((b, h) => Math.abs(h - want) < Math.abs(b - want) ? h : b);
      const [sn, so] = nodes[x], [en, eo] = nodes[Math.min(x + q.length, flat.length) - 1];
      const range = document.createRange();
      range.setStart(sn, so); range.setEnd(en, eo + 1);
      if (window.CSS?.highlights) CSS.highlights.set('tp', new Highlight(range));
      sn.parentElement.scrollIntoView({ block: 'center', behavior: 'smooth' });
      return;
    }
  }
  toast(L(['原文中未找到该句', 'Couldn’t find this line in the source']));
}
async function thKbLoad(r) {
  const el = $('thKb');
  if (!el) return;
  if (!kb) kb = await req('/api/kb').catch(() => null);
  if (!kb?.topics.length) return put(el, '');
  const key = `${r.platform}/${r.kind}/${r.id}`;
  if (thKbOn?.key !== key) {
    const on = await req(`/api/kb/links?platform=${encodeURIComponent(r.platform)}&kind=${encodeURIComponent(r.kind)}&id=${encodeURIComponent(r.id)}`).catch(() => null);
    if (!on) return;
    thKbOn = { key, on };
  }
  const on = thKbOn.on;
  put(el, on.length ? `${L(['主题', 'Topic'])}${on.map(o => ` <b class="kb-rel" translate="no" title="${esc(L(['前往主题页', 'Open topic']))}" onclick="dlgThread.close();kbSel=${o.id};tab('kb')">${esc(o.name)}</b>`).join('')}` : '');
  // 归入 / 移出主题在页头 ⋯ 里，一个主题一行，已归入的打勾
  const m = $('thKbMenu');
  if (m) put(m, `<hr class="wk-hr"><div class="sub" style="padding:4px 10px">${L(['归入主题', 'File under a topic'])}</div>${kb.topics.map(t => {
    const in_ = on.some(o => o.id === t.id);
    return `<button class="ghost" translate="no" onclick="thKbSet(${t.id},${!in_})">${in_ ? '✓ ' : ''}${esc(t.name)}</button>`;
  }).join('')}`);
}
async function thKbSet(tid, on) {
  const r = th.platform ? th : null;
  if (!r) return;
  const res = await post('/api/kb/link', { topic_id: tid, platform: r.platform, kind: r.kind, id: r.id, on });
  if (res.error) return toast(res.error);
  thKbOn = null;
  thKbLoad(r);
}
