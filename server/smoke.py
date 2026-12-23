"""冒烟测试：服务起着的时候跑，验证 ingest -> SQLite -> MCP tools -> 控制台 API 整条链路。
    .venv/Scripts/python.exe server/smoke.py
"""
import asyncio
import json
import os
import sqlite3
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import time

import httpx
from fastmcp import Client

BASE = "http://127.0.0.1:8787"
PATH = "/__smoke__/product/list"

SAMPLE = [{
    "source": "smoke",
    "url": f"https://smoke.test{PATH}?page=1&token=x",
    "body": json.dumps({"data": {"list": [{"product_id": "smoke-1", "title": "冒烟测试商品"}]}},
                       ensure_ascii=False),
    "ts": int(time.time()),
}]


class _StubHandler(BaseHTTPRequestHandler):
    """媒体下载的本地桩：/ok.jpg 返回一个最小合法 PNG，其它一律 404。

    为什么要桩而不是打外网：图床会变、会限流，测试会变得不稳。
    为什么用 404 而不是不可达的假域名来测「失败」：假域名会触发 DNS 超时，
    让 smoke 慢好几秒且在不同网络环境下表现不一致。
    """

    PNG = bytes.fromhex(
        "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c4"
        "890000000a49444154789c63000100000500010d0a2db40000000049454e44ae426082")

    def do_GET(self):
        if self.path == "/ok.jpg":
            self.send_response(200)
            self.send_header("Content-Type", "image/png")
            self.send_header("Content-Length", str(len(self.PNG)))
            self.end_headers()
            self.wfile.write(self.PNG)
        else:
            self.send_error(404, "nope")

    def log_message(self, *a):
        pass          # 不往 smoke 的输出里刷访问日志


def start_stub():
    """起桩，返回 (base_url, httpd)。端口交给系统分配，避免和别的东西撞。"""
    httpd = ThreadingHTTPServer(("127.0.0.1", 0), _StubHandler)
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{httpd.server_address[1]}", httpd


def purge_leftovers():
    """清掉上一次中途崩溃留下的 __smoke* 残留。

    smoke 的断言大量依赖「库里只有本次造的那几条」，一旦中途崩溃没跑到末尾的清理，
    下一次就会在第一个 `== []` 断言上失败，看起来像代码坏了。开头自清一次，省掉这类误判。
    只动 __smoke 前缀的行，不碰任何真实数据。库在 NUTTLE_DIR（和被测应用同一个目录），默认仓库 data/。
    """
    db = Path(os.environ.get("NUTTLE_DIR") or Path(__file__).parent.parent / "data") / "nuttle.db"
    if not db.exists():
        return
    con = sqlite3.connect(db)
    try:
        for sql in ("DELETE FROM products WHERE id LIKE '__smoke%' OR COALESCE(source,'') LIKE '%__smoke%'",
                    "DELETE FROM entities WHERE id LIKE '__smoke%' OR source LIKE '%__smoke%'",
                    "DELETE FROM entity_tags WHERE id LIKE '__smoke%' OR kind LIKE '%__smoke%'",
                    "DELETE FROM raw WHERE path LIKE '%__smoke%' OR path LIKE '%__smk%'",
                    "DELETE FROM mappings WHERE pattern LIKE '%__smoke%'"):
            con.execute(sql)
        con.commit()
    finally:
        con.close()


