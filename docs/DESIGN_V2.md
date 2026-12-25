# TVBox·RS 设计文档

- 文档版本：**v2**（2026-12-25；v1 见 `docs/DESIGN.md`，保留不覆盖）
- 对应程序版本：**0.2.0**
- 代码位置：`tvbox-rs/`（Rust 2021，单 crate）
- 维护约定：后续每次随需求迭代更新本文档；交付文件出新版时保留旧版并按 `xxxV2` 递增命名。

**v2 相对 v1 的变化**：新增「原生桌面客户端」（§5）——默认以 **原生窗口**（egui 自绘界面 + libmpv 嵌入子窗口播放）运行，不再依赖浏览器；v1 的「本地 HTTP 服务 + 同源 Web 播放器」完整保留，作为 `--web` 模式（`bin/tvbox.exe --web`），供电视/手机/局域网浏览器访问。内核（配置 / CMS / 解析器 / 直链判定 / 直播 / 代理）两个前端共用，未改动语义。

---

## 1. 背景与目标

TVBox 是 Android 上流行的影视聚合客户端，它的本质不是"播放器"，而是一套 **由配置驱动的聚合内核**：

1. 读取一份 JSON 订阅配置（`sites` 站点、`lives` 直播源、`parses` 解析器）；
2. 对站点做 首页/分类/搜索/详情；
3. 把详情里的播放地址（直链或网页）变成可播放的流（直链直接播，网页走解析器）；
4. 附带直播（TXT/M3U 频道列表）。

**本项目目标**：用 Rust 重写这套内核，提供可直接在电脑上双击运行的客户端；单二进制 + 一个播放库 DLL，零安装。

**v0.1 交付**：本地 HTTP 服务（axum）+ 内嵌 SPA（hls.js）+ 局域网浏览器访问（`--web` 模式的前身）。

**v0.2 目标（本次）**：用户反馈"为什么是在浏览器里看效果，不是在自己的界面"，明确要求 **纯原生 Rust 界面 + libmpv**，不再用浏览器窗口承载界面/播放。因此：

- 默认启动即打开原生窗口（标题 `TVBox·RS`，1280×720，可全屏）；
- 界面完全由 egui 自绘（深色电视风格：顶栏 5 个标签 + 卡片/芯片/按钮/焦点环）；
- 视频由 libmpv 解码渲染到嵌入主窗口的子窗口（D3D11 GPU 渲染，支持硬解）；
- 网络请求仍复用内核（tokio + reqwest），在后台线程执行，结果通过消息通道回到 UI 线程；
- 浏览器/局域网模式保留为 `--web`（无界面/无播放库 DLL 也能跑）。

**非目标**：
- 不做 Android APK 或复刻 TVBox 的 Android UI；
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
| `parses[].ext.header` | 抽成请求头列表；`ext.flag` 暂存（未做按 flag 路由） |
| 配置顶层没有任何 `sites/lives/parses/spider`，但像 CMS 响应（有 `code/list/class`） | 当作"裸 CMS 接口地址"：合成 `{sites:[{key:"cms", name:"苹果CMS接口", api: 原 API 去掉 query}]}` |

### 2.2 站点类型与支持边界

TVBox 社区里站点 `type` 的语义随分支而异，但 **`api` 的形态** 是最可靠的分流依据，因此按 `api` 判定驱动：

| `api` 形态 | 归类 | 处理 |
| --- | --- | --- |
| `http://` / `https://` 开头 | `SiteKind::HttpCms` | ✅ 内置 MacCMS v10 适配器 |
| `csp_xxx`、`csp_X`、空串等 | `SiteKind::Unsupported` | ⛔ 标记 `supported:false`，记录 `reason`，界面（原生设置页 / Web 设置页）明确展示 |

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
- **强制解析**：只试指定解析器（Web：`/api/resolve?parse=<idx>`；原生播放器「换解析」直接调用 `parse::resolve` 的 `force` 参数），供用户逐个验证。

### 2.5 直播源格式

- 判定：内容含 `#EXTINF` 或以 `#EXTM3U` 开头 → M3U；否则按 TXT。
- **TXT**：`分组名称,#genre#` 切换分组；`频道名,地址1#地址2`；同一频道多地址拆成多条并加 ` (2)` 后缀；非 `http(s)` 保留但 `playable=false`。
- **M3U**：`#EXTINF:...,名称` 取最后一个逗号后的名称；属性 `group-title`、`tvg-logo`；`#EXTGRP:` 补分组；`#EXTVLCOPT:http-user-agent=` / `http-referrer=` 绑定到下一个频道（播放时作为 UA/Referer 透传）。无分组归入 `默认分组`。
- 分组保持出现顺序（`GroupBuilder`：Vec 记顺序 + HashMap 存频道）。

---

## 3. 总体架构

v0.2 起程序有 **两个前端、一套内核**：

```mermaid
flowchart LR
  subgraph Native["原生模式（默认）tvbox.exe"]
    UI["egui 自绘界面<br/>顶栏/首页/详情/搜索/直播/收藏/设置"]
    FOCUS["空间焦点系统<br/>Focus / 落地规则 / 按键"]
    PLY["播放状态机 player.rs<br/>Resolving→Starting→Playing/Failed"]
    MPV["mpv.rs<br/>libmpv-2.dll 动态加载"]
    WIN["win.rs<br/>视频子窗口 HWND"]
    IMG["图片抓取 image 0.25<br/>→ egui 纹理"]
    ND[("data/native.json<br/>last_site/favs/history/volume")]
    UI --- FOCUS
    UI --> PLY --> MPV
    PLY --> WIN
    WIN --- MPV
    UI --> IMG
    UI <--> ND
  end

  subgraph Web["--web 模式（v0.1 行为保留）"]
    SPA["内嵌 SPA<br/>index.html + app.js + style.css"]
    HLS["hls.js（内嵌）"]
    V["&lt;video&gt;"]
    SPA --> HLS --> V
  end

  subgraph Core["共享内核（tokio 运行时）"]
    API["axum REST 路由<br/>（仅 --web 监听端口）"]
    CFG["config.rs 配置加载/归一化/缓存回退"]
    CMS["cms.rs MacCMS 适配器"]
    PARSE["parse.rs 解析器并发链"]
    LIVE["live.rs TXT/M3U 直播解析"]
    PROXY["proxy.rs 流代理 / m3u8 重写 / 图片代理"]
    CACHE["cache.rs TTL 缓存"]
    CORE[("data/<br/>source.json · config_cache.json")]
  end

  subgraph Up["上游"]
    SUB["TVBox 订阅 / 裸 CMS 地址"]
    CMSAPI["CMS API"]
    JX["解析器站"]
    MEDIA["m3u8 / ts / mp4 / 图片 CDN"]
    LV["直播源"]
  end

  UI -->|tokio 后台任务 + mpsc| CORE
  SPA -->|fetch /api/*| API
  API --> CFG & CMS & PARSE & LIVE & PROXY
  CFG --> SUB
  CMS --> CMSAPI
  PARSE --> JX
  LIVE --> LV
  PROXY --> MEDIA
  CFG <--> CORE
  API --- CACHE
  MPV -->|HTTP（user-agent / referrer）| MEDIA
  MPV --> LV
```

**技术选型**

