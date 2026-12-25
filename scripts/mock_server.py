#!/usr/bin/env python3
"""TVBox·RS 自测用 mock 上游：
- /config.json            TVBox 订阅配置（CMS 站点 / 失败站点 / 不支持的 csp 站点 / 直播 / 解析器）
- /api.php/provide/vod/   苹果 CMS v10 风格接口（ac=list/videolist/detail, wd, t, pg, ids）
- /parse?url=             type=0 网页解析（返回含 player_aaaa 的 HTML）
- /parse_json?url=        type=1 JSON 解析（仅 watch_json 页面成功）
- /watch/<n> /watch_fail/<n> /watch_json/<n>
- /media/*.m3u8           相对/绝对分片 + EXT-X-KEY
- /live.txt /live.m3u     直播源（txt 分组 / m3u 分组）
- /img/poster.png         1x1 PNG 图片
- /cms_direct/api.php/provide/vod/   用于测试「裸 CMS 地址当作配置」
"""
import base64
import json
import re
import sys
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 18601
BASE = f"http://127.0.0.1:{PORT}"

PNG_1PX = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg=="
)

CATS = [
    {"type_id": 1, "type_name": "电影"},
    {"type_id": 2, "type_name": "剧集"},
    {"type_id": 3, "type_name": "动漫"},
]
TITLES = [
    "山海奇缘", "长夜微光", "风起云间", "星落平川", "雾中灯塔", "归途列车",
    "夏日回声", "北境来信", "无声潮汐", "雨后街角", "远方来客", "最后一页",
]


def make_items():
    items = []
    for i in range(1, 13):
        tid = ((i - 1) % 3) + 1
        tname = {1: "电影", 2: "剧集", 3: "动漫"}[tid]
        name = f"{TITLES[i - 1]}"
        if tid == 2:
            name = f"{name} 第{i}季"
        items.append({
            "vod_id": 1000 + i,
            "vod_name": name,
            "vod_pic": f"{BASE}/img/poster.png?id={i}",
            "vod_remarks": "HD" if tid == 1 else ("更新至12集" if tid == 2 else "全24话"),
            "vod_year": str(2020 + (i % 6)),
            "vod_area": "内地",
            "vod_lang": "国语",
            "type_name": tname,
            "type_id": tid,
            "vod_score": f"{7.0 + (i % 20) / 10:.1f}",
            "vod_actor": "演员甲, 演员乙, 演员丙",
            "vod_director": "导演丁",
            "vod_content": f"<p>这是《{name}》的剧情简介，用于演示。</p><p>第二段：类型 {tname}，第 {i} 条数据。</p>",
            "vod_time": f"2026-12-{(i % 28) + 1:02d} 10:00:00",
            "vod_play_from": "m3u8$$$网页$$$JSON解析$$$坏线路",
            "vod_play_url": (
                f"第1集${BASE}/media/ep{i}_1.m3u8#第2集${BASE}/media/ep{i}_2.m3u8"
                f"$$$正片${BASE}/watch/{i}"
                f"$$$正片${BASE}/watch_json/{i}"
                f"$$$正片${BASE}/watch_fail/{i}"
            ),
        })
    return items


ITEMS = make_items()
ITEMS_BY_ID = {str(it["vod_id"]): it for it in ITEMS}


def slim(it):
    keys = ["vod_id", "vod_name", "vod_pic", "vod_remarks", "vod_year", "type_name", "vod_score"]
    return {k: it[k] for k in keys}


