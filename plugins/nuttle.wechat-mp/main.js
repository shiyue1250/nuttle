// 公众号文章（Nuttle 插件）：文章页 mp.weixin.qq.com/s?… 是服务端渲染的 HTML，
// 基本信息写在页面脚本变量里（var msg_title / nickname / ct / msg_cdn_url …），正文在 <div id="js_content">。
// 本插件在文章页返回时读出这些，交回 /nuttle/wechat-mp/articles，由平台包 weixin-mp 的映射卡解析；
// 正文里的配图（mmbiz.qpic.cn）交回为可下载资源。只读，不改页面、不改响应。
// 页面常有 3MB 以上：整页只用 indexOf 定位，正则只跑在截出来的小片段上（QuickJS 在大字符串上跑正则很慢）。

var ENT = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " " };

// 留言内容：@提及是 <a class="js_mention_entry">@某人</a> 这类标签，只留文字
function text(s) {
  return decode(s).replace(/<\/?[a-z][^>]*>/gi, "");
}

function decode(s) {
  return String(s || "")
    .replace(/\\x([0-9a-f]{2})/gi, function (m, h) { return String.fromCharCode(parseInt(h, 16)); })
    .replace(/&(#x[0-9a-f]+|#\d+|\w+);/gi, function (m, e) {
      if (e[0] === "#") {
        var n = e[1] === "x" || e[1] === "X" ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10);
        return isNaN(n) ? m : String.fromCodePoint(n);
      }
      return ENT[e.toLowerCase()] !== undefined ? ENT[e.toLowerCase()] : m;
    });
}

// var name = "" || "值" || ""; 这类写法：取这一行里第一个非空的引号字符串。
// 贴图页写成 window.name = '值' || ''，传 win 时认这种
function v(html, name, win) {
  var at = html.indexOf((win ? "window." : "var ") + name + " =");
  if (at < 0) return "";
  var end = html.indexOf("\n", at), line = html.slice(at, end > 0 ? end : at + 2000), re = /"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'/g, m;
  while ((m = re.exec(line))) {
    var s = m[1] !== undefined ? m[1] : m[2];
    if (s) return decode(s);
  }
  return "";
}

// HTML 片段 → 按段落的纯文本行
function lines(html) {
  return decode(html.replace(/<br\s*\/?>/gi, "\n").replace(/<\/(p|section|li|h\d|blockquote)>/gi, "\n").replace(/<[^>]+>/g, ""))
    .split("\n").map(function (l) { return l.replace(/\s+/g, " ").trim(); }).filter(Boolean);
}

// <div id="js_content"> 的内容：按 div 嵌套找结尾，转纯文本，并收集正文图片（懒加载的 data-src）。
// blocks 按原文顺序交替记下段落和图片（{t:"p"|"img", v}），详情页照着还原插图位置
function content(html) {
  var at = html.indexOf('id="js_content"');
  if (at < 0) return { text: "", images: [], blocks: [], snips: [], html: "" };
  var open = html.indexOf(">", at) + 1, depth = 1, i = open;
  while (depth > 0) {
    var o = html.indexOf("<div", i), c = html.indexOf("</div", i);
    if (c < 0) break;
    if (o >= 0 && o < c) { depth++; i = o + 4; } else { depth--; i = c + 5; }
  }
  var raw = html.slice(open, depth > 0 ? html.length : i - 5);
  // 插图是带 data-src 的 <img>；文章内视频是带 data-mpvid（wxv_…）的标签，封面在 data-cover
  var images = [], blocks = [], text = [], re = /<img[^>]*\bdata-src="([^"]+)"[^>]*>|<[a-z-]+[^>]*\bdata-mpvid="([^"]+)"[^>]*>/g, m, last = 0;
  function para(seg) {
    var ls = lines(seg);
    for (var k = 0; k < ls.length; k++) { text.push(ls[k]); blocks.push({ t: "p", v: ls[k] }); }
  }
  while ((m = re.exec(raw))) {
    para(raw.slice(last, m.index));
    last = re.lastIndex;
    if (m[2]) {
      var cv = /\bdata-cover="([^"]+)"/.exec(m[0]);
      blocks.push({ t: "video", v: decode(m[2]), cover: cv ? https(decodeURIComponent(decode(cv[1]))) : "" });
      continue;
    }
    var u = https(decode(m[1]));
    blocks.push({ t: "img", v: u });
    if (images.indexOf(u) < 0) images.push(u);
  }
  para(raw.slice(last));
  // ponytail: 正文里有视频类标签却没认出来时，留几段附近的 HTML 进「原始接口」，照真实结构补解析
  var snips = [];
  if (!blocks.some(function (b) { return b.t === "video"; })) {
    var from = 0, k2;
    while (snips.length < 3 && (k2 = raw.indexOf("video", from)) >= 0) {
      snips.push(raw.slice(Math.max(0, k2 - 300), k2 + 300));
      from = k2 + 600;
    }
  }
  return { text: text.join("\n"), images: images, blocks: blocks, snips: snips, html: slim(raw) };
}