| 组件 | 选型 | 理由 |
| --- | --- | --- |
| 运行时 | tokio（多线程）+ axum 0.8（仅 `--web`） | 成熟、轻量；原生模式下 tokio 作为后台任务运行时，不监听端口 |
| HTTP 客户端 | reqwest 0.12，`native-tls` + gzip/brotli/deflate + stream | Windows 走 schannel，不依赖 OpenSSL |
| 序列化/解析 | serde_json + regex + url + html-escape | 配置结构脏，手写 `Value` 遍历比派生更宽容 |
| CLI | clap 4 derive | 参数 + `probe` 子命令 |
| 原生界面 | eframe / egui 0.29.1（glow 后端、default_fonts），winit 0.30.13 | 纯 Rust 自绘、无系统 WebView / 无浏览器；即时模式适合高频状态刷新与自定义电视风格 |
| 播放 | libmpv（动态加载 `libmpv-2.dll`） | 解码/渲染/网络/字幕/硬解全在 mpv 内完成；C API 稳定；LGPL 可动态链接分发 |
| 系统调用 | windows-sys 0.59（Windows 目标） | 找 DLL、创建/同步视频子窗口、GDI 擦背景 |
| 图片 | image 0.25（png/jpeg/webp）→ 缩略 → 纹理 | 纯 Rust 解码，带 Referer、超时与大小限制 |
| 窗口句柄 | raw-window-handle 0.6 | 从 `eframe::Frame` 取 Win32 `HWND` |
| Web 前端 | 原生 JS + hls.js（`include_str!` 内嵌） | `--web` 模式继续可用，无需 Node |
| Cargo 源 | rsproxy 稀疏索引（`.cargo/config.toml`） | 本机网络下 crates.io 直连 403 |

**代码结构**

```
src/
  main.rs        CLI、tokio runtime 创建、配置引导、模式分发（默认原生 / --web）
  server.rs      AppState、全部 API handler、配置持久化/回退/热加载（--web 与原生共用 AppState）
  config.rs      ConfigSource、Site/LiveSource/ParseRule/AppConfig、normalize、load_config
  cms.rs         api_with / list_request / home / list / search / detail / parse_sources
  parse.rs       resolve / try_rule / extract_media_url / extract_json_url
  live.rs        fetch_groups / parse_live_text / parse_m3u / parse_txt
  proxy.rs       proxy_handler（m3u8 重写 + 流透传）/ image_handler / build_proxy_url
  httpc.rs       build_client / get_text / valid_header
  cache.rs       TtlCache
  error.rs       AppError → {ok:false,error} + HTTP 状态码
  util.rs        clean_jsonc / vstr / field / vint / abs_url / referer_of / strip_html / local_ip / DEFAULT_UA
  mpv.rs         libmpv 动态加载与安全封装：Mpv、MpvEvent、spawn_event_thread
  win.rs         Win32：子窗口类 TvboxVideoHost 创建/定位/显隐/销毁
  gui/
    mod.rs       App 状态、消息循环、路由、事件处理、顶栏、落地规则、图片抓取
    theme.rs     颜色/字体/绘制工具、Act、Focus 空间焦点系统（含单测）
    views.rs     7 个页面的自绘视图
    player.rs    播放器状态机、按键、按钮条、错误卡片、mpv 事件处理
web/             index.html · app.js · style.css · hls.min.js（--web 模式）
scripts/         mock_server.py · e2e_check.py · env.sh
configs/         demo.json
bin/             tvbox.exe · libmpv-2.dll · data/
```

---

## 4. 内核模块设计

### 4.1 `server.rs`：状态、持久化、路由

**AppState**（`Clone`，字段用 `Arc`；原生与 `--web` 共用同一套）：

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
- 原生模式下，设置页的「加载新配置」同样走 `server::load_and_apply`，成功后 `App::refresh_cfg()` 刷新界面用的站点/直播源列表并重载首页。

**路由表（仅 `--web` 模式监听端口）**

| 路由 | 方法 | 处理函数 |
| --- | --- | --- |
| `/` | GET | `web/index.html`（`no-cache`） |
| `/static/{file}` | GET | 白名单：`app.js` / `style.css` / `hls.min.js`，其余 404 |
| `/api/status` | GET | `status_json` |
| `/api/config` | GET | 配置摘要（sites/lives/parses + source） |
| `/api/config/load` | POST | 热加载（见 §6.3） |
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

原生播放器直接调用 `parse::resolve`（不经过本机 HTTP），`force = Some(i)` 对应「换解析」。

### 4.4 `proxy.rs`：播放代理与 m3u8 重写（`--web` 用）

**为什么 Web 模式必须服务端代理**：浏览器 `<video>`/hls.js 无法设置 `Referer`/`User-Agent`；跨域限制；m3u8 分片/密钥多为相对地址。所有最终播放地址变成同源 `/api/proxy?url=<enc>&ref=<enc>&ua=<enc>`。

**入参**：`url`（必填，仅 http/https）、`ref`（Referer）、`ua`（覆盖默认 UA）、浏览器传入的 `Range`。

**处理流程**：

1. 发请求（30s 超时，默认 UA，`Accept: */*`，带 ref/range）；得到最终 URL（跟随重定向后）与 Content-Type。
2. 判定"可能是 m3u8"：`content-type` 含 `mpegurl/m3u8`，或路径以 `.m3u8` 结尾，或文本类响应且 `content-length < 2MB`。满足则读文本：
   - 含 `#EXTM3U` 或 `#EXT-X-` → 视为 m3u8，重写后以 `application/vnd.apple.mpegurl`、`no-store` 返回；
   - 否则原样返回文本（保留状态码）。
3. 其余一律**流式透传**（`bytes_stream` → `Body::from_stream`），复制 `Content-Type/Length/Range/Accept-Ranges/Last-Modified/ETag/Cache-Control`，保留上游状态码。

**m3u8 重写规则**：普通行（分片、子清单）`abs_url` 后替换为代理地址（base 用重定向后的最终 URL）；`#` 行中 `URI="…"` 属性（`EXT-X-KEY`/`EXT-X-MAP`/`EXT-X-MEDIA`/`EXT-X-PART` 等）逐个替换；重写后的 URL 携带原 `ref`/`ua`；`data:` 与已代理地址不动。

**图片代理 `/api/image`**：12s 超时；默认 `Referer` 取图片自身 origin；`content-length ≤ 10MB` 且类型以 `image/` 开头；`Cache-Control: public, max-age=86400`。

> 原生模式不经过代理：mpv 自己直连 CDN，用 `user-agent`/`referrer` 属性带请求头（见 §5.4）。

### 4.5 `live.rs`

已见 §2.5。`fetch_groups` 18s 超时，`ua` 字段作为请求头。原生界面直接调 `live::fetch_groups` 取分组。

### 4.6 缓存策略（`cache.rs`）

| key | TTL | 写入点 |
| --- | --- | --- |
| `home:{site}` | 120s | `/api/home` |
| `list:{site}:{tid}:{pg}:{f}` | 180s | `/api/category` |
| `search:{wd}:{siteKeys}` | 60s | `/api/search` |
| `detail:{site}:{id}` | 300s | `/api/detail` |
| `live:{sourceId}` | 600s | `/api/live/channels` |

上限 2048 项；只缓存成功结果；切换配置即清空。**原生模式**不经过 HTTP 层缓存（界面自身按需请求：首页/列表/搜索/详情/直播直接调 `cms::*` / `live::*`，图片有独立的内存纹理缓存，最多约 420 张，超出清理；重进页面即重新请求，保证数据新鲜）。

---

## 5. 原生桌面客户端（v0.2 新增）

### 5.1 进程、线程与消息模型

