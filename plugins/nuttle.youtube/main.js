// YouTube 视频与评论（Nuttle 配套插件）：YouTube 网页的数据嵌在 innertube 接口和观看页 HTML 里，层层嵌套，
// 评论的视频 id 还在另一条数据里，映射卡的点号路径取不到。本插件在这些响应里找出视频和评论，拍平交回宿主（emit-record）：
//   /nuttle/youtube/videos    { videos: [...] }    观看页 / 播放器接口（完整信息）、搜索与列表里的视频（标题、频道、时长、播放数）
//   /nuttle/youtube/comments  { comments: [...] }  打开评论区、翻页、展开回复时的评论（next 接口的续页）
// 宿主把它们当作 youtube.com 下的原始记录入库，由平台包 youtube 的两张映射卡解析。只读，不改页面、不改响应。

function int(v) {
  var n = parseInt(String(v === undefined || v === null ? "" : v).replace(/[^0-9]/g, ""), 10);
  return isNaN(n) ? null : n;
}

// 「105K」「1.2M」这类缩写 → 约数；数字本身就完整时原样
function approx(s) {
  var m = /^([\d.,]+)\s*([KMB])?/i.exec(String(s || "").trim());
  if (!m) return null;
  var n = parseFloat(m[1].replace(/,/g, ""));
  if (isNaN(n)) return null;
  var mul = { K: 1e3, M: 1e6, B: 1e9 }[(m[2] || "").toUpperCase()] || 1;
  return Math.round(n * mul);
}

// 「24:09」「1:02:03」→ 秒
function clock(s) {
  var p = String(s || "").split(":"), t = 0;
  if (p.length < 2) return null;
  for (var i = 0; i < p.length; i++) {
    var n = parseInt(p[i], 10);
    if (isNaN(n)) return null;
    t = t * 60 + n;
  }
  return t;
}

function text(t) {
  if (!t) return "";
  if (typeof t === "string") return t;
  if (t.simpleText) return t.simpleText;
  if (t.content) return t.content;
  if (t.runs) return t.runs.map(function (r) { return r.text || ""; }).join("");
  return "";
}

function walk(o, key, out, depth) {
  if (!o || typeof o !== "object" || depth > 60) return;
  if (Array.isArray(o)) {
    for (var i = 0; i < o.length; i++) walk(o[i], key, out, depth + 1);
    return;
  }
  if (o[key]) out.push(o[key]);
  for (var k in o) if (Object.prototype.hasOwnProperty.call(o, k) && k !== key) walk(o[k], key, out, depth + 1);
}

function cover(id) { return "https://i.ytimg.com/vi/" + id + "/hqdefault.jpg"; }
function link(id) { return "https://www.youtube.com/watch?v=" + id; }

// 播放器数据（观看页里的 ytInitialPlayerResponse，或 /youtubei/v1/player 的返回）：一个视频的完整信息
function fromPlayer(p) {
  var d = p && p.videoDetails;
  if (!d || !d.videoId) return null;
  var mf = (p.microformat && p.microformat.playerMicroformatRenderer) || {};
  var t = Date.parse(mf.publishDate || mf.uploadDate || "");
  return {
    id: d.videoId,
    url: link(d.videoId),
    title: d.title || "",
    author: d.author || "",
    author_id: d.channelId || "",
    description: d.shortDescription || "",
    view_count: int(d.viewCount),
    duration_s: int(d.lengthSeconds),
    create_time: isNaN(t) ? null : Math.floor(t / 1000),
    category: mf.category || "",
    is_live: !!d.isLiveContent,
    cover: cover(d.videoId)
  };
}

// 搜索、频道、首页列表里的普通视频
function fromRenderer(v) {
  if (!v || !v.videoId) return null;
  var owner = (v.ownerText || v.longBylineText || v.shortBylineText || {}).runs || [];
  var nav = owner[0] && owner[0].navigationEndpoint && owner[0].navigationEndpoint.browseEndpoint;
  var snip = v.detailedMetadataSnippets && v.detailedMetadataSnippets[0] && v.detailedMetadataSnippets[0].snippetText;
  return {
    id: v.videoId,
    url: link(v.videoId),
    title: text(v.title),
    author: owner[0] ? owner[0].text || "" : "",
    author_id: nav ? nav.browseId || "" : "",
    // 列表里只有简介片段：单独一个字段，不和观看页的完整简介互相覆盖（否则每刷到一次都算「文字变了」多存一个旧版本）
    snippet: text(snip || v.descriptionSnippet),
    view_count: int(text(v.viewCountText)),
    duration_s: clock(text(v.lengthText)),
    published_text: text(v.publishedTimeText),
    cover: cover(v.videoId)
  };
}

