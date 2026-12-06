// 小红书笔记（Nuttle 插件）：笔记的图片、视频变成可下载资源。两个来源，最后走同一套处理：
//   1) 首页 / 搜索里点开笔记时，edith.xiaohongshu.com/api/sns/web/v1/feed 返回的 data.items[].note_card（字段是下划线风格）
//   2) 用链接直接打开笔记时不走 feed，数据写在页面 HTML 的 window.__INITIAL_STATE__ 里：note.noteDetailMap[笔记id].note（驼峰风格，
//      还夹着 JS 的 undefined、new Map，不是合法 JSON）。先转成 JSON、驼峰键转成下划线，就和 feed 是同一个形状。
// 资源按笔记 id 分组：xhs:<id> 合集、xhs:<id>:image:N 图片、xhs:<id>:live:N 实况图的动态部分、xhs:<id>:video 视频。
// 只读，不改页面、不改响应。

var HEADERS = { Referer: "https://www.xiaohongshu.com/" };

function obj(v) { return v && typeof v === "object" && !(v instanceof Array) ? v : {}; }
function arr(v) { return v instanceof Array ? v : []; }
function num(v) { var n = +v; return isFinite(n) ? n : 0; }

// 全局状态 → JSON：undefined 换成 null，new Map([...]) / new Set([...]) 只留数组（与扩展 content.js / proxy.rs 的 js_to_json 同义）
function jsToJson(s) {
  var ident = /[A-Za-z0-9_$]/, out = "", last = 0, inStr = false, hit = false;
  for (var i = 0; i < s.length; i++) {
    var c = s[i];
    if (inStr) {
      if (c === "\\") i++;
      else if (c === '"') inStr = false;
      continue;
    }
    if (c === '"') { inStr = true; continue; }
    if (ident.test(s[i - 1] || "")) continue;
    var skip = 0, rep = "";
    if (c === ")") skip = 1;
    else if (s.startsWith("new Map(", i) || s.startsWith("new Set(", i)) skip = 8;
    else if (s.startsWith("undefined", i) && !ident.test(s[i + 9] || "")) { skip = 9; rep = "null"; }
    if (!skip) continue;
    out += s.slice(last, i) + rep;
    i += skip - 1;
    last = i + 1;
    hit = true;
  }
  return hit ? out + s.slice(last) : null;
}

// 驼峰键 → 下划线键（noteId → note_id、masterUrl → master_url），递归
function snake(v) {
  if (v instanceof Array) return v.map(snake);
  if (!v || typeof v !== "object") return v;
  var out = {};
  for (var k in v) out[k.replace(/[A-Z]/g, function (c) { return "_" + c.toLowerCase(); })] = snake(v[k]);
  return out;
}

function jsonOf(s) { return jsToJson(s) || s; }

// 页面 HTML 里的 window.__INITIAL_STATE__ → 笔记列表
function notesFromHtml(html) {
  var at = html.indexOf("window.__INITIAL_STATE__");
  if (at < 0) return [];
  var start = html.indexOf("{", at), end = html.indexOf("</script>", at);
  if (start < 0 || end < 0) return [];
  var state;
  try { state = JSON.parse(jsonOf(html.slice(start, html.lastIndexOf("}", end) + 1))); } catch (e) { return []; }
  var map = obj(obj(state.note).noteDetailMap), out = [];
  for (var id in map) {
    var n = obj(map[id]).note;
    if (n && (n.noteId || n.id)) out.push(snake(n));
  }
  return out;
}

function notesFromFeed(text) {
  var d;
  try { d = JSON.parse(text); } catch (e) { return []; }
  return arr(obj(d.data).items).map(function (it) {
    var n = obj(it.note_card);
    if (!n.note_id) n.note_id = it.id;
    return n;
  }).filter(function (n) { return n.note_id; });
}