```
主线程（winit 事件循环 + egui 每帧 update）
 ├─ 输入：egui 事件（按键 / 文本 / 点击）；方向键走自建 Focus 空间导航
 ├─ 绘制：顶栏 + 当前页面（egui 自绘）→ 播放器覆盖层（egui::Area）
 ├─ 同步视频子窗口矩形/显隐（每帧）
 └─ 消费 mpsc 消息（网络结果 / mpv 事件 / 图片解码结果）
后台 tokio 多线程运行时
 ├─ 首页/列表/详情/搜索（join_all + 20s 超时）/直播频道/配置加载/图片抓取
 └─ 结果统一 tx.send(Msg::…)；UI 每帧 rx.try_recv() 排空
mpv 事件线程（每个播放会话一个）
 └─ wait_event(0.25s) → Msg::Mpv(MpvEvent) → 状态机
```

- `App` 持有 `rt: tokio::runtime::Runtime`；所有异步任务 `rt.spawn(async { ... tx.send(...) })`。
- 搜索用 `futures::future::join_all` 并发全部可用站点，每个站点各自 `crate::cms::search`，总超时 20s。
- 消息枚举 `Msg`：`ConfigDone` / `Home` / `List` / `Detail` / `Search` / `Live` / `Resolved{seq,out}` / `Image` / `Mpv`。带 `seq` 的请求丢弃过期结果（例如换了站点/搜索词后旧结果到达）。
- 页面加载状态 `Load { Idle, Loading, Done, Err(String) }`：`Idle` 表示尚未发起，`Done` 表示成功但数据在其它字段，视图用 `match` 三支渲染（loading/err/内容）。**v0.2 踩坑**：早期把成功状态复用为 `Idle`，导致视图永远显示「正在加载」——所以显式区分 `Done`。
- 每帧结尾 `ctx.request_repaint_after(80ms)`：即使无输入也按 ~12fps 轮询 mpv 进度/时间；有输入或消息时立即重绘。

### 5.2 启动流程与命令行

```
tvbox.exe [--config <url|file>] [--data-dir data] [--port 9527] [--host 0.0.0.0] [--web]
tvbox.exe probe <config>
```

1. 初始化日志（`RUST_LOG`，默认 `warn,tvbox=info`）、解析 CLI；
2. 创建 tokio 运行时与 `reqwest::Client`；
3. `probe` 子命令：只加载配置并打印摘要后退出；
4. 创建数据目录与 `AppState`；按 `--config` > `data/source.json` 加载配置（显式失败退出码 1）；
5. `--web` → `rt.block_on(run_web(...))` 监听端口；**否则（默认）→ `gui::run(rt, state, data_dir)`** 打开原生窗口。

窗口：标题 `TVBox·RS`，内尺寸 1280×720，最小 960×600，垂直同步；`F` 可在任意界面/播放器内切换全屏（`ViewportCommand::Fullscreen`，还原回原窗口大小）。

启动失败提示：如 `libmpv-2.dll` 缺失导致初始化播放失败，会在播放器错误卡片里显示原因，并在主流程 stderr 提示「可以改用 `tvbox --web`」。

### 5.3 egui 界面结构

- `theme.rs`：颜色常量（`BG/PANEL/CARD/CARD_HI/TEXT/DIM/FAINT/ACCENT/ACCENT_DEEP/OK/BAD/LINE`、`TOP_H=58`）；中文字体从 `%WINDIR%\Fonts\Deng.ttf`（回退 simhei/msyh/simsun/Noto）加载为 `FontData::from_owned` 插入 `Proportional` 首位；深色 `Visuals`；绘制工具：`truncate`（按字符宽度截断 + 省略号）、`text/text_c/wrapped`（手写折行，按最大行数截断）、`panel_box/draw_chip/draw_button/draw_poster/tag`、`focus_cell`（`allocate_exact_size(Sense::click)` + 登记焦点）。
- `views.rs`：流式布局 `Flow`（按宽度换行的网格/芯片组）；7 个页面：

| 页面 | 关键内容 |
| --- | --- |
| 首页 Home | 无站点时引导卡片（去设置）；站点芯片（多站点时）；「继续观看」横向卡片（取 local history 前若干条，显示看到第几集）；「分类」芯片；「推荐」网格（站点首页 items，调 `cms::home`） |
| 列表 List | 返回按钮；标题（分类名）；影片网格；页码；上一页/下一页 |
| 详情 Detail | 返回；封面 196×286（图片代理抓取，失败用首字占位）；标题 26 号；元信息（年份/地区/类型/评分/演员/导演）；简介最多 5 行；「线路」芯片（>1 条时显示）；「剧集」芯片（最多 600，当前集前缀 ▶）；「▶ 立即播放」主按钮；「☆ 收藏 / ★ 已收藏」；底部小字说明 |
| 搜索 Search | `TextEdit`（id `tvbox_search_input`，回车搜索/Esc 退出输入）+「搜索」按钮；状态行（加载中 / 共找到 N 条来自 M 个站点 / 错误）；结果网格带站点角标；未搜索时给建议文案 |
| 直播 Live | 多直播源时的源芯片；左侧分组列表（196px，当前分组高亮）；右侧频道芯片（`horizontal_wrapped`，无地址频道灰化）；加载/错误/空态 |
| 收藏 Fav | 空态卡片或网格；选中项 `Delete` 键移除；`Enter` 进详情 |
| 设置 Settings | 当前配置卡片（来源标签/加载时间/统计/warning）；「加载新配置」输入框（id `tvbox_settings_input`）+「加载」按钮；站点支持列表（✓/✗ + 原因）；页脚版本与数据目录 |

- 顶栏：品牌 `TVBox·RS`；5 个标签（首页/搜索/直播/收藏/设置，焦点环 + 当前页高亮）；右侧站点数/当前站点与时钟（每 0.5s 刷新）。
- Toast：底部居中，2.6s 自动消失（如「已收藏」「已移除收藏」「请先输入要搜索的片名」「该影片没有可播放线路」）。
- 字体渲染走 egui 默认字体管线 + 中文字体回退；测试中 2× DPI 下窗口逻辑尺寸 1280×720、物理 2586×1511，界面与文字清晰无错位。

### 5.4 libmpv 动态加载（`mpv.rs`）

**不编译期链接**：运行时 `LoadLibraryW` 找 `libmpv-2.dll`，`GetProcAddress` 取函数表。查找顺序：`tvbox.exe` 同目录 → `mpv/` → `bin/` → `dll/` 子目录。找不到时返回错误「未找到 libmpv-2.dll（请放到 tvbox.exe 同目录）」。

**函数表 `Lib`**：`mpv_create / mpv_set_option_string / mpv_set_option / mpv_initialize / mpv_terminate_destroy / mpv_command / mpv_set_property_string / mpv_get_property_string / mpv_get_property / mpv_free / mpv_wait_event / mpv_request_log_messages / mpv_error_string`。

**初始化顺序**（关键）：

1. `mpv_create`；
2. `mpv_set_option_string` 设置：`terminal=no, config=no, load-scripts=no, input-default-bindings=no, input-vo-keyboard=no, osc=no, osd-level=0, keep-open=no, idle=yes, hwdec=auto-safe, vo=gpu, cache=yes, user-agent=<默认UA>, referrer="", user-data=TVBox-RS, title=TVBox-RS, msg-level=all=warn, sub-auto=no, sid=no, ytdl=no, audio-client-name=TVBox-RS, volume=100, volume-max=130, screenshot-directory=""`；
   - 排障：环境变量 `TVBOX_MPV_LOG=<路径>` → 追加 `log-file` 并 `msg-level=all=v`；
3. **`wid` 必须在 `mpv_initialize` 之前用 `mpv_set_option(FMT_INT64)` 设置**（视频子窗口 HWND）；
4. `mpv_initialize`；`mpv_request_log_messages("warn")`；
5. `mpv_command(["loadfile", url, "replace"])` 播放；切换媒体会先 `set_property volume`、`set_property user-agent/referrer`（每条链接的 UA/Referer 可能不同），再 `loadfile`。