async def main():
    purge_leftovers()
    r = httpx.post(f"{BASE}/ingest", json=SAMPLE, timeout=10)
    assert r.status_code == 200 and r.json()["saved"] == 1, r.text

    async with Client(f"{BASE}/mcp") as c:
        tools = await c.list_tools()
        names = {t.name for t in tools}
        assert {"list_endpoints", "sample_raw", "search_products",
                "get_product", "stats", "reparse", "list_resources", "get_resource", "download_resource", "get_thread", "list_downloads"} <= names, names
        # 工具说明与参数说明是英文；只允许出现「收藏」这个标记名（数据）
        import re
        for t in tools:
            txt = re.sub("收藏", "", t.description + json.dumps(t.inputSchema, ensure_ascii=False))
            assert not re.search(r"[㐀-鿿]", txt), (t.name, txt[:200])

        # 配方英文版：指定 en 拿英文，指定 zh 拿中文；清单带英文标题
        en = json.loads((await c.call_tool("get_recipe", {"id": "xiaohongshu/comment-insight", "lang": "en"})).content[0].text)
        assert en["lang"] == "en" and "wait_for_capture" in en["markdown"], en.get("title")
        zh = json.loads((await c.call_tool("get_recipe", {"id": "xiaohongshu/comment-insight", "lang": "zh"})).content[0].text)
        assert zh["lang"] == "zh", zh.get("title")
        rl = json.loads((await c.call_tool("list_recipes", {})).content[0].text)["recipes"]
        assert any(r["id"] == "amazon/variation-compare" and r.get("title_en") for r in rl), rl

        # 配方即 MCP 提示：名字是 id 的 / 换成 -；取用返回全文，并记进调用记录
        prompts = {p.name for p in await c.list_prompts()}
        assert {"nuttle-xiaohongshu-comment-insight", "nuttle-amazon-variation-compare"} <= prompts, prompts
        pr = await c.get_prompt("nuttle-xiaohongshu-comment-insight", {"lang": "en"})
        assert "wait_for_capture" in pr.messages[0].content.text and pr.description, pr.description
        last = httpx.get(f"{BASE}/api/state", timeout=10).json()["mcp_calls"][0]
        assert last["tool"] == "prompt:nuttle-xiaohongshu-comment-insight" and last["ok"] == 1, last

        eps = json.loads((await c.call_tool("list_endpoints", {})).content[0].text)
        assert any(e["path"] == PATH for e in eps), eps

        s = json.loads((await c.call_tool(
            "sample_raw", {"path_contains": PATH})).content[0].text)
        assert "冒烟测试商品" in s["body"], s          # 中文没被编码搞坏

        st = json.loads((await c.call_tool("stats", {})).content[0].text)
        assert st["raw"] >= 1, st

        # 调用记录：刚才这次 stats 应当是最新一条，成功、带耗时和字节数；出错的调用也要记
        last = httpx.get(f"{BASE}/api/state", timeout=10).json()["mcp_calls"][0]
        assert last["tool"] == "stats" and last["ok"] == 1 and last["bytes"] > 0 and last["ms"] >= 0, last
        await c.call_tool("get_recipe", {"id": "__smoke_no_such_recipe"})
        last = httpx.get(f"{BASE}/api/state", timeout=10).json()["mcp_calls"][0]
        assert last["tool"] == "get_recipe" and last["ok"] == 0 and last["err"], last
        assert "__smoke_no_such_recipe" in last["args"], last

    # --- 全新结构的接口：不改代码，注册一条解析规则就能进商品清单 ---
    NEW = {"ret": 0, "result": {"goods": [{
        "goodsId": "__smoke_g1", "goodsName": "冒烟新接口商品",
        "shopInfo": {"shopName": "冒烟店", "score": 488},
        "priceInfo": {"salePrice": 12800},          # 分
        "promo": {"rate": 350000, "fee": 4480},     # 佣金率放大 10000 倍
        "statistic": {"sold30": 888}}]}}
    httpx.post(f"{BASE}/ingest", json=[{
        "source": "smoke", "url": "https://smoke.test/api/__smokeGoods__?t=1",
        "body": json.dumps(NEW, ensure_ascii=False), "ts": int(time.time())}], timeout=10)

    async with Client(f"{BASE}/mcp") as c:
        def val(r):
            if getattr(r, "data", None) is not None:
                return r.data
            return json.loads(r.content[0].text) if r.content else []

        assert val(await c.call_tool("search_products", {"keyword": "冒烟新接口"})) == []

        val(await c.call_tool("add_mapping", {
            "pattern": "__smokeGoods__", "item_path": "result.goods",
            "fields": {"id": "goodsId", "title": "goodsName", "shop": "shopInfo.shopName",
                       "shop_rating": "shopInfo.score/100",
                       "price": "priceInfo.salePrice/100",
                       "commission": "promo.fee/100",
                       "commission_rate": "promo.rate/10000",
                       "month_sales": "statistic.sold30"}}))

        got = val(await c.call_tool("search_products", {"keyword": "冒烟新接口"}))
        assert len(got) == 1, got
        p = got[0]
        assert (p["price"], p["commission"], p["commission_rate"], p["shop_rating"]) == \
               (128.0, 44.8, 35.0, 4.88), p          # 点号路径 + /N 换算都对
        assert p["month_sales"] == 888

        # 导出映射卡 + 脱敏样本：自己登记的映射要指定平台和实体，导出的卡能被同一引擎校验
        exp = val(await c.call_tool("export_mapping", {"pattern": "__smokeGoods__", "platform": "smoke", "entity": "goods"}))
        assert exp.get("expected") == 1 and Path(exp["card"]).exists() and Path(exp["fixture"]).exists(), exp
        card = json.loads(Path(exp["card"]).read_text(encoding="utf-8"))
        assert card["id"] == "smoke/smokegoods" and card["entity"] == "goods" and card["fields"]["price"] == "priceInfo.salePrice/100", card
        fx = json.loads(Path(exp["fixture"]).read_text(encoding="utf-8"))
        assert fx["expected"][0]["price"] == 128.0 and "token" not in fx["source_url"], fx
        for f in (exp["card"], exp["fixture"]):
            Path(f).unlink()
        assert "error" in val(await c.call_tool("export_mapping", {"pattern": "__smokeGoods__"})), "没平台归属必须报错"

        val(await c.call_tool("remove_mapping", {"pattern": "__smokeGoods__"}))

        # --- 非商品结构（订单）走通用表，字段完全自定义 ---
        new0 = httpx.get(f"{BASE}/api/new", timeout=10).json()   # 「刚记下」通知：先拿游标
        assert new0["latest"] is None and isinstance(new0["cursor"], int), new0
        ORD = {"data": {"orderList": [
            {"orderId": "__smoke_o1", "buyerNick": "某某", "status": "待发货",
             "payAmount": 5980}]}}
        httpx.post(f"{BASE}/ingest", json=[{
            "source": "smoke", "url": "https://smoke.test/api/__smokeOrders__?t=1",
            "body": json.dumps(ORD, ensure_ascii=False), "ts": int(time.time())}], timeout=10)

        val(await c.call_tool("add_mapping", {
            "pattern": "__smokeOrders__", "item_path": "data.orderList", "kind": "record",
            "fields": {"id": "orderId", "买家": "buyerNick", "状态": "status",
                       "金额": "payAmount/100"}}))

        recs = val(await c.call_tool("query_entities", {"source": "__smokeOrders__"}))
        assert len(recs) == 1, recs
        f = recs[0]["fields"]
        assert f["金额"] == 59.8 and f["状态"] == "待发货" and f["买家"] == "某某", f

        # 实体层：同一条记录能按平台 / 类型查到，旧映射归 local，类型就是规则名
        ents = val(await c.call_tool("query_entities", {"platform": "local", "kind": "__smokeOrders__"}))
        assert len(ents) == 1 and ents[0]["fields"]["金额"] == 59.8 and ents[0]["id"] == "__smoke_o1", ents
        assert val(await c.call_tool("query_entities", {"platform": "xiaohongshu", "kind": "__smokeOrders__"})) == []
        new1 = httpx.get(f"{BASE}/api/new?after={new0['cursor']}", timeout=10).json()
        assert (new1["latest"]["platform"], new1["latest"]["id"]) == ("local", "__smoke_o1"), new1
        assert httpx.get(f"{BASE}/api/new?after={new1['cursor']}", timeout=10).json()["latest"] is None, "游标之后没有新的"
        rec = httpx.get(f"{BASE}/api/new/recent?seen={new0['cursor']}", timeout=10).json()   # 右上角「最近记下」面板
        assert rec["items"][0]["id"] == "__smoke_o1" and rec["items"][0]["new"] is True, rec["items"][:1]
        assert httpx.get(f"{BASE}/api/new/recent?seen={rec['cursor']}", timeout=10).json()["items"][0]["new"] is False, "看过之后不再算新"
        print("new: 刚记下的最新一条，游标之后才算；最近记下列表按游标标新")

        # --- 服务端分页（对齐基线 05 的 page/size/total）---
        # 用独立来源 __smokePage__，测完整段删掉，不碰 __smokeOrders__ 的后续断言
        val(await c.call_tool("add_mapping", {
            "pattern": "__smokePage__", "item_path": "data.list", "kind": "record",
            "fields": {"id": "pid", "名称": "name"}}))
        for n in (1, 2, 3):
            httpx.post(f"{BASE}/ingest", json=[{
                "source": "smoke", "url": f"https://smoke.test/api/__smokePage__?t={n}",
                "body": json.dumps({"data": {"list": [{"pid": f"__smoke_p{n}", "name": f"第{n}条"}]}},
                                   ensure_ascii=False),
                "ts": int(time.time())}], timeout=10)

        def pg(**kw):
            kw.setdefault("source", "__smokePage__")
            return httpx.get(f"{BASE}/api/products", params=kw, timeout=10).json()

        # total 是过滤后的总数，list 是当前页
        p1 = pg(page=1, size=2)
        assert p1["total"] == 3 and len(p1["list"]) == 2, p1
        assert p1["page"] == 1 and p1["size"] == 2, p1
        p2 = pg(page=2, size=2)
        assert p2["total"] == 3 and len(p2["list"]) == 1, p2
        # 两页不重叠、合起来正好是全部 —— OFFSET 真生效了，不是每页都返回头几条
        ids1 = {r["__id"] for r in p1["list"]}
        ids2 = {r["__id"] for r in p2["list"]}
        assert not (ids1 & ids2), (ids1, ids2)
        assert ids1 | ids2 == {"__smoke_p1", "__smoke_p2", "__smoke_p3"}, (ids1, ids2)

        # 越界取边界值，不报错（page<1 → 1；size<1 → 25；size>200 → 200）
        assert pg(page=0, size=2)["page"] == 1
        assert pg(page=1, size=0)["size"] == 25
        assert pg(page=1, size=9999)["size"] == 200

        # 页内搜索下沉到服务端：total 必须跟着关键词变小，否则分页器页数是错的
        kwq = pg(page=1, size=25, keyword="__smoke_p2")
        assert kwq["total"] == 1 and len(kwq["list"]) == 1, kwq
        assert kwq["list"][0]["__id"] == "__smoke_p2", kwq
        assert pg(page=1, size=25, keyword="铁定搜不到的词")["total"] == 0

        # 整段清理
        val(await c.call_tool("remove_mapping", {"pattern": "__smokePage__"}))
        httpx.request("DELETE", f"{BASE}/api/parsed?source=__smokePage__", timeout=10)
        httpx.request("DELETE", f"{BASE}/api/raw?path=/api/__smokePage__", timeout=10)
        assert pg(page=1, size=25)["total"] == 0, "分页测试的数据没清干净"

        # --- 媒体：识别链接、下载落盘、失败计数、幂等（用本地桩，不打外网）---
        base, httpd = start_stub()
        try:
            MP = "/api/__smokeMedia__"
            ok_url, bad_url = f"{base}/ok.jpg", f"{base}/missing.jpg"
            httpx.post(f"{BASE}/ingest", json=[{
                "source": "smoke", "url": f"https://smoke.test{MP}?t=1",
                "body": json.dumps({"data": {"pics": [ok_url, bad_url]}}), "ts": int(time.time())}], timeout=10)

            # list_media：按后缀认出两条，都是 image
            ms = val(await c.call_tool("list_media", {"path_contains": MP}))
            assert ms["total"] == 2, ms
            got = {m["url"]: m for m in ms["items"]}
            assert set(got) == {ok_url, bad_url}, got
            assert all("referer" not in m for m in ms["items"]), "referer 是内部字段，不该给 Agent"
            assert all(m["kind"] == "image" for m in got.values()), got
            assert all(m["n"] >= 1 for m in got.values()), got   # n = 这个链接出现过几次

            # download_media：一个可达一个 404 → downloaded=1，failed 恰好是那个 404 的
            dl = val(await c.call_tool("download_media", {"path_contains": MP}))
            assert dl["downloaded"] == 1, dl
            assert dl["failed"] == [bad_url], dl
            d = Path(dl["dir"])
            assert d.is_dir(), dl
            saved = [Path(p) for p in dl["files"].values()]
            assert len(saved) == 1 and saved[0].exists() and saved[0].stat().st_size > 0, dl
            first_mtime, first_size = saved[0].stat().st_mtime, saved[0].stat().st_size

            # 幂等：已存在且非空的文件跳过，不重复下载（文件不被改写）
            dl2 = val(await c.call_tool("download_media", {"path_contains": MP}))
            assert dl2["downloaded"] == 1 and dl2["failed"] == [bad_url], dl2
            assert saved[0].stat().st_mtime == first_mtime and saved[0].stat().st_size == first_size, \
                "已存在的媒体文件被重新下载了，幂等失效"

            # download_covers：两个商品，cover 一个可达一个 404
            for n, u in ((1, ok_url), (2, bad_url)):
                httpx.post(f"{BASE}/ingest", json=[{
                    "source": "smoke", "url": f"https://smoke.test/api/__smokeCover__?t={n}",
                    "body": json.dumps({"result": {"goods": [
                        {"goodsId": f"__smoke_c{n}", "goodsName": f"封面商品{n}", "img": u,
                         "priceInfo": {"salePrice": 100}}]}}), "ts": int(time.time())}], timeout=10)
            val(await c.call_tool("add_mapping", {
                "pattern": "__smokeCover__", "item_path": "result.goods",
                "fields": {"id": "goodsId", "title": "goodsName", "cover": "img",
                           "price": "priceInfo.salePrice/100"}}))
            cv = val(await c.call_tool("download_covers", {"ids": ["__smoke_c1", "__smoke_c2"]}))
            assert cv["downloaded"] == 1, cv
            assert cv["failed"] == ["__smoke_c2"], cv
            cover_f = Path(list(cv["files"].values())[0])
            assert cover_f.exists() and cover_f.stat().st_size > 0, cv

            # HTTP 侧同样跑一遍（控制台走的是这条路）
            hm = httpx.get(f"{BASE}/api/media", params={"path": MP}, timeout=10).json()
            assert len(hm["items"]) == 2, hm
            hd = httpx.post(f"{BASE}/api/media/download", json={"path": MP}, timeout=60).json()
            assert hd["downloaded"] == 1 and hd["failed"] == [bad_url], hd
            # /api/covers 现在也接受 ids（补），结果应与 MCP download_covers 一致
            hc = httpx.post(f"{BASE}/api/covers",
                            json={"ids": ["__smoke_c1", "__smoke_c2"]}, timeout=60).json()
            assert hc["downloaded"] == 1 and hc["failed"] == ["__smoke_c2"], hc
            # 空数组等同没给：退回 limit 行为，不报错。limit=0 时什么都不下。
            hz = httpx.post(f"{BASE}/api/covers", json={"ids": [], "limit": 0}, timeout=60).json()
            assert hz["downloaded"] == 0 and hz["failed"] == [], hz

            # 清理：删落盘的文件与目录、规则、原始记录
            for f in saved + [cover_f]:
                f.unlink(missing_ok=True)
            for p_ in (d, d.parent / d.name):
                if p_.is_dir() and not any(p_.iterdir()):
                    p_.rmdir()
            val(await c.call_tool("remove_mapping", {"pattern": "__smokeCover__"}))
            httpx.request("DELETE", f"{BASE}/api/raw?path={MP}", timeout=10)
            httpx.request("DELETE", f"{BASE}/api/raw?path=/api/__smokeCover__", timeout=10)
        finally:
            httpd.shutdown()

        # 收藏（标签只留收藏）：只有人在控制台点星标，Agent 不再打标签；按收藏能查回来
        assert not {"tag_entity", "untag_entity", "list_tags"} & names, names
        key = {"platform": "local", "kind": "__smokeOrders__", "id": "__smoke_o1"}
        assert httpx.post(f"{BASE}/api/entity/tag", json={**key, "tag": "需求池"}, timeout=10).status_code == 400, "只能收藏"
        httpx.post(f"{BASE}/api/entity/tag", json={**key, "tag": "收藏", "note": "包装需求"}, timeout=10)
        hits_ = val(await c.call_tool("query_entities", {"tag": "收藏", "source": "__smokeOrders__"}))
        assert len(hits_) == 1 and hits_[0]["tags"][0]["note"] == "包装需求", hits_
        # 导出带收藏
        ex = httpx.post(f"{BASE}/api/export", json={"kind": "entities", "source": "__smokeOrders__"}, timeout=20).json()
        head, row = Path(ex["file"]).read_text(encoding="utf-8-sig").splitlines()[:2]
        assert head.endswith(",tags,notes") and "收藏" in row and "包装需求" in row, (head, row)
        Path(ex["file"]).unlink()
        # 控制台实体页带三段键和收藏
        pr_ = httpx.get(f"{BASE}/api/products?source=__smokeOrders__&tag=收藏", timeout=10).json()
        assert pr_["list"] and pr_["list"][0]["__id"] == "__smoke_o1" and pr_["list"][0]["__tags"], pr_
        assert httpx.get(f"{BASE}/api/products?source=__smokeOrders__&tag=-", timeout=10).json()["list"] == []
        httpx.request("DELETE", f"{BASE}/api/entity/tag", json={**key, "tag": "收藏"}, timeout=10)

        # 场景配方：Agent 能列出并取到全文
        rc = val(await c.call_tool("list_recipes", {}))
        assert any(r["id"] == "xiaohongshu/comment-insight" for r in rc["recipes"]), rc
        gr = val(await c.call_tool("get_recipe", {"id": "amazon/variation-compare"}))
        assert "page_path" in gr["markdown"] and gr["title"], gr

        srcs = val(await c.call_tool("list_sources", {}))
        assert any(s["source"] == "__smokeOrders__" for s in srcs["records"]), srcs
        # 订单不该混进商品表
        assert not any(s["source"] == "__smokeOrders__" for s in srcs["products"]), srcs

        # --- 正文搜索 / 取单个商品 / 规则清单（这三个工具此前从没被调用过）---
        sr = val(await c.call_tool("search_raw", {"keyword": "冒烟测试商品"}))
        assert any(e["path"] == PATH for e in sr["endpoints"]), sr
        assert "error" in val(await c.call_tool("search_raw", {"keyword": "  "})), "空关键词要报错"

        gs = val(await c.call_tool("search_products", {"keyword": "冒烟新接口"}))
        assert gs, "get_product 用例需要一个商品"
        gp = val(await c.call_tool("get_product", {"id": gs[0]["id"]}))
        assert gp["id"] == gs[0]["id"] and "cover_path" in gp, gp
        assert "error" in val(await c.call_tool("get_product", {"id": "__不存在的商品__"})), "不存在的 id 应返回 error"

        lm = val(await c.call_tool("list_mappings", {}))
        assert lm["builtin"] and any(m["pattern"] == "__smokeOrders__" for m in lm["configured"]), lm

        # --- 长轮询 wait_for_capture：人一边翻页，Agent 一边处理 ---
        WP = "/api/__smokeWait__"

        async def ingest_later(delay, n):
            await asyncio.sleep(delay)
            await asyncio.to_thread(
                httpx.post, f"{BASE}/ingest",
                json=[{"source": "smoke", "url": f"https://smoke.test{WP}?t={n}",
                       "body": json.dumps({"n": n}), "ts": int(time.time())}], timeout=10)

        # 都带 path_contains 只等自己的路径：应用开着时用户浏览器的真实采集也会进来，不过滤就会被它们抢先返回
        own = {"path_contains": "__smokeWait__"}
        # 超时无新数据：返回 timed_out=true / new=0，不是报错也不是空数组
        t0 = time.time()
        w = val(await c.call_tool("wait_for_capture", {"timeout_secs": 2, **own}))
        assert w["timed_out"] is True and w["new"] == 0, w
        assert time.time() - t0 >= 1.5, "没有真的阻塞等待，立刻就返回了"

        # 阻塞到有新记录才返回
        task = asyncio.create_task(ingest_later(1.5, 1))
        w1 = val(await c.call_tool("wait_for_capture", {"timeout_secs": 20, **own}))
        await task
        assert w1["timed_out"] is False and w1["new"] >= 1, w1
        assert any(WP in r["url"] for r in w1["records"]), w1

        # cursor 续传：带 after_id 再等，不该重复返回上一批
        task = asyncio.create_task(ingest_later(1.5, 2))
        w2 = val(await c.call_tool("wait_for_capture",
                                   {"timeout_secs": 20, "after_id": w1["cursor"], **own}))
        await task
        assert w2["timed_out"] is False, w2
        assert all(r["id"] > w1["cursor"] for r in w2["records"]), (w1["cursor"], w2)
        assert any("t=2" in r["url"] for r in w2["records"]), w2

        # path_contains 过滤：期间确实有新数据，但不匹配 → 仍然超时
        task = asyncio.create_task(ingest_later(0.5, 3))
        w3 = val(await c.call_tool("wait_for_capture",
                                   {"timeout_secs": 3, "after_id": w2["cursor"],
                                    "path_contains": "__绝不匹配的片段__"}))
        await task
        assert w3["timed_out"] is True, w3

        # --- 洞察（TC-IN-04 / 05）：建任务的校验；MCP 四个工具走一圈 ---
        bad = httpx.post(f"{BASE}/api/insights", json={"scenario": "nope", "scope": {}}, timeout=30)
        assert bad.status_code == 400 and "做法" in bad.text, (bad.status_code, bad.text)
        bad = httpx.post(f"{BASE}/api/insights", json={"scenario": "demand", "scope": {"platforms": ["__no_such__"]}}, timeout=30)
        assert bad.status_code == 400 and "没有可分析的内容" in bad.text, (bad.status_code, bad.text)
        bad = httpx.post(f"{BASE}/api/insights", json={"scenario": "demand", "scope": {"days": 3}}, timeout=30)
        assert bad.status_code == 400 and "days" in bad.text, (bad.status_code, bad.text)
        assert httpx.delete(f"{BASE}/api/insights?id=999999999", timeout=30).status_code == 404
        assert "error" in val(await c.call_tool("get_insight_job", {"job_id": 999999999}))
        assert "error" in val(await c.call_tool("submit_insight_result", {"job_id": 999999999, "report": "", "items": []}))
        # 预览接口随「新建分析」删掉；直接建，库里没有可分析的内容时只测错误路径
        made = httpx.post(f"{BASE}/api/insights", json={"scenario": "summary", "scope": {}, "title": "__smoke_insight"}, timeout=30)
        if made.status_code == 200:
            jid = made.json()["id"]
            try:
                assert any(j["id"] == jid for j in val(await c.call_tool("list_insight_jobs", {"status": "waiting"})))
                job = val(await c.call_tool("get_insight_job", {"job_id": jid}))
                assert job["instructions"] and job["total"] > 0, job.get("total")
                page = val(await c.call_tool("get_insight_data", {"job_id": jid, "page": 1, "size": 5}))
                ref = page["items"][0]["ref"]
                res = val(await c.call_tool("submit_insight_result", {"job_id": jid, "report": "# smoke", "items": [
                    {"title": "smoke", "evidence": [dict(ref, quote=page["items"][0]["text"].split("\n")[0][:8]), {"platform": "x", "kind": "post", "id": "__fake__", "quote": "q"}]}]}))
                assert res["evidence_kept"] == 1 and res["evidence_dropped"] == 1, res
                got = httpx.get(f"{BASE}/api/insights/job?id={jid}", timeout=30).json()
                assert got["status"] == "done" and got["dropped"] == 1 and got["executor"].startswith("agent:"), got
                print("insight: MCP 四个工具走通，编造的引用被丢弃")
            finally:
                httpx.delete(f"{BASE}/api/insights?id={jid}", timeout=30)
        else:
            print("insight: 库里没有可分析的内容，只测了错误路径")

        # reparse 工具本身（此前只被 add_mapping 内部触发过）
        rp = val(await c.call_tool("reparse", {}))
        assert rp.get("reparsed_items", 0) >= 1, rp

        httpx.request("DELETE", f"{BASE}/api/raw?path={WP}", timeout=10)

        val(await c.call_tool("remove_mapping", {"pattern": "__smokeOrders__"}))

    # 控制台切到通用来源时要返回动态列
    d = httpx.get(f"{BASE}/api/products?source=__smokeOrders__", timeout=10).json()
    assert d["kind"] == "record" and "金额" in d["columns"], d


    # 清空前必须先备份 —— 失效时不报错，只在用户误删数据后才会发现，所以这条必须有断言。
    # 注意不能断言「文件数 +1」：backup() 只保留最近 10 份，写一份同时会删最老的一份，净增为 0。
    backups = Path(__file__).parent.parent / "data" / "backups"
    r_del = httpx.request("DELETE", f"{BASE}/api/raw?path=__smokeGoods__", timeout=10).json()
    assert r_del.get("backup"), f"清空原始数据前没有落备份: {r_del}"
    bk = Path(r_del["backup"])
    assert bk.exists() and bk.stat().st_size > 0, f"备份路径不存在或是空文件: {bk}"
    assert "before-clear-raw" in bk.name, bk.name
    # 保留策略：只留最近 10 份，否则备份会把盘吃满（本机 F 盘常年只剩几 GB）
    assert len(list(backups.glob("*.db"))) <= 10, \
        f"备份没有按「保留 10 份」清理: {len(list(backups.glob('*.db')))} 份"

    for p_ in ("__smokeGoods__", "__smokeOrders__"):
        httpx.request("DELETE", f"{BASE}/api/raw?path={p_}", timeout=10)
    # 解析出来的测试商品也要清掉，不然会混进真实数据里
    con = sqlite3.connect(Path(__file__).parent.parent / "data" / "nuttle.db")
    con.execute("DELETE FROM products WHERE id LIKE '__smoke%'")
    con.execute("DELETE FROM entity_tags WHERE kind LIKE '__smoke%'")
    con.execute("DELETE FROM entities WHERE source LIKE '__smoke%'")
    con.commit()
    con.close()

    # --- 接口路径里的下划线是字面量，不能当 LIKE 通配符 ---
    for p in ("/__smk_a__/x", "/__smkYa__/x"):
        httpx.post(f"{BASE}/ingest", json=[{
            "source": "smoke", "url": f"https://smoke.test{p}",
            "body": json.dumps({"n": 1}), "ts": int(time.time())}], timeout=10)
    hit = httpx.request("DELETE", f"{BASE}/api/raw?path=/__smk_a__/x",
                        timeout=10).json()["deleted"]
    assert hit == 1, f"删一个接口误伤了路径相近的另一个（命中 {hit} 条）"
    httpx.request("DELETE", f"{BASE}/api/raw?path=/__smkYa__/x", timeout=10)

    # --- 安全：本地服务不能对任意网页敞开 ---
    evil = {"Origin": "https://evil.example"}
    r = httpx.get(f"{BASE}/api/state", headers=evil, timeout=10)
    assert "access-control-allow-origin" not in r.headers, \
        "任意网页都能读走采集数据"
    r = httpx.post(f"{BASE}/api/open", json={"path": "C:/Windows"},
                   headers=evil, timeout=10)
    assert r.status_code == 400, "能被诱导打开数据目录之外的路径"
    # 扩展要照常放行
    ext = "chrome-extension://abcedoocjfacongnlifpfoieediloghk"  # 囤囤鼠扩展（manifest 写了 key，编号固定）
    r = httpx.get(f"{BASE}/config", headers={"Origin": ext}, timeout=10)
    assert r.headers.get("access-control-allow-origin") == ext
    # 别人的扩展直接拒
    r = httpx.get(f"{BASE}/config", headers={"Origin": "chrome-extension://abc"}, timeout=10)
    assert r.status_code == 403 and "access-control-allow-origin" not in r.headers

    # --- 解析出来的数据要能分来源查看 ---
    pr = httpx.get(f"{BASE}/api/products?limit=1", timeout=10).json()
    assert "list" in pr and "sources" in pr and "total" in pr, pr

    # --- 映射市场：内置索引可见、已安装的包带卡和记账；卸载再装回不丢实体 ---
    mk = httpx.get(f"{BASE}/api/market", timeout=10).json()
    assert mk["source"] == "bundled" or mk["source"].startswith("http"), mk["source"]
    assert any(p["id"] == "xiaohongshu" for p in mk["available"]), [p["id"] for p in mk["available"]]
    inst = {p["id"]: p for p in mk["installed"]}
    assert "xiaohongshu" in inst and any(c["id"] == "xiaohongshu/comment-page" and "hits" in c for c in inst["xiaohongshu"]["cards"]), inst.get("xiaohongshu")
    if mk["source"] == "bundled":
        before = httpx.get(f"{BASE}/api/state", timeout=10).json()["stats"]["entities"]
        un = httpx.post(f"{BASE}/api/market/uninstall", json={"id": "amazon"}, timeout=10).json()
        assert un["removed_cards"] >= 1, un
        assert httpx.get(f"{BASE}/api/state", timeout=10).json()["stats"]["entities"] == before, "卸载不该删实体"
        re_ = httpx.post(f"{BASE}/api/market/install", json={"id": "amazon"}, timeout=60).json()
        assert "amazon/dp-twister" in re_["result"]["installed"], re_

    # --- 控制台 API ---
    stt = httpx.get(f"{BASE}/api/state", timeout=10).json()
    assert any(e["path"] == PATH for e in stt["endpoints"]), stt["endpoints"]
    assert stt["stats"]["bytes"] > 0

    # 实时采集 + 扩展自报：控制台靠它们回答「到底有没有数据进来」
    assert stt["recent"] and {"ts", "host", "path", "bytes"} <= set(stt["recent"][0]), stt["recent"][:1]
    # 用户真实的 Chrome 插件也在同时上报，两次请求之间可能被它覆盖：最多试 5 次
    for _ in range(5):
        httpx.get(f"{BASE}/config", params={"scripts": "3", "err": "boom"}, timeout=10)
        ext = httpx.get(f"{BASE}/api/state", timeout=10).json()["ext"]
        if ext["scripts"] == 3 and ext["err"] == "boom":
            break
    assert ext["scripts"] == 3 and ext["err"] == "boom", ext
    httpx.get(f"{BASE}/config", params={"scripts": "0", "err": ""}, timeout=10)

    assert httpx.get(f"{BASE}/", timeout=10).status_code == 200      # 控制台页面

    # 系统代理采集：代理随应用启动、证书已生成；只读状态，不碰系统设置
    px = httpx.get(f"{BASE}/api/state", timeout=10).json()["proxy"]
    assert px["port"] == 8789 and px["running"] is True and px["error"] is None, px
    assert Path(px["cert_path"]).exists() and "system_on" in px and "cert_installed" in px, px

    # 插件运行时：清单与资源只读；安装一个不存在的目录要被拒
    pl = httpx.get(f"{BASE}/api/plugins", timeout=10).json()
    assert isinstance(pl["installed"], list) and isinstance(pl["resd"], list), pl
    r = httpx.post(f"{BASE}/api/plugins/install", json={"path": "Z:/__no_such_plugin__"}, timeout=10)
    assert r.status_code == 400 and "plugin.json" in r.json()["error"], r.text
    # 商店：读缓存或联网；连不上时 items 可能为空但结构不变；不存在的商店条目要拒
    st = httpx.get(f"{BASE}/api/plugins/store", timeout=60).json()
    assert isinstance(st["items"], list) and "fetched_at" in st, st
    assert all({"id", "version", "domains", "capabilities", "store"} <= set(x) for x in st["items"]), st["items"][:1]
    r = httpx.post(f"{BASE}/api/plugins/install", json={"store": "__no_such__"}, timeout=60)
    assert r.status_code == 502 and "__no_such__" in r.json()["error"], r.text
    # 资源下载：不存在的资源要拒
    r = httpx.post(f"{BASE}/api/downloads", json={"resource_id": -1}, timeout=10)
    assert r.status_code == 400 and "-1" in r.json()["error"], r.text
    # 下载管理：列表结构；文件只按任务 id 给
    dl = httpx.get(f"{BASE}/api/downloads", timeout=10).json()
    assert {"all", "active", "done", "failed"} <= set(dl["counts"]) and dl["dir"], dl
    assert httpx.get(f"{BASE}/api/downloads/file", params={"id": -1}, timeout=10).status_code == 404
    assert httpx.post(f"{BASE}/api/settings", json={"download_dir": "relative/dir"}, timeout=10).status_code == 400
    # 视频 + 评论树：不存在的实体 404；媒体文件只给 media/ 下的
    assert httpx.get(f"{BASE}/api/thread", params={"platform": "x", "kind": "y", "id": "z"}, timeout=10).status_code == 404

    saved = httpx.get(f"{BASE}/api/state", timeout=10).json()

    # 扩展拉的配置：暂停、关掉的接口、开着的平台（保存模式与关注的接口都已删除），加上应用内置的插件版本
    cfg = httpx.get(f"{BASE}/config", timeout=10).json()
    assert set(cfg) == {"paused", "muted", "platforms", "ext_latest"}, cfg   # ext_latest：插件版本对不上时据此重载自己（续）

    # 界面语言：只接受写入，读回一致；测完还原
    saved_lang = saved.get("ui_lang", "")
    httpx.post(f"{BASE}/api/settings", json={"ui_lang": "en"}, timeout=10)
    assert httpx.get(f"{BASE}/api/state", timeout=10).json()["ui_lang"] == "en"
    httpx.post(f"{BASE}/api/settings", json={"ui_lang": saved_lang}, timeout=10)

    # 暂停开关要真的反映到扩展拉的 /config 上；测完还原用户原来的开关（用户可能本来就是暂停的）
    saved_paused = bool(saved.get("paused"))
    httpx.post(f"{BASE}/api/settings", json={"paused": True}, timeout=10)
    assert httpx.get(f"{BASE}/config", timeout=10).json()["paused"] is True
    httpx.post(f"{BASE}/api/settings", json={"paused": False}, timeout=10)
    assert httpx.get(f"{BASE}/config", timeout=10).json()["paused"] is False
    httpx.post(f"{BASE}/api/settings", json={"paused": saved_paused}, timeout=10)

    # 导出：桌面窗口没有下载管理器，必须由服务端落盘并回报路径
    exp = httpx.post(f"{BASE}/api/export", json={"path": PATH, "kind": "json"},
                     timeout=20).json()
    f = Path(exp["file"])
    assert f.exists() and exp["rows"] >= 1, exp
    got = json.loads(f.read_text(encoding="utf-8"))
    assert got[0]["body"]["data"]["list"][0]["title"] == "冒烟测试商品", got
    f.unlink()

    csv_exp = httpx.post(f"{BASE}/api/export", json={"kind": "csv"}, timeout=20).json()
    fc = Path(csv_exp["file"])
    assert fc.exists(), csv_exp
    head = fc.read_text(encoding="utf-8-sig").splitlines()[0]
    assert "commission_rate" in head and "month_sales" in head, head
    fc.unlink()

    d = httpx.request("DELETE", f"{BASE}/api/raw?path={PATH}", timeout=10).json()
    assert d["deleted"] >= 1, d

    httpx.post(f"{BASE}/ingest", json=[])              # 空批不该炸

    print("OK — ingest / MCP tools / 控制台 API / 开关下发 / 导出清理 全部通过")


asyncio.run(main())
