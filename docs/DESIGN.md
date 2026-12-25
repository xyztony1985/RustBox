# TVBox·RS 设计文档

- 文档版本：**v1**（初版，2026-12-25）
- 对应程序版本：**0.1.0**
- 代码位置：`tvbox-rs/`（Rust 2021，单 crate）
- 维护约定：后续每次随需求迭代更新本文档；交付文件出新版时保留旧版并按 `xxxV2` 递增命名。

---

## 1. 背景与目标

TVBox 是 Android 上流行的影视聚合客户端，它的本质不是"播放器"，而是一套 **由配置驱动的聚合内核**：

1. 读取一份 JSON 订阅配置（`sites` 站点、`lives` 直播源、`parses` 解析器）；
2. 对站点做 首页/分类/搜索/详情；
3. 把详情里的播放地址（直链或网页）变成可播放的流（直链直接播，网页走解析器）；
4. 附带直播（TXT/M3U 频道列表）。

**本项目目标**：用 Rust 重写这套内核，并以「本地 HTTP 服务 + 同源 Web 播放器」作为通用客户端，让 **Windows 电脑 / 电视盒子浏览器 / 手机** 都能直接使用；单二进制、零运行时依赖、可移植。

**v0.1 的非目标**：
- 不做 Android APK 或复刻 TVBox UI；
- 不执行 JAR/DEX（`csp_*` 爬虫）与 JS 爬虫（drpy 等）；
- 不内置任何影视资源或私有接口。

---

## 2. TVBox 生态与兼容性分析

### 2.1 配置结构（订阅 JSON）

```jsonc
{
  "sites": [
    {
      "key": "cms_demo", "name": "演示站", "type": 0,
      "api": "https://host/api.php/provide/vod/",   // 也可能是 csp_xxx（JAR 类爬虫）
      "ext": "…或对象…", "group": "影视", "searchable": 1, "quickSearch": 1,
      "filterable": 1, "hide": 0
    }
  ],
  "lives": [
    { "name": "直播A", "type": 0, "url": "https://host/live.txt", "ua": "…", "epg": "…" },
    { "name": "直播B", "urls": [ { "name": "线路1", "url": "https://host/live.m3u" } ] }
  ],
  "parses": [
    { "name": "Web解析", "type": 0, "url": "https://jx/?url=", "ext": { "header": { "Referer": "…" } } },
    { "name": "JSON解析", "type": 1, "url": "https://jx/json?url=", "ext": { "flag": ["qq"] } }
  ],
  "flags": ["qq", "youku", "…"]
}
```

兼容处理（`config.rs::normalize`）：

| 原始形态 | 归一化结果 |
| --- | --- |
| `//`、`/* */` 注释，尾逗号，BOM | `clean_jsonc` 清洗后再 `serde_json` 解析 |
| `searchable`/`quickSearch` 为 `1`/`"1"`/`true` | 统一成 `bool`；`searchable` 缺省 `true`，其余缺省 `false` |
| `ext` 为对象或 `?a=b&c=d` 字符串 | 统一成 `Vec<(k,v)>`，请求时追加为查询参数；其他纯文本 `ext` 忽略（v0.1 无 JAR 语义） |
| `key` 缺失 / 重复 | 用 `api` 或 `site_{i}` 补全；重复时追加 `_{i}` 去重 |
| `lives[].urls[]` | 展开成多个 `LiveSource`，名称 `父名 · 子名` |
| `parses[].ext.header` | 抽成请求头列表；`ext.flag` 暂存（v0.1 未做按 flag 路由） |
| 配置顶层没有任何 `sites/lives/parses/spider`，但像 CMS 响应（有 `code/list/class`） | 当作"裸 CMS 接口地址"：合成 `{sites:[{key:"cms", name:"苹果CMS接口", api: 原 API 去掉 query}]}` |

### 2.2 站点类型与 v0.1 的支持边界

TVBox 社区里站点 `type` 的语义随分支而异，但 **`api` 的形态** 是最可靠的分流依据，因此 v0.1 按 `api` 判定驱动：

| `api` 形态 | 归类 | v0.1 处理 |
| --- | --- | --- |
| `http://` / `https://` 开头 | `SiteKind::HttpCms` | ✅ 内置 MacCMS v10 适配器 |
| `csp_xxx`、`csp_X`、空串等 | `SiteKind::Unsupported` | ⛔ 标记 `supported:false`，记录 `reason`，UI 明确展示（不崩溃、不拖慢搜索） |

> 现实里大量热门站点是 `csp_*` 类爬虫（需在 JVM 里跑 JAR），v0.1 无法覆盖；但配置中通常混有可直接访问的 CMS 站点，加上"裸 CMS 地址即可当配置"的设计，内核已经具备实际可用性，同时给后续扩展（原生重写常用 csp / JVM sidecar / QuickJS）留好位置。

### 2.3 苹果 CMS（MacCMS v10）协议