**事件**：`mpv_wait_event` 解析 `event_id`：`FILE_LOADED(8)`、`END_FILE(7)`（`reason`: EOF=0/STOP=2/QUIT=3/ERROR=4，`error` 用 `mpv_error_string` 转文本）、`SHUTDOWN(1)`；其余忽略。事件线程每 0.25s 醒来一次，超时返回 0 的事件忽略；`Mpv` 实现 `Send + Sync`（内部句柄由 mpv 自身线程安全保证，调用序列由 `Arc<Mpv>` 共享），`Drop` 调用 `terminate_destroy`。

**避坑记录**：
- 用 `http-header-fields` 传递含 `\r\n` 的多行头会导致 mpv 按逗号解析失败（libcurl 报 bad argument）→ 改为只设 `user-agent` / `referrer` 两个属性；
- `vo=gpu` + `hwdec=auto-safe` 在本机（Intel Arc 集显）走 D3D11 硬件解码/渲染；`sid=no` 禁用字幕轨，规避某 HLS fMP4 源内嵌 WebVTT 被疯狂顺序拉取的问题；
- `keep-open=no` + `idle=yes`：EOF 后状态回到空闲，由播放器状态机决定「自动下一集 / 关闭」。

### 5.5 视频子窗口嵌入（`win.rs`）

为什么用子窗口而不是离屏渲染：`wid` 方案让 mpv 直接以独立 HWND 为目标（`vo=gpu` 在其上建 D3D11 交换链），实现简单、硬件加速无需自管 GL 纹理。

- 窗口创建：首次 `update` 时从 `frame.window_handle()` 取 Win32 `HWND`（`main_hwnd`）；给主窗口加 `WS_CLIPCHILDREN`；注册窗口类 `TvboxVideoHost`（`hbrBackground` 黑刷）并创建子窗口（`WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN`），过程函数：`WM_ERASEBKGND` 返回 1、`WM_PAINT` 用黑刷 `FillRect`（避免启动瞬间灰底）。
- 每帧同步：`draw_player` 计算 16:9 视频区 `video_rect`（逻辑坐标），乘 `pixels_per_point` 得物理像素矩形，`SetWindowPos(SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER)`（每帧或尺寸变化时）；子窗口仅在播放器状态为 `Starting / Playing` 时 `ShowWindow(SW_SHOW)` + `InvalidateRect`，其余状态（`Resolving` 解析中、`Failed` 错误卡片）`SW_HIDE`，此时该区域由 egui 绘制提示/错误内容。
- 关闭播放器（`close_player`）：停止并隐藏子窗口，`Mpv` 保留复用（下一集/下一频道直接 `loadfile`）；窗口销毁时 `Drop` 释放 mpv。
- 限制：子窗口永远盖在 egui 之上，因此播放期间不能在视频画面上叠加 egui 控件（按钮条、标题栏、进度条都在视频区之外的底栏；错误卡片只在子窗口隐藏时绘制）。

### 5.6 自建空间焦点系统（`theme.rs::Focus`）

egui 自带的 tab 顺序/焦点不适合电视遥控方向键，因此在每次绘制时登记可聚焦项，由自建规则计算移动：

- 每帧 `focus.begin(focus_key())`：`focus_key` 含当前路由 + 数据是否已到达（如 `detail:{site}:{id}:{has_data}`、`live:{src}:{grp}:{n_groups}`、`fav:{n}`），**key 变化即把 `cur` 归零并置 `entered=true`**；
- 绘制页面时通过 `focus_cell(ui, &mut F, size, act)`（或 `focus.push(rect, act)`）登记项，返回是否当前焦点用于画焦点环；数据变化（加载完成、切换分类/分组）会换 key 从而重置焦点；
- `move_dir(dir)` 两轮搜索：
  1. **第一轮**（锥形限制）：候选须在主方向前方（`main > 2`）且 `cross ≤ main*1.2 + 30`；在此集合中，**与当前项在正交轴上有重叠（同排/同列）的候选优先**（评分 `main + 0.3*cross`），否则取 `main + 1.6*cross` 最小者；
  2. **第二轮**（无角度限制）：第一轮无候选时，在全部前方候选中按同样规则选最近（例如从最左侧的内容芯片按「上」回顶栏）；
- **顶栏约束**：当前项在顶栏（`rect.top() < TOP_H-2`）时，左右键只在顶栏内移动，不跳到下方内容；顶栏向下的移动自然落到与标签水平重叠的内容项；
- `Enter / Space`：`pending = Some(current.act)`，由 `do_act` 执行（`Act` 枚举：`Go(Route) / Back / PickSite / PickCategory / OpenDetail / ListPage / DoSearch / FocusSearch / LiveSource / LiveGroup / PlayLive / DetailSource / DetailEp / Favorite / PlayDetail / LoadSettingsConfig / Retry / NoOp`）；
- `Esc / Backspace`：非首页调用 `go_back()`（`back_stack` 记录来路）；收藏页 `Delete` 移除当前项；
- **落地规则 `apply_landing()`**（`focus.entered` 为真时在绘制后执行，覆盖「key 变化 / 数据刚到达」的帧）：
  - `Detail` → 焦点落到「立即播放」；
  - `List / Fav` → 第一张卡片；`Search` → 「搜索」按钮；`Live` → 第一个频道（无则第一个分组）；
  - 其它（Home/Settings）及兜底：`skip_tabs()` 跳过顶栏，落到内容区第一项；
  - 这样从顶栏进入任意页面后，焦点不会停在「首页」标签上。
- 滚动：`ensure_visible(ui, rect, focused, moved)` → `ui.scroll_to_rect(rect, Align::Center)`，焦点移出可视区时自动滚动。
- 鼠标同样可用：`focus_cell` 返回 `Response`，`resp.clicked()` 时 `pending = Some(act)`。

### 5.7 播放器（`player.rs`）

**状态机**

```
VOD:   Resolving ──解析成功/直链──▶ Starting ──FILE_LOADED──▶ Playing
          │                            │                        │
          └──全失败──▶ Failed(卡片)      └──END_FILE(ERROR/stop)─┴──EOF──▶ 自动下一集(step_ep +1；已是最后一集则不动作)
Live:  Starting ──FILE_LOADED──▶ Playing        Failed 同上
```

- `play_from_detail(app)`：从详情当前线路/剧集取地址；`parse::resolve` 在 tokio 后台执行，结果 `Msg::Resolved{seq, out}`；`Ep` 元信息写入标题副标题（`{name} · {ep}/{total} 集 · 第N集 · {站点} · {线路}`）。打开时记录 `touch_history`（site/id/name/pic/ep_idx/src_idx/ts，最多 30 条，去重置顶）。
- `play_live(app, g, c)`：频道 URL（空地址不可点）直接播放，副标题「直播 · 第 x / n 台 · 频道列表来自当前直播源」；切台时 `step_ch(±1)` 循环找下一个有地址的频道。
- `Msg::Mpv` 处理：`FileLoaded` → `Playing`；`EndFile`：VOD 且 `reason==EOF` 且存在下一集 → 自动 `step_ep(+1)`（重新 `start_current`，从解析开始）；`ERROR` → `Failed`（保留 `tried` 解析记录）；忽略 STOP/QUIT（主动停止导致）；`Shutdown` 忽略。
- 进度轮询：`poll_player` 每帧（~80ms 节流）读 `time-pos / duration / pause`；`seek_rel(±10s)`；`toggle_pause`；`volume` 来自 `native.json`（默认 100），起播前 `set_property volume`。
- 失败卡片：半透明黑底 + 标题「播放失败」+ 错误原因（如 `loading failed` / `libcurl: …`）+ 解析尝试列表（`tried` 每项名称与原因）+ 提示「按 ↑ 选中按钮：换解析 / 换线路 重试，Esc 退出」。
- 「换线路」：在详情 `sources` 里循环下一个并重新解析起播；「换解析」：`parse_force` 循环 `None → 0 → 1 … → None` 后重试（配置里有解析器时按钮出现，直链/解析失败后都可用）。

