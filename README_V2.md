# TVBox·RS

用 Rust 写的 **TVBox 兼容客户端**：解析 TVBox 订阅配置 → 聚合搜索 / 分类浏览 / 详情选集 / 解析播放 / 直播。
**v0.2 默认是原生桌面窗口**（纯 Rust 自绘界面 + libmpv 嵌入播放），不再需要浏览器；v0.1 的「本地 HTTP 服务 + 网页播放器」保留为 `--web` 模式，方便电视 / 手机 / 局域网浏览器访问。

> 当前版本：**v0.2.0**。详细设计见 [`docs/DESIGN_V2.md`](docs/DESIGN_V2.md)（v0.1 设计见 [`docs/DESIGN.md`](docs/DESIGN.md)，保留不覆盖）。
>
> 本工具不提供任何影视/直播资源，所有配置与内容均由你自己提供，请遵守当地法律法规。

---

## 它能做什么（v0.2）

| 能力 | 说明 |
| --- | --- |
| 原生桌面界面 | 默认打开 `TVBox·RS` 窗口（1280×720，可全屏）：顶栏 5 个页面（首页 / 搜索 / 直播 / 收藏 / 设置）+ 遥控器风格方向键焦点导航 |
| 原生播放 | libmpv 渲染到窗口内嵌视频区（D3D11，硬解 `hwdec=auto-safe`）；下沿按钮条：上一集 / «10秒 / 暂停 / 10秒» / 下一集 / 换线路 / 换解析 / 退出（直播：上一频道 / 暂停 / 下一频道 / 退出） |
| TVBox 配置解析 | 标准 `sites / lives / parses` 订阅 JSON；容错 `//`、`/* */` 注释、尾逗号、数字/字符串混用；`lives[].url` 与 `lives[].urls[]` 两种写法 |
| 苹果 CMS 站点 | `api` 为 http(s) 地址的站点走内置 MacCMS v10 适配器：分类、分页、搜索、详情、多条播放线路/选集 |
| 直接填 CMS 地址 | 在「设置」里直接粘贴一个苹果 CMS 接口地址（如 `https://host/api.php/provide/vod/`），会自动合成单站点配置 |
| 聚合搜索 | 配置里所有可搜索（`searchable != 0`）的 HTTP CMS 站点并发搜索，单个站点失败不影响整体 |
| 播放解析 | 直链（m3u8/mp4…）直接播；网页地址并发尝试 `parses`（type 0 网页解析 / type 1 JSON 解析），全失败列出每个解析器的原因，支持「换解析」逐个强制尝试 |
| 直播 | 解析 TXT（`分组,#genre#`）与 M3U（`group-title` / `tvg-logo` / `#EXTVLCOPT` UA·Referer）直播源；分组切换、上下换台；不可播频道置灰 |
| 本地数据 | 继续观看（最近 30 条历史，记录线路/集数）、收藏、上次站点、音量 → `data/native.json` |
| 配置热加载 | 设置页可换配置（URL / 本地 JSON / 内联 JSON / 裸 CMS 地址）；当前配置来源保存在 `data/source.json`，下次启动自动沿用；URL 拉取失败自动回退上次缓存 |
| 浏览器模式 | `bin\tvbox.exe --web`：v0.1 同款 HTTP 服务 + 内嵌 SPA（hls.js、服务端代理 m3u8 重写、图片代理），适合电视/手机/局域网访问 |

**暂不支持**（设置页会明确列出原因）：`csp_xxx` / JAR / drpy 之类需要 JVM 或 JS 运行的爬虫站点；首页 `filters` 筛选 UI；EPG；GBK 编码接口。

---

## 快速开始

### 1. 直接运行（推荐）

```
tvbox-rs\
├─ bin\tvbox.exe          可执行文件（约 13MB）
├─ bin\libmpv-2.dll       播放库（约 118MB，必须和 tvbox.exe 放在一起）
└─ start.bat              双击启动（参数透传给 tvbox.exe）
```

```bat
:: Windows：双击 start.bat，或：
bin\tvbox.exe                                            :: 原生窗口，沿用上次保存的配置
bin\tvbox.exe --config https://example.com/tvbox.json    :: 指定 TVBox 订阅地址
bin\tvbox.exe --config configs\demo.json                 :: 自带演示配置（只有公开直播源）
bin\tvbox.exe --data-dir D:\tvbox-data                   :: 自定义数据目录（默认 ./data）
bin\tvbox.exe --web                                      :: 浏览器/局域网模式（见下）
```