- 基地址示例：`https://host/api.php/provide/vod/`，统一通过 query 交互（api 自身带 query 时保留并合并）。
- 参数：`ac`（`list` / `videolist` / `detail`）、`t` 分类 id、`pg` 页码、`wd` 关键词、`ids` 影片 id、`f` 筛选串。
- 回退策略：列表/搜索优先 `ac=videolist`（字段全），非成功或响应无 `list` 时回退 `ac=list`；详情优先 `ac=videolist&ids=`，空/失败回退 `ac=detail&ids=`；分类为空时再请求一次 `ac=list` 补 `class`。
- 返回：`code`（1 / 200 为成功，0 为失败取 `msg`）；`page`、`pagecount`、`total`、`limit`（可能为字符串）；`class[{type_id,type_name}]`；`list[]`。
- `pagecount` 缺失：先按 `ceil(total/limit)` 推算，仍未知时若本页非空给 `page+1`（乐观允许翻下一页，由空页自然终止）。
- 单条视频字段映射：`vod_id, vod_name, vod_pic, vod_remarks, vod_year, type_name|vod_class, vod_score, vod_area, vod_lang, vod_actor, vod_director, vod_content(清洗 HTML), vod_time`；图片 `//` 补 `https:`、`/` 拼 API origin。
- 播放数据：
  - `vod_play_from` 与 `vod_play_url` 都用 `$$$` 分隔线路，按索引对应；
  - 每条线路内 `#` 分隔剧集，`名称$地址`（无 `$` 时地址即整段，名称自动为 `第N集`）；`&amp;` 反转义；空地址丢弃；
  - 线路名缺失时生成 `线路N`。

### 2.4 播放地址与解析器

- **直链判定**：路径以 `.m3u8/.mp4/.flv/.mkv/.ts/.webm/.mov/.m4v/.mpd` 结尾，或 URL 含 `.m3u8` / `.mp4?`。
- **网页地址**：走 `parses`：
  - `type 0`（网页解析）：GET `rule.url + 播放页地址`（TVBox 惯例直接字符串拼接），对返回 HTML/JS 反转义（`\/`、`\u0026`、`&amp;`）后用正则提取 `http(s)://….(m3u8|mp4|flv)(?query)?`，优先 m3u8；
  - `type 1`（JSON 解析）：解析返回 JSON，按 `url` → `data`(字符串) → `data.url` → `data.video` → `data.play_url` → `video` 依次找候选，优先直链媒体；
  - 规则级请求头来自 `ext.header`。
- **执行方式**：按配置顺序取前 24 个候选，**并发 4 个**，谁先成功用谁（`buffer_unordered`），单个超时 8s；全失败返回 `tried[]`（每个解析器名称 + 失败原因）。
- **强制解析**：`/api/resolve?parse=<idx>` 只试指定解析器，供前端「换解析」逐个验证。
- 非 `http(s)` 地址（`rtmp://`、`ftp://`、`magnet:` 等）直接返回业务失败与说明。

### 2.5 直播源格式

- 判定：内容含 `#EXTINF` 或以 `#EXTM3U` 开头 → M3U；否则按 TXT。
- **TXT**：`分组名称,#genre#` 切换分组；`频道名,地址1#地址2`；同一频道多地址拆成多条并加 ` (2)` 后缀；非 `http(s)` 保留但 `playable=false`。
- **M3U**：`#EXTINF:...,名称` 取最后一个逗号后的名称；属性 `group-title`、`tvg-logo`；`#EXTGRP:` 补分组；`#EXTVLCOPT:http-user-agent=` / `http-referrer=` 绑定到下一个频道（前端播放时透传给代理）。无分组归入 `默认分组`。
- 分组保持出现顺序（`GroupBuilder`：Vec 记顺序 + HashMap 存频道）。

---

## 3. 总体架构

```mermaid
flowchart LR
  subgraph Client["浏览器 / 电视浏览器 / 手机"]
    UI["内嵌 SPA<br/>index.html + app.js + style.css"]
    HLS["hls.js（本地内嵌）"]
    V["&lt;video&gt;"]
  end

  subgraph Server["tvbox.exe（Rust, axum）"]
    API["REST API 层<br/>/api/home /category /search /detail /resolve"]
    CFG["config.rs<br/>配置加载 · 归一化 · 缓存回退"]
    CMS["cms.rs<br/>MacCMS 适配器"]
    PARSE["parse.rs<br/>解析器并发链"]
    LIVE["live.rs<br/>TXT/M3U 解析"]
    PROXY["proxy.rs<br/>流代理 · m3u8 重写 · 图片代理"]
    CACHE["cache.rs TTL 缓存"]
    DATA[("data/<br/>source.json<br/>config_cache.json")]
  end

  subgraph Upstream["上游"]
    SUB["TVBox 订阅 JSON / 裸 CMS 地址"]
    CMSAPI["CMS API（多站点）"]
    JX["解析器站点"]
    MEDIA["m3u8 / ts / mp4 CDN（带防盗链）"]
    LV["直播源 TXT/M3U"]
    IMG["海报图片"]
  end

  UI -->|fetch /api/*| API
  HLS -->|分片/清单| PROXY
  V --> HLS
  API --> CFG
  API --> CMS --> CMSAPI
  API --> PARSE --> JX
  API --> LIVE --> LV
  API --> PROXY --> MEDIA
  API --> PROXY --> IMG
  CFG --> SUB
  CFG <--> DATA
  API --- CACHE
```

**技术选型**

