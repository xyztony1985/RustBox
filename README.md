# RustBox

> **RustBox 是一款仿 TVBox 的 Windows 桌面端播放器**，用纯原生 Rust 编写。
>
> 它直接使用你已有的 **TVBox 配置源**（订阅地址 / 本地 JSON / 苹果 CMS 接口），在电脑上完成点播、直播、搜索、选集与解析播放；**特色功能是投屏**——普通 DLNA 投屏之外，还能让**只要支持 DLNA 的老旧电视**也流畅投屏。
>
> 当前版本：**v0.3.41**。本工具不提供任何影视 / 直播资源，所有配置与内容均由你自己提供，请遵守当地法律法规。
>
> 文档共四份：本文件（简介与用法）、[`docs/DESIGN.md`](docs/DESIGN.md)（唯一设计文档，只保留最新完整需求与界面 / 架构规范）、[`CHANGELOG.md`](CHANGELOG.md)（按版本记录改动，也是 Release 说明来源）、[`AGENTS.md`](AGENTS.md)（给 AI 的开发规则）。

---

## 一、定位：仿 TVBox 的 Windows 桌面端

TVBox 的玩法（订阅配置 → 聚合搜索 / 分类浏览 / 详情选集 / 解析播放 / 直播）在电脑窗口里完整实现，不依赖安卓模拟器或浏览器：

- **原生桌面窗口**：默认 1280×720（最小 960×600，可最大化 / 全屏），记住窗口大小位置；底部控制条、进度条悬停时间气泡、选集浮窗、片头片尾自动跳过、播放进度记忆、视频信息卡片、浅色 / 深色 / 跟随系统主题。
- **内置播放引擎**：默认优先使用系统自带的 WebView2（`<video>` + hls.js），没装则回退 libmpv；支持点击进度条 / 拖柄跳转、自动连播、`←/→` 快退快进、`F` 全屏等。
- **可选组件按需下载**：`ffmpeg.exe`（老设备兼容投屏，约 105MB）与 `libmpv-2.dll`（MPV 引擎，约 123MB）不随安装包分发——设置页「可选组件」卡片一键下载（进度 / 取消 / 重试 / 验证，双重 SHA-256 校验，可配镜像）；投屏面板开了「老设备兼容」但缺 `ffmpeg.exe` 时，状态行右侧也能直接点「下载」，下完自动开启兼容。
- **键鼠 / 遥控器友好**：方向键移动焦点、回车激活、任意页面直接打字即搜索、`Tab` 聚焦频道筛选；鼠标可直接点击频道、卡片、按钮、进度条。
- **本地数据**：继续观看、收藏、进度、片头片尾偏移、主题、窗口几何等都在 `data/native.json`，程序不联网上报任何东西。

## 二、支持 TVBox 配置源

- **标准 TVBox 订阅 JSON**：`sites`（点播站点）、`lives`（直播源）、`parses`（解析器）；兼容 `//`、`/* */` 注释、尾逗号、数字 / 字符串混用、`lives[].url` 与 `urls[]` 两种写法。
- **苹果 CMS 站点**：`api` 为 http(s) 的站点走内置 MacCMS v10 适配器（分类 / 分页 / 搜索 / 详情 / 多线路 / 选集）；在「设置」里粘贴 CMS 接口地址即可自动合成单站点配置。
- **加载方式**：顶栏「设置」最顶部「订阅源」卡片里填入订阅地址 / 本地 JSON 路径 / 内联 JSON / 裸 CMS 地址，回车或点「加载」即用并记住（当前启用存 `data/source.json`）；加载过的订阅源会记在订阅源列表（`data/sources.json`，最多 12 条、当前启用置顶），点击非当前行切换启用，右侧 × 删除；也可用 `--config <地址或文件>` 启动；URL 失败时回退到上次缓存。
- **播放解析**：直链（m3u8 / mp4 …）直接播；网页地址并发尝试 `parses`（网页 / JSON 两类），支持播放中「更多 → 换线路 / 换解析」。
- **直播**：TXT（`分组,#genre#`）与 M3U（`group-title` / `tvg-logo` / `#EXTVLCOPT`）直播源，分组切换、上下换台，直播同样可投屏。
- **聚合搜索**：顶栏搜索框回车，并发搜索所有可搜索站点，结果带站点角标，单站失败不影响整体；自动记录最近 8 条搜索词，光标聚焦搜索框时在其下方弹出「最近搜索」浮窗，点任一记录即可直接重搜；浮窗条目右侧 × 可单条删除，搜索页最近搜索芯片支持右键删除与「清空」。
- **容错**：频道测速与可用性标记、不支持站点（`csp_xxx` / JAR / drpy 等）在设置页说明原因并跳过。

