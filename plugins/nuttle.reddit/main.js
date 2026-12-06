// Reddit 帖子与评论（Nuttle 插件）：Reddit 新版网页（shreddit）没有给页面用的 JSON 接口，
// 帖子和评论直接渲染在 HTML 里——首屏在页面本身，往下翻 / 展开更多评论时由 /svc/shreddit/... 返回 HTML 片段。
// 本插件在这些 HTML 返回时读出 <shreddit-post> / <shreddit-comment> 元素的属性和正文，拍平后交回宿主（emit-record）：
//   /nuttle/reddit/posts     { posts: [...] }     看到的帖子（列表、搜索、详情页）
//   /nuttle/reddit/comments  { comments: [...] }  打开帖子时的评论，含楼中楼（reply_to 指向上一级）
// 宿主把它们当作 www.reddit.com 下的原始记录入库，由平台包 reddit 的两张映射卡解析。只读，不改页面、不改响应。

var ENT = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " " };

function decode(s) {
  return String(s || "").replace(/&(#x[0-9a-f]+|#\d+|\w+);/gi, function (m, e) {
    if (e[0] === "#") {
      var n = e[1] === "x" || e[1] === "X" ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10);
      return isNaN(n) ? m : String.fromCodePoint(n);
    }
    return ENT[e.toLowerCase()] !== undefined ? ENT[e.toLowerCase()] : m;
  });
}

// 开始标签里的属性；没有值的布尔属性（is-op）记为 ""
function attrs(tag) {
  var out = {}, re = /([\w:-]+)(?:="([^"]*)")?/g, m;
  re.lastIndex = tag.indexOf(" ");
  while ((m = re.exec(tag))) out[m[1]] = m[2] === undefined ? "" : decode(m[2]);
  return out;
}

function int(v) {
  var n = parseInt(v, 10);
  return isNaN(n) ? null : n;
}

// "2026-10-03T13:37:37.344000+0000" → Unix 秒（Reddit 给的都是 UTC）
function unix(s) {
  var m = /^(\d{4})-(\d\d)-(\d\d)T(\d\d):(\d\d):(\d\d)/.exec(s || "");
  return m ? Math.floor(Date.UTC(+m[1], +m[2] - 1, +m[3], +m[4], +m[5], +m[6]) / 1000) : null;
}

function strip(prefix, id) {
  return id && id.indexOf(prefix) === 0 ? id.slice(prefix.length) : id || "";
}

// 正文块：id="<thing>-comment-rtjson-content" / "<thing>-post-rtjson-content" 的 div，按 div 嵌套找到它的结尾，转成纯文本。
// 从元素自己的位置往后找（正文就在元素内部）——每条都从页头搜，评论一多就超时（插件有 5 秒上限）
function body(html, domId, from) {
  var none = { text: "", image: "", images: [] };
  var at = html.indexOf('id="' + domId + '"', from || 0);
  if (at < 0) return none;
  var start = html.lastIndexOf("<div", at);
  var open = html.indexOf(">", at) + 1;
  if (start < 0 || open <= 0) return none;
  // 只用 indexOf 走 div 嵌套：QuickJS 在整页（1MB+）上反复跑正则很慢
  var depth = 1, i = open;
  while (depth > 0) {
    var o = html.indexOf("<div", i), c = html.indexOf("</div", i);
    if (c < 0) break;
    if (o >= 0 && o < c) { depth++; i = o + 4; } else { depth--; i = c + 5; }
  }
  var raw = html.slice(open, depth > 0 ? html.length : i - 5);
  // 只发图 / 动图的评论没有文字：正文里第一张图（<figure><img>）单独给出
  var img = /<img[^>]*\bsrc="([^"]+)"/.exec(raw);
  var inner = raw
    .replace(/<br\s*\/?>/gi, "\n")
    .replace(/<\/(p|li|h\d|blockquote|pre)>/gi, "\n")
    .replace(/<[^>]+>/g, "");
  var text = decode(inner).split("\n").map(function (l) { return l.replace(/\s+/g, " ").trim(); })
    .filter(function (l, k, a) { return l || (k > 0 && a[k - 1]); }).join("\n").trim();
  // 正文里所有图（图文帖 multi_media 一篇可以有多张）
  var all = [], re = /<img[^>]*\bsrc="([^"]+)"/g, mm;
  while ((mm = re.exec(raw))) all.push(decode(mm[1]));
  return { text: text, image: img ? decode(img[1]) : "", images: all };
}

