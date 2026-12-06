// Amazon 商品页（Nuttle 插件）：商品页的标题、价格、评分、评论数都只渲染在 HTML 里，页面内嵌的 a-state 块全是页面配置
// （愿望清单、加购弹窗、CSRF 令牌），没有这些字段（Nuttle 实测）。
// 本插件在商品页 HTML 返回时按元素 id 读出这些字段，交回宿主（emit-record）：
//   /nuttle/amazon/product  { product: {...} }
// 宿主把它当作 www.amazon.com 下的原始记录入库，由平台包 amazon 的映射卡 amazon/product 解析。只读，不改页面、不改响应。
// 读不到标题（验证码页、地区跳转页）就什么都不交。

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

function clean(s) {
  var t = decode(s).replace(/\s+/g, " ").trim();
  return t || null;
}

// 第一个匹配的第 1 组
function pick(html, re, from) {
  var m = re.exec(from ? html.slice(from) : html);
  return m ? m[1] : null;
}

function num(s) {
  if (s == null) return null;
  var n = parseFloat(String(s).replace(/[^0-9.]/g, ""));
  return isNaN(n) ? null : n;
}

function product(html, path) {
  var title = clean(pick(html, /id="productTitle"[^>]*>([^<]*)</));
  if (!title) return null;
  var asin = pick(path, /\/(?:dp|gp\/product)\/([A-Z0-9]{10})/) || pick(html, /data-csa-c-asin="([A-Z0-9]{10})"/);
  // 价格：核心价格区里的「符号 + 整数 + 小数」（a-offscreen 有时是空的），取不到再用非空的 a-offscreen；
  // 没有报价的商品（缺货、仅二手）为 null
  var core = html.search(/id="(?:corePriceDisplay_desktop_feature_div|corePrice_desktop|corePrice_feature_div)"/);
  var priceText = null;
  if (core >= 0) {
    var seg = html.slice(core, core + 20000);
    var whole = pick(seg, /class="a-price-whole">([\d,]+)/);
    priceText = whole
      ? (pick(seg, /class="a-price-symbol">([^<]*)</) || "") + whole + "." + (pick(seg, /class="a-price-fraction">(\d+)/) || "00")
      : clean(pick(seg, /class="a-offscreen">\s*([^<\s][^<]*)</));
  }
  var reviews = pick(html, /id="acrCustomerReviewText"[^>]*aria-label="([^"]*)"/) || pick(html, /id="acrCustomerReviewText"[^>]*>([^<]*)</);
  var ratingAt = html.search(/id="acrPopover"|id="averageCustomerReviews"/);
  var rating = ratingAt < 0 ? null : pick(html.slice(ratingAt, ratingAt + 5000), /class="a-icon-alt">([\d.]+) out of 5/);
  var brand = clean(pick(html, /<a[^>]*id="bylineInfo"[^>]*>([^<]*)</));
  if (brand) brand = brand.replace(/^Visit the (.*) Store$/, "$1").replace(/^Brand:\s*/, "");
  // 可售状态：#availability 里第一段非空文字（In Stock / Only 1 left… / Currently unavailable.）
  var av = html.indexOf('id="availability"');
  var availability = av < 0 ? null : clean(pick(html.slice(av, av + 3000), /<span[^>]*>\s*([^<\s][^<]*)</));
  return {
    asin: asin,
    title: title,
    price: num(priceText),
    price_text: priceText,
    rating: num(rating),
    review_count: reviews ? num(reviews) : null,
    brand: brand,
    image: pick(html, /data-old-hires="(https:[^"]+)"/),
    availability: availability ? availability.slice(0, 120) : null,
  };
}

function onObservation(observation, api) {
  var res = observation.response;
  if (!res || res.statusCode !== 200 || res.truncated || !res.body) return { decision: "continue" };
  var p = product(res.body, observation.request.path || "");
  if (!p || !p.asin) return { decision: "continue" };
  return { decision: "continue", records: [{ path: "/nuttle/amazon/product", data: { product: p } }] };
}