**按键（播放器打开时由 `player::handle_keys` 独占）**

| 键 | 按钮条未激活 | 按钮条激活（`↑` 进入 / `↓` 退出） |
| --- | --- | --- |
| `← / →` | 快退 / 快进 10 秒 | 上一个 / 下一个按钮（循环） |
| `空格 / 回车` | 播放/暂停（回车=执行当前按钮） | 执行选中按钮 |
| `↑ / ↓` | `↑` 进入按钮条 | `↓` 退出按钮条 |
| `Esc` | 关闭播放器（回详情/直播页） | 同左 |
| `F` | 切换全屏 | 同左 |

**按钮条**（底栏右侧，按可用宽度缩放）：VOD：`上一集`、`« 10 秒`、`暂停/播放`（主按钮）、`10 秒 »`、`下一集`、（线路>1）`换线路`、（有解析器）`换解析`、`退出`；直播：`上一频道`、`暂停/播放`、`下一频道`、`退出`。底栏左侧显示标题/副标题，底部进度条（VOD 有总时长；直播显示已播放时间与「直播」标记）。

**播放器界面**：`egui::Area`（`Order::Foreground`）全屏覆盖：纯黑背景（其内 16:9 区域留给视频子窗口，周围黑边）、底栏 92px、标题文字、`ui.interact` 按钮响应、解析中提示（「正在解析播放地址…」+ 转圈文本）、错误卡片。

### 5.8 图片与字体

- `ensure_image(url)`：每个 URL 一个 `ImgState{ Loading / Ready(TextureHandle) / Failed }`；后台 `fetch_image`：`reqwest` GET（默认 UA + 图片 origin 作为 Referer）、10s 超时、15s 读取超时、12MB 上限、`image::load_from_memory` 解码 → 超过 320×460 则 `thumbnail` → `ColorImage::from_rgba_unmultiplied` → `ctx.load_texture`；失败或占位时界面用首字 + 渐变底色画占位封面。纹理缓存超过 420 条时整体清空后按需重建。
- 字体：`theme::setup` 优先加载系统中文 TTF（见 §5.3），保证界面不依赖 egui 内置拉丁字体显示中文。

### 5.9 本地数据（`data/native.json`）

```json
{
  "last_site": "cms_demo",
  "favs": [{ "site": "cms_demo", "id": "1", "name": "…", "pic": "http://…", "remarks": "HD" }],
  "history": [{ "site": "cms_demo", "id": "1", "name": "…", "pic": "http://…", "ep_idx": 0, "src_idx": 1, "ts": 1798211147 }],
  "volume": 100.0
}
```

- 位置：`<data-dir>/native.json`（默认 `data/`，与 `source.json` / `config_cache.json` 同目录）。
- 写入时机：切站点、收藏/取消收藏、播放记录（打开播放即记录）、退出/每次改动后 `save_native()`（直接写文件，v0.2 文件很小）。
- 行为：启动时按 `last_site` 选站点；首页「继续观看」按 `ts` 倒序取前 10 条；从历史/详情打开播放时若未指定线路/集数则恢复 `src_idx / ep_idx`；收藏页 `Delete` 移除并写盘。

### 5.10 文本输入（搜索 / 设置页）

- `TextEdit` 仅在获得 egui 焦点时接收字符；页面默认不进入输入态（方向键/回车仍可操作）。
- **直接打字**：`handle_keys` 在 Search / Settings 页检测到 `Event::Text`（或 `/` 键）即 `request_focus(id)` 并把 `editing` 置真，下一帧起文本进入输入框；`Esc` 退出输入态（`stop_text_input`），`Enter` 提交（搜索 / 加载配置）。中文输入走系统 IME → `WM_CHAR` → winit `KeyEvent.text` → `Event::Text`；测试中用 `SendInput(KEYEVENTF_UNICODE)` 输入「长夜」验证可正常入框并搜索。
- 仅当「`editing == true` 且 egui 当前确有焦点控件」时才把按键交给输入框（`typing` 判定），避免焦点丢失后按键被吞。

---

## 6. HTTP API 设计（`--web` 模式）

所有响应 `Content-Type: application/json`（静态资源除外）。

### 6.1 `/api/status`

```json
{
  "ok": true, "name": "tvbox-rs", "version": "0.2.0",
  "config": {
    "loaded": true, "label": "https://…/tvbox.json", "kind": "url|file|inline",
    "loaded_at": 1798206335, "warning": "",
    "sites_total": 4, "sites_supported": 3, "lives": 3, "parses": 3, "single_cms": false
  },
  "lan_url": "http://192.168.3.24:9527", "data_dir": "…/data"
}
```

### 6.2 `/api/config`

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

### 6.3 `POST /api/config/load`

请求 `{ "url": "https://…" }` 或 `{ "content": "<TVBox JSON 文本>" }`（`content` 若整段是 http 链接则按 URL 处理）。成功返回与 `/api/status` 同结构（多一个 `ok:true`）；失败返回 4xx/5xx + `{ok:false,error}`，**旧配置保持不变**。

### 6.4 内容接口

| 接口 | 参数 | 返回要点 |
| --- | --- | --- |
| `GET /api/home` | `site` | `{site, site_name, categories:[{id,name}], items:[VideoItem], page, pagecount}` |
| `GET /api/category` | `site, tid, pg=1, f?` | `{site, site_name, tid, page, pagecount, items}` |
| `GET /api/search` | `wd, sites?`（逗号分隔 key，缺省=所有支持的 searchable 站点） | `{wd, total, results:[{site, site_name, items, error, took_ms}]}`，按配置站点顺序排序；无站点时带 `note` |
| `GET /api/detail` | `site, id` | `{site, site_name, id, name, pic, remarks, year, area, lang, type_name, score, actor, director, content, time, sources:[{name, episodes:[{name,url}]}]}` |
| `GET /api/live` | — | `{sources:[LiveSource]}` |
| `GET /api/live/channels` | `id` | `{id, name, groups:[{name, channels:[{name,url,logo,playable,ua,referer}]}]}` |

`VideoItem = {id, name, pic, remarks, year, type_name, score}`（字符串，缺省 `""`）。

### 6.5 `GET /api/resolve`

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

### 6.6 `GET /api/proxy` / `GET /api/image`

见 §4.4。`/api/proxy` 失败为 4xx/5xx 纯文本；`/api/image` 失败统一 404。

---

## 7. Web 前端设计（`web/`，`--web` 模式）

### 7.1 路由与页面

hash 路由：`#/home`、`#/search?wd=`、`#/detail?site=&id=`、`#/play?site=&id=&src=&ep=`、`#/live`、`#/fav`、`#/settings`。

| 页面 | 关键行为 |
| --- | --- |
| 首页 | 左侧站点列表（仅 supported 且 `hide=false`）；主区：继续观看 → 分类 chips → 海报网格 → 翻页；首屏自动聚焦第一张卡片；未加载配置时显示引导卡片 |
| 搜索 | 输入框 + Enter/按钮；结果按站点分组；卡片左上角站点徽标；底部列出失败站点及原因 |
| 详情 | 海报/标题/标签/导演主演/简介/收藏按钮/来源与更新时间；线路 chips + 剧集网格；默认聚焦第一个剧集；切换线路重渲染并保持焦点 |
| 播放 | `#/play` 载入详情 → 打开全屏播放器；控制条：上一集 / 播放暂停 / 下一集 / 换解析 / 返回 |
| 直播 | 左：直播源；右：分组 chips + 频道网格（不可播频道置灰）；点击频道打开播放器 |
| 收藏 | localStorage `favs[]`；空态引导 |
| 设置 | 配置 URL 加载 / 粘贴 JSON 加载 / 重新拉取；状态卡片；可用站点列表；不支持站点折叠列表 |