## 三、特色功能：DLNA 投屏（老旧电视也能投）

**只要电视支持 DLNA 投屏（UPnP / AVTransport），就能把电脑上正在播的内容投过去**——程序按本机每张网卡分别做 SSDP 搜索，多网卡 / 虚拟机 / VPN 环境也能找到真实电视；面板里点哪台就投哪台，换集 / 换线路 / 换台自动同步，最近投过的设备排在前面，可随时断开或换设备。

**老旧电视的兼容模式（「老设备兼容」）**：很多老电视只认简单 HTTP 的 MPEG-TS 流，不认识 m3u8、也连不上带防盗链的片源。**旧设备投屏失败才打开**投屏面板底部的「老设备兼容」开关：

- 由本机 `ffmpeg.exe` **边转边播**：把片源实时封装 / 转码为连续 MPEG-TS，经本机 HTTP（`/cast/<token>.ts`）分块喂给电视，电视无需认识 m3u8、也无需能直连片源；H.264 + AAC/MP3 单文件直拷，其余与 HLS / DASH 分段流转码（跨插播广告不断流）。
- **从哪里播起就从哪里转起**：HLS 片源由程序自己取 m3u8，裁出从当前播放位置所在分片开始的播放列表交给 ffmpeg 直接抓该分片（起点对齐分片边界），不必从头转；分片表与帧率探测结果有内存缓存，再次拖动直接复用。
- **拖动进度 / 换集 / 换台不中断电视**：旧链接继续给电视供流，新位置的中继在后台准备好并预热完成后才让电视切到新链接，切换成功才停旧中继；连续调整只追最新目标，准备失败不碰电视继续播原内容。
- 提前缓存后续内容（含暂停时，默认 30 分钟可配），预转下一集；电视中途断开自动按当前位置续播；投屏中同样自动跳片头片尾；10 秒未连上提醒检查防火墙。

**投屏怎么用**：播放中点控制栏「投屏」（或按 `C`）→ 等 2～3 秒搜到设备 → 点设备行（或 `↑/↓` + 回车）→ 就绪后电视开始播放。旧设备投屏失败（黑屏 / 转圈 / 提示不支持）时，再点面板底部同一行的「老设备兼容」开关重投一次即可（悬停有说明）。投屏中再点「投屏中」可断开并切回本机（接着电视播到的位置继续）。

**不支持**的投屏协议：Google Cast / AirPlay（仅 DLNA / UPnP AVTransport）。普通投屏要求电视能直接访问片源地址，因此不能拖进度；老设备兼容模式才支持拖动、跳转与自动跳过。

---

## 快速开始

```
tvbox-rs\
├─ bin\rustbox.exe        可执行文件（约 14MB，双击不弹黑窗）
├─ bin\WebView2Loader.dll  WebView2 引擎加载器（约 160KB，必须与 rustbox.exe 放在一起）
├─ bin\libmpv-2.dll        可选：MPV 引擎播放库（默认 WebView2 引擎不需要；设置页「可选组件」可一键下载）
├─ bin\ffmpeg.exe          可选：仅勾选「老设备兼容」投屏时才需要（设置页「可选组件」可一键下载，也可自行放置，需含 libx264 的构建）
└─ start.bat               双击启动（参数透传给 rustbox.exe）
```

```bat
bin\rustbox.exe                                            :: 原生窗口，沿用上次保存的配置
bin\rustbox.exe --config https://example.com/tvbox.json    :: 指定 TVBox 订阅地址
bin\rustbox.exe --config configs\demo.json                 :: 自带演示配置（仅公开直播源）
bin\rustbox.exe --data-dir D:\rustbox-data                 :: 自定义数据目录（默认 ./data）
bin\rustbox.exe --web                                      :: 浏览器 / 局域网模式（见下）
```

