#!/usr/bin/env python3
"""TVBox·RS 端到端自测（需要先启动 scripts/mock_server.py 与 tvbox 服务）。
用法: python e2e_check.py [tvbox_port] [mock_port]
"""
import json
import sys
import urllib.error
import urllib.parse
import urllib.request

TV = "http://127.0.0.1:%s" % (sys.argv[1] if len(sys.argv) > 1 else "19527")
MOCK = "http://127.0.0.1:%s" % (sys.argv[2] if len(sys.argv) > 2 else "18601")

passed = 0
failed = 0


def check(name, cond, extra=""):
    global passed, failed
    if cond:
        passed += 1
        print("  PASS  ", name)
    else:
        failed += 1
        print("  FAIL  ", name, extra)


def get(path, base=None):
    url = (base or TV) + path
    try:
        with urllib.request.urlopen(url, timeout=20) as r:
            return r.status, r.read(), {k.lower(): v for k, v in r.headers.items()}
    except urllib.error.HTTPError as e:
        return e.code, e.read(), {k.lower(): v for k, v in e.headers.items()}


def jget(path):
    code, body, _ = get(path)
    try:
        return code, json.loads(body.decode("utf-8"))
    except Exception:
        return code, {"_raw": body[:200].decode("utf-8", "ignore")}