| 组件 | 选型 | 理由 |
| --- | --- | --- |
| 运行时 | tokio + axum 0.8 | 成熟、轻量；axum 0.8 路由 `/{param}` 语法 |
| HTTP 客户端 | reqwest 0.12，`native-tls` + gzip/brotli/deflate + stream | Windows 走 schannel，不依赖 OpenSSL；Linux/macOS 自动用系统 TLS |
| 序列化/解析 | serde_json + regex + url + html-escape | 配置结构脏，手写 `Value` 遍历比派生更宽容 |
| CLI | clap 4 derive | 子命令 + 参数帮助 |
| CORS | tower-http `CorsLayer::permissive()` | 方便第三方前端/调试直接调 API |
| 前端 | 原生 JS（无构建、无框架） | 单 HTML + 2 个文件，`include_str!` 嵌入二进制；不依赖 npm/Node |
| HLS | hls.js 1.x（624KB，本地 `/static/hls.min.js`） | 离线/局域网可用，不依赖外网 CDN；Safari/部分电视回退原生 HLS |
| Cargo 源 | rsproxy 稀疏索引（`.cargo/config.toml`） | 本机网络下 crates.io 直连 403 |

**代码结构**

```
src/
  main.rs    CLI、启动横幅、优雅退出
  server.rs  AppState、全部 API handler、配置持久化/回退/热加载
  config.rs  ConfigSource、Site/LiveSource/ParseRule/AppConfig、normalize、load_config
  cms.rs     api_with / list_request / home / list / search / detail / parse_sources
  parse.rs   resolve / try_rule / extract_media_url / extract_json_url
  live.rs    fetch_groups / parse_live_text / parse_m3u / parse_txt
  proxy.rs   proxy_handler（m3u8 重写 + 流透传）/ image_handler / build_proxy_url
  httpc.rs   build_client / get_text / valid_header
  cache.rs   TtlCache（Mutex<HashMap>，上限 2048，清理过期）
  error.rs   AppError → {ok:false,error} + HTTP 状态码
  util.rs    clean_jsonc / vstr / field / vint / abs_url / referer_of / strip_html / local_ip
web/         index.html · app.js · style.css · hls.min.js
scripts/     mock_server.py · e2e_check.py · env.sh
configs/     demo.json
```

---

## 4. 后端模块设计

### 4.1 `server.rs`：状态、持久化、路由

**AppState**（`Clone`，字段用 `Arc`）：

| 字段 | 说明 |
| --- | --- |
| `http: reqwest::Client` | 全局共享（连接池 8/host，connect 8s，总 25s，重定向 ≤8） |
| `cfg: Arc<RwLock<Arc<AppConfig>>>` | 读多写少，读时克隆 `Arc` |
| `meta: RwLock<Meta>` | 当前 `source`、`loaded_at`（unix 秒）、`warning`（回退/降级提示） |
| `cache: Arc<TtlCache>` | 列表/搜索/详情/直播频道缓存，配置切换时 `clear()` |
| `data_dir` / `port` | 持久化目录与对外展示端口 |

**配置加载与持久化**

- 来源 `ConfigSource { kind: Url | File | Inline, value }`；CLI 自动判定（`http(s)` → Url，否则转为**绝对路径** File）；`--config` 优先于 `data/source.json` 中保存的来源。
- URL 来源成功加载后：写 `source.json`（当前来源），并把原始文本写入 `config_cache.json`（`{source, raw}`）。
- 若某次启动/热加载 URL 拉取失败：仅当缓存里的 `source` 与当前 URL 完全一致时，用缓存原文重新解析并 `warning = "实时拉取失败（原因），正在使用上次缓存的配置"`；否则报错（CLI 显式 `--config` 失败则退出码 1）。
- 加载失败（非法 JSON、内容不识别）**不修改**现有配置与缓存。
- 每次 `apply` 成功后 `cache.clear()`。

**路由表**

| 路由 | 方法 | 处理函数 |
| --- | --- | --- |
| `/` | GET | `web/index.html`（`no-cache`） |
| `/static/{file}` | GET | 白名单：`app.js` / `style.css` / `hls.min.js`，其余 404 |
| `/api/status` | GET | `status_json` |
| `/api/config` | GET | 配置摘要（sites/lives/parses + source） |
| `/api/config/load` | POST | 热加载（见 §5） |
| `/api/home` | GET | CMS 首页（分类 + 第 1 页） |
| `/api/category` | GET | 分类列表分页 |
| `/api/search` | GET | 聚合搜索 |
| `/api/detail` | GET | 详情 + 线路 + 剧集 |
| `/api/resolve` | GET | 解析/判定播放地址 |
| `/api/proxy` | GET | 播放代理（m3u8 重写 / 流透传） |
| `/api/image` | GET | 海报图片代理 |
| `/api/live` | GET | 直播源列表 |
| `/api/live/channels` | GET | 某直播源的频道分组 |

**统一错误约定**：`AppError { status, msg }` → HTTP 非 2xx + `{ "ok": false, "error": "…" }`。状态码语义：400 参数/不支持、404 未知站点/资源、502 上游失败或超时。**例外**：`/api/resolve` 的"没解析出来"是业务结果，返回 HTTP 200 + `ok:false` + `tried[]`。