// 从 from 往后找下一个 <name 开始标签（后面紧跟空白，排除 <shreddit-post-text-body 这类同前缀元素）：[起点, 终点, 标签文本]
function tags(html, name, from) {
  var i = from || 0;
  for (;;) {
    i = html.indexOf(name, i);
    if (i < 0) return [];
    var ch = html.charAt(i + name.length);
    if (ch === " " || ch === "\n" || ch === "\t" || ch === "\r") {
      var end = html.indexOf(">", i);
      if (end < 0) return [];
      return [i, end + 1, html.slice(i, end + 1)];
    }
    i += name.length;
  }
}

var IMG = /\.(jpe?g|png|gif|webp)(\?|$)/i;

// 帖子封面：帖子元素内的第一张 Reddit 预览图（图片帖 / 外链缩略图 / 视频预览），其次视频的 poster，最后图片直链
var PREVIEW = /<img[^>]*\bsrc="(https:\/\/(?:preview|i|external-preview)\.redd\.it\/[^"]+)"|\bposter="([^"]+)"/;

function cover(html, from, href) {
  var end = html.indexOf("</shreddit-post>", from);
  var m = PREVIEW.exec(html.slice(from, end > 0 ? end : from + 20000));
  if (m) return decode(m[1] || m[2]);
  return IMG.test(href) ? href : "";
}

// 相册帖：<gallery-carousel> 里每页一个 <li slot="page-N">，原图是其中 src="https://i.redd.it/…" 的那张（按出现顺序去重）
function gallery(html, from) {
  var end = html.indexOf("</shreddit-post>", from);
  var at = html.indexOf("<gallery-carousel", from);
  if (at < 0 || (end >= 0 && at > end)) return [];
  var stop = html.indexOf("</gallery-carousel>", at);
  var seg = html.slice(at, stop > 0 ? stop : end), out = [], re = /\bsrc="(https:\/\/i\.redd\.it\/[^"]+)"/g, m;
  while ((m = re.exec(seg))) if (out.indexOf(m[1]) < 0) out.push(decode(m[1]));
  return out;
}

function post(a, html, from) {
  var id = strip("t3_", a.id), b;
  var href = a["content-href"] || "";
  return {
    id: id,
    url: a.permalink ? "https://www.reddit.com" + a.permalink : "",
    title: a["post-title"] || "",
    content: (b = body(html, a.id + "-post-rtjson-content", from)).text,
    images: a["post-type"] === "gallery" ? gallery(html, from) : b.images,
    author: a.author || "",
    author_id: a["author-id"] || "",
    subreddit: a["subreddit-prefixed-name"] || "",
    score: int(a.score),
    comment_count: int(a["comment-count"]),
    upvote_ratio: a["upvote-ratio"] ? Math.round(parseFloat(a["upvote-ratio"]) * 100) / 100 : null,
    award_count: int(a["award-count"]),
    create_time: unix(a["created-timestamp"]),
    post_type: a["post-type"] || "",
    domain: a.domain || "",
    link: href && href.indexOf("https://www.reddit.com") !== 0 ? href : "",
    cover: cover(html, from, href),
    lang: a["post-language"] || ""
  };
}