def jpost(path, payload):
    req = urllib.request.Request(
        TV + path,
        data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return r.status, json.loads(r.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read().decode("utf-8"))


def q(s):
    return urllib.parse.quote(s, safe="")


print("== 状态 / 配置 ==")
code, st = jget("/api/status")
check("GET /api/status 200", code == 200 and st.get("ok") is True)
check("支持站点数=3（4 个里 1 个 csp）", st["config"]["sites_supported"] == 3 and st["config"]["sites_total"] == 4, st["config"])
check("直播源=3 / 解析器=3", st["config"]["lives"] == 3 and st["config"]["parses"] == 3)

code, cfg = jget("/api/config")
check("GET /api/config 站点 4 个", code == 200 and len(cfg["sites"]) == 4)
csp = [s for s in cfg["sites"] if s["key"] == "cms_csp"][0]
check("csp 站点标记为不支持且有原因", csp["supported"] is False and "csp_Demo" in csp["reason"] and csp["kind"] == "unsupported", csp)
check("parses 返回 3 条", len(cfg["parses"]) == 3 and cfg["parses"][0]["name"] == "Mock网页解析")

print("== 首页 / 分类 ==")
code, home = jget("/api/home?site=cms_demo")
check("home 200", code == 200)
check("home 分类 3 个（电影/剧集/动漫）", [c["name"] for c in home["categories"]] == ["电影", "剧集", "动漫"], home.get("categories"))
check("home 第一页 6 条 / 共 2 页", len(home["items"]) == 6 and home["page"] == 1 and home["pagecount"] == 2, (len(home["items"]), home.get("page"), home.get("pagecount")))
check("item 字段完整", home["items"][0]["name"] == "山海奇缘" and home["items"][0]["id"] == "1001" and home["items"][0]["pic"].startswith("http://127.0.0.1:18601/img/"), home["items"][0])

code, cat = jget("/api/category?site=cms_demo&tid=2&pg=1")
check("剧集分类 4 条且都是剧集", code == 200 and len(cat["items"]) == 4 and all(i["type_name"] == "剧集" for i in cat["items"]), (code, cat.get("items", [])[:2]))
check("剧集分类 pagecount=1", cat["pagecount"] == 1, cat.get("pagecount"))

code, cat2 = jget("/api/category?site=cms_demo&tid=1&pg=2")
check("电影分类第 2 页为空（越界页不报错）", code == 200 and cat2["items"] == [], (code, cat2))

print("== 搜索聚合 ==")
code, sr = jget("/api/search?wd=" + q("山海"))
check("搜索 200", code == 200 and sr.get("wd") == "山海")
names = [r["site_name"] for r in sr["results"]]
check("只搜 searchable 站点（demo + broken，排除 searchable=0）", set(names) == {"本地演示 CMS", "失效站点(404)"} and len(sr["results"]) == 2, names)
demo_res = [r for r in sr["results"] if r["site"] == "cms_demo"][0]
broken_res = [r for r in sr["results"] if r["site"] == "cms_broken"][0]
check("demo 搜到 1 条《山海奇缘》", len(demo_res["items"]) == 1 and demo_res["items"][0]["name"] == "山海奇缘", demo_res)
check("失效站点返回错误而不拖垮整体", bool(broken_res["error"]) and broken_res["items"] == [])

print("== 详情 ==")
code, d = jget("/api/detail?site=cms_demo&id=1001")
check("详情 200 且名称正确", code == 200 and d["name"] == "山海奇缘" and d["site"] == "cms_demo")
check("4 条线路（m3u8/网页/JSON解析/坏线路）", [s["name"] for s in d["sources"]] == ["m3u8", "网页", "JSON解析", "坏线路"], [s["name"] for s in d["sources"]])
check("m3u8 线路 2 集", len(d["sources"][0]["episodes"]) == 2 and d["sources"][0]["episodes"][0]["name"] == "第1集")
check("剧情简介清洗掉 HTML 标签", "<p>" not in d["content"] and "剧情简介" in d["content"], d.get("content"))

code, d404 = jget("/api/detail?site=cms_demo&id=999999")
check("不存在的详情返回 404", code == 404, (code, d404))

print("== 解析器 ==")
code, r1 = jget("/api/resolve?url=" + q(MOCK + "/media/ep1_1.m3u8"))
check("直链 m3u8 直接返回", r1.get("ok") and r1.get("via") == "直链" and r1["raw_url"].endswith("ep1_1.m3u8"), r1)
check("返回同源代理地址", r1["play_url"].startswith("/api/proxy?url="), r1.get("play_url"))

code, r2 = jget("/api/resolve?url=" + q(MOCK + "/watch/1"))
check("网页地址经解析器解析成功", r2.get("ok") and r2["raw_url"].endswith("ep1_1.m3u8") and "解析" in r2["via"], r2)

code, r3 = jget("/api/resolve?url=" + q(MOCK + "/watch_json/1"))
check("JSON 解析器成功且命中 MockJSON解析", r3.get("ok") and r3["raw_url"].endswith("ep_json.m3u8") and "MockJSON解析" in r3["via"], r3)

code, r4 = jget("/api/resolve?url=" + q(MOCK + "/watch_fail/1"))
check("全部解析失败时返回 ok=false + tried 列表", r4.get("ok") is False and len(r4.get("tried", [])) == 3, r4)

code, r5 = jget("/api/resolve?url=" + q(MOCK + "/watch/1") + "&parse=1")
check("强制指定 parse=1（JSON 解析）失败", code == 200 and r5.get("ok") is False and len(r5.get("tried", [])) == 1, r5)

code, r6 = jget("/api/resolve?url=" + q("rtmp://example.com/live/a"))
check("非 HTTP 地址被拒绝", r6.get("ok") is False and "非 HTTP" in r6.get("error", ""), r6)

code, r7 = jget("/api/resolve?url=" + q(MOCK + "/watch/1") + "&parse=0")
check("强制指定 parse=0（网页解析）成功", r7.get("ok") is True and r7["raw_url"].endswith("ep1_1.m3u8"), r7)

print("== 播放代理 / m3u8 重写 ==")
proxied = urllib.parse.urlparse(r1["play_url"])
code, m3u_body, m3u_h = get(r1["play_url"])
m3u_text = m3u_body.decode("utf-8", "ignore")
check("代理 m3u8 200 + mpegurl 类型", code == 200 and "mpegurl" in m3u_h.get("content-type", "").lower(), (code, m3u_h.get("Content-Type")))
check("m3u8 头保留", m3u_text.startswith("#EXTM3U"))
uri_lines = [l for l in m3u_text.splitlines() if l and not l.startswith("#")]
check("分片行全部改写为 /api/proxy", len(uri_lines) == 2 and all(l.startswith("/api/proxy?url=") for l in uri_lines), uri_lines)
check("相对分片解析正确 (seg1.ts)", "url=http%3A%2F%2F127.0.0.1%3A18601%2Fmedia%2Fseg1.ts" in m3u_text, m3u_text)
check("绝对路径分片解析正确 (/abs/seg2.ts?token=abc)", "url=http%3A%2F%2F127.0.0.1%3A18601%2Fabs%2Fseg2.ts%3Ftoken%3Dabc" in m3u_text, m3u_text)
check("EXT-X-KEY 的 URI 属性被改写并带 ref", 'URI="/api/proxy?url=http%3A%2F%2F127.0.0.1%3A18601%2Fmedia%2Fkey.bin' in m3u_text and "ref=" in m3u_text, m3u_text)

code, seg_body, seg_h = get(uri_lines[0])
check("按改写后的代理地址取分片 200", code == 200 and len(seg_body) == 188, (code, len(seg_body), seg_h))
check("分片 Content-Type 透传", "mp2t" in seg_h.get("content-type", "").lower(), seg_h.get("Content-Type"))

code, missing, _ = get("/api/proxy?url=" + q(MOCK + "/media/notfound.m3u8"))
check("上游 404 原样透传状态码", code == 404, code)
code, badp, _ = get("/api/proxy?url=" + q("file:///c:/windows/win.ini"))
check("代理拒绝非 http(s) 协议", code == 400, code)

print("== 图片代理 ==")
code, img, ih = get("/api/image?url=" + q(MOCK + "/img/poster.png"))
check("图片代理 200 PNG", code == 200 and ih.get("content-type") == "image/png" and img[:8] == b"\x89PNG\r\n\x1a\n", (code, ih.get("content-type"), len(img)))

print("== 直播 ==")
code, lv = jget("/api/live")
check("直播源 3 个", code == 200 and len(lv["sources"]) == 3, lv)
code, lc0 = jget("/api/live/channels?id=live_0")
groups0 = {g["name"]: g["channels"] for g in lc0.get("groups", [])}
check("TXT 直播解析 2 个分组", set(groups0.keys()) == {"央视频道", "卫视频道"}, list(groups0.keys()))
check("TXT 央视频道 4 条（多地址拆分 + 非HTTP）", len(groups0.get("央视频道", [])) == 4, groups0.get("央视频道"))
names0 = [c["name"] for c in groups0.get("央视频道", [])]
check("多地址频道加序号", "演示 CCTV-2 (2)" in names0, names0)
check("rtmp 频道标记不可播", [c for c in groups0.get("央视频道", []) if "非HTTP" in c["name"]][0]["playable"] is False)

code, lc1 = jget("/api/live/channels?id=live_1")
groups1 = {g["name"]: g["channels"] for g in lc1.get("groups", [])}
check("M3U 直播解析 2 个分组", set(groups1.keys()) == {"央视", "地方"}, list(groups1.keys()))
ch0 = groups1.get("央视", [])[0]
check("M3U 频道带 logo / UA / group", ch0["logo"].endswith("/img/poster.png") and ch0["ua"] == "MockPlayer/1.0", ch0)
check("M3U 非HTTP 频道不可播", [c for c in groups1.get("地方", []) if "非HTTP" in c["name"]][0]["playable"] is False)

code, lc2 = jget("/api/live/channels?id=live_2")
check("失效直播源返回 502", code == 502, (code, lc2))
code, lc3 = jget("/api/live/channels?id=nope")
check("未知直播源返回 404", code == 404, code)

print("== 错误处理 ==")
code, e1 = jget("/api/home?site=cms_broken")
check("失效 CMS 站点返回 502 + JSON 错误", code == 502 and e1.get("ok") is False and e1.get("error"), (code, e1))
code, e2 = jget("/api/home?site=cms_csp")
check("不支持的站点返回 400 + 原因", code == 400 and "暂不支持" in e2.get("error", ""), (code, e2))
code, e3 = jget("/api/home?site=no_such_site")
check("未知站点 404", code == 404, code)
code, e4 = jget("/api/search?wd=")
check("空关键词 400", code == 400, code)

print("== 配置热加载（裸 CMS 地址 / 内联 JSON） ==")
code, lr = jpost("/api/config/load", {"url": MOCK + "/cms_direct/api.php/provide/vod/"})
check("裸 CMS 地址合成单站点配置", code == 200 and lr["config"]["single_cms"] is True and lr["config"]["sites_supported"] == 1, (code, lr.get("config")))
code, h2 = jget("/api/home?site=cms")
check("合成站点可直接取首页", code == 200 and len(h2["items"]) == 6 and h2["site_name"] == "苹果CMS接口", (code, h2.get("site_name")))

inline_cfg = {
    "sites": [],
    "lives": [{"name": "内联直播", "urls": [{"name": "线路A", "url": MOCK + "/live.m3u"}, {"name": "线路B", "url": MOCK + "/live.txt"}]}],
    "parses": [],
}
code, lr2 = jpost("/api/config/load", {"content": json.dumps(inline_cfg)})
check("内联 JSON（带注释/尾逗号风格单独有单测）加载", code == 200 and lr2["config"]["kind"] == "inline" and lr2["config"]["sites_total"] == 0, (code, lr2.get("config")))
code, lv2 = jget("/api/live")
check("lives[].urls 展开为 2 个直播源", len(lv2["sources"]) == 2 and lv2["sources"][0]["name"] == "内联直播 · 线路A", lv2)

code, bad = jpost("/api/config/load", {"content": "not a config at all"})
check("非法配置内容返回 400 且不破坏旧配置", code == 400 and bad.get("ok") is False, (code, bad))
code, st_after = jget("/api/status")
check("失败加载后旧配置仍可用", st_after["config"]["loaded"] is True and st_after["config"]["kind"] == "inline", st_after["config"])

# 恢复 mock 配置
code, lr3 = jpost("/api/config/load", {"url": MOCK + "/config.json"})
check("恢复 mock 配置", code == 200 and lr3["config"]["sites_supported"] == 3 and lr3["config"]["lives"] == 3, lr3.get("config"))

print("== 静态资源 ==")
code, html, hh = get("/")
check("首页 HTML 200", code == 200 and b"RustBox" in html and b"/static/app.js" in html)
code, js, _ = get("/static/app.js")
check("app.js 200", code == 200 and len(js) > 10000)
code, css, _ = get("/static/style.css")
check("style.css 200", code == 200 and len(css) > 3000)
code, hls, _ = get("/static/hls.min.js")
check("hls.min.js 200", code == 200 and len(hls) > 100000)
code, _, _ = get("/static/../Cargo.toml")
check("静态路由拒绝路径穿越/未知文件", code == 404, code)

print()
print("RESULT: passed=%d failed=%d" % (passed, failed))
sys.exit(1 if failed else 0)
