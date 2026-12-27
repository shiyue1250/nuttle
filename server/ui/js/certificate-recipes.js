// 侧栏底部：平时不显示，出问题时一行说明，点一下进设置
function renderAlert(msg) {
  if (msg === undefined && state) {
    const pb = problem(state);
    msg = pb ? pb[2] : state.proxy && state.proxy.error ? '采集服务未启动，需重开囤囤鼠' : '';
  }
  // 没有故障时，暂停也要看得见：琥珀色一行，点一下恢复
  const paused = !msg && !!state?.paused;
  $('sideAlert').classList.toggle('paused', paused);
  $('sideAlert').hidden = !msg;
  $('sideAlert').textContent = msg || '';
  railStatus();
}
// 卸载证书：后果写在确认框里
async function certUninstall() {
  if (await ask({ title: L(['卸载采集证书？', 'Uninstall the capture certificate?']), input: false, ok: L(['卸载', 'Uninstall']), danger: true,
    msg: L(['将无法采集微信里的视频号、公众号', "Channels and Official Accounts in WeChat won’t be captured"]) }) === null) return;
  proxyCert(false);
}
// 安装 / 卸载证书：卸载前先断开系统代理——断开失败就停，不发卸载请求（原来不看结果照样卸）；
// 每一步看结果，部分失败如实说；进行中不重复受理
let proxyCertBusy = false;
async function proxyCert(install) {
  if (proxyCertBusy) return;
  proxyCertBusy = true;
  const call = (u, b) => post(u, b).catch(e => ({ error: e.message }));
  try {
    if (install) toast('在弹出的系统窗口中确认安装');
    // 卸载前先断开系统代理，否则桌面应用会连不上
    if (!install && state.proxy?.system_on) {
      const s = await call('/api/proxy/system', { on: false });
      if (s.error) return toast(L([`未能断开系统代理，证书未卸载：${s.error}`, `Couldn’t turn off the system proxy, so the certificate wasn’t removed: ${s.error}`]), { label: L(['重试', 'Retry']), run: () => proxyCert(false) });
    }
    const r = await call('/api/proxy/cert', { install });
    if (r.error) return toast(install ? L([`证书未安装：${r.error}`, `Certificate not installed: ${r.error}`]) : L([`证书未卸载：${r.error}`, `Certificate not removed: ${r.error}`]));
    // 装好后，采集开着就接上桌面应用
    if (install && !state.paused) {
      const c = await call('/api/capture', { on: true });
      if (c.error) return toast(L([`证书已安装，但恢复采集失败：${c.error}`, `Certificate installed, but capture didn’t resume: ${c.error}`]));
    }
    toast(install ? '证书已安装' : '证书已卸载');
  } finally { proxyCertBusy = false; poll(); }
}
// 场景在 Claude Code 里的命令：配方装成技能后是 /nuttle-<平台>-<配方>（与 skills.rs::skill_name 一致）
const skillName = id => 'nuttle-' + id.replace('/', '-');
// 配方装成 Claude Code 技能：写到用户的 Claude 配置目录，所以只在点击时做
async function installSkill(id) {
  const r = await post('/api/skills', { id });
  if (r.error) return toast(r.error);
  toast(`已装到 Claude Code：/${r.name}（新会话中可用）`);
  await loadMarket(); renderRecipes();
  if (dlg.open) viewRecipe(id, true);
}
async function removeSkill(id) {
  const r = await fetch('/api/skills', { method: 'DELETE', headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ id }) }).then(x => x.json());
  if (r.error) return toast(r.error);
  toast(`已从 Claude Code 移除 /${skillName(id)}`);
  await loadMarket(); renderRecipes();
  if (dlg.open) viewRecipe(id, true);
}
// 可以让 AI 做的事：已装平台包自带的做法，列在「囤囤鼠 MCP」里（从平台详情挪来——平台卡只管装和开）
async function renderRecipes() {
  if (!market) await loadMarket();
  const rs = (market?.installed || []).flatMap(x => x.recipes || []).filter((r, i, a) => a.findIndex(x => x.id === r.id) === i);
  put($('aiRecipes'), rs.length ? rs.map(r => `<div class="mk-rec"><a class="nm olink" href="#" translate="no" title="${esc(L(['看完整做法', 'See the full recipe']))}" onclick="event.preventDefault();viewRecipe(${jsq(r.id)},true)">${esc(recipeTitle(r))}</a>
      ${(market.skills || []).includes(r.id) ? '<span class="stt on">Claude Code</span>' : ''}${refTag(String(r.id).split('/').pop(), `recipeCopy(${jsq(r.id)},this)`, 'sm')}</div>`).join('')
    : `<div class="empty" style="padding:6px 0">${L(['暂无做法', 'None yet'])}</div>`);
}
// 配方 = 给 Agent 的提示模板，Agent 通过 MCP 提示直接调用；这里只给人看全文
// 复制给 AI（方案 6.5：原「查看」）：把这份做法复制下来，粘给接入了囤囤鼠的 AI；剪贴板不让写时打开正文
async function recipeCopy(id, btn) {
  const r = await fetch('/api/recipe?lang=' + LANG + '&id=' + encodeURIComponent(id)).then(r => r.json()).catch(e => ({ error: e.message }));
  if (r.error) return toast(r.error);
  try { await navigator.clipboard.writeText(r.markdown); okMark(btn, L(['已复制', 'Copied'])); } catch { viewRecipe(id, true); }
}
async function viewRecipe(id, installed) {
  const r = await req('/api/recipe?lang=' + LANG + '&id=' + encodeURIComponent(id)).catch(e => ({ error: e.message }));
  // 远端包的配方正文是装包时才下载缓存的，没装就只有名字 —— 说清楚而不是干巴巴报「没有这份配方」
  if (r.error) return toast(installed === false
    ? '需先连接该平台'
    : r.error);
  $('dlgTitle').textContent = L([`做法 · ${r.title}`, `Recipe · ${r.title}`]);
  $('dlgPre').textContent = r.markdown; $('dlgMd').innerHTML = skMd(r.markdown.replace(/^#[^\n]*\n+/, ''));   // 第一行就是弹窗标题，不写两遍；复制的仍是原文
  const on = (market?.skills || []).includes(id);
  $('dlgCmd').textContent = on ? '/' + skillName(id) : '';
  $('dlgActs').innerHTML = on
    ? `<button class="mini danger" onclick="removeSkill(${jsq(id)})">从 Claude Code 移除</button>`
    : `<button class="mini pri" onclick="installSkill(${jsq(id)})">装到 Claude Code</button>`;
  if (!dlg.open) dlg.showModal();
}

// Agent 调用记录：最近 12 次 MCP 工具调用，让人看到 Agent 拿这些数据做了什么
// 工具的中英文名与分组；「AI 可用的工具」按分组列实际注册的，没在这里的归「其他」，界面检查会报出来
const TOOL_GROUPS = [
  ['读数据', 'Read data', { stats: ['看库存概览', 'Overview'], list_sources: ['看数据清单', 'List sources'], query_entities: ['查实体', 'Query entities'], get_thread: ['读详情', 'Read a thread'],
    get_versions: ['看历史版本', 'Earlier versions'], wait_for_capture: ['等新采集', 'Wait for captures'], search_products: ['检索商品', 'Search products'], get_product: ['看商品详情', 'Product details'], get_mail_briefs: ['读邮件简报', 'Read mail briefs'], get_live_summaries: ['读直播总结', 'Read live summaries'], export_all: ['导出全部', 'Export all'],
    search: ['搜全部内容', 'Search everything'], get_image: ['看图片', 'View an image'], list_things: ['看事物清单', 'List things'], get_thing: ['读一个事物', 'Read a thing'], list_objects: ['看主题、项目与事物', 'List topics, projects and things'], get_object: ['看关联的内容', 'See what’s linked'], list_devices: ['看其他设备', 'List devices'] }],
  ['原始接口与解析规则', 'Raw endpoints & mappings', { list_endpoints: ['看接口清单', 'List endpoints'], sample_raw: ['读原始响应', 'Read raw responses'], search_raw: ['搜响应正文', 'Search raw bodies'],
    add_mapping: ['登记映射', 'Add a mapping'], list_mappings: ['看解析规则', 'List mappings'], remove_mapping: ['删除映射', 'Remove a mapping'], reparse: ['重新解析', 'Reparse'], export_mapping: ['导出映射卡', 'Export a mapping card'] }],
  ['图片、视频与下载', 'Media & downloads', { list_media: ['列媒体链接', 'List media links'], download_media: ['下载媒体', 'Download media'], download_covers: ['下载主图', 'Download covers'],
    list_resources: ['列资源', 'List resources'], get_resource: ['看资源', 'Get a resource'], download_resource: ['下载资源', 'Download a resource'], list_downloads: ['看下载记录', 'List downloads'] }],
  ['成品与零件', 'Pieces & parts', { get_piece: ['读成品', 'Read pieces'], write_piece: ['写成品', 'Write a piece'], get_parts: ['读零件', 'Read parts'], start_parts: ['开始拆零件', 'Break into parts'], submit_parts: ['交回零件', 'Submit parts'], submit_assessment: ['交回需求评估', 'Submit an assessment'], submit_case: ['交回案例', 'Submit a case'] }],
  ['分析与简报', 'Analyses & briefs', { create_insight_job: ['建分析任务', 'Create an analysis'], list_insight_jobs: ['看分析与简报', 'List analyses & briefs'], get_insight_job: ['领分析任务', 'Get an analysis'],
    get_insight_data: ['读分析数据', 'Read analysis data'], submit_insight_result: ['交回分析', 'Submit an analysis'], get_insight_result: ['读结论与简报', 'Read results & briefs'] }],
  ['知识', 'Knowledge', { get_knowledge: ['读知识', 'Read knowledge'], list_group_shares: ['读群分享', 'Read group shares'], list_group_qa: ['读群问答', 'Read group Q&A'], start_knowledge_compile: ['开始更新知识', 'Start a knowledge update'], get_knowledge_data: ['读更新知识用的内容', 'Read the content for a knowledge update'], submit_knowledge_result: ['交回知识', 'Submit knowledge'] }],
  ['项目', 'Projects', { list_work_projects: ['看项目清单', 'List projects'], get_work_project: ['读一个项目', 'Read a project'], get_work_outputs: ['读周报与报告', 'Read reports'], start_work_track: ['开始整理会话事项', 'Start tracking a chat'],
    get_work_track_data: ['读整理用的消息', 'Read messages to track'], submit_work_track: ['交回整理的事项', 'Submit tracked items'], organize_chat: ['整理一个会话', 'Organize a chat'],
    set_work_item: ['更新看板', 'Update the board'], dispatch_items: ['派发事项', 'Dispatch items'], hand_back: ['交回结果', 'Hand back a result'], ask_decision: ['请你决定', 'Ask for a decision'], get_decision: ['读你的决定', 'Read a decision'], update_handoff: ['更新交接', 'Update the handoff'], update_plan: ['更新待办', 'Update the to-do list'] }],
  ['协作与能力', 'Teamwork & abilities', { delegate: ['派给其他 AI', 'Give to another AI'], team_read: ['读小组消息', 'Read the group'], team_say: ['在小组发言', 'Post to the group'], get_memory: ['读长期记忆', 'Read memory'], suggest_memory: ['提议一条记忆', 'Suggest a memory'],
    get_skill: ['读技能', 'Read a skill'], install_skill: ['安装技能', 'Install a skill'], external_service: ['使用外部服务', 'Use an external service'], browser: ['操作浏览器', 'Use the browser'] }],
  ['关注、平台与申请', 'Follows, platforms & requests', { get_follow_updates: ['看关注动态', 'Follow updates'], list_followed_chats: ['看关注的会话', 'List followed chats'], follow_chat: ['关注会话', 'Follow a chat'], get_connect_guide: ['读接入教程', 'Read the connect guide'], get_watch_scope: ['看简报时间表', 'Brief schedule'], list_platforms: ['看平台清单', 'List platforms'],
    request_platform_change: ['申请改平台', 'Request a platform change'], request_access: ['申请你决定的事', 'Request access'], request_schedule: ['申请定时任务', 'Ask for a schedule'], ask_user_to_visit: ['请你查看', 'Ask you to visit'], get_approval: ['看审批结果', 'Check an approval'],
    list_push_targets: ['看推送地址', 'List push targets'], list_recipes: ['看配方列表', 'List recipes'], get_recipe: ['取配方', 'Get a recipe'] }],
];
const toolName = k => { const g = TOOL_GROUPS.find(g => g[2][k]); return g ? L(g[2][k]) : k; };
async function showUsage() {
  const r = await req('/api/mcp/tools').catch(e => { toast(e.message); return null; });
  if (!r) return;
  const by = new Map(r.tools.map(t => [t.name, t]));
  // 说明是写给 AI 的英文：中文界面只列中文名 + 函数名（设置页第二批），英文界面照旧带说明
  const row = (name, zh) => `<tr><td><b>${esc(zh)}</b><br><code>${esc(name)}</code></td>${LANG === 'en' ? `<td class="sub" translate="no">${esc(by.get(name)?.description || '')}</td>` : ''}</tr>`;
  const known = new Set(TOOL_GROUPS.flatMap(g => Object.keys(g[2])));
  const rest = r.tools.filter(t => !known.has(t.name));
  $('usageHead').textContent = L([`${r.tools.length} 个工具`, `${r.tools.length} tools`]);
  put($('usageBody'), [...TOOL_GROUPS.map(g => [L([g[0], g[1]]), Object.entries(g[2]).filter(([k]) => by.has(k)).map(([k, v]) => row(k, L(v)))]),
    [L(['其他', 'Other']), rest.map(t => row(t.name, t.name))]].filter(([, rows]) => rows.length)
    .map(([h, rows]) => lkFold('t:' + h, esc(h), `<table class="tools"><tbody>${rows.join('')}</tbody></table>`, { n: rows.length, by: 'tools' })).join(''));
  dlgUsage.showModal();
}
