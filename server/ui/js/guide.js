// 1) 上手清单：按真实状态自动打勾，「带我去」切页并高亮对应位置
// （规格 docs：我的AI助理/工作/囤囤鼠/-首日价值规格.md 卡点 4、5）：首日闭环 4 步——装采集 → 确认平台 → 采到第一条 → 向 Bot 提问并查看出处；
// 采到第一条后第 3、4 步之间出「已采集：标题 · 问 Bot ›」；示例演示折叠在清单末尾
const gdCut = (s, n) => [...String(s)].length > n ? [...String(s)].slice(0, n).join('') + '…' : String(s);
const gdGot = () => (home?.recent_entities || []).find(x => x.title);
// 确认过平台：点第 2 步、进平台页、开关或安装平台时记下，并报漏斗「备好采集」
function gdPlatChecked() {
  if (!state || smp || state.demo || state.guide?.plat_checked) return;
  guideSet({ plat_checked: 1 });
  post('/api/usage', { funnel: 'ready' });
}
// 去 Bot：没接模型停在 Bot 页（居中就是「接模型」）；接了模型预填一句针对刚采到的内容（只填不发）
async function gdGoBot() {
  tab('bot');
  const e = gdGot();
  if (!state.use?.llm || !e) return;
  for (let i = 0; i < 20 && !$('bcIn'); i++) await new Promise(r => setTimeout(r, 100));
  const box = $('bcIn'); if (!box) return;
  box.value = L([`刚采集的「${gdCut(e.title, 24)}」讲了什么？附原文出处`, `What is “${gdCut(e.title, 24)}” about? Include the source link.`]);
  box.dispatchEvent(new Event('input', { bubbles: true })); box.focus();
}
// 第 3 步「前往」：列出开着的常用网页平台挑一个打开（不再硬开第一个平台）
const GD_PREF = { zh: ['bilibili.com', 'xiaohongshu.com', 'zhihu.com', 'douyin.com'], en: ['youtube.com', 'x.com', 'reddit.com', 'amazon.com'] };
async function gdBrowse(btn) {
  const ps = (state.platforms || []).filter(p => p.enabled && /\./.test(p.host || '') && !/weixin|wechat|qq\.com/.test(p.host) && !/^api\./.test(p.host));
  const root = h => h.replace(/^\*\./, '').replace(/^www\./, '');
  const seen = new Set(), sites = [];
  for (const p of ps) { const r = root(p.host); if (!seen.has(r)) { seen.add(r); sites.push({ r, url: 'https://' + (p.host.startsWith('*.') ? 'www.' + r : p.host), name: gdCut((p.label || r).split(/\s*\/\s*/)[0], 12) }); } }
  if (!sites.length) { srcOpen(); return spot('#scSrcs', L(['平台', 'Platforms']), L(['在微信电脑版中打开公众号文章或视频号，浏览即可采集', 'Open an article or video in desktop WeChat to capture it'])); }
  const pref = GD_PREF[LANG === 'en' ? 'en' : 'zh'], rank = s => { const i = pref.findIndex(d => s.r === d || s.r.endsWith('.' + d)); return i < 0 ? 99 : i; };
  const top = sites.map((s, i) => [s, i]).sort((a, b) => rank(a[0]) - rank(b[0]) || a[1] - b[1]).slice(0, 4).map(([s]) => s);
  const v = await askPop(btn, { title: L(['选择要浏览的网站', 'Choose a site to browse']), actions: top.map(s => [s.url, s.name === s.r ? s.r : W(`${s.name}（${s.r}）`, `${s.name} (${s.r})`)]) });
  if (v) openUrl(v);
}
const STEPS = [
  { t: ['安装浏览器扩展或采集证书', 'Install browser extension or certificate'], d: ['浏览器用扩展，微信电脑版用证书，任装其一', 'Extension for browsers; certificate for desktop WeChat'],
    done: s => !!s.proxy?.cert_installed || s.ext.config_ago !== null,
    go: async () => { tab('sc'); scGo('scCap',false,'downloads'); await gpW(350); spot('#btnInstall', L(['浏览器扩展', 'Browser extension']), L(['点击「Chrome」或「Edge」接入浏览器；采集微信电脑版可安装下方证书', 'Click Install for browsers; use the certificate below for WeChat'])); } },
  { t: ['确认要采集的平台', 'Check platforms to capture'], d: ['检查常用网站，如 B 站、小红书、微信', 'Enable the sites you browse, such as Bilibili, RedNote or WeChat'],
    done: s => !!s.guide?.plat_checked || s.stats.raw > 0,
    go: () => { srcOpen(); spot('#scSrcs', L(['确认平台', 'Check platforms']), L(['已开启的平台在浏览器打开网页即可自动采集', 'Enabled platforms capture automatically as you browse'])); } },
  { t: ['浏览网站，采集第一条内容', 'Browse a site to capture your first item'], d: ['打开已开启平台的网页，浏览任意内容', 'Open an enabled site and view any page'],
    done: s => s.stats.raw > 0, go: btn => gdBrowse(btn) },
  { t: ['向 Bot 提问并查看出处', 'Ask Bot and check the source'],
    d: s => s.use?.llm ? ['针对已采集内容提问，点击回答中的链接查看原文', 'Ask about your capture and click a source link to verify'] : ['连接对话模型后，针对已采集内容提问', 'Connect a chat model, then ask about what you captured'],
    b: s => s.use?.llm ? ['去提问', 'Ask Bot'] : ['接模型', 'Connect model'],
    done: s => !!s.use?.bot_asked, go: () => gdGoBot() },
];
// 四步做完后同一位置换出「用起来」：不是前提，可单项跳过（guide.skip_use）、整张关掉（guide.hide_use）
const USE = [
  { k: 'mcp', t: L(['囤囤鼠 MCP', 'Nuttle MCP']), d: L(['接入 Claude / Codex 读取囤囤鼠的内容', 'Connect Claude or Codex to read content from Nuttle.']), done: s => s.use?.mcp,
    go: () => { tab('sc'); spot('#rowMcp', L(['囤囤鼠 MCP', 'Nuttle MCP']), L(['点「管理」，按提示接入 Claude / Codex', 'Choose Manage to connect Claude or Codex.'])); } },
  { k: 'phone', t: L(['手机', 'Phone']), d: L(['配对后在手机上使用 Bot 与电脑上的 AI', 'Pair your phone to use Bot and your computer’s AI.']), done: s => s.use?.phone,
    go: () => { tab('sc'); spot('#rowPhone', L(['手机', 'Phone']), L(['点「管理」，用手机扫码配对', 'Choose Manage and scan the code with your phone.'])); } },
];
// 从设置页「上手清单与演示 › 打开」进来时（gdForce）：清单被隐藏了也照样打开，关掉抽屉后恢复（普查：原来先出空抽屉、几秒后自己关掉）
let gdUse = false, gdDemoOpen = false, gdForce = false, gdNote = '';
function renderGuide() {
  if (!state) return;
  const g = state.guide || {}, done = STEPS.map(x => x.done(state)), n = done.filter(Boolean).length;
  const skip = g.skip_use || [], uDone = USE.map(x => !!x.done(state) || skip.includes(x.k)), un = uDone.filter(Boolean).length;
  gdUse = n === STEPS.length;
  const shown = gdUse ? !g.hide_use && un < USE.length && !state.demo : !g.hide_list, show = shown || gdForce;
  $('cardGuide').style.display = show ? '' : 'none';
  if (!show) return void ($('drGuide').open && drClose('drGuide'));
  gdNote = (gdUse ? L(['用起来', 'Next up']) : L(['上手', 'Setup'])) + ' ' + (gdUse ? `${un}/${USE.length}` : `${n}/${STEPS.length}`);
  $('gdTitle').textContent = gdUse ? L(['用起来', 'Next up']) : L(['上手清单', 'Getting started']);
  $('gdCnt').textContent = gdUse ? `${un} / ${USE.length}` : `${n} / ${STEPS.length}`;
  ndsGuideProgress(gdUse?un:n,gdUse?USE.length:STEPS.length);
  const demo = [['g1', GP.g1.t, L(['用示例数据走通建项目到 AI 交付', 'Create a sample project and review the AI delivery.'])], ['g2', GP.g2.t, L(['用示例群聊体验今日待办、原话核对与自动周报', 'Check tasks and messages, then prepare a weekly report.'])],
    ['g3', GP.g3.t, L(['用示例商品数据体验采集、筛选导出与 AI 选品分析', 'Capture, filter, export and compare sample products.'])], ['g4', GP.g4.t, L(['用示例直播与文章体验沉淀知识到产出带出处图文', 'Turn a stream and article into a piece with sources.'])]]
    .filter(([id]) => !(g.gp_done || []).includes(id));
  const demoBox = demo.length ? `<details class="gd-demo"${gdDemoOpen ? ' open' : ''} ontoggle="gdDemoOpen=this.open"><summary>${L([`先看交互示例（${demo.length} 个场景）`, `Try interactive demos (${demo.length})`])}</summary><div class="gd-demo-list">${demo.map(([id, t, d]) => `<div class="gd"><span class="ok"></span><div><b>${t}</b><div class="sub">${d}</div></div><button class="mini" onclick="gpStart('${id}')">${L(['体验示例', 'Try demo'])}</button></div>`).join('')}</div></details>` : '';
  if (gdUse) return put($('gdBody'), USE.map((x, i) => `<div class="gd${uDone[i] ? ' done' : ''}">
      <span class="ok">${uDone[i] ? '✓' : ''}</span>
      <div><b>${x.t}</b><div class="sub">${x.d}</div></div>
      ${uDone[i] ? '' : `<span style="display:flex;gap:8px"><button class="ghost mini" onclick="guideSet({ skip_use: [...(state.guide?.skip_use || []), '${x.k}'] })">${L(['跳过', 'Skip'])}</button><button class="mini" onclick="USE[${i}].go()">${L(['带我去', 'Show me'])}</button></span>`}</div>`).join('') + demoBox);
  const e = gdGot(), got = state.stats.raw > 0 && !state.use?.bot_asked && e && !state.demo && !smp
    ? `<div class="gd-got">${appIco(appOf(e.key, e.kind), 'xs')}<span class="ell">${L(['已采集：', 'Captured: '])}<span translate="no">${esc(e.title)}</span></span><button class="mini pri" onclick="gdGoBot()">${L(['问 Bot ›', 'Ask Bot ›'])}</button></div>` : '';
  put($('gdBody'), STEPS.map((x, i) => `<div class="gd${done[i] ? ' done' : ''}">
      <span class="ok">${done[i] ? '✓' : ''}</span>
      <div><b>${i + 1}. ${L(x.t)}</b><div class="sub">${L(typeof x.d === 'function' ? x.d(state) : x.d)}</div></div>
      ${done[i] ? '' : `<button class="mini" onclick="STEPS[${i}].go(this)">${x.b ? L(x.b(state)) : L(['前往', 'Go'])}</button>`}</div>${i === 2 ? got : ''}`).join('') + demoBox);
}