// 贴图（item_show_type=8，左边图片轮播、右边文字，类似小红书）：没有 js_content，
// 数据在 window.cgiDataNew 对象字面量里——正文 content_noencode，图片 picture_page_info_list 每项的 cdn_url。
// 每项里还嵌着水印、分享封面等对象也叫 cdn_url，所以按括号层级只取列表项第一层的。
// 实况图：同一项里 live_photo.format_info 是几档 mp4（带时效签名），取文件最大的一档，跟这张图一起交回
function cgi(html, from, key) {
  var at = html.indexOf(key + ": '", from);
  if (at < 0) return "";
  var i = at + key.length + 3, out = "";
  for (; i < html.length && html[i] !== "'"; i++) out += html[i] === "\\" ? html[i] + html[++i] : html[i];
  return decode(out.replace(/\\'/g, "'"));
}
function pictures(html, from) {
  var at = html.indexOf("picture_page_info_list: [", from);
  if (at < 0) return { urls: [], lives: {} };
  var urls = [], lives = {}, depth = 0, i = html.indexOf("[", at), q = "", live = -1;
  for (; i < html.length; i++) {
    var ch = html[i];
    if (q) { if (ch === "\\") i++; else if (ch === q) q = ""; continue; }
    if (ch === "'" || ch === '"') { q = ch; continue; }
    if (ch === "[" || ch === "{") depth++;
    else if (ch === "]" || ch === "}") {
      if (--depth === 0) break;
      if (depth === 2 && live >= 0) { liveOf(html.slice(live, i), urls[urls.length - 1], lives); live = -1; }
    }
    else if (depth === 2 && html.startsWith("cdn_url: '", i)) {
      var u = https(cgi(html, i, "cdn_url"));
      if (u && urls.indexOf(u) < 0) urls.push(u);
      i += 8;   // 停在开引号前，下一轮按字符串跳过
    }
    else if (depth === 2 && html.startsWith("live_photo: {", i)) live = i;
  }
  return { urls: urls, lives: lives };
}
// live_photo 对象里各档 {url, file_size, width, height, duration}：记下最大的一档
function liveOf(seg, img, lives) {
  if (!img) return;
  var re = /url: '([^']+)',\s*file_size: '(\d+)'[\s\S]*?duration: '(\d+)'[\s\S]*?width: '(\d+)'[\s\S]*?height: '(\d+)'/g, m, best = null;
  while ((m = re.exec(seg))) if (!best || +m[2] > best.size) best = { url: https(decode(m[1])), size: +m[2], duration: +m[3] / 1000, width: +m[4], height: +m[5] };
  if (best) lives[img] = best;
}
function esc(t) {
  return t.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
}
function picContent(html, from) {
  // 话题是 <a class="wx_topic_link" …>#话题</a>：去标签只留文字（同留言的 text()）
  var text = (cgi(html, from, "content_noencode") || cgi(html, from, "desc")).replace(/<\/?[a-z][^>]*>/gi, "").split("\n")
    .map(function (l) { return l.replace(/\u200b/g, "").replace(/\s+/g, " ").trim(); }).filter(Boolean);
  // 图片是贴图的轮播、不在正文里：正文 html 只放文字（详情页正文按 html 显示）；
  // blocks 照样带图片块，详情页左侧轮播从这里取图
  var got = pictures(html, from), blocks = text.map(function (l) { return { t: "p", v: l }; });
  got.urls.forEach(function (u) { blocks.push({ t: "img", v: u }); });
  return { text: text.join("\n"), images: got.urls, lives: got.lives, snips: [], blocks: blocks,
    html: text.map(function (l) { return "<p>" + esc(l) + "</p>"; }).join("") };
}