### 7.2 状态与缓存

- `S.status / S.config`、`S.detailCache`、`S.view`、`S.liveCh`、`S.player`；localStorage（前缀 `tvbox:`）：`site`、`history`（≤60 条）、`favs`。
- 与原生客户端互不影响（Web 模式数据在浏览器；原生数据在 `native.json`）。

### 7.3 遥控器空间导航

- 可聚焦元素带 `.f` 类；`moveFocus(dir)` 取候选，评分 `主轴距离 + 2.4 × 副轴偏移`，取最小并 `scrollIntoView`；`Enter/Space` 触发 `click()`；输入框内只处理 `Enter/Escape/↓`；`Backspace` 非首页 `history.back()`；`Escape` 播放器内关闭。
- （原生界面用的是 §5.6 的自建 Focus 系统，规则更细：同排优先、顶栏约束、落地规则。）

### 7.4 播放器状态机（Web）

`openVodPlayer` → `resolveAndPlay` → `attachAndPlay`（m3u8 + hls.js；Safari 原生 HLS；mp4 直连）→ `ended` 自动下一集 → 关闭回详情；`parseTry` 循环换解析；直播频道 URL 走 `/api/proxy`。错误呈现在 `#player-msg` 覆盖层。

### 7.5 兼容性约定

- 不使用可选链 `?.`、空值合并 `??`；不依赖构建工具；`include_str!` 打进二进制；`[data-act]` 事件委托。

---

## 8. 关键时序

**原生点播：**

```mermaid
sequenceDiagram
  participant U as 用户
  participant G as egui 主线程 (App/player)
  participant T as tokio 后台任务
  participant M as libmpv (事件线程)
  participant C as CDN

  U->>G: 焦点移到卡片，Enter
  G->>T: cms::detail(site, id)
  T-->>G: Msg::Detail → 进入详情页，焦点落到「立即播放」
  U->>G: Enter（立即播放）
  G->>T: parse::resolve(url, parses, force)
  T-->>G: Msg::Resolved{seq, out}
  G->>G: 创建播放器状态机（Starting），显示视频子窗口
  G->>M: loadfile(raw_url, replace)（先设 user-agent/referrer/volume）
  M-->>C: HTTP GET（UA/Referer）
  M-->>G: FILE_LOADED → Playing
  loop 每 ~80ms
    G->>M: get_property time-pos / duration / pause
  end
  M-->>G: END_FILE(EOF) → 自动下一集 / 或 ERROR → Failed(卡片)
```

**原生启动：** `main` → 建 tokio runtime → 加载配置（`--config` > `source.json`；失败按规则回退缓存或退出）→ `gui::run` → eframe 创建窗口（首次 `update` 绑定 mpv 子窗口）→ 进入首页：无配置/无站点显示引导卡片，否则后台请求 `cms::home` → 数据到达后 `Msg::Home` → 焦点落地到站点芯片/第一张卡片。

**Web 点播：** 同 v1（`/api/resolve` → `/api/proxy` 重写 m3u8 → hls.js → `<video>`），见 `docs/DESIGN.md` §7。

**配置加载（两种模式一致）：** `URL/file` → 抓取原文 → `clean_jsonc` → JSON 解析 → 判定（TVBox 配置 / 裸 CMS 响应合成 / 报错）→ `normalize` → 应用 + 写 `source.json` / `config_cache.json` + 清缓存。

---

## 9. 设计决策记录（ADR）

| # | 决策 | 理由 / 备选与代价 |
| --- | --- | --- |
| 1 | 只做 HTTP CMS 驱动，不执行 JAR/JS | 执行 JVM 需要外部运行时或 JNI，与"单二进制"目标冲突；按 `api` 形态判定最稳，不依赖各家 `type` 语义；代价是覆盖率受限于配置里直连 CMS 的比例 → 由"裸 CMS 地址即可当配置"+路线图补足 |
| 2 | Web 模式下播放统一走服务端代理并重写 m3u8 | 浏览器无法设置 Referer/UA、且跨域；重写相对地址/KEY URI 才能稳定播放；代价是流量经本机（流式透传，不落盘） |
| 3 | Web 前端与 hls.js 用 `include_str!` 内嵌 | 单文件分发、无需 Node/构建；代价是改前端需重新编译 |
| 4 | `reqwest` 选 `native-tls` | Windows gnu 工具链无 OpenSSL；schannel 天然可用；Linux/macOS 用系统 TLS |
| 5 | 持久化用 JSON 文件而非 SQLite | 状态小（配置来源 + 缓存 + `native.json`）；避免引入数据库与迁移 |
| 6 | `/api/resolve` 业务失败返回 HTTP 200 + `ok:false` | 前端需要拿到 `tried[]` 展示和"换解析"；HTTP 错误只表示请求本身有问题 |
| 7 | 解析器并发 4 路取最快成功 | 配置常有 10~30 个解析器且不少已失效；串行体验差；并发过高对解析站不友好；失败列表用于排障 |
| 8 | 支持把裸 CMS 地址当配置 | 大幅降低上手门槛 |
| 9 | 站点支持性**判定并暴露原因** | 不"静默丢弃"：设置页列出不支持站点及 `reason` |
| 10 | 配置来源保存规则 | 优先 `--config`，否则 `source.json`；URL 失败自动回退 `config_cache.json`（仅同 URL）；加载失败不覆盖旧配置 |
| 11 | **v0.2 原生界面选 eframe/egui 自绘（glow）** | 用户明确"不要浏览器"：WebView2 仍是浏览器内核、Tauri/Electron 需要额外运行时与体积；egui 纯 Rust、即时模式适合高频状态刷新、自绘可控电视风格；**备选**：WebView2 独立窗口（小但仍是浏览器、需 WebView2 Runtime）、iced（保留模式、控件样式定制重、渲染性能好）；**代价**：所有控件（芯片/卡片/滚动/焦点/文本输入）需手写，约 3,600 行界面代码 |
| 12 | **libmpv 运行时动态加载**，不编译期链接 | 静态链接 LGPL 的 mpv 构建链复杂（需 ffmpeg 全量、pkg-config、大量依赖），Windows 下还需 MSYS2；动态加载让 exe 保持 ~13MB、构建 ~40s、可自由替换 mpv 版本（含 GPL 构建的 extra 功能）；**代价**：分发必须带 `libmpv-2.dll`（约 118MB，LGPL/GPL 许可需随附声明、可替换），缺 DLL 时无法播放（会在卡片提示） |
| 13 | 视频用**子 HWND**（`wid`）嵌入而非离屏渲染 | mpv `vo=gpu` 可直接在该 HWND 建 D3D11 交换链并硬解，代码量与风险最低；**备选**：libmpv render API（OpenGL 离屏 + 纹理上传，可把视频画进 egui 纹理里叠加任何控件，但要自管 FBO/帧同步/性能）；**代价**：子窗口永远盖住 egui，播放中不能在画面上叠控件，必须在显示/隐藏与矩形同步上严格（每帧 `SetWindowPos`，只在 Starting/Playing 显示） |
| 14 | 自建空间焦点系统（不使用 egui 自带 Tab 焦点） | 遥控器语义是几何方向而非 Tab 顺序，且焦点项每帧随数据重建；规则：锥形限制 + 同排优先 + 无匹配放宽角度回退 + 顶栏左右约束 + 页面/数据变化落地规则（详情→立即播放，列表→首卡，直播→首频道）；**代价**：规则需单测与实测（已补 6 项单测） |
| 15 | UI 线程只做绘制与状态机，网络/解析全部在 tokio 后台 | egui 立即模式每帧都在跑，主线程阻塞会直接卡界面；统一 `Msg` 通道 + `seq` 防乱序；每帧 `try_recv` 排空、`request_repaint_after(80ms)` 兜底刷新播放进度/时钟；**代价**：状态同步靠消息 + 克隆数据（详情/直播分组每帧克隆，数据量小可接受） |
| 16 | mpv 选项避坑：不用 `http-header-fields` 传多行头，改用 `user-agent`/`referrer` 属性；`sid=no` 禁字幕 | `http-header-fields` 按逗号分隔，`\r\n` 会触发 libcurl bad argument 导致加载失败；fMP4 HLS 源内嵌 WebVTT 时 ffmpeg/mpv 会顺序拉取大量 `.vtt` 无画面，禁用字幕轨后正常；`wid` 必须在 `mpv_initialize` 前 `mpv_set_option(FMT_INT64)` 否则无效 |
| 17 | 页面加载状态显式区分 `Idle / Loading / Done / Err` | 早期把"成功"复用为 `Idle`，视图把 `Idle` 当"加载中"→ 界面永远停在「正在加载首页…」；`Done` 让视图只关心"成功且数据在别处" |
| 18 | 原生模式不监听任何端口；`--web` 才启动 axum | 桌面使用不需要暴露端口/代理，避免无鉴权代理被局域网滥用；两种模式共享 `AppState` 与内核函数 |

