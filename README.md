# TVBox·RS

> **本文件是 v0.1.0 的历史版本说明（保留不删）**。当前最新版本为 **v0.3.27（RustBox）**，请先看 [`README_V3_27.md`](README_V3_27.md) 与 [`docs/DESIGN_V3_27.md`](docs/DESIGN_V3_27.md)（README_V3_27 是最新情况的完整现状说明）。

用 Rust 写的 **TVBox 兼容客户端**：解析 TVBox 订阅配置 → 聚合搜索 / 分类浏览 / 详情选集 / 解析播放 / 直播，自带一套 **电视遥控器友好** 的网页播放器，单个可执行文件即可运行。

> 当前版本：**v0.1.0**（首个可用版本）。详细设计见 [`docs/DESIGN.md`](docs/DESIGN.md)。
>
> 本工具不提供任何影视/直播资源，所有配置与内容均由你自己提供，请遵守当地法律法规。

---

## 它能做什么（v0.1）

| 能力 | 说明 |
| --- | --- |
| TVBox 配置解析 | 标准 `sites / lives / parses` 订阅 JSON；容错 `//`、`/* */` 注释、尾逗号、数字/字符串混用；`lives[].url` 与 `lives[].urls[]` 两种写法 |
| 苹果 CMS 站点 | `api` 为 http(s) 地址的站点走内置 MacCMS v10 适配器：分类、分页、搜索、详情、多条播放线路/选集 |
| 直接填 CMS 地址 | 在「设置」里直接粘贴一个苹果 CMS 接口地址（如 `https://host/api.php/provide/vod/`），会自动合成单站点配置 |
| 聚合搜索 | 配置里所有可搜索（`searchable != 0`）的 HTTP CMS 站点并发搜索，单个站点失败不影响整体，并列出失败原因 |
| 播放解析 | 直链（m3u8/mp4…）直接播；网页地址并发尝试 `parses`（type 0 网页解析 / type 1 JSON 解析），全失败返回每个解析器的原因，支持「换解析」逐个强制尝试 |
| 播放代理 | 服务端统一代理播放流：自动携带 `Referer/UA`、绕过跨域、**重写 m3u8**（分片/子清单/`EXT-X-KEY`/`EXT-X-MAP` 的 `URI`）并透传 `Range`（mp4 可拖动） |
| 直播 | 解析 TXT（`分组,#genre#`）与 M3U（`group-title` / `tvg-logo` / `#EXTVLCOPT` UA·Referer）直播源；分组切换、上下换台；非 HTTP 频道置灰 |
| 体验 | 继续观看（按站点）、收藏、最近播放、深色电视 UI、方向键空间导航、HLS 自动连播、换解析、切线路、实时显隐不支持站点原因 |
| 配置热加载 | 设置页可换配置 / 粘贴 JSON / 重新拉取；当前配置来源保存在 `data/source.json`，下次启动自动沿用；URL 拉取失败自动回退上次缓存 |

**v0.1 暂不支持**（会在设置页明确列出原因）：`csp_xxx` / JAR / drpy 之类需要 JVM 或 JS 运行的爬虫站点（配置里其他 HTTP CMS 站点照常可用）；首页 `filters` 筛选 UI；EPG；GBK 编码接口。

---

## 快速开始

### 1. 直接运行（推荐）

```bat
:: Windows：在 tvbox-rs 目录里双击 start.bat，或：
bin\tvbox.exe                         :: 沿用上次保存的配置，监听 0.0.0.0:9527
bin\tvbox.exe --config https://example.com/tvbox.json   :: 指定 TVBox 订阅地址
bin\tvbox.exe --config configs\demo.json                :: 自带演示配置（只有公开直播源）
bin\tvbox.exe --host 127.0.0.1 --port 9527              :: 只允许本机访问
```

启动后终端会打印两个地址：

- 本机：`http://127.0.0.1:9527`
- 电视（同一局域网）：`http://<你的局域网IP>:9527` —— 在电视/盒子的浏览器里打开即可

### 2. 加载你的 TVBox 配置

- 首页首次打开会有引导：粘贴 **TVBox 接口地址** 即可；
- 或者进「设置」页：填 URL 加载 / 粘贴配置 JSON / 重新拉取；
- 「设置」页还能看到：可用站点列表（名称 + API）、暂不支持的站点及原因、直播源/解析器数量、电视访问地址。

### 3. 遥控器 / 键盘操作

| 按键 | 作用 |
| --- | --- |
| 方向键 | 在按钮/卡片/标签之间移动焦点（黄色描边为当前焦点） |
| 确认 / 空格 | 点击当前焦点；播放页视频区：播放/暂停 |
| 返回 / Backspace / Esc | 返回上一页；播放页里：关闭播放器回到详情/频道列表 |
| 播放页视频区 ← / → | 快退 / 快进 10 秒 |
| 播放页视频区 ↑ / ↓ | 把焦点移到下方控制条（上一集、下一集、换解析、返回） |

鼠标/触屏同样可用；播放器保留原生 `<video>` 控制条（进度、音量、全屏）。

### 4. 命令行子命令