- **首次使用**：打开后在顶栏「设置」填入你的 TVBox 订阅地址 / 本地 JSON / 苹果 CMS 接口，回车即开始加载。
- **组件需求**：有系统自带的 WebView2 Runtime（Windows 11 与多数 Win10 已预装）时只需 `rustbox.exe` + `WebView2Loader.dll`；`ffmpeg.exe` 仅「老设备兼容」投屏需要（也可用环境变量 `RUSTBOX_FFMPEG` 指定完整路径）；`libmpv-2.dll` 仅切到 MPV 引擎时需要。缺少时不用手动找：设置页「可选组件」卡片可一键下载（默认从 GitHub Release `components-1` 获取，下载后自动校验 SHA-256 并放到 `rustbox.exe` 同目录；只读目录回落 `%LOCALAPPDATA%\RustBox\components`），也可自行放到 `rustbox.exe` 同目录。
- **`--web` 浏览器 / 电视模式**：`bin\rustbox.exe --web`（默认 `0.0.0.0:9527`，`--host` / `--port` 可改），终端会打印局域网地址，电视或手机浏览器打开即可访问，按键与原生版一致。默认无鉴权，请只在可信局域网使用。
- **命令行**：`--version` 打印版本；`probe <配置地址>` 只检查配置并列站点 / 直播源 / 解析器，不起界面；`--config` / `--data-dir` 如上表。

### 常用按键

| 场景 | 操作 |
| --- | --- |
| 主界面 | 方向键移动焦点、回车激活、`Esc` 返回；任意页面直接打字即进顶部搜索框，`Tab` 聚焦频道筛选 |
| 播放器 | 空格或点画面播放 / 暂停；点击或拖动进度条跳转（时间在进度条左下方，悬停显示时间点气泡）；`←/→` ±10 秒；`PgUp/PgDn` 上一集 / 下一集；`F` 全屏（退出全屏点底栏「退出全屏」或按 `Esc`）；`C` 投屏；点底栏「小窗」（全屏按钮左侧）或按 `M` 进入右下角小窗播放（点画面或小窗「全屏」回整屏）；鼠标移到最右「更多」自动展开（换线路 / 换解析 / 片头 / 片尾，悬停菜单行有操作说明）；悬停左下「i」看视频信息，播放地址 / 转码地址旁的复制图标可一键复制地址；`Esc` 逐级收起浮窗 / 退出全屏 / 关闭播放器 |
| 片头片尾 | 播放中点右下「更多」→ 左键点「片头」/「片尾」行记录当前位置，右键点该行清除，悬停该行滚轮可微调；之后每集自动跳片头、播到片尾前自动切下一集（投屏中不能记录 / 清除） |
| 投屏面板 | `↑/↓` 选设备、回车连接、`Esc` 关闭；鼠标点设备行即投；底部同一行：左「老设备兼容」开关；右侧按实际显示从右往左排「断开投屏」（投屏中）/「重新搜索」；其下一行小字提示当前状态——开了兼容但缺 `ffmpeg.exe` 时这条提示右侧会出现「下载」（下载中变「取消」+ 细进度条，失败可「重试」） |

---

## 从源码构建与发布

```bash
cd tvbox-rs
source scripts/env.sh          # 把 .tools/mingw64/bin 与 ~/.cargo/bin 加入 PATH
cargo test --release           # 126 个单元测试（另有 1 项需真实局域网的手动测试默认 ignored）
cargo build --release          # 产物：target/release/rustbox.exe
cp target/release/rustbox.exe bin/rustbox.exe
cp target/release/WebView2Loader.dll bin/WebView2Loader.dll
```

- 工具链：Rust `x86_64-pc-windows-gnu` + mingw-w64 gcc；主要依赖 `eframe`（egui）、`wry`（WebView2）、`reqwest`、`windows-sys`。Linux / macOS 可编译 `--web`，原生界面目前仅 Windows。
- 图标：`python scripts/make_icon.py` 生成 `assets/rustbox.ico` 与 `rustbox_preview.png`，`build.rs` 把图标编进 exe 资源。
- **CI / CD**：推送到 GitHub 后 `.github/workflows/ci.yml` 自动构建 + 测试并打包 zip（`rustbox.exe`、`WebView2Loader.dll`、`README.md`、`docs/DESIGN.md`、`CHANGELOG.md`、`configs/demo.json`）；`main` 上版本号变化时自动打 `v<版本>` 标签并用 `CHANGELOG.md` 对应小节生成 Release 说明。
- **发版流程**：更新 `docs/DESIGN.md` 正文为最新口径 → 在 `CHANGELOG.md` 顶部加 `## [v<版本>] - 日期` → 需要时更新本 README → 改 `Cargo.toml` 版本号 → 提交推送 `main`。
- **自测**：`cargo test --release`（单元测试，真实 ffmpeg 相关测试在缺少 `bin/ffmpeg.exe` 时自动跳过）；`scripts/mock_server.py` + `scripts/e2e_check.py` 可跑 67 项内核 / Web 接口断言；另有真窗口驱动脚本在仓库外 `.tools/`。

