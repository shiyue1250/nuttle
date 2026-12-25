function renderAgent() {
  // 启动时第一次轮询还没回来 state 是空的：进设置页就会调到这里
  const cs = (state?.mcp_calls || []).slice(0, 12);
  const rows = [];
  for (const c of cs) {
    const last = rows[rows.length - 1];
    if (last && last.c.tool === c.tool && last.c.ok === c.ok) last.k++; else rows.push({ c, k: 1 });
  }
  put($('agentBody'), cs.length ? `<div class="mini-list">${rows.slice(0, 6).map(({ c, k }) => `<div class="it">
      <div class="tt">${esc(c.tool.startsWith('prompt:') ? L(['按做法执行', 'Ran a recipe']) : toolName(c.tool))}${k > 1 ? ` <span class="sub">×${k}</span>` : ''}</div>
      <div class="mt">${fmtAgo(c.ts)} · ${c.ok ? (c.n !== null ? `${c.n} 条` : '完成') : '<span style="color:var(--danger)">出错</span>'}</div></div>`).join('')}</div>`
    : `<div class="empty" style="padding:6px 0">${L(['AI 尚未读取', 'Nothing read yet'])}</div>`);
  // 设置「囤囤鼠 MCP」一行的摘要
  put($('mcpSum'), cs.length ? `${L(['最近读取 ', 'Last read '])}${fmtAgo(cs[0].ts)}` : `<span class="sub">${L(['未接入', 'Not connected'])}</span>`);
  scAiDemoSync();
}

