let thTab = '', thTabFor = null, thPic = 0;
// 图片地址：网址字符串，或对象（小红书：url_default / url_pre / url / info_list）
const picUrl = p => typeof p === 'string' ? p : p && (p.url_default || p.url_pre || p.url || p.info_list?.[0]?.url) || '';
// 左栏的图：文章取正文插图（blocks），笔记 / 帖子取 images（小红书图文笔记的轮播图），都没有就只有封面
const thPics = it => {
  const b = Array.isArray(it.blocks) ? it.blocks.filter(x => x.t === 'img').map(x => x.v) : [];
  const imgs = b.length ? b : Array.isArray(it.images) ? it.images.map(picUrl).filter(Boolean) : [];
  return imgs.length ? imgs : it.cover ? [it.cover] : [];
};
function thCarousel(p, total) {
  thPic = Math.min(thPic, p.length - 1);
  // 这一张是实况图（小红书 LIVE）：下载过就循环静音播放，没下载给「下载后播放」（接口的 lives，按图序从 1 起）
  const live = (th.lives || []).find(l => +l.index === thPic + 1);
  const slide = live && live.file_url && !th?.device
    ? `<video id="thPicImg" src="${esc(live.file_url)}" poster="${esc(cimg(p[thPic]))}" autoplay loop muted playsinline></video>`
    : `<img id="thPicImg" src="${esc(cimg(p[thPic]))}" referrerpolicy="no-referrer" alt="" onload="thImgAr(this)" style="cursor:zoom-in" onclick="picOpen(thPics(th.item || {}).map(cimg), thPic)">`;
  return `${slide}${live ? `<span class="th-live">LIVE</span>${live.file_url && !th?.device ? '' : `<div class="th-cta">${thDl(live)}</div>`}` : ''}
    ${p.length > 1 ? `<button class="th-nav prev" onclick="thPicGo(-1)" aria-label="上一张">‹</button><button class="th-nav next" onclick="thPicGo(1)" aria-label="下一张">›</button>
      <span class="th-n" id="thPicN">${thPic + 1} / ${p.length}</span>` : total > 1 ? `<span class="th-n">${L([`${total} 张`, `${total} images`])}</span>` : ''}`;
}
// 看大图：评论配图、左栏轮播图点一下放大；同一组有多张时左右切换；点空白处或 Esc 关闭
let picList = [], picAt = 0, picNames = [], picGoTo = null;
// names：下载时的文件名（可不给）；back(第几张)：有的话多一个「回到对话」，张数旁边写上名字
function picOpen(list, i, names, back) {
  picList = list; picAt = i; picNames = names || []; picGoTo = back || null;
  picShow();
  dlgPic.showModal();
}
let picBlob = '';
function picShow() {
  const u = picList[picAt], at = picAt, v = $('picVid'), vid = BC_MEDIA.video.test(u);
  v.hidden = !vid; $('picImg').hidden = vid;
  if (vid) { v.src = u; v.play().catch(() => {}); } else v.removeAttribute('src'), v.load();
  $('picImg').classList.remove('thumb');
  $('picTip').hidden = true;
  $('picN').textContent = [picList.length > 1 && `${picAt + 1} / ${picList.length}`, picGoTo && picNames[picAt]].filter(Boolean).join('　');
  $('picBack').hidden = !picGoTo;
  dlgPic.querySelectorAll('.th-nav').forEach(b => b.hidden = picList.length < 2);
  $('picDl').hidden = !u.startsWith('/api/img?u=');
  if (vid) return;
  if (!u.includes('/api/wechat-local/img')) { $('picImg').src = u; return; }
  // 微信聊天图：取一次（微信自家格式的原图要现解），图和「只能给缩略图」的原因一起拿到——
  // 微信里没点开过（原图没下载），或原图是微信自家格式里这里解不出来的那种
  fetch(u).then(async r => {
    if (at !== picAt) return;
    if (!r.ok) { $('picImg').src = u; return; }
    URL.revokeObjectURL(picBlob);
    $('picImg').src = picBlob = URL.createObjectURL(await r.blob());
    const why = r.headers.get('x-nuttle-thumb');
    if (why !== 'missing' && why !== 'wxgf') return;
    $('picImg').classList.add('thumb');
    $('picTip').textContent = why === 'missing'
      ? L(['仅有缩略图。在微信中打开该图片后可查看原图', 'Thumbnail only. Open the image in WeChat to get the original'])
      : L(['该图片格式暂无法解码，在微信中打开可查看原图', "The original uses an uncommon variant of WeChat's own format that can't be decoded here — this is the thumbnail; open it in WeChat to see it clearly"]);
    $('picTip').hidden = false;
  }).catch(() => { $('picImg').src = u; });
}
// 飞书文档里的视频附件：点了才下到下载目录（视频大，等下完才返回），下完在文件夹里选中、文档里直接播放；下过的直接选中
async function docVidSave(b) {
  const w = b.closest('.th-dvidw'), label = b.textContent;
  b.disabled = true; b.textContent = L(['下载中…', 'Downloading…']);
  const r = await post('/api/feishu/file/save', { t: w.dataset.t, name: w.dataset.n }).catch(e => ({ error: e.message }));
  b.disabled = false; b.textContent = label;
  if (r.error) return toast('✗ ' + r.error);
  toast(r.existed ? L(['已在下载目录', 'Already in the download folder']) : L(['已保存到下载目录', 'Saved to the download folder']));
  if (!w.querySelector('video')) w.insertAdjacentHTML('afterbegin', `<video class="th-dvid" src="/api/feishu/file?t=${esc(w.dataset.t)}&v=${Date.now()}" controls controlslist="nodownload" preload="metadata"></video>`);
}
async function picSave() {
  const u = new URLSearchParams(picList[picAt].split('?')[1]).get('u');
  const r = await post('/api/img/save', { u, name: picNames[picAt] || th?.item?.title || '' });
  toast(r.error ? '✗ ' + r.error : L(['已保存到下载目录', 'Saved to the download folder']));
}
function picGo(d) { picAt = (picAt + d + picList.length) % picList.length; picShow(); }
dlgPic.addEventListener('keydown', e => { if (e.target.id === 'picVid') return; if (e.key === 'ArrowLeft') picGo(-1); if (e.key === 'ArrowRight') picGo(1); });
dlgPic.addEventListener('close', () => { $('picVid').removeAttribute('src'); $('picVid').load(); });
function thPicGo(d) {
  const p = thPics(th.item || {});
  thPic = (thPic + d + p.length) % p.length;
  renderThread();   // 整个左栏重画：这一张可能是实况图（视频 + LIVE 标）
}
