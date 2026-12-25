// ── MCP 接入平台切换 ──
$('platSeg').innerHTML = Object.entries(PLATFORMS).map(([k,v]) =>
  `<button data-p="${k}" onclick="setPlat('${k}')">${v.name}</button>`).join('');
function setPlat(k) {
  plat = k;
  $('snipCode').textContent = PLATFORMS[k].code;
  $('platNote').dataset.tip = PLATFORMS[k].note;
  $('platAct').textContent = PLATFORMS[k].act || '';
  $('platAct').style.display = PLATFORMS[k].act ? '' : 'none';
  $('platNote').style.display = PLATFORMS[k].note ? '' : 'none';
  [...$('platSeg').children].forEach(b =>
    b.className = b.dataset.p === k ? 'act' : '');
}
setPlat('claude-code');
// 一键添加：Cursor 走它的安装链接（Cursor 自己弹窗确认）；Claude Code 由应用替用户执行 claude mcp add
async function platAct(btn) {
  if (plat === 'cursor') {
    const cfg = btoa(JSON.stringify({ url: URLMCP }));
    const r = await openUrl('cursor://anysphere.cursor-deeplink/mcp/install?name=nuttle&config=' + encodeURIComponent(cfg));
    toast(r.error ? W('无法打开 Cursor：','Could not open Cursor: ') + r.error : '已发送至 Cursor，在 Cursor 中确认');
    return;
  }
  btn.disabled = true;
  try {
    const r = await post('/api/mcp/claude-code');
    if (r.error) toast(W('添加失败：','Could not add it: ') + r.error.slice(0, 200));
    else { toast(r.already ? 'Claude Code 中已存在 nuttle' : '已添加到 Claude Code，新会话中生效'); }
  } finally { btn.disabled = false; }
}