// 正文排版原样保留：只留标签和 style、图片地址（data-src）、视频标记；脚本 / 样式表 / 其他属性去掉。
// 这只是瘦身，不是安全边界——详情页渲染前还会按白名单再过滤一遍。超过 600 KB 不存（详情页退回按段落显示）
var KEEP_ATTR = /^(style|data-src|data-mpvid|data-cover)$/i;
// 正文里嵌的视频号（<mp-common-videosnap>）：作者、简介、编号留着，详情页画成卡片（封面与视频地址都要凭证，不留）
var SNAP_ATTR = /^data-(nickname|desc|id|nonceid|type|width|height)$/i;
function slim(raw) {
  var h = raw.replace(/<script[\s\S]*?<\/script>|<style[\s\S]*?<\/style>|<!--[\s\S]*?-->/gi, "")
    .replace(/<([a-zA-Z][\w-]*)(\s[^>]*?)?(\/?)>/g, function (all, tag, attrs, self) {
      if (!attrs) return all;
      var keep = "", re = /([\w-]+)\s*=\s*("[^"]*"|'[^']*')/g, a;
      var snap = /^mp-common-videosnap$/i.test(tag);
      while ((a = re.exec(attrs))) if (KEEP_ATTR.test(a[1]) || (snap && SNAP_ATTR.test(a[1]))) keep += " " + a[1].toLowerCase() + "=" + a[2];
      return "<" + tag + keep + self + ">";
    });
  return h.length > 600000 ? "" : h;
}