function https(u) { return String(u || "").replace(/^http:\/\//, "https://"); }

function imageUrl(img) {
  img = obj(img);
  var dft = arr(img.info_list).filter(function (i) { return obj(i).image_scene === "WB_DFT"; })[0];
  return https(img.url_default || (dft && dft.url) || img.url || "");
}

function title(n) {
  return String(n.title || "").trim() || String(n.desc || "").split(/\r?\n/)[0].trim().slice(0, 120) || "小红书 " + n.note_id;
}

function meta(n, extra) {
  var m = { "xiaohongshu.noteId": n.note_id };
  var author = obj(n.user).nickname || obj(n.user).nick_name;
  if (author) m.author = author;
  if (num(n.time)) m.publishedAt = num(n.time);
  for (var k in extra || {}) m[k] = extra[k];
  return m;
}

// 一组码流里的所有条目（stream 是 {EF4:[...], EF5:[...]} 或 {h264:[...], h265:[...]}，键名不重要）
function streams(group) {
  var out = [];
  for (var k in obj(group)) out = out.concat(arr(group[k]).filter(function (s) { return obj(s).master_url; }));
  return out;
}
function hasAudio(s) { return num(s.audio_channels) > 0; }
function area(s) { return num(s.width) * num(s.height); }

function track(s, id, role) {
  var audio = role === "audio";
  return {
    id: id, role: role, url: https(s.master_url), extension: audio ? ".m4a" : ".mp4", mime: audio ? "audio/mp4" : "video/mp4",
    size: num(s.size), width: num(s.width), height: num(s.height), headers: HEADERS
  };
}

// 视频：分辨率最高的一路；同分辨率时优先无声的 fmp4 + 单独音轨（已核实 1080P fmp4 无水印），没有音轨可配就只选自带声音的。
// 另附一路自带声音的 H.264 mp4 作预览轨（下载的高清多为 H.265，不少机器的内置浏览器放不了）
function video(n) {
  var v = obj(n.video), v2 = {};
  try { v2 = obj(typeof v.media_v2 === "string" ? JSON.parse(v.media_v2) : v.media_v2); } catch (e) {}
  var all = streams(obj(v2).stream).concat(streams(obj(v.media).stream));
  var audios = streams(obj(v2).audio_stream).sort(function (a, b) { return num(b.avg_bitrate) - num(a.avg_bitrate); });
  var pick = all.filter(function (s) { return hasAudio(s) || audios.length; }).sort(function (a, b) {
    return area(b) - area(a) || (hasAudio(a) ? 1 : 0) - (hasAudio(b) ? 1 : 0);
  })[0];
  if (!pick) return null;
  var tracks = [track(pick, "video", "video")];
  if (!hasAudio(pick)) tracks.push(track(audios[0], "audio", "audio"));
  var r = { tracks: tracks, width: num(pick.width), height: num(pick.height) };
  var pv = all.filter(function (s) { return hasAudio(s) && /\.mp4(\?|$)/.test(s.master_url) && !/EF5|265|hevc/i.test(s.video_codec || ""); })
    .sort(function (a, b) { return area(b) - area(a); })[0];
  if (pv && pv !== pick) {
    tracks.push(track(pv, "preview", "preview"));
    r.preview = { renderer: "video", mime: "video/mp4", trackId: "preview" };
  }
  return r;
}

function resources(n) {
  var group = "xhs:" + n.note_id, t = title(n), images = arr(n.image_list), out = [];
  var cover = imageUrl(images[0]);
  if (n.type === "video") {
    var v = video(n);
    if (v) {
      out.push({
        groupKey: group + ":video", parentGroupKey: group, kind: "media.video", title: t, coverUrl: cover,
        metadata: meta(n, { "xiaohongshu.height": v.height }), tracks: v.tracks, preview: v.preview,
        width: v.width, height: v.height
      });
    }
  } else {
    for (var i = 0; i < images.length; i++) {
      var img = obj(images[i]), url = imageUrl(img), sub = t + " " + ("00" + (i + 1)).slice(-3);
      if (!url) continue;
      out.push({
        groupKey: group + ":image:" + (i + 1), parentGroupKey: group, kind: "media.image", title: sub, coverUrl: url,
        metadata: meta(n, { "xiaohongshu.imageIndex": i + 1 }),
        tracks: [{ id: "image", role: "image", url: url, extension: ".jpg", width: num(img.width), height: num(img.height), headers: HEADERS }]
      });
      // 实况图：动态部分是一段 mp4，单独一条
      var live = img.live_photo ? streams(img.stream).sort(function (a, b) { return area(b) - area(a); })[0] : null;
      if (live) {
        out.push({
          groupKey: group + ":live:" + (i + 1), parentGroupKey: group, kind: "media.video", title: sub + " Live", coverUrl: url,
          metadata: meta(n, { "xiaohongshu.imageIndex": i + 1, "xiaohongshu.livePhoto": true }), tracks: [track(live, "video", "video")]
        });
      }
    }
  }
  if (out.length) out.unshift({ groupKey: group, kind: "media.collection", title: t, coverUrl: cover, metadata: meta(n) });
  return out;
}

function onObservation(observation, api) {
  var res = observation.response;
  if (!res || res.statusCode !== 200 || !res.body) return { decision: "continue" };
  var req = observation.request || {};
  var notes = req.host === "edith.xiaohongshu.com" ? notesFromFeed(res.body) : notesFromHtml(res.body);
  var out = [];
  for (var i = 0; i < notes.length; i++) out = out.concat(resources(notes[i]));
  return { decision: "continue", resources: out };
}