// 动图评论（content-type="giphy"）没有正文块：<shreddit-player src="…gif?format=mp4…"> 在评论自己的操作栏之前
function gif(html, from) {
  var stop = html.indexOf("<shreddit-comment-action-row", from);
  var at = html.indexOf("<shreddit-player", from);
  if (at < 0 || (stop >= 0 && at > stop)) return "";
  var m = /\bsrc="([^"]+)"/.exec(html.slice(at, html.indexOf(">", at)));
  return m ? decode(m[1]) : "";
}

function comment(a, html, from) {
  var b = body(html, a.thingId + "-comment-rtjson-content", from);
  var postId = strip("t3_", a.postId);
  if (!postId) {
    var m = /\/comments\/(\w+)\//.exec(a.permalink || "");
    postId = m ? m[1] : "";
  }
  return {
    id: strip("t1_", a.thingId),
    post_id: postId,
    reply_to: a.parentId ? strip("t1_", a.parentId) : "0",
    depth: int(a.depth),
    author: a.author || "",
    avatar: a.avatar || "",
    content: b.text,
    image: b.image,
    gif: a["content-type"] === "giphy" ? gif(html, from) : "",
    score: int(a.score),
    award_count: int(a["award-count"]),
    create_time: unix(a.created),
    is_op: a["is-op"] !== undefined,
    url: a.permalink ? "https://www.reddit.com" + a.permalink : ""
  };
}

// ── 可下载资源（emit-resource）：图片帖原图、评论里的图、动图评论 ──
// 预览图 preview.redd.it/<标题>-v0-<媒体id>.<后缀>?… 对应原图 i.redd.it/<媒体id>.<后缀>；对不上就用预览地址本身
function original(u) {
  var m = /^https:\/\/preview\.redd\.it\/(?:[^\/?]*-v0-)?([a-z0-9]+)\.(jpe?g|png|gif|webp)\?/i.exec(u || "");
  return m ? "https://i.redd.it/" + m[1] + "." + m[2] : u;
}

function ext(u, fallback) {
  var m = /\.(jpe?g|png|gif|webp|mp4)(?:\?|$)/i.exec(u || "");
  return m ? "." + m[1].toLowerCase().replace("jpeg", "jpg") : fallback;
}

function resource(key, kind, title, url, cover, meta) {
  return {
    groupKey: key, kind: kind, title: title, coverUrl: cover || "", metadata: meta,
    tracks: [{ id: "primary", role: kind === "media.video" ? "video" : "image", url: url, extension: ext(url, kind === "media.video" ? ".mp4" : ".jpg") }]
  };
}

function resources(posts, comments) {
  var out = [];
  for (var i = 0; i < posts.length; i++) {
    var p = posts[i], pm = { "reddit.postMedia": p.id, author: p.author, subreddit: p.subreddit, url: p.url };
    if (p.post_type === "image" && p.link && IMG.test(p.link)) {
      out.push(resource("reddit:" + p.id + ":image", "media.image", p.title, p.link, p.cover || p.link, pm));
    }
    // 图文帖：正文里的每张图（列表页没有正文，打开帖子才有）
    if (p.post_type !== "image") {
      for (var k = 0; k < (p.images || []).length; k++) {
        out.push(resource("reddit:" + p.id + ":image:" + (k + 1), "media.image", p.title + (p.images.length > 1 ? " (" + (k + 1) + ")" : ""),
          original(p.images[k]), p.images[k], pm));
      }
    }
    // 视频帖：先登记标题和封面；下载地址要等视频播放时读到播放清单才有（见 playlist()），两边按视频 id 合成一条
    var v = /^https:\/\/v\.redd\.it\/(\w+)/.exec(p.link || "");
    if (v) {
      pm["reddit.videoId"] = v[1];
      out.push({ groupKey: "reddit:video:" + v[1], kind: "media.video", title: p.title, coverUrl: p.cover || "", metadata: pm });
    }
  }
  for (var j = 0; j < comments.length; j++) {
    var c = comments[j], title = c.content ? c.content.slice(0, 80) : c.author + " 的评论";
    var meta = { "reddit.commentId": c.id, "reddit.postId": c.post_id, author: c.author, url: c.url };
    if (c.image) out.push(resource("reddit:" + c.post_id + ":comment:" + c.id + ":image", "media.image", title, original(c.image), c.image, meta));
    if (c.gif) out.push(resource("reddit:" + c.post_id + ":comment:" + c.id + ":gif", "media.video", title, c.gif, "", meta));
  }
  return out;
}