目录与模块说明见 [`docs/DESIGN.md`](docs/DESIGN.md) §4：`config.rs`（TVBox 配置）/ `maccms.rs` / `tvbox.rs`（搜索与解析）/ `proxy.rs`（播放代理）/ `dlna.rs`（DLNA 发现与控制）/ `castrelay.rs`（老设备投屏中继）/ `webview.rs` + `mpv.rs`（播放引擎）/ `gui/`（界面与状态机）/ `api.rs` + `web/`（`--web` 模式）。

---

## 常见问题与限制

- **没有 `ffmpeg.exe` / `libmpv-2.dll` 能用吗？** 能：默认只需 `rustbox.exe` + `WebView2Loader.dll`（+ 系统 WebView2 Runtime）；`ffmpeg.exe` 仅老设备兼容投屏需要，`libmpv-2.dll` 仅 MPV 引擎需要。需要时到设置页「可选组件」点「下载」即可（投屏面板缺 `ffmpeg.exe` 时状态行右侧也有「下载」）；下完自动校验并生效，已装好的可点「验证」与内置组件包 r1 比对。
- **组件下载失败 / 很慢 / 想离线装？** 失败原因会显示在组件行（或投屏面板状态行），点「重试」即可；可换下载镜像：在 `data/native.json` 把 `component_mirror` 设为镜像前缀（如 `https://mirror.example.com/rb/`，或设环境变量 `RUSTBOX_COMPONENT_MIRROR`）；也可点「复制下载地址」手动下载两个 zip，解压后把 `ffmpeg.exe` / `libmpv-2.dll` 放到 `rustbox.exe` 同目录（「打开组件目录」可直接定位）。手动放置的其他版本仍可使用，「验证」会标注「已就绪（手动放置的版本）」。
- **搜不到电视？** 确认电视与电脑在同一局域网、电视端已打开 DLNA / 多屏互动开关、VPN 未接管全部流量，Windows 防火墙弹窗选「允许」。
- **投屏后电视转圈 / 黑屏 / 提示格式不支持？** 普通投屏要求电视能直接访问片源地址；老电视或不支持 HLS / 带防盗链 / 仅本机可达的片源，请打开「老设备兼容」开关再投（需 `ffmpeg.exe`）。
- **投屏中拖动进度会中断电视吗？** 不会：老设备兼容模式下旧链接继续给电视供流，新位置准备好并预热完成后才切到新链接；准备失败电视继续播原内容。界面覆盖层会提示「正在准备新位置 … / 正在切换电视…」。
- **投屏中能操作吗？** 换集 / 换线路 / 换台自动同步到电视；老设备兼容模式可拖进度 / 跳转；暂停由电视遥控器控制；断开投屏后本机接着电视播到的位置继续。
- **缺失的 TVBox 能力**：需要 JVM / JS 的爬虫站点（`csp_xxx`、JAR、drpy）、首页 `filters` 筛选、EPG；投屏仅 DLNA（不支持 Google Cast / AirPlay）；老设备兼容投屏吃 CPU（低配机器投 4K / HEVC 可能吃力），切换新位置需等新中继就绪（一般数秒，期间电视播旧内容），电视端换地址本身有约 0.5～2 秒加载。
- 完整限制见 [`docs/DESIGN.md`](docs/DESIGN.md) §6。

## 许可

程序代码 MIT；`bin/WebView2Loader.dll` 为 Microsoft WebView2 SDK 加载器；`bin/libmpv-2.dll` 为 mpv 第三方构建（LGPLv2.1+，可能含 GPL 组件）；`ffmpeg.exe` 为可选第三方程序（自行从官方渠道获取并遵守其许可），不在仓库内；可选组件压缩包发布在 GitHub Release 的 `components-1` 标签下。