### 4.2 `cms.rs`：MacCMS 适配器

```
api_with(api, ext, params)      Url::parse → 保留原 query → append ext → append params（自动编码中文）
request(http, site, params)     get_text(10s) → parse_json_body（容忍 BOM、前后杂字符、JSONP 取 {…}）
list_request(base_params)       ac=videolist → 失败/无 list → ac=list；两者权衡后返回
home / list / search / detail   以上述为基础；detail 额外 ac=detail 回退
parse_sources / parse_episodes  $$$ / # / $ 解析
```

- 超时：单次上游 10s；搜索外层再包 13s `tokio::time::timeout` 兜底。
- `detail` 两次尝试都失败时返回最后一次错误（优先 `msg`、`not_found`）。

### 4.3 `parse.rs`：解析器链

```
resolve(http, url, parses, force):
  url 规范化（// → https://）；非 http(s) → 业务失败
  is_direct_media → ok("直链")
  候选 = force 指定 or 全部（最多取 24 个）
  stream::iter(candidates).map(try_rule).buffer_unordered(4)
  第一个 Ok → 返回 ok + raw_url + via="解析 · 名字" + tried[]
  全部 Err → 返回 ok=false + tried[]（截断到 24）
try_rule(rule, url):
  target = rule.url.trim() + url；8s；附加 rule.headers（经 valid_header 过滤）
  type==1: extract_json_url(body) 失败再 extract_media_url(body)
  else   : extract_media_url(body)
```

- 为什么并发：配置里 `parses` 动辄 10~30 个，串行在失效解析器上会等到天荒地老；并发 4 取最快成功是体验/压力折中。
- 失败原因会回传前端展示（最多 6 条），方便用户判断是解析器挂了还是地址无效。

### 4.4 `proxy.rs`：播放代理与 m3u8 重写

**为什么必须服务端代理**：浏览器 `<video>`/hls.js 无法设置 `Referer`/`User-Agent`（防盗链）；跨域限制；m3u8 里分片/密钥多为相对地址，需要统一改写。于是所有最终播放地址都变成同源 `/api/proxy?url=<enc>&ref=<enc>&ua=<enc>`。

**入参**：`url`（必填，仅 http/https）、`ref`（Referer）、`ua`（覆盖默认 UA）、浏览器传入的 `Range`。

**处理流程**：

1. 发请求（30s 超时，默认 UA，`Accept: */*`，带 ref/range）；得到最终 URL（跟随重定向后）与 Content-Type。
2. 判定"可能是 m3u8"：`content-type` 含 `mpegurl/m3u8`，或路径以 `.m3u8` 结尾，或文本类响应且 `content-length < 2MB`。满足则读文本：
   - 含 `#EXTM3U` 或 `#EXT-X-` → 视为 m3u8，重写后以 `application/vnd.apple.mpegurl`、`no-store` 返回；
   - 否则原样返回文本（保留状态码）。
3. 其余一律**流式透传**（`bytes_stream` → `Body::from_stream`），复制 `Content-Type/Length/Range/Accept-Ranges/Last-Modified/ETag/Cache-Control`，保留上游状态码（如 404 原样返回）。

**m3u8 重写规则**：

- 普通行（分片、子清单）：`abs_url(base, line)` 后替换为代理地址；`base` 用重定向后的最终 URL。
- `#` 行：把形如 `URI="…"` 的属性（`EXT-X-KEY`、`EXT-X-MAP`、`EXT-X-MEDIA`、`EXT-X-PART` 等）逐个替换为代理地址；`data:`、已代理地址不动。
- 重写后的 URL 会**携带原 `ref`/`ua`**，于是子清单/密钥/分片的二次请求仍带同样头。
- 空行丢弃；未知标签原样保留。

**图片代理 `/api/image`**：12s 超时；默认 `Referer` 取图片自身 origin（应对常见防盗链）；限制 `content-length ≤ 10MB` 且响应类型以 `image/` 开头；`Cache-Control: public, max-age=86400` 让浏览器缓存。

### 4.5 `live.rs`

已见 §2.5。`fetch_groups` 18s 超时，`ua` 字段作为请求头。接口返回 `groups[{name, channels[{name,url,logo,playable,ua,referer}]}]`（`ua/referer` 需要给前端透传，故未 `skip`）。

### 4.6 缓存策略（`cache.rs`）

| key | TTL | 写入点 |
| --- | --- | --- |
| `home:{site}` | 120s | `/api/home` |
| `list:{site}:{tid}:{pg}:{f}` | 180s | `/api/category` |
| `search:{wd}:{siteKeys}` | 60s | `/api/search` |
| `detail:{site}:{id}` | 300s | `/api/detail` |
| `live:{sourceId}` | 600s | `/api/live/channels` |

上限 2048 项，超限先清过期（>900s）再整体清空；只缓存成功结果；切换配置即清空。直播取频道失败不写缓存。

---

## 5. HTTP API 设计

所有响应 `Content-Type: application/json`（静态资源除外）；`/api/status`、`/api/config`、`/api/live` 等返回不带 `ok` 字段时视为成功。

### 5.1 `/api/status`