// 2) 页面导览：右下角「?」随时重放当前页；新用户首次打开总览自动播放一次
const TOURS = {
  ov: [['#ndsStartPage .nds-intro-actions', L(['从一条消息开始', 'Start with a message']), L(['接入第一个来源，或用虚构消息体验整理笔记','Connect a source or try making a note with a sample message'])],
       ['#nwDay .nw-hrs', L(['今天记下', 'Captured today']), L(['点某个小时，看那时记下的内容', 'Select an hour to see what was captured then.'])],
       ['#nwNodL', L(['等你拍板', 'Decisions']), L(['AI 的申请、待核对的判断、到期事项与待回邮件', 'Review AI requests, suggestions, items due and emails awaiting a reply.'])],
       ['#nwWx', L(['群聊', 'Chats']), L(['关注对象的更新，点一行看原文', 'Select an update to see the original message.'])],
       ['#capTrack', L(['采集状态', 'Capture status']), L(['打开状态菜单，暂停或恢复采集', 'Open the status menu to pause or resume capture'])]],
  ep: [['#discover', L(['网站', 'Sites']), L(['浏览器中打开的新网站会列于此处，点击「开始发现」即可采集', 'New sites you visit appear here. Start discovery to capture their data.'])],
       ['#kw', L(['筛选与搜索', 'Filter and search']), L(['按接口名筛选。响应正文中匹配的接口会标注「内容命中」。', 'Filter by endpoint name and search response bodies. Matches are marked in the results.'])],
       ['#epBody tr:first-child .acts', L(['接口操作', 'Endpoint actions']), L(['可对照原始 JSON 和解析结果，导出文件或查看图片和视频', 'Compare raw and parsed JSON, export files or view images and videos'])]],
  pr: [['#cardFlow', L(['近 14 天', 'Last 14 days']), L(['悬停查看各平台每日记录和 AI 读取量，点击平台切换来源', 'Hover for captures and AI reads by platform. Select a platform to filter sources below.'])],
       ['#prHd', L(['筛选', 'Filters']), L(['按平台、项目、时间筛选；收藏的内容你的 AI 也可读取', 'Filter by platform, project or date. Your AI can also read favorites.'])],
       ['#viewPr', L(['内容', 'Content']), L(['点一行，在右侧看原文；商品等表格来源可点表头排序、筛选', 'Select an item to read it on the right. Table sources such as products sort and filter by column heading.'])]],
  in: [['#briefChats', L(['来源范围', 'Source chats']), L(['勾选要汇总的群聊，下方预览本次用到的原话', 'Choose the chats to include. The preview shows the messages that will be used.'])],
       ['#briefFoot', L(['单次运行或定时', 'Run once or daily']), L(['先单次运行看结果，再开启定时，每天按设定的时间执行', 'Run once to see the result, then turn on the daily schedule'])],
       ['#inJsw', L(['往期', 'History']), L(['数字表示简报或分析的条数，点击后在下方查看内容', 'Select a report or analysis to view it below. The number shows the item count.'])],
       ['#inRes', L(['简报', 'Digest']), L(['点击原话查看原文，选择「归入主题」或「交给在做」分配条目', 'Open a quote to check the source, then assign the item to a topic or a task'])],
       ['#inDgBtn', L(['简报设置', 'Digest settings']), L(['按每日、每周或每月设定的时间先更新知识，再生成简报', 'Choose a daily, weekly or monthly schedule. Knowledge updates before the digest runs.'])]],
  sc: [['#rowLlm', L(['模型', 'Models']), L(['配置后，知识更新、简报与分析自动执行', 'Configure a model to update knowledge and run scheduled digests and analyses.'])],
       ['#rowMcp', L(['囤囤鼠 MCP', 'Nuttle MCP']), L(['接入 Claude / Codex：在「管理」里按提示接入', 'Choose Manage to connect Claude or Codex.'])],
       ['#rowCert', L(['采集证书', 'Capture certificate']), L(['安装后可采集微信电脑版中打开的视频号、公众号', 'Capture Channels and official accounts opened in WeChat on your computer'])],
       ['#btnInstall', L(['浏览器扩展', 'Browser extension']), L(['安装后可采集浏览器中的内容', 'Capture content as you browse'])]],
};
function pageTour(v) {
  if (openDialog()) return;
  const steps = (TOURS[v] || []).filter(([el]) => vis(el))
    .map(([element, title, description]) => ({ element: () => vis(element), popover: { title, description } }));
  if (!steps.length) return toast(L(['本页暂无导览', 'No tour is available for this page.']));
  drv({ steps }).drive();
  guideSet({ ['tour_' + v]: 1 });
}