// v.redd.it/<视频id>/HLSPlaylist.m3u8：挑带宽最高的画面，以及它所用音频组的音轨；每条 .m3u8 对应同名 .mp4（画面、声音分开，下载时合并）
function playlist(url, text) {
  var id = /^https:\/\/v\.redd\.it\/(\w+)\//.exec(url || "");
  if (!id) return [];
  var base = "https://v.redd.it/" + id[1] + "/", lines = text.split(/\r?\n/), best = null, audio = {};
  for (var i = 0; i < lines.length; i++) {
    var l = lines[i], m;
    if ((m = /^#EXT-X-MEDIA:.*TYPE=AUDIO/.exec(l))) {
      var g = /GROUP-ID="([^"]+)"/.exec(l), u = /URI="([^"]+)"/.exec(l);
      if (g && u) audio[g[1]] = u[1];
    } else if ((m = /^#EXT-X-STREAM-INF:(.*)$/.exec(l)) && lines[i + 1] && lines[i + 1].charAt(0) !== "#") {
      var bw = +((/BANDWIDTH=(\d+)/.exec(m[1]) || [])[1] || 0);
      if (!best || bw > best.bw) best = { bw: bw, uri: lines[i + 1].trim(), group: (/AUDIO="([^"]+)"/.exec(m[1]) || [])[1], res: (/RESOLUTION=(\d+x\d+)/.exec(m[1]) || [])[1] };
    }
  }
  if (!best) return [];
  var mp4 = function (u) { return base + u.replace(/\.m3u8$/, ".mp4"); };
  var wh = (best.res || "").split("x");
  var tracks = [{ id: "video", role: "video", url: mp4(best.uri), extension: ".mp4", width: +wh[0] || 0, height: +wh[1] || 0 }];
  if (best.group && audio[best.group]) tracks.push({ id: "audio", role: "audio", url: mp4(audio[best.group]), extension: ".mp4" });
  return [{ groupKey: "reddit:video:" + id[1], kind: "media.video", metadata: { "reddit.videoId": id[1], resolution: best.res || "" }, tracks: tracks }];
}

function onObservation(observation, api) {
  var res = observation.response;
  if (!res || res.statusCode !== 200 || !res.body) return { decision: "continue" };
  var req = observation.request || {};
  if (req.host === "v.redd.it") return { decision: "continue", resources: playlist(req.url, res.body) };
  var html = res.body, posts = [], comments = [], seen = {};
  if (html.indexOf("<shreddit-") < 0) return { decision: "continue" };
  var t;
  for (t = tags(html, "<shreddit-post"); t.length; t = tags(html, "<shreddit-post", t[1])) {
    var a = attrs(t[2]);
    if (!a.id || a.id.indexOf("t3_") !== 0 || seen[a.id]) continue;
    seen[a.id] = true;
    posts.push(post(a, html, t[0]));
  }
  for (t = tags(html, "<shreddit-comment"); t.length; t = tags(html, "<shreddit-comment", t[1])) {
    var c = attrs(t[2]);
    if (!c.thingId || seen[c.thingId]) continue;
    seen[c.thingId] = true;
    var f = comment(c, html, t[0]);
    if (f.id && f.post_id) comments.push(f);
  }
  var records = [];
  if (posts.length) records.push({ path: "/nuttle/reddit/posts", data: { posts: posts } });
  if (comments.length) records.push({ path: "/nuttle/reddit/comments", data: { comments: comments } });
  return { decision: "continue", records: records, resources: resources(posts, comments) };
}