```json
{
  "ok": true, "name": "tvbox-rs", "version": "0.1.0",
  "config": {
    "loaded": true, "label": "https://…/tvbox.json", "kind": "url|file|inline",
    "loaded_at": 1798206335, "warning": "",
    "sites_total": 4, "sites_supported": 3, "lives": 3, "parses": 3, "single_cms": false
  },
  "lan_url": "http://192.168.3.24:9527", "data_dir": "…/data"
}
```

### 5.2 `/api/config`

```json
{
  "source": { "kind": "url", "label": "…", "loaded_at": 1798206335, "warning": "" },
  "single_cms": false,
  "sites": [{ "key":"cms_demo","name":"本地演示 CMS","group":"","kind":"http_cms|unsupported","supported":true,
              "reason":"","api":"http://…/api.php/provide/vod/","searchable":true,"quick_search":true,
              "filterable":false,"hide":false }],
  "lives": [{ "id":"live_0","name":"…","url":"…","epg":"" }],
  "parses": [{ "name":"…","type":0,"url":"…" }]
}
```

### 5.3 `POST /api/config/load`

请求 `{ "url": "https://…" }` 或 `{ "content": "<TVBox JSON 文本>" }`（`content` 若整段是 http 链接则按 URL 处理）。成功返回与 `/api/status` 同结构（多一个 `ok:true`）；失败返回 4xx/5xx + `{ok:false,error}`，**旧配置保持不变**。

### 5.4 内容接口

| 接口 | 参数 | 返回要点 |
| --- | --- | --- |
| `GET /api/home` | `site` | `{site, site_name, categories:[{id,name}], items:[VideoItem], page, pagecount}` |
| `GET /api/category` | `site, tid, pg=1, f?` | `{site, site_name, tid, page, pagecount, items}` |
| `GET /api/search` | `wd, sites?`（逗号分隔 key，缺省=所有支持的 searchable 站点） | `{wd, total, results:[{site, site_name, items, error, took_ms}]}`，按配置站点顺序排序；无站点时带 `note` |
| `GET /api/detail` | `site, id` | `{site, site_name, id, name, pic, remarks, year, area, lang, type_name, score, actor, director, content, time, sources:[{name, episodes:[{name,url}]}]}` |
| `GET /api/live` | — | `{sources:[LiveSource]}` |
| `GET /api/live/channels` | `id` | `{id, name, groups:[{name, channels:[{name,url,logo,playable,ua,referer}]}]}` |

`VideoItem = {id, name, pic, remarks, year, type_name, score}`（字符串，缺省 `""`，前端不处理 null）。

### 5.5 `GET /api/resolve`

参数 `url`（必填）、`parse`（可选，解析器下标，0 起）。

成功：

```json
{ "ok": true, "play_url": "/api/proxy?url=…&ref=…", "raw_url": "https://cdn/…/index.m3u8",
  "via": "直链 | 解析 · Mock网页解析", "tried": [] }
```

失败（HTTP 仍为 200）：

```json
{ "ok": false, "error": "3 个解析器均未解析出播放地址", "raw_url": "https://…/watch/1",
  "tried": [{ "name": "Mock网页解析", "error": "返回内容中没有 m3u8/mp4 地址" }] }
```

`play_url` 由后端直接拼好：`ref = 最终 raw_url 的 origin`（`https://host/` 形式），`ua` 不传（代理用默认 UA）。

### 5.6 `GET /api/proxy` / `GET /api/image`

见 §4.4。`/api/proxy` 失败为 4xx/5xx 纯文本；`/api/image` 失败统一 404，成功返回图片字节与 `image/*`。

---

## 6. 前端设计（`web/`）

### 6.1 路由与页面

hash 路由：`#/home`、`#/search?wd=`、`#/detail?site=&id=`、`#/play?site=&id=&src=&ep=`、`#/live`、`#/fav`、`#/settings`。

| 页面 | 关键行为 |
| --- | --- |
| 首页 | 左侧站点列表（仅 supported 且 `hide=false`）；主区：继续观看 → 分类 chips → 海报网格（每页 6 条示意）→ 翻页；首屏自动聚焦第一张卡片；未加载配置时显示引导卡片 |
| 搜索 | 输入框 + Enter/按钮；结果按站点分组（标题 + 数量），卡片左上角站点徽标；底部 `<details>` 列出失败站点及原因 |
| 详情 | 海报/标题/标签/导演主演/简介/收藏按钮/来源与更新时间；线路 chips + 剧集网格；默认聚焦第一个剧集；切换线路重渲染并保持焦点 |
| 播放 | `#/play` 载入详情 → 打开全屏播放器；视频就绪前显示「正在解析…」/ 错误面板；控制条：上一集 / 播放暂停 / 下一集 / 换解析 / 返回 |
| 直播 | 左：直播源；右：分组 chips + 频道网格（不可播频道置灰并提示）；点击频道打开播放器，底部为「上一频道/下一频道/返回」 |
| 收藏 | localStorage `favs[]`；空态引导 |
| 设置 | 配置 URL 加载 / 粘贴 JSON 加载 / 重新拉取；状态卡片（来源、加载时间、warning、站点统计、电视访问地址）；可用站点列表；不支持站点折叠列表 |

### 6.2 状态与缓存