---

## 10. 安全与合规

- **原生模式（默认）不监听端口**、不提供代理服务，仅出站请求；`--web` 模式才监听（默认 `0.0.0.0:9527`，**无鉴权**且内置通用代理 `/api/proxy` 可请求任意 http/https 地址），**只应在可信局域网使用**，不要做端口映射/公网暴露；仅本机使用请加 `--host 127.0.0.1`。
- 代理与图片代理只允许 `http/https`，拒绝 `file:` 等协议；静态路由白名单防路径穿越；来自配置的自定义 Header 经 `valid_header` 校验。
- 图片响应体上限 10MB（Web 代理）/ 12MB（原生抓取解码），m3u8 文本判定上限 2MB。
- **libmpv DLL**：`bin/libmpv-2.dll` 来自 mpv-winbuild-cmake 的 shinchiro 构建（mpv 项目 LGPLv2.1+；该构建可能启用 GPL 组件，分发时需遵守相应许可：随附许可文本、保留可替换性，勿把它与闭源静态链接）。程序通过 `LoadLibraryW` 动态加载，路径固定为 exe 同目录及子目录，不加载任意路径的 DLL。
- **合规**：项目不内置任何影视/直播源；`configs/demo.json` 仅含 iptv-org 公开频道列表；用户需自行确保所填配置与内容合法。
- 测试用 mock 服务（`scripts/mock_server.py`、`.tools/gui_test/*`）仅监听 `127.0.0.1`，不随产品分发。

---

## 11. 测试与验证

1. **单元测试**（`cargo test --release`，**19 项全过**）：
   - v1 的 13 项：JSONC 清洗、直链判定、URL join、配置归一化、裸 CMS 合成、剧集与线路解析、CMS URL 构造、HTML 转义 m3u8 提取、JSON 解析器、m3u8 重写、TXT/M3U 直播解析；
   - v0.2 新增 6 项焦点导航：同排优先（右移选同排频道而非更近的斜上方标签）、顶栏左右不越界、最左内容项向上回顶栏（无锥形候选回退）、标签向下落到重叠内容、落地辅助（`skip_tabs` / `focus_act`）、`entered` 标记 key 变化。
2. **端到端**（`--web` 模式：`mock_server.py 18601` + `tvbox.exe --web --host 127.0.0.1 --port 19527` + `scripts/e2e_check.py 19527 18601`）：**67 项断言全过**（成功/失败/边界/状态码/配置热加载/非法配置不破坏旧配置/静态资源）。
3. **原生界面实测**（Windows 11，1440×960 屏，2× DPI；用 Python `PostMessage` 发方向键/回车/Esc、`SendInput(UNICODE)` 真实键入、`PIL.ImageGrab` 截屏、`libmpv` 日志核对）：
   - 首页首屏加载：站点芯片、继续观看（2 条历史）、分类、推荐网格与占位封面；焦点落地到首个站点芯片；
   - 方向键：顶栏 5 标签左右循环/止于两端；下进入站点芯片 → 继续观看卡 → 分类 → 推荐卡；同排卡片左右移动；上回退；
   - 卡片 Enter → 详情（焦点落「立即播放」）→ Enter → 全屏播放覆盖层（按钮条 8 个按钮：上一集 / «10秒 / 暂停 / 10秒» / 下一集 / 换线路 / 换解析 / 退出；标题「… 1/2 集 · 第1集 · Apple 测试站 · 直链」；进度 00:06/10:34）；点播真实 HLS（mux Big Buck Bunny）在子窗口内播放，D3D11 硬解；
   - 换线路 → 网页解析线路：mock 解析器失败 → 错误卡片显示原因与「网页解析 / JSON解析」的 tried 列表与按键提示；Esc 回详情且线路状态保持；
   - 收藏：☆→★（落盘 `native.json`）→ 收藏页可见并在落地时聚焦该卡；`--web` 不受影响；
   - 搜索：输入「长夜」（真实 Unicode 键入）→ 回车 → 「共找到 1 条结果（来自 1 个站点）」+ 站点角标卡片 → 下进入卡片 → Enter 进详情 → Esc 返回搜索页（查询词与结果保留）；
   - 直播：分组列表 + 3 个频道；坏频道（不可达）→ 错误卡片 `loading failed`；「测试第二台」真实 HLS 播放（画面 + 进度）；按钮条「上一频道/暂停/下一频道/退出」可操作；Esc 返回直播页且焦点保留在原频道；
   - 设置：当前配置信息、站点列表（✓/✗+原因）；键入备用配置路径 `alt.json` → Enter → 加载成功（标题栏变「3 个站点 · 备用配置·测试站」，站点列表 4 项，页脚/配置标签更新）；
   - 全屏：主界面 `F` 切换（窗口 1293×756 ↔ 1440×960 全屏，还原正常）；播放器内 `F` 亦可；
   - 关闭：播放中向主窗口发 `WM_CLOSE` → 进程干净退出（退出码 0，mpv 正常销毁），`native.json` 已保存历史/收藏/线路；
   - 缺陷修复记录（均在测试中发现并修复）：加载成功仍显示「正在加载首页」（`Load::Done`）、详情 Enter 不触发播放（`Act::PlayDetail`）、真实 HLS 报 `libcurl bad argument`（`http-header-fields` → `user-agent/referrer`）、fMP4 源字幕狂拉无画面（`sid=no`）、搜索页进入即进入输入态导致方向键失效（改为直接打字才进入 + 真实焦点判定）、方向键选错目标（同排优先 + 回退 + 顶栏约束 + 落地规则）、设置页无法直接键入配置地址。
