// TikTok 视频（Nuttle 配套插件）：作品与评论的数据由平台包 tiktok 的映射卡直接读网页接口；
// 本插件只做一件事——把刷到 / 打开的视频交回为可下载资源，下载走视频下载组件（ytdlp::url_for 按 tiktok.videoId 拼作品页地址）。
//   /api/*item_list/   推荐、作者主页、转发、探索等列表，itemList[]
//   /api/search/item/full/  搜索的「视频」标签（要登录），item_list[]，作品结构同上
//   /@<作者>/video/<id> 直接打开的作品页，作品在 <script id="__UNIVERSAL_DATA_FOR_REHYDRATION__"> 的 webapp.video-detail 里
// 字段依据 用 Chrome 实际浏览采到的返回。只读，不改页面、不改响应。图文作品（imagePost）没有视频，不交回。

function str(v) { return v === undefined || v === null ? "" : String(v); }

function resource(it) {
  if (!it || !it.id || it.imagePost) return null;
  var v = it.video || {}, a = it.author || {};
  if (!v.duration) return null;
  var handle = str(a.uniqueId), url = "https://www.tiktok.com/@" + handle + "/video/" + it.id;
  return {
    groupKey: "tiktok:" + it.id + ":video", kind: "media.video",
    title: str(it.desc).slice(0, 120) || handle + " 的视频", coverUrl: str(v.cover || v.originCover),
    metadata: { "tiktok.videoId": str(it.id), "tiktok.author": handle, author: str(a.nickname), url: url, duration: v.duration, width: v.width, height: v.height },
    tracks: [{ id: "primary", role: "video", url: str(v.playAddr) || url, extension: ".mp4", width: v.width, height: v.height }]
  };
}

// 作品页内嵌 JSON：只截出这一段再解析（整页常有几百 KB）
function pageItem(html) {
  var at = html.indexOf('id="__UNIVERSAL_DATA_FOR_REHYDRATION__"');
  if (at < 0) return null;
  var from = html.indexOf(">", at) + 1, to = html.indexOf("</script>", from);
  if (from <= 0 || to < 0) return null;
  try {
    var scope = JSON.parse(html.slice(from, to)).__DEFAULT_SCOPE__ || {};
    var d = scope["webapp.video-detail"];
    return d && d.itemInfo && d.itemInfo.itemStruct;
  } catch (e) {
    return null;
  }
}

function onObservation(observation, api) {
  var res = observation.response;
  if (!res || res.statusCode !== 200 || res.truncated || !res.body) return { decision: "continue" };
  var items = [];
  if (/^\s*</.test(res.body)) {
    var it = pageItem(res.body);
    if (it) items.push(it);
  } else {
    try { var j = JSON.parse(res.body); items = j.itemList || j.item_list || []; } catch (e) { return { decision: "continue" }; }
  }
  var out = [], seen = {};
  for (var i = 0; i < items.length; i++) {
    var r = resource(items[i]);
    if (r && !seen[r.groupKey]) { seen[r.groupKey] = true; out.push(r); }
  }
  return { decision: "continue", resources: out };
}