- `S.status / S.config`：接口结果缓存；`ensureStatus(force)`、`ensureConfig(force)`。
- `S.detailCache = {key, data}`：详情页 → 播放页共享，避免重复请求；切配置时清空。
- `S.view`：首页当前站点视图 `{site, categories, items, page, pagecount, tid, catName}`。
- `S.liveCh = {id, name, groups, gi}`。
- `S.player`：当前播放会话（见 6.4）。
- localStorage（前缀 `tvbox:`）：`site` 上次站点、`history`（最多 60 条，含线路/集数/名称/海报）、`favs`。

### 6.3 遥控器空间导航

- 所有可聚焦元素带 `.f` 类（卡片是 `div.f[tabindex=0]`，原生按钮直接带 `.f`）。
- `focusables()`：在 `#player`（播放器打开时）或 `document` 中取 `.f`，过滤 `disabled`、`offsetParent === null`（隐藏）、不在当前作用域的元素。
- `moveFocus(dir)`：取当前焦点 rect 中心，筛出该方向上的候选（带 6px 容差），评分 `主轴距离 + 2.4 × 副轴中心偏移`，取最小；焦点平移后 `focus` + `scrollIntoView({block:'nearest', behavior:'smooth'})`。无候选则不处理（允许浏览器默认）。
- 键盘约定：方向键导航；`Enter`/`Space` 对 `div.f` 手动触发 `click()`（原生按钮/链接交给浏览器，避免双触发）；输入框内只处理 `Enter`、`Escape`（失焦）与 `↓`（进入下方内容）；`Backspace` 非首页时 `history.back()`；`Escape` 播放器内关闭。
- 焦点样式：`:focus` 3px 金色描边（outline）+ 外发光，卡片额外上浮 3px。

### 6.4 播放器状态机

```
openVodPlayer(d, srcIdx, epIdx)          playChannel(idx)
  S.player = {kind:'vod', d, srcIdx,      S.player = {kind:'live', idx, rawUrl}
              epIdx, rawUrl, parseTry}      showPlayer(...)
  pushHistory(); history.replaceState     attachAndPlay(proxyUrl, ch.url)
  showPlayer(...) ; resolveAndPlay()
        │
        ▼
resolveAndPlay: GET /api/resolve[&parse=i]
  ok  → setPlayerSub(subBase + " · " + via) → attachAndPlay(play_url, raw_url)
  !ok → showPlayerError(error, tried)
        │
        ▼
attachAndPlay(playUrl, rawUrl):
  raw 含 m3u8 且 Hls.isSupported → new Hls(...)，loadSource(playUrl)，attachMedia(video)
     ERROR(fatal): NETWORK_ERROR→startLoad 重试≤2；MEDIA_ERROR→recoverMediaError 重试≤2；其余→错误面板
     MANIFEST_PARSED → video.play()
  否则 Safari 原生 HLS → video.src
  否则（mp4 等）→ video.src + play()
```

- **切集/连播**：`ended` → `openVodPlayer(..., epIdx+1)`；`history.replaceState` 同步地址栏（不增加历史记录）。
- **关闭**：销毁 hls.js、暂停、清 `src`、隐藏遮罩；VOD 用 `replaceState(hashFor('detail'))` + `renderRoute()` 回详情（Back 不回到播放页）；直播调用 `onClose` 重渲染频道列表并聚焦原频道。
- **换解析**：`parseTry` 循环：`null(自动) → 0 → 1 … → 末尾 → null`；每次调用 `resolveAndPlay`，期间视频保留到新地址就绪再切换。
- **直播**：频道 URL 直接走 `/api/proxy`（带频道级 `ref/ua`）；`playable=false` 的频道点击仅提示；上下频道重新 `playChannel`。
- **错误呈现**：`#player-msg` 覆盖层：解析中（spinner）、无法播放（原因 + tried 列表 + 提示「换解析」）、HLS 致命错误、video error 兜底。

### 6.5 兼容性约定

- 不使用可选链 `?.`、空值合并 `??` 等较新语法，降低老旧电视浏览器（Chrome 60~70 内核）报错概率；
- 不依赖任何构建工具，`app.js` / `style.css` / `hls.min.js` 由 `include_str!` 打进二进制；
- 鼠标/触屏/键盘/遥控器共用一套 `[data-act]` 事件委托，无框架状态管理。

---

## 7. 关键时序

**点播：**

```mermaid
sequenceDiagram
  participant U as 前端
  participant S as tvbox 服务
  participant P as 解析器站点
  participant C as 播放 CDN
  U->>S: GET /api/detail?site&id
  S-->>U: 详情 + sources(线路/剧集 URL)
  U->>S: GET /api/resolve?url=网页地址
  S->>P: 并发 GET rule.url + url (×4)
  P-->>S: 含 m3u8 的 HTML/JSON
  S-->>U: {ok, play_url:/api/proxy?…, raw_url, via}
  U->>S: GET /api/proxy?url=index.m3u8&ref=origin
  S->>C: GET index.m3u8 (Referer/UA)
  C-->>S: m3u8 原文
  S-->>U: 重写后的 m3u8（分片/密钥→代理）
  U->>S: GET /api/proxy?url=seg.ts&ref=…
  S->>C: GET seg.ts
  C-->>S: 字节流（Range 透传）
  S-->>U: 流式响应 → hls.js → video
```