def cms_response(query):
    ac = (query.get("ac") or ["list"])[0]
    pg = max(1, int((query.get("pg") or ["1"])[0] or 1))
    tid = (query.get("t") or [""])[0]
    wd = (query.get("wd") or [""])[0].strip()
    ids = (query.get("ids") or [""])[0]

    rows = list(ITEMS)
    if ids:
        wanted = {x.strip() for x in ids.split(",") if x.strip()}
        rows = [it for it in rows if str(it["vod_id"]) in wanted]
    if tid:
        rows = [it for it in rows if str(it["type_id"]) == tid]
    if wd:
        rows = [it for it in rows if wd.lower() in it["vod_name"].lower()]

    limit = 6
    total = len(rows)
    pagecount = max(1, (total + limit - 1) // limit) if total else 1
    start = (pg - 1) * limit
    page_rows = rows[start:start + limit]

    full = ac in ("videolist", "detail")
    out = []
    for it in page_rows:
        if full:
            out.append(it)
        else:
            out.append(slim(it))

    body = {
        "code": 1,
        "msg": "数据列表",
        "page": pg,
        "pagecount": pagecount,
        "limit": str(limit),
        "total": total,
        "list": out,
        "class": CATS,
    }
    return body


CONFIG = {
    "sites": [
        {"key": "cms_demo", "name": "本地演示 CMS", "type": 0, "api": f"{BASE}/api.php/provide/vod/", "searchable": 1, "quickSearch": 1},
        {"key": "cms_broken", "name": "失效站点(404)", "type": 0, "api": f"{BASE}/no_such_api/", "searchable": 1},
        {"key": "cms_csp", "name": "CSP 爬虫站点", "type": 3, "api": "csp_Demo", "searchable": 1},
        {"key": "cms_off", "name": "不参与搜索的站", "type": 0, "api": f"{BASE}/api.php/provide/vod/", "searchable": 0},
    ],
    "lives": [
        {"name": "演示直播(TXT)", "type": 0, "url": f"{BASE}/live.txt"},
        {"name": "演示直播(M3U)", "type": 0, "url": f"{BASE}/live.m3u"},
        {"name": "失效直播源", "type": 0, "url": f"{BASE}/no_such_live.txt"},
    ],
    "parses": [
        {"name": "Mock网页解析", "type": 0, "url": f"{BASE}/parse?url="},
        {"name": "MockJSON解析", "type": 1, "url": f"{BASE}/parse_json?url="},
        {"name": "Mock坏解析", "type": 0, "url": f"{BASE}/parse_bad?url="},
    ],
}

LIVE_TXT = """央视频道,#genre#
演示 CCTV-1,{base}/media/live1.m3u8
演示 CCTV-2,{base}/media/live2.m3u8#http://127.0.0.1:{port}/media/live2b.m3u8
演示 非HTTP频道,rtmp://example.com/live/stream

卫视频道,#genre#
演示 卫视A,{base}/media/live3.m3u8
演示 卫视B,{base}/media/notfound.m3u8
""".format(base=BASE, port=PORT)

LIVE_M3U = """#EXTM3U
#EXTINF:-1 tvg-logo="{base}/img/poster.png" group-title="央视",演示 M3U 央视一
#EXTVLCOPT:http-user-agent=MockPlayer/1.0
{base}/media/live1.m3u8
#EXTINF:-1 group-title="央视",演示 M3U 央视二
{base}/media/live2.m3u8
#EXTINF:-1 group-title="地方",演示 M3U 地方一
{base}/media/live3.m3u8
#EXTINF:-1 group-title="地方",演示 M3U 非HTTP
rtmp://example.com/live/other
""".format(base=BASE)

PAGE = """<!doctype html><html><head><meta charset="utf-8"><title>watch</title></head><body>
<h3>演示播放页 {n}</h3>
<script>var player_aaaa={{"flag":"play","encrypt":0,"url":"http:\\/\\/127.0.0.1:{port}\\/media\\/ep{n}_1.m3u8"}};</script>
</body></html>"""

M3U8 = """#EXTM3U
#EXT-X-VERSION:3
#EXT-X-TARGETDURATION:10
#EXT-X-MEDIA-SEQUENCE:0
#EXT-X-KEY:METHOD=AES-128,URI="key.bin"
#EXTINF:10.0,
seg1.ts
#EXTINF:10.0,
/abs/seg2.ts?token=abc
#EXT-X-ENDLIST
"""


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):  # 安静点
        pass

    def send_body(self, code, body, ctype="application/json; charset=utf-8", extra=None):
        if isinstance(body, str):
            data = body.encode("utf-8")
        else:
            data = body
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        for k, v in (extra or {}).items():
            self.send_header(k, v)
        self.end_headers()
        try:
            self.wfile.write(data)
        except Exception:
            pass

    def do_GET(self):
        parsed = urllib.parse.urlparse(self.path)
        path = parsed.path
        query = urllib.parse.parse_qs(parsed.query)

        if path == "/config.json":
            body = dict(CONFIG)
            body["sites"] = [dict(s, api=s["api"]) for s in CONFIG["sites"]]
            return self.send_body(200, json.dumps(body, ensure_ascii=False))

        if path in ("/api.php/provide/vod/", "/cms_direct/api.php/provide/vod/"):
            return self.send_body(200, json.dumps(cms_response(query), ensure_ascii=False))

        if path == "/parse":
            target = (query.get("url") or [""])[0]
            m = re.search(r"/watch/(\d+)", target)
            if m:
                return self.send_body(200, PAGE.format(n=m.group(1), port=PORT), "text/html; charset=utf-8")
            return self.send_body(200, "<html><body>no video here</body></html>", "text/html; charset=utf-8")

        if path == "/parse_json":
            target = (query.get("url") or [""])[0]
            if "/watch_json/" in target:
                return self.send_body(200, json.dumps({"code": 200, "msg": "ok", "url": f"{BASE}/media/ep_json.m3u8"}))
            return self.send_body(200, json.dumps({"code": 0, "msg": "未解析"}))

        if path == "/parse_bad":
            return self.send_body(200, "<html><body>解析失败</body></html>", "text/html; charset=utf-8")

        if path.startswith("/watch/"):
            return self.send_body(200, PAGE.format(n=path.rsplit("/", 1)[-1], port=PORT), "text/html; charset=utf-8")
        if path.startswith("/watch_fail/") or path.startswith("/watch_json/"):
            return self.send_body(200, "<html><body>nothing</body></html>", "text/html; charset=utf-8")

        if path.startswith("/media/") and path.endswith(".m3u8"):
            if "notfound" in path:
                return self.send_body(404, "not found", "text/plain")
            return self.send_body(200, M3U8, "application/vnd.apple.mpegurl")
        if path.startswith("/media/") and path.endswith(".ts"):
            return self.send_body(200, b"\x47" + b"\x00" * 187, "video/mp2t")
        if path == "/media/key.bin":
            return self.send_body(200, b"0123456789abcdef", "application/octet-stream")

        if path == "/live.txt":
            return self.send_body(200, LIVE_TXT, "text/plain; charset=utf-8")
        if path == "/live.m3u":
            return self.send_body(200, LIVE_M3U, "audio/x-mpegurl; charset=utf-8")

        if path == "/img/poster.png":
            return self.send_body(200, PNG_1PX, "image/png")

        return self.send_body(404, json.dumps({"code": 0, "msg": "not found"}))


if __name__ == "__main__":
    srv = ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    print(f"mock tvbox upstream on {BASE}", flush=True)
    srv.serve_forever()