4. **真实网络验证**：mux `x36xhzz.m3u8`（Big Buck Bunny，多码率 HLS）在原生窗口经 mpv 播放成功（D3D11 + hwdec，日志确认 `hwdec` 生效）；`test-streams.mux.dev` 直播；Apple `img_bipbop_adv_example_fmp4` 在 mpv 中因 ffmpeg 对多码率 fMP4 变体+内嵌字幕处理失败（见 §14），Web 模式（hls.js）可播。
5. **构建/运行**：`cargo build --release`（thin LTO、strip、codegen-units=4）增量约 40s，产物 `bin/tvbox.exe` 约 13.2MB；新增依赖 eframe 0.29 / image 0.25 / raw-window-handle 0.6 / windows-sys 0.59（仅 Windows 目标）。`target/debug` 配置 `opt-level=1`（依赖 2）保证调试构建界面不卡。

---

## 12. 已知限制（v0.2）

| 类别 | 限制 | 影响/备注 |
| --- | --- | --- |
| 平台 | 原生界面与 libmpv 嵌入仅 **Windows**（`win.rs`、`windows-sys`、`wid` 为 Win32 HWND，mpv DLL 为 Windows 构建） | 代码其余部分跨平台；Linux/macOS 目前只能用 `--web` |
| 分发 | 需随 exe 放 `bin/libmpv-2.dll`（~118MB，LGPL/GPL 构建） | 只拷贝 exe 时无法播放（卡片提示找不到 DLL）；`--web` 模式不依赖该 DLL |
| 播放 | 依赖 mpv/ffmpeg 对流的兼容性，Apple `img_bipbop_adv_example_fmp4` 一类多码率 fMP4 HLS 会失败并给错误卡片 | 切换其他线路/解析器或换源可绕过 |
| 字幕/音轨 | 字幕轨禁用（`sid=no`）、无字幕/音轨切换 UI、无音量面板（仅保存默认音量） | 视频画面 + 基本播控可用 |
| 视频叠加 | 子窗口永远在 egui 之上，播放中不能在画面上叠加控件 | 控件放底栏；错误/提示卡仅在子窗口隐藏时显示 |
| 大屏缩放 | 全屏只扩大可用空间，不按屏幕 DPI/尺寸放大 UI 字号 | 4K 电视上界面元素偏小（可在系统缩放或后续加 zoom） |
| IME | 中文经系统 IME 组合输入依赖 winit/egui 的 IME 事件；已用 Unicode 直接输入验证，未覆盖各输入法候选窗定位 | 一般输入法可正常使用；候选窗位置未精调 |
| 站点驱动 | 不支持 `csp_*`/JAR/drpy 站点 | 设置页列出原因 |
| CMS 协议 | 仅 MacCMS v10 风格 JSON；GBK/GB2312 响应按 UTF-8 有损解码 | 少数老站中文会乱码 |
| 播放进度 | 只记录看到第几集/线路，不记录秒数（无断点续播） | 可后续加 `time-pos` 周期写盘 |
| 直播 | 无 EPG、无频道收藏、无同频道多源自动换源；原生直播不显示总时长 | 频道列表、分组、换台、失败提示可用 |
| 解析 | 仅 type 0/1；按 `flag` 路由未实现；只取第一个匹配的媒体地址 | 部分站点需专用解析 |
| 原生数据 | `native.json` 为单份、直接覆盖写；无多配置档案 | 足够单机使用 |
| 服务（`--web`） | 无鉴权、无 HTTPS、单实例内存缓存、无速率限制 | 仅限可信内网 |

---

## 13. 路线图与后续迭代方式

**迭代约定（配合用户需求）**：
1. 新需求先落到本文档：更新对应章节 + 追加 ADR + 在 §15 变更记录写一行；
2. 实现后补 `cargo test` / `e2e_check.py` 用例（原生逻辑尽量抽成可单测的纯函数/规则）；
3. 程序版本与文档版本递增；对外交付文件按约定保留旧版（`xxxV2`、`V3`…），不覆盖。

**候选路线（按优先级，待需求确认）**：

- **v0.3 原生体验补强**
  - 海报/继续观看秒级续播；播放结束/切集时保留进度；音量加减键（`+/-`）与记忆；
  - 焦点记忆：从详情 Esc 回列表/首页时回到原卡片；顶栏「上」键回当前标签；
  - 全屏/高分屏 UI 缩放（按物理屏宽设置 `zoom_factor`）；播放中自动隐藏/显示底栏（鼠标移动呼出）；
  - 字幕/音轨切换（放开 `sid/slang`、`aid/alang`，`sub-auto` 可选）；mpv 进程内消息/缓冲提示；
  - 直播：EPG、频道收藏、同频道多源自动切换；搜索多页；筛选 UI（`filters` → `f=`）；
  - 原生界面「加载中/失败重试」统一组件与骨架屏。
- **v0.4 兼容性与平台**
  - 常见 `csp` 逻辑 Rust 原生重写（如 `csp_Douban`、`csp_AppysV2`、`360kan`）；解析器 `flag` 路由；
  - Linux/macOS 原生界面（`mpv` 子窗口用 X11/Wayland/NSView 的 `wid`，或改走 render API 统一各平台）；
  - 多配置档案与快速切换、订阅定时刷新、配置定时重载。
- **长期（谨慎评估）**
  - 兼容 JAR 爬虫：JVM sidecar 或 Graal 静态编译；QuickJS（rquickjs）运行 drpy 类 JS；
  - Web 模式加访问令牌（`?token=` / Header）；Docker 镜像；Android 壳。

---

## 14. 构建与运行环境（本机）

| 项 | 值 |
| --- | --- |
| Rust | 1.101.0（2026-12-22），`stable-x86_64-pc-windows-gnu`，`RUSTUP_HOME=~/.rustup`，`CARGO_HOME=~/.cargo`（通过 rsproxy 安装） |
| 链接器 | MinGW-w64 gcc 16.2.0，项目上级 `.tools/mingw64/bin`（仅编译需要） |
| Cargo 源 | `tvbox-rs/.cargo/config.toml`：`sparse+https://rsproxy.cn/index/` |
| 构建命令 | `source scripts/env.sh && cargo build --release`（增量约 40s） |
| 产物 | `target/release/tvbox.exe`（已复制到 `bin/tvbox.exe`，约 13.2MB） |
| 播放库 | `bin/libmpv-2.dll`：`mpv-dev-x86_64-20261210-git-afd386480c.7z`（shinchiro/mpv-winbuild-cmake，mpv v0.42.0-git；本机经 `v6.gh-proxy.com` 镜像下载到 `.tools/dl/`，解压于 `.tools/libmpv/` 并 strip 得 123,267,584 字节） |
| 运行依赖 | 系统 DLL + `libmpv-2.dll`（同目录或 `mpv/`、`bin/`、`dll/` 子目录） |
| 数据文件 | `data/source.json`、`data/config_cache.json`、`data/native.json` |
| 环境变量 | `RUST_LOG`（日志级别）；`TVBOX_MPV_LOG=<文件>`（mpv 详细日志，排障用） |

---

## 15. 变更记录

| 文档版本 | 日期 | 程序版本 | 变更 |
| --- | --- | --- | --- |
| v1 | 2026-12-25 | 0.1.0 | 初版：完成配置解析 / MacCMS 适配 / 解析器链 / 播放与图片代理（含 m3u8 重写）/ 直播 / 内嵌 Web 播放器 / 单元与 e2e 测试 / 真实源验证 |
| v2 | 2026-12-25 | 0.2.0 | 默认改为**原生桌面客户端**：egui 自绘界面 + libmpv 动态加载 + 视频子窗口嵌入 + 自建空间焦点导航（遥控器）+ 原生播放状态机/换线路/换解析/错误卡片 + 收藏/历史/继续观看落盘 `native.json` + 设置页加载配置；v0.1 的 HTTP+Web 播放器保留为 `--web` 模式；补 6 项焦点单测（共 19 项）、e2e 67 项回归全过、原生全流程实测；新增 ADR #11~#18 |