**配置加载：** `URL` → 抓取原文 → `clean_jsonc` → JSON 解析 → 判定（TVBox 配置 / 裸 CMS 响应合成 / 报错）→ `normalize` → 应用 + 写 `source.json` / `config_cache.json` + 清缓存。

---

## 8. 设计决策记录（ADR）

| # | 决策 | 理由 / 备选与代价 |
| --- | --- | --- |
| 1 | v0.1 只做 HTTP CMS 驱动，不执行 JAR/JS | 执行 JVM 需要外部运行时或 JNI，与"单二进制"目标冲突；按 `api` 形态判定最稳，不依赖各家 `type` 语义；代价是覆盖率受限于配置里直连 CMS 的比例 → 由"裸 CMS 地址即可当配置"+#13 路线图补足 |
| 2 | 所有播放统一走服务端代理并重写 m3u8 | 浏览器无法设置 Referer/UA、且跨域；重写相对地址/KEY URI 才能稳定播放；代价是流量经本机（局域网无压力），长视频/直播对单连接有一定吞吐要求（流式透传，不落盘） |
| 3 | 前端与 hls.js 用 `include_str!` 内嵌 | 单文件分发、无需 Node/构建、离线局域网可用；代价是改前端需重新编译（release 约 1 分钟） |
| 4 | `reqwest` 选 `native-tls` | Windows gnu 工具链无 OpenSSL；schannel 天然可用；Linux/macOS 用系统 TLS；代价是不同平台 TLS 行为略有差异（v0.1 不影响功能） |
| 5 | 持久化用 JSON 文件而非 SQLite | v0.1 只需保存"当前配置来源 + 上次原文"；历史/收藏留在浏览器 localStorage；避免为小状态引入数据库与迁移 |
| 6 | `/api/resolve` 业务失败返回 HTTP 200 + `ok:false` | 前端需要拿到 `tried[]` 展示和"换解析"；若用非 2xx 会和网络错误混淆；HTTP 错误只表示请求本身有问题 |
| 7 | 解析器并发 4 路取最快成功 | 配置常有 10~30 个解析器且不少已失效；串行体验差；并发过高对解析站不友好；失败列表用于排障 |
| 8 | 支持把裸 CMS 地址当配置 | 大幅降低上手门槛：任意苹果 CMS 接口直接可用，不必先找现成 TVBox 订阅 |
| 9 | 站点支持性**判定并暴露原因** | 不做"静默丢弃"：设置页列出不支持站点及 `reason`，避免用户误以为配置没生效 |
| 10 | 配置来源保存规则 | 优先 `--config`，否则 `source.json`；URL 失败自动回退 `config_cache.json`（仅同 URL）；加载失败不覆盖旧配置 |

---

## 9. 安全与合规

- **默认绑定 `0.0.0.0`** 是为了局域网电视/手机可直接访问；服务**无鉴权**且内置通用代理（`/api/proxy` 可请求任意 http/https 地址），**只应在可信局域网使用**，不要做端口映射/公网暴露；仅本机使用请加 `--host 127.0.0.1`。
- 代理与图片代理只允许 `http/https`，拒绝 `file:` 等协议；静态路由白名单防路径穿越。
- 来自配置的自定义 Header 经 `valid_header` 校验（合法 HeaderName + HeaderValue），防止脏数据导致请求构造失败或头注入。
- 图片响应体上限 10MB、m3u8 文本判定上限 2MB，避免误把大文件读入内存（其余流式）。
- 配置/响应文本仅用于解析展示；前端所有动态内容经 `esc()` HTML 转义，属性同样转义。
- **合规**：项目不内置任何影视/直播源；`configs/demo.json` 仅含 iptv-org 公开频道列表；用户需自行确保所填配置与内容合法。

---

## 10. 测试与验证

1. **单元测试**（`cargo test`，13 项）：JSONC 清洗、直链判定、URL join、配置归一化（重复 key / csp 标记 / lives.urls）、裸 CMS 合成、剧集与线路解析、CMS URL 构造（中文编码）、HTML 转义 m3u8 提取、JSON 解析器路径、m3u8 重写（相对/绝对/KEY URI）、TXT/M3U 直播解析。
2. **端到端**（`scripts/mock_server.py` + `scripts/e2e_check.py`，**67 项断言全过**）：见 README「自测」。覆盖成功/失败/边界/状态码/缓存外行为/配置热加载/非法配置不破坏旧配置。
3. **真实网络验证**：
   - iptv-org 中国 M3U（HTTPS，2026-12-25）：28 分组 / 165 频道解析成功；
   - Apple BipBop HLS：主清单 → 子清单（308 行 → 100 分片）→ 分片（video/mp4）三级代理全通；
   - ABN China 直播 m3u8 代理成功重写；失效源（如过期 IPTV 频道）正确返回 502。
4. **界面验证**：Edge 159 无头模式截图检查 首页 / 搜索 / 详情 / 直播 / 设置 / 播放页；确认播放页 hls.js 解析 mock m3u8 并显示时长（20s）。
5. **构建/运行验证**：`cargo build --release`（thin LTO，约 59s，产物 7.9MB）；`objdump -p` 确认仅依赖系统 DLL；在清空 PATH 的环境下 `--help` 正常运行。