// 3) 新功能提示：每条只出现一次；全新用户直接记为已读，不打扰
// 新功能提示（清空：原来 5 条讲的是已改名或隐藏的「市场 / 插件 / 场景 / 数据 → 发现」，没看过的老用户仍会弹）
const FEATURES = [];
// 4) 定点提示：出问题时直接指到位置，每类问题每次启动最多提示一次
const hinted = new Set();
function problem(s) {
  const alive = s.ext.config_ago !== null && s.ext.config_ago < EXT_ALIVE;
  if (alive && s.ext.err) return ['ext-err', '#capTrack', '浏览器扩展注入报错', W(`扩展在注册采集脚本时出错：${esc(s.ext.err)}。在 chrome://extensions 中刷新扩展后重试。`, `The extension hit an error while registering capture scripts: ${esc(s.ext.err)}. Reload it at chrome://extensions and try again.`)];
  if (alive && extOld(s.ext.version, s.ext.latest)) return ['ext-old', '#capTrack', '浏览器扩展需要更新', W(`当前扩展 ${esc(s.ext.version || '0.4 以前')}，应用内置 ${esc(s.ext.latest)}。在 chrome://extensions 中点击扩展的刷新按钮即可。`, `The extension is ${esc(s.ext.version || 'older than 0.4')}; this app comes with ${esc(s.ext.latest)}. Open chrome://extensions and click the reload button of the extension.`)];
  if (alive && s.ext.scripts === 0 && (s.platforms || []).some(p => p.enabled)) return ['ext-noinject', '#capTrack', '浏览器扩展未注入任何平台', W('扩展已连接，但未在任何平台注入采集脚本。在 chrome://extensions 中刷新扩展，或检查「来源管理」中的平台是否已启用。','The extension is connected but captures on no platform. Reload it on chrome://extensions, or check that platforms are on under Sources.')];
  // 只在真会漏采时才算问题：系统代理没在采集（扩展是唯一通道），且 Chrome / Edge 开着却收不到心跳。浏览器没开是正常状态
  if (!alive && s.ext.config_ago !== null && s.browser_running === true) return ['ext-off', '#capTrack', '浏览器扩展已断开', '浏览器已打开，但超过 1 分钟未收到扩展心跳，扩展可能已停用。在 chrome://extensions 中启用扩展。'];
  return null;
}
let guideInit = false, guideStartTimer;
function guideTick() {
  const s = state, g = s.guide || {};
  if (!guideInit) {
    guideInit = true;
    if (!g.v) {   // 第一次使用引导：全新用户（还没采到数据）把新功能都记为已读，并自动播放总览导览
      const fresh = s.stats.raw === 0;
      guideSet({ v: 1, seen: fresh ? FEATURES.map(f => f.id) : [] });
      // 演示模式不自动放导览：商务当着客户的面打开，弹出来打断
      if (fresh && view === 'ov' && !s.demo) {
        const generation=teamPageGeneration;
        const start=()=>{
          if(view!=='ov'||generation!==teamPageGeneration||state?.demo||smp||gp||drvOn()||openDialog())return;
          if(nw.sub||state?.guide?.tour_ov)return;
          // 欢迎页要等首页数据到齐才画，它本身就是第一步，导览不叠上去（原来固定 0.6 秒，数据慢一点就指着被盖住的卡片）
          if(!home||!fuData||!nw.pieces)guideStartTimer=setTimeout(start,300);
          else if(!ndsWelcomeEligible())pageTour('ov');
        };
        guideStartTimer=setTimeout(start,600);
      }
      return;
    }
  }
  renderGuide();
  if (gp || drvOn() || openDialog()) return;
  const pb = problem(s);
  if (pb && !hinted.has(pb[0])) { hinted.add(pb[0]); return spot(pb[1], pb[2], pb[3]); }
  const f = FEATURES.find(f => f.page === view && !(g.seen || []).includes(f.id) && vis(f.el));
  if (f) { guideSet({ seen: [...(g.seen || []), f.id] }); spot(f.el, f.t, f.d); }
}

function vwGo(d) { vw.index = Math.max(0, Math.min(vw.total - 1, vw.index + d)); vwLoad(); }