// 列表里的 Shorts
function fromShort(s) {
  var ep = s && s.onTap && s.onTap.innertubeCommand && s.onTap.innertubeCommand.reelWatchEndpoint;
  if (!ep || !ep.videoId) return null;
  var om = s.overlayMetadata || {};
  var title = text(om.primaryText) || String(s.accessibilityText || "").replace(/, [^,]* views - play Short$/, "");
  return {
    id: ep.videoId,
    url: "https://www.youtube.com/shorts/" + ep.videoId,
    title: title,
    view_count: approx(text(om.secondaryText)),
    is_short: true,
    cover: cover(ep.videoId)
  };
}

// 评论：next 接口续页里的 commentEntityPayload；视频 id 在同一批的 commentSurfaceEntityPayload 里
function comments(data) {
  var muts = (data.frameworkUpdates && data.frameworkUpdates.entityBatchUpdate && data.frameworkUpdates.entityBatchUpdate.mutations) || [];
  var vid = "";
  for (var i = 0; i < muts.length && !vid; i++) {
    var sp = muts[i].payload && muts[i].payload.commentSurfaceEntityPayload;
    var we = sp && sp.publishedTimeCommand && sp.publishedTimeCommand.innertubeCommand && sp.publishedTimeCommand.innertubeCommand.watchEndpoint;
    if (we && we.videoId) vid = we.videoId;
  }
  var out = [];
  for (var j = 0; j < muts.length; j++) {
    var c = muts[j].payload && muts[j].payload.commentEntityPayload;
    if (!c || !c.properties || !c.properties.commentId) continue;
    var pr = c.properties, au = c.author || {}, tb = c.toolbar || {};
    var id = pr.commentId, level = pr.replyLevel || 0;
    out.push({
      id: id,
      video_id: vid,
      url: vid ? link(vid) + "&lc=" + id : "",
      content: text(pr.content),
      author: au.displayName || "",
      author_id: au.channelId || "",
      head: au.avatarThumbnailUrl || "",
      like_count: approx(tb.likeCountNotliked),
      reply_count: int(tb.replyCount),
      published_text: pr.publishedTime || "",
      is_creator: !!au.isCreator,
      // 回复的 id 是「上级评论 id.后缀」；一级评论记 "0"
      reply_to: level > 0 && id.indexOf(".") > 0 ? id.split(".")[0] : "0"
    });
  }
  return out;
}

// 观看页 HTML 里的 var ytInitialPlayerResponse = {...};：从第一个 { 起按括号配对截出 JSON（跳过字符串里的括号）
function embedded(html, name) {
  var i = html.indexOf(name + " = {");
  if (i < 0) i = html.indexOf(name + "={");
  if (i < 0) return null;
  var s = html.indexOf("{", i), depth = 0, str = false, esc = false;
  for (var k = s; k < html.length; k++) {
    var ch = html[k];
    if (str) {
      if (esc) esc = false;
      else if (ch === "\\") esc = true;
      else if (ch === '"') str = false;
    } else if (ch === '"') str = true;
    else if (ch === "{") depth++;
    else if (ch === "}" && --depth === 0) {
      try { return JSON.parse(html.slice(s, k + 1)); } catch (e) { return null; }
    }
  }
  return null;
}

function onObservation(observation, api) {
  var res = observation.response, req = observation.request || {};
  if (!res || res.statusCode !== 200 || res.truncated || !res.body) return { decision: "continue" };
  var path = req.path || "", videos = [], cs = [], data;
  if (path.indexOf("/youtubei/") === 0) {
    try { data = JSON.parse(res.body); } catch (e) { return { decision: "continue" }; }
    if (path.indexOf("/player") > 0) {
      var v = fromPlayer(data);
      if (v) videos.push(v);
    } else {
      cs = comments(data);
      var rs = [], ss = [];
      walk(data, "videoRenderer", rs, 0);
      walk(data, "shortsLockupViewModel", ss, 0);
      rs.forEach(function (r) { var x = fromRenderer(r); if (x) videos.push(x); });
      ss.forEach(function (r) { var x = fromShort(r); if (x) videos.push(x); });
    }
  } else {
    var p = embedded(res.body, "ytInitialPlayerResponse");
    var pv = fromPlayer(p);
    if (pv) videos.push(pv);
  }
  // 同一个视频在一次响应里出现多次时留第一个
  var seen = {}, uniq = [];
  for (var i = 0; i < videos.length; i++) if (!seen[videos[i].id]) { seen[videos[i].id] = true; uniq.push(videos[i]); }
  var records = [];
  if (uniq.length) records.push({ path: "/nuttle/youtube/videos", data: { videos: uniq } });
  if (cs.length) records.push({ path: "/nuttle/youtube/comments", data: { comments: cs } });
  return { decision: "continue", records: records };
}