---

## 11. 已知限制（v0.1）

| 类别 | 限制 | 影响/备注 |
| --- | --- | --- |
| 站点驱动 | 不支持 `csp_*`/JAR/drpy 站点 | 设置页列出原因；可用站点取决于配置里 HTTP CMS 的比例 |
| CMS 协议 | 仅 MacCMS v10 风格 JSON；GBK/GB2312 响应按 UTF-8 有损解码 | 少数老站中文会乱码 |
| 筛选 | `filters` 定义与 `f=` 参数未做 UI，仅透传 `f` | 分类页只有分页 |
| 推荐 | 无豆瓣推荐/热播榜 | 首页为"各站点最新" |
| 播放 | HLS 仅 m3u8；`.mpd`/flv 直链依赖浏览器能力；`flv` 需后端代理但无 flv.js；有 DRM/加密私有协议不支持 | m3u8 AES-128 可播（KEY 已重写） |
| 解析 | 仅 type 0/1 两类；不做 WebView 嗅探；按 flag 路由未实现；只取第一个匹到的媒体地址 | 部分站点需专用解析或 `flag` 匹配 |
| 直播 | 无 EPG、无台标兜底、无"同一频道多源自动换源"、无收藏 | 频道列表和换台可用 |
| 播放进度 | 只记录看到第几集，不记录秒数（无断点续播） | 可后续加 `timeupdate` 节流上报/本地存 |
| 服务 | 无鉴权、无 HTTPS、单实例内存缓存、无速率限制 | 仅限可信内网；重启缓存清空 |
| 前端 | 无分页搜索（每站只取第 1 页）、无结果去重合并 | 搜索第一页通常够用 |
| 数据 | 配置持久化是单份；无多订阅切换/定时更新 | 可手工换 URL |

---

## 12. 路线图与后续迭代方式

**迭代约定（配合用户需求）**：
1. 新需求先落到本文档：更新对应章节 + 追加 ADR + 在 §14 变更记录写一行；
2. 实现后补 `cargo test` / `e2e_check.py` 用例；接口变化同步更新 §5；
3. 程序版本与文档版本递增；对外交付文件按约定保留旧版（`xxxV2`、`V3`…），不覆盖。

**候选路线（按优先级，待需求确认）**：

- **v0.2 体验向（低成本、收益直接）**
  - 播放进度续播（本地记录秒数）；搜索每站多页；详情页筛选 UI（`filters` → `f=`）；
  - 直播：EPG 显示、频道收藏、同频道多源切换；收藏/历史导出导入；
  - 缓存落盘、配置定时刷新；`/api/health` + 简单访问令牌（`?token=` / Header）。
- **v0.3 兼容性向（扩大可用站点）**
  - 内置常用 `csp` 逻辑的 Rust 原生重写：如 `csp_Douban`（豆瓣推荐/分类/搜索，公开 API）、`csp_AppysV2`、360kan 等常见源；
  - 解析器按 `flag` 优先路由；type 2/更高版本解析器兼容；WebView 式嗅探（可选无头浏览器，或服务端 regex 加强）；
  - 多配置档案与快速切换、订阅自动更新。
- **v0.4 平台与分发**
  - Docker 镜像 / Linux 服务；Tauri 或 Android 壳（WebView + 内嵌服务）方便直接装电视；DLNA 投屏；下载与离线缓存。
- **长期（谨慎评估）**
  - 兼容 JAR 爬虫：JVM sidecar（外部 java 进程 + 本地 RPC）或 Graal 静态编译原型；QuickJS（rquickjs）运行 drpy 类 JS 爬虫。

---

## 13. 构建与运行环境（本机）

| 项 | 值 |
| --- | --- |
| Rust | 1.101.0（2026-12-22），`stable-x86_64-pc-windows-gnu`，`RUSTUP_HOME=~/.rustup`，`CARGO_HOME=~/.cargo`（通过 rsproxy 安装） |
| 链接器 | MinGW-w64 gcc 16.2.0，位于项目上级 `.tools/mingw64/bin`（从清华 MSYS2 镜像获取，仅编译需要） |
| Cargo 源 | `tvbox-rs/.cargo/config.toml`：`sparse+https://rsproxy.cn/index/` |
| 构建命令 | `source scripts/env.sh && cargo build --release` |
| 产物 | `target/release/tvbox.exe`（已复制到 `bin/tvbox.exe`） |
| 运行时依赖 | 仅 Windows 系统 DLL（kernel32/crypt32/secur32/ws2_32/msvcrt/…）；无需 gcc、Node、Python |
| 前端依赖 | 无（hls.js 本地文件随二进制内嵌） |
| 数据文件 | `data/source.json`、`data/config_cache.json` |

---

## 14. 变更记录

| 文档版本 | 日期 | 程序版本 | 变更 |
| --- | --- | --- | --- |
| v1 | 2026-12-25 | 0.1.0 | 初版：完成配置解析 / MacCMS 适配 / 解析器链 / 播放与图片代理（含 m3u8 重写）/ 直播 / 内嵌 Web 播放器 / 单元与 e2e 测试 / 真实源验证 |