```bat
bin\tvbox.exe probe https://example.com/tvbox.json
:: 只加载并检查配置：列出可用站点、不支持的站点、直播源、解析器，不启动服务
```

| 参数 | 默认 | 说明 |
| --- | --- | --- |
| `-p, --port` | `9527` | 监听端口 |
| `-H, --host` | `0.0.0.0` | 监听地址；`127.0.0.1` = 仅本机 |
| `-c, --config` | 无 | 配置来源（URL 或本地 JSON 文件）；不传则沿用上次保存的配置 |
| `--data-dir` | `data` | 数据目录（`source.json` 当前配置来源、`config_cache.json` 上次成功拉取的原始配置） |

---

## 从源码构建

本机工具链已装好（Rust 1.101 `x86_64-pc-windows-gnu` + MinGW gcc 在项目上级 `.tools/mingw64`，cargo 走 rsproxy 镜像，见 `tvbox-rs/.cargo/config.toml`）：

```bash
cd tvbox-rs
source scripts/env.sh          # 把 .tools/mingw64/bin 与 ~/.cargo/bin 加入 PATH
cargo test                     # 13 个单元测试
cargo build --release          # 产物：target/release/tvbox.exe（约 8MB，仅依赖系统 DLL）
```

> 换一台机器从零构建：安装 Rust（`x86_64-pc-windows-gnu` + 任意 mingw-w64 gcc 在 PATH 里），或直接用 Linux/macOS 的 `cargo build --release`（依赖 `native-tls` 走系统 TLS）。

---

## 自测（无需任何外部影视源）

仓库自带 mock 上游，覆盖 CMS、解析器、m3u8 重写、直播、错误路径：

```bash
# 终端 1
python scripts/mock_server.py 18601
# 终端 2
bin/tvbox.exe --config http://127.0.0.1:18601/config.json --port 19527 --host 127.0.0.1 --data-dir ../.tools/testdata
# 终端 3
python scripts/e2e_check.py 19527 18601     # 67 项断言
```

覆盖点：配置解析 / 不支持站点标记 / 分类分页 / 聚合搜索（含失败站点隔离）/ 详情线路 / 直链与网页·JSON 解析器（含强制指定与全失败）/ m3u8 重写（相对路径、绝对路径、KEY URI）/ 分片代理 / 状态码透传 / 图片代理 / TXT·M3U 直播 / 错误码 / 配置热加载（URL、裸 CMS 地址、内联 JSON、非法配置不破坏旧配置）/ 静态资源。

真实环境另验证过：`iptv-org` 中国频道 M3U（HTTPS，28 组 165 频道）、Apple BipBop HLS 示例流的三级代理（主清单 → 子清单 → 分片）。

---

## 目录结构

```
tvbox-rs/
├─ src/
│  ├─ main.rs        入口 / CLI / 启动横幅
│  ├─ server.rs      AppState、路由、API 处理器、配置持久化与回退
│  ├─ config.rs      TVBox 配置模型与归一化（含裸 CMS 合成、JSONC 容错）
│  ├─ cms.rs         苹果 CMS v10 适配器（列表/搜索/详情/线路解析）
│  ├─ parse.rs       解析器链（并发、超时、网页正则/JSON 提取）
│  ├─ live.rs        TXT / M3U 直播源解析
│  ├─ proxy.rs       播放代理、m3u8 重写、图片代理
│  ├─ httpc.rs       共享 HTTP 客户端与 Header 校验
│  ├─ cache.rs       内存 TTL 缓存
│  ├─ error.rs       统一错误 → JSON
│  └─ util.rs        JSONC 清洗、URL/HTML 工具、本机 IP
├─ web/              内嵌前端（include_str! 进二进制）
│  ├─ index.html  app.js  style.css  hls.min.js
├─ configs/demo.json 演示配置（公开直播源）
├─ scripts/          mock_server.py / e2e_check.py / env.sh
├─ docs/DESIGN.md    设计文档（架构、协议、API、决策记录、路线图）
├─ bin/tvbox.exe     release 可执行文件
└─ start.bat         Windows 启动脚本
```

---

## 常见问题

- **站点显示「暂不支持」**：该站点 `api` 是 `csp_xxx` / 空值等，需要 JAR 或 JS 爬虫，v0.1 不执行它们；同一配置里 HTTP CMS 站点、直播源、解析器不受影响。
- **某个站点加载失败**：`/api/home` 等会返回上游真实原因（如 HTTP 404、超时）；可在设置页看站点 API 是否已失效。
- **视频卡/黑屏**：先点「换解析」；或返回详情页换一条「播放线路」；直播里灰色频道表示非 HTTP 协议（rtmp 等）浏览器放不了。
- **安全提示**：默认监听 `0.0.0.0` 方便电视访问，但本服务 **没有鉴权** 且带通用代理能力，请只在可信局域网使用，不要把端口暴露到公网；需要时用 `--host 127.0.0.1` 或防火墙限制。
- **配置重启后丢失？** 成功加载的配置来源会写入 `data/source.json`；用 `--config` 指定时也会保存。移动目录后请重新 `--config` 或用设置页。
- **接口清单、数据流、后续规划**：见 [`docs/DESIGN.md`](docs/DESIGN.md)。