> **没有 `libmpv-2.dll` 会怎样？** 界面照常打开，但点播放时错误卡片会提示找不到 DLL；把 `libmpv-2.dll` 放到 `tvbox.exe` 同目录（或 `mpv\`、`bin\`、`dll\` 子目录）即可。`--web` 模式不依赖它。

### 2. 加载你的 TVBox 配置

- 首次打开若没有任何配置：首页显示引导卡片，按提示进入「设置」（标签栏 `设置`）；
- 「设置」页：在输入框直接键入或用鼠标点输入框，填入 **TVBox 订阅地址 / 本地 JSON 路径 / 内联 JSON / 苹果 CMS 接口地址**，回车或点「加载」（成功后自动保存，下次启动沿用）；
- 设置页同时列出：当前配置来源、站点统计、每个站点是否可用（✓/✗ + 原因）、直播源/解析器数量。

### 3. 键盘 / 遥控器操作

**主界面**

| 按键 | 作用 |
| --- | --- |
| 方向键 | 移动焦点（黄色描边为当前焦点；同排优先，最左/最右内容项按「上」可回到顶栏） |
| 回车 / 空格 | 激活当前项 |
| Esc / Backspace | 返回上一页（详情 → 列表/首页；顶层无操作） |
| 搜索页 / 设置页直接打字 | 自动进入输入框；`Esc` 退出输入，`Enter` 提交（搜索 / 加载配置） |
| 收藏页 `Delete` | 移除当前收藏 |
| `F` | 切换全屏 / 窗口 |

**播放器**（点播与直播共用的底栏按钮条）

| 按键 | 未选中按钮时 | 已选中按钮（按 `↑` 进入 / `↓` 退出） |
| --- | --- | --- |
| `←` / `→` | 快退 / 快进 10 秒 | 上一个 / 下一个按钮 |
| 回车 / 空格 | 播放 / 暂停 | 执行选中按钮 |
| `↑` / `↓` | `↑` 进入按钮条 | `↓` 退出按钮条 |
| `Esc` | 关闭播放器，回到详情 / 直播页 | 同左 |
| `F` | 切换全屏 | 同左 |

鼠标也可以直接点卡片、按钮、输入框。

### 4. 浏览器 / 电视模式（`--web`）

```bat
bin\tvbox.exe --web                          :: 监听 0.0.0.0:9527
bin\tvbox.exe --web --host 127.0.0.1         :: 只允许本机
bin\tvbox.exe --web --port 8080
```

启动后终端打印：

- 本机：`http://127.0.0.1:9527`
- 电视（同一局域网）：`http://<你的局域网IP>:9527` —— 电视/手机浏览器打开即可

Web 模式按键与 v0.1 相同（方向键移动焦点、回车/空格确认、`Backspace`/Esc 返回、播放页 `←/→` 快退快进、`↑/↓` 切到控制条）。

### 5. 命令行参数

| 参数 | 默认 | 说明 |
| --- | --- | --- |
| `-p, --port` | `9527` | 监听端口（仅 `--web` 模式） |
| `-H, --host` | `0.0.0.0` | 监听地址（仅 `--web` 模式）；`127.0.0.1` = 仅本机 |
| `-c, --config` | 无 | 配置来源（URL 或本地 JSON 文件）；不传则沿用上次保存的配置 |
| `--data-dir` | `data` | 数据目录：`source.json`、`config_cache.json`、`native.json` |
| `--web` | 关 | 以浏览器/HTTP 服务模式运行（v0.1 行为）；不加则打开原生窗口 |

```bat
bin\tvbox.exe probe https://example.com/tvbox.json
:: 只加载并检查配置：列出可用站点、不支持的站点、直播源、解析器，不启动界面/服务
```

---

## 从源码构建

本机工具链已装好（Rust 1.101 `x86_64-pc-windows-gnu` + MinGW gcc 在项目上级 `.tools/mingw64`，cargo 走 rsproxy 镜像，见 `tvbox-rs/.cargo/config.toml`）：

```bash
cd tvbox-rs
source scripts/env.sh          # 把 .tools/mingw64/bin 与 ~/.cargo/bin 加入 PATH
cargo test --release           # 19 个单元测试（13 个内核 + 6 个焦点导航）
cargo build --release          # 产物：target/release/tvbox.exe（约 13MB，增量构建约 40s）
cp target/release/tvbox.exe bin/tvbox.exe
```

- 新增依赖：`eframe 0.29`（egui，glow 后端）、`image 0.25`（png/jpeg/webp 解码）、`raw-window-handle 0.6`、`windows-sys 0.59`（仅 Windows）。
- 播放库 `bin/libmpv-2.dll` 来自 [shinchiro/mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake) 的 `mpv-dev-x86_64-*.7z`（解压后取 `libmpv-2.dll`）；程序运行时动态加载它，不需要编译期依赖。
- 换机器从零构建：安装 Rust（`x86_64-pc-windows-gnu` + mingw-w64 gcc）；Linux/macOS 可编译，但原生界面目前仅适配 Windows（`--web` 模式跨平台）。

---

## 自测（无需任何外部影视源）

### 内核 / Web 接口（67 项断言）

```bash
# 终端 1
python scripts/mock_server.py 18601
# 终端 2
bin/tvbox.exe --web --config http://127.0.0.1:18601/config.json --port 19527 --host 127.0.0.1 --data-dir ../.tools/testdata
# 终端 3
python scripts/e2e_check.py 19527 18601     # passed=67 failed=0
```