function https(u) {
  return u ? u.replace(/^http:\/\//, "https://") : "";
}

function ext(u) {
  var m = /wx_fmt=(jpe?g|png|gif|webp)/i.exec(u || "") || /\.(jpe?g|png|gif|webp)(?:\?|$)/i.exec(u || "");
  return m ? "." + m[1].toLowerCase().replace("jpeg", "jpg") : ".jpg";
}

function q(u, k) {
  var m = new RegExp("[?&]" + k + "=([^&#]*)").exec(u || "");
  try { return m ? decodeURIComponent(m[1]) : ""; } catch (e) { return m[1]; }
}

function where(ip) {
  return ip ? ip.province_name || ip.country_name || "" : "";
}

// 留言接口的返回 → 记录。getcomment 是顶层留言（带前几条回复），getcommentreply 是某条留言的更多回复。
// 阅读数 / 点赞（getappmsgext）作为文章的局部字段交回，入库时并进已有的文章（空字段不覆盖）。
// 文章内视频（videoplayer）：播放地址交回为可下载的视频资源。广告（getappmsgad）只存进「原始接口」，暂不映射。
// 返回 {records, resources}
function transfer(reqUrl, result, a) {
  var none = { records: [], resources: [] };
  var r = typeof result === "string" ? JSON.parse(result) : result;
  if (!r || (r.base_resp && r.base_resp.ret)) return none;
  var biz = a.biz || q(reqUrl, "__biz"), mid = a.mid || q(reqUrl, "appmsgid") || q(reqUrl, "mid"), idx = a.idx || q(reqUrl, "idx") || "1";
  var article = biz && mid ? biz + "_" + mid + "_" + idx : "";
  if (reqUrl.indexOf("getappmsgad") >= 0) return none;
  // 微信主窗口分屏打开的文章：页面走客户端本地的快速模板（请求带 fasttmplajax=1），文章页 HTML 不经代理、页面脚本也注入不了。
  // 只能用「听全文」的两个接口拼：/mp/tts 有标题、公众号、封面、发布时间、链接；/mp/audiolyrics 是逐句朗读的全文。
  // 按字段合并入库，独立窗口再打开时 HTML 解析出的正文、配图照常补上
  if (reqUrl.indexOf("/mp/tts") >= 0) {
    var ai = (r.tts_listenitem || {}).article_info, au = (r.tts_listenitem || {}).author_info || {};
    var link = ai && ai.url ? https(decode(ai.url)).split("#")[0] : "";
    var tb = q(link, "__biz"), tm = q(link, "mid"), ti = q(link, "idx") || "1";
    if (!ai || !ai.title || !tb || !tm) return none;
    return { resources: [], records: [{ path: "/nuttle/wechat-mp/articles", data: { articles: [{ id: tb + "_" + tm + "_" + ti, biz: tb, title: decode(ai.title),
      account: decode(au.nickname || ai.author), account_id: au.username || ai.biz_username || "", avatar: https(ai.head_img || ""),
      create_time: ai.create_time || null, cover: https(ai.cover || ""), url: link }] } }] };
  }
  if (reqUrl.indexOf("/mp/audiolyrics") >= 0) {
    var ss = (r.audio_lyrics && r.audio_lyrics.sentence_lyrics) || [], paras = [], node = null;
    // 第一句（node_id 为空）是朗读加的「标题。公众号: 某某。」，不是正文；node_id 相同的句子同属一段
    for (var n = 0; n < ss.length; n++) {
      if (!ss[n].node_id) continue;
      if (ss[n].node_id !== node || !paras.length) paras.push("");
      paras[paras.length - 1] += ss[n].text || "";
      node = ss[n].node_id;
    }
    if (!biz || !mid || !paras.length) return none;
    return { resources: [], records: [{ path: "/nuttle/wechat-mp/articles", data: { articles: [{ id: article, content: paras.join("\n") }] } }] };
  }
  if (reqUrl.indexOf("/mp/videoplayer") >= 0) return { records: [], resources: video(reqUrl, r, article, a.title || "") };
  if (reqUrl.indexOf("getappmsgext") >= 0) {
    var s = r.appmsgstat || {};
    if (!article || s.read_num == null) return none;
    // 页面上的「赞」是 old_like_num，「在看」（爱心）是 like_num
    return { resources: [], records: [{ path: "/nuttle/wechat-mp/articles", data: { articles: [{ id: article, read_num: s.read_num, like_num: s.old_like_num,
      seen_num: s.like_num, share_num: s.share_num, collect_num: s.collect_num, comment_count: r.comment_count }] } }] };
  }
  var out = [];
  // 留言配图：multi_info.pictures（表情包 emojis 是加密 buffer，不取）
  function pics(x) {
    var p = (x.multi_info && x.multi_info.pictures) || [];
    return p.map(function (y) { return https(y.url || ""); }).filter(Boolean);
  }
  function reply(x, parent) {
    out.push({
      id: x.content_id || parent + "_" + x.reply_id, article_id: article, reply_to: parent,
      nickname: decode(x.nick_name), head: x.logo_url || "", content: text(x.content),
      like_count: x.reply_like_num || x.like_num || 0, create_time: x.create_time || null,
      is_author: !!(x.is_from === 2 || x.is_from_author), ip_location: where(x.ip_wording),
      image: pics(x)[0] || "", images: pics(x)
    });
  }
  var top = r.elected_comment || [];
  for (var i = 0; i < top.length; i++) {
    var c = top[i];
    out.push({
      id: c.content_id || String(c.id), article_id: article, reply_to: "0",
      nickname: decode(c.nick_name), head: c.logo_url || "", content: text(c.content),
      like_count: c.like_num || 0, create_time: c.create_time || null, is_top: !!c.is_top,
      reply_count: (c.reply_new && c.reply_new.reply_total_cnt) || 0, ip_location: where(c.ip_wording),
      image: pics(c)[0] || "", images: pics(c)
    });
    var rs = (c.reply_new && c.reply_new.reply_list) || [];
    for (var j = 0; j < rs.length; j++) reply(rs[j], c.content_id || String(c.id));
  }
  var more = (r.reply_list && r.reply_list.reply_list) || [];
  for (var k = 0; k < more.length; k++) reply(more[k], q(reqUrl, "content_id"));
  return { resources: [], records: out.length ? [{ path: "/nuttle/wechat-mp/comments", data: { comments: out } }] : [] };
}

// videoplayer 返回的各清晰度（url_info）里取最大的一路
function video(reqUrl, r, article, title) {
  var vid = q(reqUrl, "vid") || q(reqUrl, "mpvid");
  var list = (r.url_info || []).filter(function (x) { return x && x.url; });
  if (!vid || !list.length) return [];
  list.sort(function (x, y) { return (+y.filesize || +y.width || 0) - (+x.filesize || +x.width || 0); });
  var best = list[0], u = https(decode(best.url));
  return [{
    groupKey: "mp:" + article + ":video:" + vid, kind: "media.video",
    title: title || r.title || vid, coverUrl: https(r.cover_url || r.cover || ""),
    metadata: { "wechatMp.articleId": article, "wechatMp.vid": vid, width: best.width, height: best.height, duration: best.duration_ms ? best.duration_ms / 1000 : null },
    tracks: [{ id: "primary", role: "video", url: u, extension: ".mp4" }]
  }];
}

function onObservation(observation, api) {
  var req = observation.request;
  // 页面钩子（page.js）的上报：数据已由宿主存进「原始接口」，这里解析后给页面一个空响应，不发到微信
  if (observation.stage === "request") {
    var got = { records: [], resources: [] };
    try {
      var d = JSON.parse(req.body || "{}");
      got = transfer(d.reqUrl || "", d.result, d.article || {});
    } catch (e) {}
    return { decision: "stop", records: got.records, resources: got.resources, syntheticResponse: { statusCode: 204, headers: {}, body: "" } };
  }
  // 老版本客户端 / 浏览器里留言走普通 HTTP
  if (req.path.indexOf("/mp/") === 0) {
    var b = observation.response && observation.response.body;
    if (!b) return { decision: "continue" };
    var ref = [].concat((req.headers && req.headers.referer) || "")[0];
    try {
      var t = transfer(req.url, b, { biz: q(ref, "__biz"), mid: q(ref, "mid"), idx: q(ref, "idx") });
      return { decision: "continue", records: t.records, resources: t.resources };
    } catch (e) {
      return { decision: "continue" };
    }
  }
  var res = observation.response;
  if (!res || res.statusCode !== 200 || !res.body) return { decision: "continue" };
  var html = res.body;
  var pic = v(html, "item_show_type", true) === "8";
  if (pic) return picture(html);
  var biz = v(html, "biz"), mid = v(html, "mid"), idx = v(html, "idx");
  var title = v(html, "msg_title");
  if (!biz || !mid || !title) return { decision: "continue" };
  var id = biz + "_" + mid + "_" + (idx || "1");
  var c = content(html);
  var link = https(v(html, "msg_link"));
  var article = {
    id: id, biz: biz, mid: mid, idx: idx || "1",
    title: title,
    account: v(html, "nickname"),
    account_id: v(html, "user_name"),
    author: v(html, "author"),
    avatar: https(v(html, "round_head_img")),
    create_time: parseInt(v(html, "ct"), 10) || null,
    desc: v(html, "msg_desc"),
    content: c.text,
    blocks: c.blocks,
    html: c.html,
    image_count: c.images.length,
    cover: https(v(html, "msg_cdn_url")),
    comment_id: v(html, "comment_id").replace(/^0$/, ""),
    original: v(html, "copyright_stat") === "1",
    source_url: v(html, "msg_source_url"),
    url: link || "https://mp.weixin.qq.com/s?__biz=" + biz + "&mid=" + mid + "&idx=" + (idx || "1") + "&sn=" + v(html, "sn")
  };
  return emit(article, c);
}

// 贴图页 → 同一种文章记录（字段从 window.xxx 与 cgiDataNew 取），封面用第一张图
function picture(html) {
  var biz = v(html, "biz", true), mid = v(html, "mid", true), idx = v(html, "idx", true) || "1", title = v(html, "title", true);
  if (!biz || !mid || !title) return { decision: "continue" };
  var from = html.indexOf("window.cgiDataNew = {");
  if (from < 0) return { decision: "continue" };
  var c = picContent(html, from), link = https(cgi(html, from, "link"));
  return emit({
    id: biz + "_" + mid + "_" + idx, biz: biz, mid: mid, idx: idx,
    title: title,
    account: cgi(html, from, "nick_name"),
    account_id: cgi(html, from, "user_name"),
    author: cgi(html, from, "author"),
    avatar: https(cgi(html, from, "round_head_img")),
    create_time: parseInt(v(html, "ct", true), 10) || null,
    desc: c.text.split("\n")[0] || "",
    content: c.text,
    blocks: c.blocks,
    html: c.html,
    image_count: c.images.length,
    cover: c.images[0] || "",
    comment_id: cgi(html, from, "comment_id").replace(/^0$/, ""),
    original: cgi(html, from, "copyright_stat") === "1",
    source_url: "",
    url: link.indexOf("/s?") > 0 ? link : "https://mp.weixin.qq.com/s?__biz=" + biz + "&mid=" + mid + "&idx=" + idx + "&sn=" + v(html, "sn", true)
  }, c);
}

function emit(article, c) {
  var id = article.id, title = article.title;
  var resources = [];
  for (var k = 0; k < c.images.length; k++) {
    var u = https(c.images[k]);
    resources.push({
      groupKey: "mp:" + id + ":img:" + (k + 1), kind: "media.image",
      title: title + (c.images.length > 1 ? " (" + (k + 1) + ")" : ""), coverUrl: u,
      metadata: { "wechatMp.articleId": id, account: article.account, url: article.url },
      tracks: [{ id: "primary", role: "image", url: u, extension: ext(u) }]
    });
    var lv = c.lives && c.lives[c.images[k]];
    if (lv) resources.push({
      groupKey: "mp:" + id + ":live:" + (k + 1), kind: "media.video",
      title: title + " (" + (k + 1) + " 实况)", coverUrl: u,
      // imageIndex：详情页左侧轮播按它把实况对到第几张图（threads::lives_for）
      metadata: { "wechatMp.articleId": id, "wechatMp.imageIndex": k + 1, "wechatMp.livePhoto": true, account: article.account, url: article.url, width: lv.width, height: lv.height, duration: lv.duration },
      tracks: [{ id: "primary", role: "video", url: lv.url, extension: ".mp4" }]
    });
  }
  var records = [{ path: "/nuttle/wechat-mp/articles", data: { articles: [article] } }];
  if (c.snips.length) records.push({ path: "/nuttle/wechat-mp/diag", data: { article: id, title: title, video_snips: c.snips } });
  return { decision: "continue", records: records, resources: resources };
}