覆盖：配置解析 / 不支持站点标记 / 分类分页 / 聚合搜索（含失败站点隔离）/ 详情线路 / 直链与网页·JSON 解析器（含全失败）/ m3u8 重写 / 分片代理 / 状态码透传 / 图片代理 / TXT·M3U 直播 / 错误码 / 配置热加载（URL、裸 CMS 地址、内联 JSON、非法配置不破坏旧配置）/ 静态资源。

### 原生界面

用 `.tools/` 下的自测脚本（Python + Pillow；模拟按键/真实 Unicode 键入/截屏）实测通过：首页加载与焦点落地、顶栏与卡片/分类/芯片四向导航、详情 → 立即播放（真实 HLS 在窗口内播放）、换线路失败卡片、收藏切换与收藏页、中文搜索、直播分组/坏频道提示/真实直播播放/按钮条、设置页加载新配置、`F` 全屏、播放中关闭窗口干净退出、`native.json` 落盘。

---

## 目录结构

```
tvbox-rs/
├─ src/
│  ├─ main.rs        入口 / CLI / 模式分发（原生窗口 或 --web）
│  ├─ server.rs      AppState、API 处理器、配置持久化与回退（内核）
│  ├─ config.rs      TVBox 配置模型与归一化（裸 CMS 合成、JSONC 容错）
│  ├─ cms.rs         苹果 CMS v10 适配器
│  ├─ parse.rs       解析器链（并发、超时、网页正则/JSON 提取）
│  ├─ live.rs        TXT / M3U 直播源解析
│  ├─ proxy.rs       播放代理、m3u8 重写、图片代理（--web）
│  ├─ httpc.rs       共享 HTTP 客户端与 Header 校验
│  ├─ cache.rs       内存 TTL 缓存
│  ├─ error.rs       统一错误 → JSON
│  ├─ util.rs        JSONC 清洗、URL/HTML 工具、本机 IP
│  ├─ mpv.rs         libmpv 动态加载封装（Mpv / MpvEvent / 事件线程）
│  ├─ win.rs         Win32 视频子窗口（创建 / 定位 / 显隐 / 销毁）
│  └─ gui/
│     ├─ mod.rs      App 状态、消息循环、路由、顶栏、落地规则、图片抓取
│     ├─ theme.rs    主题/字体/绘制工具 + 空间焦点系统（含 6 项单测）
│     ├─ views.rs    首页 / 列表 / 详情 / 搜索 / 直播 / 收藏 / 设置
│     └─ player.rs   播放状态机、按键、按钮条、错误卡片、mpv 事件
├─ web/              浏览器模式前端（include_str! 进二进制）
├─ configs/demo.json 演示配置（公开直播源）
├─ scripts/          mock_server.py / e2e_check.py / env.sh
├─ docs/DESIGN_V2.md v0.2 设计文档（原生客户端章节、ADR #11~#18、测试、路线图）
├─ docs/DESIGN.md    v0.1 设计文档（保留）
├─ bin/              tvbox.exe · libmpv-2.dll · data/
├─ start.bat         Windows 启动脚本
└─ README.md         v0.1 说明（保留）
```

---

## 常见问题

- **播放报「未找到 libmpv-2.dll」**：把 `libmpv-2.dll` 放到 `tvbox.exe` 同目录；或用 `--web` 模式（基于浏览器 `<video>`，不需要播放库）。
- **播放失败卡片**：卡片里会列出「解析尝试记录」；按 `↑` 选中「换线路」「换解析」（若有）重试，`Esc` 退出。直链地址被防盗链/失效时换线路即可。
- **某个真实流能解析但放不出来**：`libmpv` 基于 ffmpeg，个别多码率 fMP4 HLS 源兼容性差会报 `loading failed`（错误卡片有原因）；换线路/换解析，或换源。
- **站点显示「暂不支持」**：该站点 `api` 是 `csp_xxx` / 空值等，需要 JAR 或 JS 爬虫；同一配置里 HTTP CMS 站点、直播源、解析器不受影响。
- **界面字号在大屏上偏小**：全屏只扩大可用区域，v0.2 未按屏幕尺寸放大 UI（可先用系统缩放）；计划在后续版本加入。
- **安全提示**：原生模式不监听端口；`--web` 默认监听 `0.0.0.0` 且 **没有鉴权**、带通用代理能力，请只在可信局域网使用，不要把端口暴露到公网；需要时用 `--web --host 127.0.0.1` 或防火墙限制。
- **配置重启后丢失？** 成功加载的配置来源会写入 `data/source.json`；用 `--config` 指定时也会保存。
- **许可**：程序代码 MIT；`bin/libmpv-2.dll` 为 mpv 第三方构建（LGPLv2.1+，该构建可能含 GPL 组件），再分发时请遵守其许可。
- **接口清单、数据流、ADR、后续规划**：见 [`docs/DESIGN_V2.md`](docs/DESIGN_V2.md)。
