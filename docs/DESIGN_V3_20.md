# RustBox 设计文档 v3.20（v0.3.20）

> **文档约定（v0.3.2 起）**：**本文正文只记录「截至当前版本的最新设计要求」**——v3 / v3.1 / v3.2 / v3.3 / v3.4 / v3.5 / v3.6 / v3.7 / v3.8 / v3.9 / v3.10 / v3.11 / v3.12 / v3.13 / v3.14 / v3.15 / v3.16 / v3.17 / v3.18 / v3.19 / v3.20 的全部有效设计已合并进正文，
> 不再在正文里标注「某版本改了什么」；中间过程的需求变更统一按版本记录在文末 **§14 变更记录**。
> 以后每次迭代：直接修订正文 + 在 §14 追加一行。
>
> 前序文档保留不覆盖：[`DESIGN.md`](DESIGN.md)（v1：HTTP 服务 + 浏览器播放器）、[`DESIGN_V2.md`](DESIGN_V2.md)（v2：原生 egui 窗口 + libmpv 嵌入）、
> [`DESIGN_V3.md`](DESIGN_V3.md)（v0.3.0：RustBox 更名 + 三入口顶栏 + 双栏点播 + 浅深主题）、[`DESIGN_V3_1.md`](DESIGN_V3_1.md)（v0.3.1：滚动 / 进度条修复）、
> [`DESIGN_V3_2.md`](DESIGN_V3_2.md)（v0.3.2：全屏 / 投屏 / 外观按钮 / 历史删除 / 精致化）、[`DESIGN_V3_3.md`](DESIGN_V3_3.md)（v0.3.3：投屏发现算法修复）、
> [`DESIGN_V3_4.md`](DESIGN_V3_4.md)（v0.3.4：老设备兼容本机转码投屏 + 断流 / 拖动修复）、[`DESIGN_V3_5.md`](DESIGN_V3_5.md)（v0.3.5：进度条悬停时间点 / GUI 子系统 / exe 图标 / 投屏列表点选）、
> [`DESIGN_V3_6.md`](DESIGN_V3_6.md)（v0.3.6：投屏点击即时反馈 / 连接准备全异步）、> [`DESIGN_V3_7.md`](DESIGN_V3_7.md)（v0.3.7：窗口 / 任务栏图标与 exe 同源 + README 现状化）、[`DESIGN_V3_8.md`](DESIGN_V3_8.md)（v0.3.8：投屏列表最近投屏置顶 + 老设备兼容默认不勾选并记住）、[`DESIGN_V3_9.md`](DESIGN_V3_9.md)（v0.3.9：原生标题栏跟随主题与播放界面 + 顶栏搜索 / 设置页表单控件融合）、[`DESIGN_V3_10.md`](DESIGN_V3_10.md)（v0.3.10：播放界面选集入口 + 悬停浮窗 + 上一集 / 下一集快捷按钮）、[`DESIGN_V3_11.md`](DESIGN_V3_11.md)（v0.3.11：自动跳过片头片尾（设置页全局秒数；v0.3.12 改为播放界面按片标记））、[`DESIGN_V3_12.md`](DESIGN_V3_12.md)（v0.3.12：每部片单独记录偏移 + 播放底栏「片头」「片尾」按钮；v0.3.13 起偏移显示在按钮内、右键清除）、[`DESIGN_V3_13.md`](DESIGN_V3_13.md)（v0.3.13：片头 / 片尾按钮左键记录、右键清除，按钮内小字显示偏移量 mm:ss）、[`DESIGN_V3_14.md`](DESIGN_V3_14.md)（v0.3.14：兼容投屏从当前进度起转 / 播放进度记忆 / 控制条 5 秒自动隐藏 / 视频信息「i」卡片）、[`DESIGN_V3_15.md`](DESIGN_V3_15.md)（v0.3.15：窗口大小与位置记忆——关闭时保存、重开还原；最大化状态 / 离屏兜底；关窗口顺手记播放进度）、[`DESIGN_V3_16.md`](DESIGN_V3_16.md)（v0.3.16：投屏中信息卡片加显「转码地址」）、[`DESIGN_V3_17.md`](DESIGN_V3_17.md)（v0.3.17：投屏中自动跳片头片尾）、[`DESIGN_V3_18.md`](DESIGN_V3_18.md)（v0.3.18：播放界面优化——剧名旁选集 / 信息行并入视频信息卡片 / 画面点击暂停 / 标题栏图标）、[`DESIGN_V3_19.md`](DESIGN_V3_19.md)（v0.3.19：标题栏图标悬停提示 / 全屏自绘顶栏与退出全屏图标 / 暂停大浮标 / 选集底部上下集）。
> v1 / v2 的内核（配置解析、CMS 适配、解析器、代理、缓存、`--web` 模式）不变，本文不再重复，只描述 v3 起的界面与播放层设计。

## 0. 一句话

**RustBox 是纯原生 Rust 桌面客户端（egui 自绘界面 + libmpv 嵌入播放，release 版为 Windows GUI 子系统、双击不弹黑窗，exe 带黄色播放图标，窗口标题栏左上角与任务栏 / Alt-Tab 图标与 exe 图标同源一致；**原生标题栏跟随外观（浅色 / 深色与顶栏同色，进入固定暗色的播放界面时标题栏也变暗色），顶栏搜索与设置页表单融合为统一的圆角输入条**）。当前界面的基线是：顶栏「点播 / 直播 / 设置 + 常驻搜索框 + 右上角深浅色切换按钮」，
点播页「左侧频道栏（筛选 / 标签 / 响应时间排序 / 测速）+ 右侧内容」双栏，浅色 / 深色主题（默认跟随系统）；
播放器支持进度条点击拖动（鼠标悬停实时显示所在位置时间点）、**选集（剧名旁的「选集 X/N」入口——v0.3.18 起从底栏移到剧名右边，鼠标移到即展开剧集浮窗，浮窗底部带上一集 / 下一集两个快捷按钮（v0.3.19 从头部挪到底部，离选集入口最近），`PgUp` / `PgDn` 直接切换上下集）、**自动跳过片头片尾（每部片单独记录：点播播放底栏「片头」「片尾」两个按钮，左键点一下就把当前播放进度记为本片的片头偏移 / 距结尾的片尾偏移并在按钮文字下方以小字 mm:ss 显示偏移量，右键清除该偏移；每集开播自动跳到片头之后，播到片尾前自动切下一集；老设备兼容投屏中同样按电视播放位置估算自动跳片头片尾）**、全屏播放与 DLNA/UPnP 投屏（按本机每个 IPv4 网卡接口逐接口 SSDP 搜索，多网卡机器也能发现局域网电视；**投屏设备列表把最近投屏过的设备排在最前**；点哪台就立刻选中哪台并连接，连接准备全部在后台进行、界面不卡；「老设备兼容」默认不勾选、记住上一次勾选状态，可选由本机 ffmpeg 分块转码成 MPEG-TS 边转边播，旧电视也能投屏，该模式下进度条可拖动 / `←/→` 跳转、电视断开会自动续播）；**老设备兼容投屏从本机当前播放位置接着播（中继以当前进度为起点，投屏期间按「中继起点 + 电视连上后经过的时间」估算电视播到的位置，断开投屏后本机回到该位置继续播）**；**播放进度记忆（退出播放 / 断开投屏 / 换集前 / 每 5 秒自动记下当前集的播放位置，下次播放同一集自动跳回上次位置并提示「已回到上次播放位置 mm:ss」；开头 3 秒内不覆盖旧记录，已在结尾 3 秒内或自然播完 / 自动跳片尾切下一集则清掉记录、下次从头播；首页「继续观看」卡片显示看到第几集 / 哪个位置）**；**控制条自动隐藏（窗口与全屏播放时鼠标在画面上静止 5 秒自动隐藏底部控制条，移动鼠标 / 任意按键 / 暂停 / 打开投屏面板或选集浮窗 / 弹出提示 / 按钮有键盘焦点时立即重新显示）**；**视频信息「i」圆（控制条最右侧的圆圈小写 i，鼠标悬停时在控制条上方弹出信息卡片：剧集 / 集名 / 站点 / 线路 / 投屏（v0.3.18：原剧名底下的信息行并入卡片）+ 视频编码 / 画面 / 音频编码 / 解码方式 / 码率与播放地址，投屏中技术行只显示投屏状态说明，老设备兼容投屏时另列下发给电视的「转码地址」）**；**标题栏图标按钮（v0.3.18：窗口模式播放界面把「投屏」「全屏」两个按钮以图标形式放在 Windows 原生标题栏系统按钮左侧，悬停高亮、投屏中投屏图标变强调色；v0.3.19：悬停图标显示文字提示（「投屏 (C)」「全屏 (F)」「退出全屏 (Esc)」）；全屏时鼠标移到屏幕顶部 48px 内显示自绘顶栏（黑底 + 剧名 + 右上角两图标，第二个变为「退出全屏」），离开即隐藏，键盘 `C` 投屏、`Esc` / `F` 退出全屏照旧；v0.3.20：图标放大——字形占条高 68%（原 46%）、窗口标题栏图标格加宽到 1.5 倍标题栏高、全屏图标宽 56，普通态文字色提亮）**；**画面点击暂停 / 播放（v0.3.18：本机播放时鼠标左键点画面切换暂停 / 播放，投屏中 / 浮窗 / 面板 / 信息卡片打开时不触发；v0.3.19：暂停时画面正中显示大号圆形暂停浮标——深色半透明圆底 + 浅色圆环 + 白色播放三角，分层窗真 alpha 透明且鼠标穿透，点击浮标与点画面等效即可恢复播放）**；**播放界面关闭窗口回到上一页（v0.3.20：播放时点窗口右上角关闭按钮 × / Alt+F4 不退出整个程序，而是保存进度、停播、断开投屏、退出全屏后回到播放前的页面；非播放界面关闭才退出应用）**；**投屏中自动跳过片头片尾（v0.3.17：老设备兼容投屏时按「电视播放位置估算」套用同一套片头 / 片尾偏移——片头 = 本机中继从片头之后重建并让电视重新加载，片尾 = 自动切下一集且下一集中继直接从片头之后起转；普通投屏由电视直连片源、本机不知道电视进度，不参与）**；**窗口大小与位置记忆（关闭窗口时记住上次的窗口大小、位置以及是否最大化，下次打开原样还原；最大化关闭 → 重开仍最大化、取消最大化即回到上次正常几何；保存的位置已不在任何显示器上时自动挪回主显示器中央）**；「继续观看」可单条删除 / 清空。**

## 1. 需求（用户原文要点，全部有效）

**v0.3.20 新增需求**

- 「1、播放界面的投屏按钮和全屏按钮再放大一些，现在看起来不是很明显 2、播放界面，点击右上角的关闭按钮，改为不是退出整个应用程序，而是回到播放前的页面」→ ① **放大标题栏图标**：图标字形占条高的比例 `TITLE_ICON_SCALE` 由 0.46 提到 0.68（经 `title_icon_px(bar_h)` 统一换算，窗口标题栏与全屏顶栏共用），窗口模式图标格宽由 `cap_h × 1.25` 加宽到 `cap_h × 1.5`（悬停高亮格同步变大），全屏顶栏 `FS_ICON_BTN` 由 48 增到 56；普通态图标颜色由 `(204,211,224)` 提亮为 `(228,233,242)`、悬停为纯白 + 格底 `(40,46,62)`（原 `(32,35,46)`）、投屏中悬停 `(255,226,148)`；图标仍是同样的矢量轮廓（投屏框 + 信号弧 / 全屏四角折线 / 退出全屏四角向内箭头），放大后线条按比例变粗、更醒目。② **播放界面关闭按钮回到播放前的页面**：`App::update` 开头检测 `ctx.input(|i| i.viewport().close_requested())`，若在播放器里（`close_request_returns_to_previous(self.player.is_some())` 纯函数）→ 发 `ViewportCommand::CancelClose` 取消退出，并调 `player::close_player(self, ctx)`——保存当前集进度 + toast「已记住播放进度 mm:ss」、`m.stop()`、隐藏视频子窗口、清投屏（`cast_forget`）、若全屏则回窗口模式；窗口仍留在原路由（详情 / 首页 / 直播 / 搜索等，即「播放前的页面」）。不在播放器里点关闭才真正退出应用（`on_exit` 照旧写窗口几何与进度）。全屏中 Alt+F4 同样回到播放前页面并恢复窗口模式。

**v0.3.19 新增需求**

- 「1、图标需要鼠标移上去，有文字提醒，比如投屏、全屏。全屏后没有退出全屏的按钮。考虑全屏后，当鼠标移到顶部时显示标题栏，同时全屏按钮可以点击，以便退出全屏。2、点击播放界面暂停时，需要显示中间有一个大的悬浮图标，以明确是暂停效果，同时点击该图标又可以恢复播放 3、把选集悬浮窗的“上下集”那一栏挪到底部，方便鼠标在选集位置时，以最近距离快速挪到上下集」→ ① **图标悬停提示**：新增 owner 弹窗 `RustBoxTitleTip`（`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT`，`WM_NCHITTEST` 返回 `HTTRANSPARENT` 鼠标穿透），鼠标移到标题栏图标上时在图标正下方弹出深色圆角小提示，纯函数 `title_tip_text(idx, cast_on, fullscreen)` 决定文案（投屏：「投屏 (C)」/ 投屏中「投屏中 · 点击查看」；全屏：「全屏 (F)」/ 全屏中「退出全屏 (Esc)」），移开 / 状态切换 / 图标隐藏即收起；`RustBoxTitleIcons` 用 `GetTextExtentPoint32W` 量字宽自适应提示宽度、`CreateRoundRectRgn` 圆角 7px、`DrawTextW` 居中绘制，拖动窗口时提示跟随图标。② **全屏顶部标题栏 + 退出全屏**：全屏时每帧 `fs_top_bar_visible(fullscreen, cursor_y, screen_top)`（光标位于屏幕顶部 48px 逻辑像素内）决定 `App.fs_top_bar`；为真时屏幕顶部绘制 48px 纯黑顶栏（底部 1px `pal.line` + 左侧剧名），视频子窗口下移 48px 不被遮挡；覆盖窗图标改由 `fs_icon_rect(left, top, right, ppp)` 贴屏幕右上角（`FS_TOP_H = 48`、`FS_ICON_BTN = 48`、`FS_ICON_MARGIN = 12`），全屏时右侧图标改画「退出全屏」（`kind = 2`，四角向中心的箭头 `exit_fullscreen_cov`），点击即 `TITLE_ACT_FULLSCREEN` → `set_fullscreen(!fullscreen)` 退出全屏；全屏时左侧图标仍为「投屏」，点击打开投屏面板；`sync_title_icons` 多一个 `fullscreen` 参数，`visible = player.is_some() && (!fullscreen || fs_top_bar)`。③ **暂停大浮标**：新增分层窗 `RustBoxPauseBadge`（`WS_POPUP`、`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT`，`WM_NCHITTEST → HTTRANSPARENT` 鼠标穿透），本机播放暂停时在视频区正中显示直径 136 逻辑像素的圆形浮标（深色半透明圆底 + 浅色圆环 + 白色播放三角），像素由 `paint_pause_pixels` 生成预乘 alpha ARGB 位图，`UpdateLayeredWindow(ULW_ALPHA)` 输出真 alpha 透明；是否显示由纯函数 `pause_badge_wanted(status, paused, casting, overlay_open)` 判定（仅本机 `Playing && paused` 且投屏面板 / 选集浮窗 / 信息卡片都未打开）；浮标鼠标穿透，点击由既有的画面左键轮询接管（点在浮标中心即落在画面内 → `toggle_pause`），恢复播放即隐藏。④ **选集浮窗上下集挪到底部**：`EP_HEAD_H = 62`、`EP_FOOT_H = 48`；头部只留标题「选集」+ 第 X / N 集 + 正在播放集名（副标题可用宽改为整行）；新增纯函数 `ep_quick_rects(panel) -> (prev, next)`（各 80×30、间隔 8、距底 9、左侧 `panel.left + EP_PAD`），在底部按钮行画「上一集」「下一集」+ 右侧小字操作提示；`ep_step` 不清固定态，切集后浮窗保持展开。

**v0.3.18 新增需求**

- 「优化播放界面：1、剧名底下的信息，去掉，红框的部分挪到视频信息内（这样考虑是因为播放的集数在选集那里已经有了，至于红框的信息不是很重要，把它隐藏在视频信息内即可）2、选集考虑移到剧名旁边 3、画面支持点击暂停和播放 4、投屏按钮、全屏按钮移到顶部的标题栏，考虑通过图标的方式呈现」→ ① 控制条左侧去掉剧名底下的副标题行（集数 / 集名 / 站点 / 线路 / 解析 / 投屏中），这些信息改由视频信息卡片新增的「来源行」显示（`info_source_rows(PlayerKind, SourceCtx)`：点播 `剧集 / 集名 / 站点 / 线路 / 解析`，直播 `频道 / 来源`，投屏中追加 `投屏 投屏中：设备名`；卡片副标题只留剧名）；② 「选集 X/N」入口从底栏按钮移到剧名右侧（`ep_chip_geom` 计算截断后的剧名与入口矩形，全屏同样如此；悬停展开 / 点击固定 / 空白与 `Esc` 收起 / 键盘操作全部保留，浮窗锚定入口并夹在屏幕内）；③ 画面区鼠标左键点击切换暂停 / 播放（mpv 子窗口吃掉了画面区的鼠标事件，改为每帧轮询 `GetAsyncKeyState(VK_LBUTTON)` 取按下沿 + 轮询到的光标位置判断是否落在画面区；投屏中、解析 / 缓冲、浮窗 / 面板 / 信息卡片打开时不触发；进入播放器的那一下点击不算）；④ 底栏去掉「投屏」「全屏」按钮，改在窗口标题栏放两个自绘图标按钮（`win::sync_title_icons`：owner = 主窗口的 `WS_POPUP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` 覆盖窗，贴在系统最小化按钮左侧，主窗口子类化跟随移动 / 缩放，点击经原子变量 + `request_repaint` 通知主循环；全屏时标题栏不可见，图标隐藏，按 `C` 打开投屏面板、`Esc` / `F` 退出全屏）。

**v0.3.17 新增需求**

- 「投屏时没有按照设定的，自动跳片头片尾」→ 根因两条：① `apply_auto_skip` 开头 `if app.cast.active.is_some() { return; }`，投屏中完全不判定；② 投屏中换集 / 换线 / 换台的 `cast_play_remote` 总是 `cast_play_at(url, title, 0)` 从 0 起转，新一集片头不会被跳过。现改为：老设备兼容投屏（本机中继在跑、电视已连上）按 `cast_watch_pos()`（电视播放位置估算 = 中继起点 + 电视连上后经过的时间）套用同一套片头 / 片尾偏移——片头 = 中继从片头之后重建（`cast_seek_to` → `cast_seek`，电视重新加载），片尾 = 自动切下一集；新一集（投屏连接 / 投屏中换集 / 自动连播）的起转点由 `cast_start_plan(app)` 决定：本片设了片头偏移且还在片头内 → 中继直接从片头之后起转并 toast「已自动跳过片头 mm:ss」。普通投屏（电视直连片源、本机不知道电视进度）不参与。

**v0.3.16 新增需求**

- 「那个I的小图标在投屏状态时显示的播放地址是原始的地址吧？是否可以把转码后的地址也加上？」→ 信息卡片的地址行改由 `info_url_rows(resolved, raw_url, cast_url)` 生成：`播放地址`（解析后的片源地址，没有则原始地址）之后，老设备兼容投屏且本机转码中继在跑时增加一行 `转码地址`（`http://<本机 IP>:<端口>/cast/<token>.ts`，即真正下发给电视的 `SetAVTransportURI` 地址，最多折 2 行）；普通投屏由电视直接拉片源地址，不另列。

**v0.3.15 新增需求**

- 「关闭窗口后，要记住上次的大小和位置，以便重新打开时还原」→ `native.json` 新增 `window: {w, h, x, y, max}`（客户区尺寸 / 外层窗口左上角 / 是否最大化，egui 逻辑点）；启动按它 `with_inner_size + with_position` 还原，上次最大化关闭的启动首帧发 `ViewportCommand::Maximized(true)`（运行时不再用 `with_maximized`，避免建窗时位置 / 尺寸把最大化冲掉）；运行中每帧跟踪窗口几何（非最大化 / 非全屏 / 非最小化时才更新正常几何，350ms 节流落盘）、退出时再写最终快照；全屏 / 最小化期间不覆盖正常几何；保存位置离屏（拔掉副屏 / 改分辨率）时启动自动挪回主显示器工作区中央；点标题栏 × / Alt+F4 关窗也会顺手记下当前集播放进度。

**v0.3.14 新增需求**

- 「兼容老设备的投屏，似乎没有根据当前播放的进度来。比如我当前看到3分钟，这个时候点投屏，投屏是从0开始。」→ 老设备兼容投屏（本机转码中继）以**本机当前播放位置**为起点 `-ss` 起转（`cast_start_ms`：<2 秒从头；否则毫秒取整并夹在 `(总时长-1s)` 内；不影响普通投屏）。
- 「退出当前播放时，需要记住播放的进度，下次播放能回到上一次的进度」→ 每集一份播放进度（`native.json` 的 `resume`，键 `站点键|影片 id|集序号`）：退出播放 / 断开投屏 / 换集 / 换线路 / 每 5 秒静默保存；再次播放同一集在文件加载完成后自动 `seek` 回上次位置并提示「已回到上次播放位置 mm:ss」；开头 3 秒内不覆盖旧记录、结尾 3 秒内 / 自然播完 / 自动跳片尾切集视为看完并清记录；首页「继续观看」卡片显示「看到第 N 集 mm:ss · 点击继续」。
- 「本机播放时，鼠标有一段时间没在播放界面上移动（比如5秒钟），自动隐藏底部的控制信息，当鼠标移动回播放界面再显示」→ 窗口与全屏统一：鼠标（或键盘 / 无操作）静止 5 秒自动隐藏整条控制条（`bar_h = 0`，视频占满），移动鼠标 / 按键 / 显示条件满足时重新出现；暂停、缓冲、投屏面板、选集浮窗、信息卡片、弹出提示、键盘焦点在按钮上、鼠标按下、指针停在底部 120px 内时不隐藏。
- 「在播放界面找一个位置，放一个圆圈，里面是一个小“i”的图标。当鼠标移上去时，显示当前播放视频的详细信息，主要包括播放地址、视频的编码等」→ 控制条最右侧圆圈小写 i（`INFO_BTN_R = 14`），悬停时隐藏 mpv 子窗口、在其上方弹出 480px 宽卡片：视频信息（视频编码 / 画面 W × H · fps / 音频编码 · Hz · 声道 / 解码方式（软解 / 硬解 + hwdec）/ 码率（视频 / 音频））+ 播放地址（折行，与解析前不同的原始地址另行折行）+ 投屏中只显示「投屏中：由电视播放，本机不解码」与地址。

**v0.3.13 新增需求**

- 「片头片尾左键点击是把当前播放进度记录为偏移量，右键点击是清除偏移设置。设置偏移量后，在片头片尾按钮内显示偏移量，不要占用过大空间，比如在片头的文字下面加小字的偏移量，偏移量使用mm:ss方式显示」→ 左键 = 记录当前进度（不变）；右键「片头」/「片尾」= 清除本片对应偏移（取代 v0.3.12 的「在开头 / 结尾 1 秒内点一下即清除」）；已记录偏移时在按钮文字下方加一行小字显示偏移量（`mm:ss`，≥1 小时 `h:mm:ss`），不额外占宽度；右键清除而本来没有设置时提示「本片尚未设置片头 / 片尾偏移」。

**v0.3.12 新增需求（对 v0.3.11 的纠正）**

- 「片头片尾的偏移时长放在设置里面是不对的，因为每部片的偏移量不同，要放在播放界面，增加两个按钮叫“片头”和“片尾”，点击按钮的时候，把当前播放进度记录为偏移量」→ 删除设置页的「播放 · 自动跳过片头片尾」卡片与全局 `skip_intro / skip_outro`；改为**每部片单独记录**：点播播放底栏新增「片头」「片尾」两个按钮，点击时把当前播放进度记为该影片的片头偏移（从片头起跳到此处）/ 片尾偏移（距结尾多少秒切下一集），存 `native.json` 的 `skip_marks`（键 `站点键|影片 id`），已记录时按钮显示激活态并 toast 提示；在开头 1 秒内点「片头」、结尾 1 秒内点「片尾」视为清除该偏移。记录只改偏移、当前集不回跳，下一集开播 / 下次播放按新偏移自动跳过。

**v0.3.11 新增需求**

- 「增加自动跳片头片尾」→ 设置页新增「播放 · 自动跳过片头片尾」卡片：片头 / 片尾秒数（0 = 关闭；步进 5 秒，预设 30/60/90/120 秒，最大 600 秒，持久化到 `native.json` 的 `skip_intro / skip_outro`）。点播本机播放时：每集开播若播放位置在片头内自动跳到「片头秒数」之后（toast 提示；每集只自动跳一次，手动拖回片头不重复跳）；播到「总时长 - 片尾秒数」时自动切到下一集（仅当前线路还有下一集；最后一集 / 单集电影不跳片尾，让其自然播完）。投屏 / 直播不生效。

**v0.3.10 新增需求**

- 「播放界面增加选集，我的想法是把上一集和下一集都融合为一个入口，叫选集，鼠标移到选集入口时，以浮窗的形式列出选集列表，同时增加“上一集”和“下一集”两个快捷入口。如果你有更好的实现方式，可以用你的。」→ 点播底栏把原来的「上一集」「下一集」两个独立按钮合并为一个「选集 X/N」入口（仅当当前线路剧集数 > 1 时出现，单集电影不出现）；鼠标移到「选集」按钮即以浮窗列出全部剧集（6 列网格，可滚轮滚动，当前集橙色高亮，支持键盘光标环），浮窗头部提供「上一集」「下一集」两个快捷按钮；点剧集即切换并收起浮窗；点按钮固定 / 收起，点空白或 `Esc` 收起；`PgUp / PgDn` 任何模式下直接切换上一集 / 下一集，全屏下同样可用。

**v0.3.9 新增需求**

- 「标题栏改成和整体风格是一样的，比如切换成深色时也一起深色，比如切换到播放界面时，因为播放界面都是深色的，现在标题栏是浅色的，显得非常突兀。标题栏改成整体风格一致时，有些按钮、布局或表单也可以考虑融合一下」→ ① Windows 原生标题栏跟随应用外观：浅色主题 = 浅色标题栏、深色主题 = 深色标题栏，且标题栏底色与 egui 顶栏（`panel`）完全同色，视觉上连成一体；进入播放界面（无论当前主题，播放层固定暗色）标题栏立即变暗色（纯黑，与视频黑边无缝），退出播放界面恢复当前主题对应的标题栏。② 与标题栏一起融合控件：顶栏搜索框 +「搜索」按钮、设置页「加载新配置」输入框 +「加载」按钮各自合并为一条圆角输入条（图标 / 输入 / 按钮同处一个底框，整体聚焦描边），输入框底色改为清晰的淡冷灰填充（深色为更深的填充），使按钮、布局、表单与整体风格一致。

**v0.3.8 新增需求**

- 「投屏列表，最近投屏的排在前面。」→ 投屏设备列表按「最近投屏」排序：最近一次投屏成功的设备排第一，其次按最近顺序依次靠前，其余设备保持扫描顺序（按名称）；该顺序持久化（`native.json` 的 `cast_recent`），重启后仍生效；面板每次打开、每次重新扫描后都按最新记录重排，选中项跟随原来那台设备。
- 「老设备兼容，默认不勾选，同时记住上一次勾选的状态」→ 「老设备兼容」开关默认不勾选（配置文件缺省 / 无记录时为 `false`）；用户切换后立即写入 `native.json` 的 `cast_compat`，下次启动沿用上一次的勾选状态（选中或取消都记住）。清掉旧数据里遗留的勾选值后，首次打开应为未勾选。

**v0.3.7 新增需求**

- 「任务栏的图标以及窗口左上角的图标，和exe的图标保持一致」→ 窗口标题栏左上角小图标与任务栏 / Alt-Tab 大图标必须与资源管理器里 `rustbox.exe` 显示的图标一致（黄底白色播放三角），不得出现系统默认图标或由 256px 预览图缩糊的版本；窗口图标从 exe 自身内嵌的图标资源按系统尺寸取档，首帧即有、运行期间不被覆盖。
- 「Readme文件的内容明显滞后了，要更新为最新的情况描述，中间的变更就不必提了」→ `README` 改为**最新情况的完整现状说明**（功能总览、用法、构建、实测、FAQ、限制），不再保留按版本罗列的「新变化 / 变更流水」；历史版本快照仅以旧文件（`README_V3_x.md`）形式保留。

**v0.3.6 新增需求**

- 「投屏的列表点击之后没有马上把点击项选中，给人感觉就是卡顿的状态」→ 投屏设备列表单击某台后**立刻**把选中态（高亮描边 +「连接中…」+ 底部按钮状态）画出来，不等连接准备；连接准备（片源探测、中继启动、预热、向电视下发）全部在后台线程进行，界面期间保持可操作（可继续悬停 / 关闭面板 / 断开），不得冻结窗口。
- 同类卡顿一并消除：老设备兼容模式下拖动 / 点击进度条、投屏中换集 / 换线路、电视断线自动续播，都不得在界面线程同步探测片源。

**v0.3.5 需求**

- 「播放进度条，鼠标移到上面时可以显示所在位置的时间点」→ 鼠标悬停在进度条上时，在光标所在比例处显示该位置的时间点气泡（不限于拖动时）；进度条右侧时间标签同步预览。
- 「编译后的 rustbox.exe 文件为什么双击时会先固定弹出一个命令行窗口，而不是直接打开主界面？」→ 双击 exe 直接打开主界面、不再出现命令行黑窗；同时保留命令行用法（`--version` / `--web` / probe 等从终端启动时输出仍可见），启动失败有可见提示。
- 「另外，这个 exe 文件要加图标，比如黄色的播放图标」→ `rustbox.exe` 内嵌 Windows 图标资源（黄色圆角方块 + 白色播放三角），资源管理器 / 任务栏 / 窗口均显示该图标，多分辨率不糊。
- 「投屏的列表，似乎总是默认选中第一个点，选第二个时没有界面效果」→ 投屏设备列表点哪台就选中哪台：高亮描边与「连接中…」立即跟到被点击的那一行，不再固定停在第一行；连接目标与选中项一致。

**v0.3.4 需求**

- 「接下来测试投屏到这台设备：`[TV] UA65JU6800`。这台设备是旧电视，可能不支持 HLS。考虑在投屏时增加一个老设备的专用选项，借助本机对播放的视频进行转换。注意，转换时不要将整个大文件一次性转完再投放，这样播放体验很不好，最好能够分块转换，分块无缝播放。」
  → 投屏面板增加「老设备兼容」选项：开启后投屏不由电视直接拉原始片源，而是由本机边转换边通过本地 HTTP 喂给电视（分段/分块输出、连续无缝播放），不整片转完再投；必须能在真实旧电视上成功播放。
- 「我现在播的视频，播到快6分钟的时候就断了，没有再继续转，这是问题一。问题二，这种模式下，我没办法拖动播放条的进度。」
  → ① 老设备兼容投屏长片（真实片源 4:58 起插播一段分辨率 / 帧率 / 时间戳都不同的广告，5 处 `#EXT-X-DISCONTINUITY`）不得在数分钟处断流、转码停滞，须持续播完整片；② 该模式下进度条可点击 / 拖动，`←/→` 与 ±10 秒可跳转，电视从目标位置继续播放，界面时间显示真实播放位置。

**v0.3.3 需求**

- 投屏找不到电视：「投屏没有找到电视，正常应该要有的，检查一下算法吧」→ 投屏的**设备发现算法**必须能发现同一局域网内的真实电视；本机有多张网卡（Wi-Fi / 有线 / 虚拟机 / WSL / VPN 虚拟网卡）时，不能只在默认网卡上发 SSDP 请求。

**v0.3.2 需求**

1. 播放器增加**全屏播放**，增加**投屏**功能。
2. 首页右上角的显示时间去掉，把切换深浅颜色放在右上角。
3. 「继续观看」的历史记录要支持删除。
4. 界面整体要更加精致一些。
5. 设计文档正文永远记录最新的设计要求；中间过程的变更要求，统一在文档末尾增加一节「变更记录」。

**基线需求（v0.3 / v0.2 起）**

6. 软件名称 **RustBox**；原生 Rust 界面 + libmpv（不走浏览器，`--web` 仅作保留模式）。
7. 界面布局优化：合理分区、充分利用空间，操作尽可能简化、减少点击次数。
   - 顶部只留「点播」「直播」「设置」三个入口，搜索用顶栏常驻搜索框完成；
   - 点播页：(a) 左侧直接显示多个频道；(b) 频道支持筛选；(c) 优质频道排在前面（显示每个频道的响应时间，并由短到长排序）。
8. 浅色 / 深色主题，默认跟随系统。
9. 点播频道列表滚动不能「滚了又弹回」；播放器进度条可点击 / 拖动；其余影响体验的问题应主动发现并修复。

## 2. 命名、版本与交付物

| 位置 | 值 |
| --- | --- |
| 窗口标题 / 任务栏 / `--web` 页面标题 | `RustBox` |
| 顶栏品牌 | 圆角播放标记 + `Rust`（`text`）+ `Box`（`accent`） |
| Cargo 包 / 二进制 | `rustbox` / `rustbox.exe`（与 `libmpv-2.dll` 同目录） |
| 设置页脚注 | `RustBox v0.3.20` |
| mpv `user-data` / `title` | `RustBox` |
| Windows 子系统（release） | **GUI 子系统（subsystem=2）**：双击 `rustbox.exe` 直接打开主界面、不弹黑窗；debug / test 构建保留控制台便于调试。从终端（cmd / PowerShell / Git Bash）启动时 `attach_parent_console()` 接管父控制台，`--version` / `--web` / 启动日志仍可见；GUI 启动失败弹 `MessageBoxW` 错误框而不是静默退出 |
| exe 图标 | 内嵌资源 `assets/rustbox.ico`（黄底白色播放三角，9 档尺寸 16–256px）；由 `build.rs` 解析 ICO → 手写 `.rsrc` COFF 对象（`RT_ICON` ×N + `RT_GROUP_ICON` ×1，`IMAGE_REL_AMD64_ADDR32NB` 重定位）经 `cargo:rustc-link-arg` 链接进 exe，不依赖 `rc.exe` / `windres`；图标源文件由 `scripts/make_icon.py` 生成 |
| 窗口 / 任务栏图标 | 与 exe 同一图标资源（§7.4）：建窗时 `ViewportBuilder::with_icon(app_icon())`（`assets/rustbox_preview.png` → `egui::IconData` RGBA）保证首帧即有图标；`win::ensure_window_icon(hwnd)` 在 `bind_native` 及 `App::update` 每帧经 `WM_GETICON` 校验，不一致即用 `LoadImageW(GetModuleHandleW(null), MAKEINTRESOURCEW(1), IMAGE_ICON, SM_CXSMICON / SM_CXICON, LR_DEFAULTCOLOR)` 从 exe 自身的 `RT_GROUP_ICON` id 1 取系统尺寸档并 `WM_SETICON`（`ICON_SMALL` / `ICON_BIG`）+ `SetClassLongPtrW(GCLP_HICONSM / GCLP_HICON)`，64px 大图标与 exe 同尺寸参考逐像素一致 |
| 窗口标题栏 | 跟随应用外观（§7.5）：`win::ensure_titlebar(hwnd, dark, caption, text, border)` 每帧在 `App::update` 调用（状态变化才调 DWM）——`DwmSetWindowAttribute` 设置 `DWMWA_USE_IMMERSIVE_DARK_MODE`(20，旧版回退 19) + `DWMWA_CAPTION_COLOR`(35) + `DWMWA_TEXT_COLOR`(36) + `DWMWA_BORDER_COLOR`(34)；普通页面用当前调色板的 `panel / text / line`，播放界面固定 `dark=true` + 纯黑标题栏 + `PLAYER_PAL.text` |
| 剧名旁 · 选集（v0.3.10；v0.3.18 移到剧名旁） | 点播把上一集 / 下一集合并为「选集 X/N」入口（`ep_btn_label`，仅当前线路剧集数 > 1 时出现；单集电影不出现）；**v0.3.18 起入口是剧名右侧的小圆角标签**（`ep_chip_geom(screen, fullscreen, bar_top, title, ep_label) -> (截断后的剧名, Option<Rect>)`，窗口 / 全屏 / 控制条隐藏时都不越出左侧信息区），不再占底栏按钮位；悬停 / 点击展开选集浮窗（§8.6）：6 列剧集网格 + 底部「上一集」「下一集」快捷按钮（v0.3.19：从头部挪到底部，头部只留标题 / 第 X / N 集 / 正在播放集名）+ `PgUp / PgDn` 与方向键 / Enter 键盘操作；浮窗展开时视频子窗口临时隐藏 |
| 标题栏图标按钮（v0.3.18；v0.3.20 放大） | 播放界面把「投屏」「全屏」两个按钮以图标形式放进标题栏（窗口模式贴系统标题栏最小化按钮左侧；v0.3.19 起全屏时鼠标移到屏幕顶部出现自绘顶栏，图标在右上角且第二个变为「退出全屏」）（`win::sync_title_icons`：owner = 主窗口的 `WS_POPUP \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE` 覆盖窗贴在系统最小化按钮左侧，自绘 24px 网格抗锯齿位图 `StretchDIBits`；主窗口 `GWLP_WNDPROC` 子类化跟随移动 / 缩放；点击 → `TITLE_ACT_CAST / TITLE_ACT_FULLSCREEN` 原子变量 + `ctx.request_repaint()` → `App::update` 里 `take_title_action()` → `cast_open()` / `set_fullscreen`）；投屏中投屏图标变强调色；v0.3.19 起悬停图标显示文字提示（`RustBoxTitleTip` 弹窗：「投屏 (C)」「全屏 (F)」「退出全屏 (Esc)」）；全屏时鼠标移到屏幕顶部 48px 内显示自绘顶栏（黑底 + 剧名 + 右上角两图标），键盘 `C` / `Esc` / `F` 照旧；**v0.3.20 图标放大**：字形占条高 68%（`TITLE_ICON_SCALE`，原 46%）、窗口模式图标格宽 `1.5 × cap_h`（原 1.25）、全屏 `FS_ICON_BTN = 56`（原 48）、普通态色提亮 `(228,233,242)`（§7.5 / §8.1 / §8.3） |
| 标题栏图标悬停提示（v0.3.19） | 鼠标移到标题栏「投屏」「全屏 / 退出全屏」图标上时，在图标下方弹出深色圆角小提示（`win::RustBoxTitleTip`：owner = 主窗口的 `WS_POPUP`、`WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE \| WS_EX_TRANSPARENT`，`WM_NCHITTEST → HTTRANSPARENT` 鼠标穿透；文案由纯函数 `title_tip_text(idx, cast_on, fullscreen)` 决定：「投屏 (C)」「投屏中 · 点击查看」「全屏 (F)」「退出全屏 (Esc)」）；`GetTextExtentPoint32W` 量字宽自适应、`CreateRoundRectRgn` 圆角 7px、`DrawTextW` 居中；移开 / 状态切换 / 图标隐藏即收起，拖动窗口时跟随（§7.5） |
| 全屏自绘顶栏 + 退出全屏图标（v0.3.19） | 全屏时鼠标移到屏幕顶部 48px 内（纯函数 `fs_top_bar_visible(fullscreen, cursor_y, screen_top)` → `App.fs_top_bar`）出现自绘顶栏：48px 纯黑条 + 底部 1px `pal.line` + 左侧剧名，视频子窗口下移 48px 不遮挡；右上角两图标由覆盖窗绘制（`fs_icon_rect(left, top, right, ppp)`：`FS_TOP_H = 48`、`FS_ICON_BTN = 48`、`FS_ICON_MARGIN = 12`），第二个图标变为「退出全屏」（`kind = 2`，四角向内的箭头 `exit_fullscreen_cov`），点击即 `set_fullscreen(!fullscreen)` 退出全屏；左侧仍为投屏图标；光标离开顶部顶栏与图标隐藏，键盘 `C` / `Esc` / `F` 照旧（§7.5 / §8.3） |
| 暂停大浮标（v0.3.19） | 本机播放暂停时画面正中显示直径 `PAUSE_BADGE_D = 136` 逻辑像素的圆形浮标（深色半透明圆底 + 浅色圆环 + 白色播放三角）：`win::RustBoxPauseBadge` 分层窗（`WS_EX_LAYERED \| WS_EX_TRANSPARENT`，`WM_NCHITTEST → HTTRANSPARENT` 鼠标穿透），`paint_pause_pixels` 生成预乘 alpha 位图 + `UpdateLayeredWindow(ULW_ALPHA)` 真 alpha 透明；`draw_player` 每帧 `sync_pause_badge(main, show, center, PAUSE_BADGE_D, ppp)`，`show = pause_badge_wanted(status, paused, casting, overlay_open)`；点浮标与点画面等效（左键轮询判定落在画面内 → `toggle_pause`），恢复播放 / 投屏 / 浮窗 / 面板 / 信息卡片打开 / 关闭播放器即隐藏（§8.1） |
| 播放界面关闭窗口回到上一页（v0.3.20） | 播放时点窗口右上角关闭按钮（×）/ Alt+F4：`App::update` 检测 `viewport().close_requested()` → 在播放器里（纯函数 `close_request_returns_to_previous(playing)` 为真）发 `ViewportCommand::CancelClose` 取消关闭 + `player::close_player(self, ctx)`（保存当前集进度、停 mpv、隐藏视频、`cast_forget` 断开投屏、若全屏先退回窗口），应用不退出、留在原路由（播放前的页面）；不在播放器里点关闭才真正退出应用（§8.3） |
| 画面点击暂停 / 播放（v0.3.18） | 本机播放（点播 / 直播，`PlayStatus::Playing` 且非投屏）时鼠标左键点画面切换暂停 / 播放：`win::left_button_state()` 每帧轮询 `GetAsyncKeyState(VK_LBUTTON)`，取按下沿 + `app.fs_cursor` 换算逻辑坐标判断落在 `video_rect` 内（纯函数 `video_click_toggles(down, prev_down, playing, overlay_open, cursor, video)` 单测覆盖）；投屏中 / 解析与缓冲 / 投屏面板 / 选集浮窗 / 信息卡片打开时不触发；进入播放器的 `video_click_down` 初始为 `true`，进入那一下点击不算；暂停时画面正中显示大号暂停浮标（v0.3.19：分层窗 `RustBoxPauseBadge`，鼠标穿透，点浮标与点画面等效），恢复播放 / 投屏 / 浮窗 / 面板 / 信息卡片打开时隐藏（§8.1） |
| 播放底栏 · 片头 / 片尾偏移标记（v0.3.13） | 点播底栏「片头」「片尾」两个按钮（`MarkIntro / MarkOutro`，v0.3.18 起紧跟「10 秒 »」之后，单集电影也有、直播没有、全屏同样显示）：**左键**把当前播放进度记为本片的片头偏移 / 距结尾的片尾偏移 → `native.json` 的 `skip_marks`（键 `site|id`）；**右键**清除本片对应偏移；已记录时按钮激活态，并在按钮文字下方小字显示偏移量（`mm:ss`）；点播本机播放时每集开播自动跳到片头之后、播到片尾前自动切下一集（§8.7） |
| 投屏中自动跳片头片尾（v0.3.17） | 老设备兼容投屏中按「电视播放位置估算」（`cast_watch_pos()` = 中继起点 + 电视连上后经过的时间）套用同一套片头 / 片尾偏移：片头 = `cast_seek_to` 让中继从片头之后重建（电视重新 `Stop / SetAVTransportURI / Play` 加载）+ toast「已自动跳过片头 mm:ss」；片尾 = `advance_next_episode` 自动切下一集，下一集中继直接从片头之后起转（`cast_start_plan`，toast「已自动跳过片头 mm:ss」）；投屏连接 / 投屏中换集的起点同样先过 `cast_start_plan`；普通投屏（无中继、本机不知道电视进度）不参与（§8.7） |
| 播放进度记忆（v0.3.14） | 每集记录播放位置到 `native.json` 的 `resume`（键 `site|id|ep_idx`，`ResumePos { pos, dur, ts }`，最多 300 条按 `ts` 淘汰最旧）；退出播放 / 断开投屏 / 换集 / 每 5 秒静默保存；下次播放同一集在文件加载完成后 `seek` 回上次位置并 toast「已回到上次播放位置 mm:ss」；开头 3 秒内不覆盖旧记录、结尾 3 秒内 / 自然播完 / 自动跳片尾视为看完清记录；删除历史 / 清空历史一并清除；首页「继续观看」卡片副标题显示「看到第 N 集 mm:ss · 点击继续」（§8.8） |
| 控制条自动隐藏（v0.3.14） | 窗口与全屏同一套规则：鼠标 / 键盘静止 5 秒（`CTRL_IDLE_MS = 5000`）自动隐藏整条控制条（`bar_h = 92 / 70 → 0`，视频子窗口占满），移动鼠标 / 按键 / 暂停 / 缓冲 / 投屏面板 / 选集浮窗 / 信息卡片 / 弹出提示 / 按钮键盘焦点 / 鼠标按下 / 指针在底部 120px 内时显示（§8.3、§8.9） |
| 视频信息「i」圆（v0.3.14） | 控制条最右侧圆圈小写 i（半径 14，`layout_player_buttons` 右侧预留 `INFO_RESERVE = 36` 为它让位；窗口 / 全屏位置见 §8.10）；鼠标悬停隐藏视频子窗口、在控制条上方弹出 480px 信息卡片：视频编码 / 画面（W × H · fps）/ 音频编码（codec · kHz · 声道）/ 解码方式（软件解码 / 硬件解码（hwdec））/ 码率 + 播放地址（折行）；投屏中只显示「状态：投屏中：由电视播放，本机不解码」与地址行：播放地址（片源）+ 老设备兼容投屏时的「转码地址」（本机中继 `http://<本机 IP>:<端口>/cast/<token>.ts`，即下发给电视的地址）+ 原始地址（与解析后不同时，v0.3.16）；移开 260ms 后关闭 |
| 窗口大小与位置记忆（v0.3.15） | `native.json` 的 `window: WindowGeom { w, h, x, y, max }`（egui 逻辑点，`w/h` = 客户区、`x/y` = 外层窗口左上角、`max` = 最大化关闭；§7.6）：启动按保存值 `ViewportBuilder::with_inner_size([w,h]).with_position([x,y])` 还原（无效 / 无记录则默认 1280×720；`min_inner_size = 960×600`）；上次最大化关闭 → 启动首帧发 `ViewportCommand::Maximized(true)`（`pending_maximize`，不用 `with_maximized`）；`App::track_window_geom` 每帧跟踪（仅非最大化 / 非全屏 / 非最小化时更新正常几何，350ms 节流 `save_native`）；`persist_window_geom` + `on_exit` 退出写最终快照（同时 `save_progress_quiet`：点 × 关窗也记当前集进度）；`win::ensure_on_screen` 把离屏窗口挪回主显示器工作区中央 |
| 数据模型 | 完全兼容 TVBox 订阅格式与旧 `data/native.json`（新增字段全部带默认值；v0.3.4 新增 `cast_compat`；v0.3.8 新增 `cast_recent`；v0.3.12 新增 `skip_marks`（每部片的片头 / 片尾偏移；v0.3.11 的全局 `skip_intro / skip_outro` 已移除）；v0.3.14 新增 `resume`（每集播放进度）；v0.3.15 新增 `window`（窗口大小与位置）） |
| 外部依赖（可选） | `ffmpeg.exe`（仅「老设备兼容」投屏使用；不入库，由用户放在 `rustbox.exe` 同目录 / PATH / `RUSTBOX_FFMPEG`） |
| 文档 | `DESIGN_V3_20.md`（本文）/ `README_V3_20.md`（最新情况现状说明，不含变更流水）；旧版本文档与 `bin/rustbox_v0.3.0_old.exe` `bin/rustbox_v0.3.1_old.exe` `bin/rustbox_v0.3.2_old.exe` `bin/rustbox_v0.3.3_old.exe` `bin/rustbox_v0.3.4_old.exe`（初版 v0.3.4：未含断流 / 拖动修复）`bin/rustbox_v0.3.4_fix_old.exe`（v0.3.4 修订版：断流 / 拖动修复）`bin/rustbox_v0.3.5_old.exe`（v0.3.5：悬停时间点 / GUI 子系统 / 图标 / 列表点选，但点设备行仍同步探测而卡界面）`bin/rustbox_v0.3.6_old.exe`（v0.3.6：投屏点击即时反馈 / 异步准备；窗口图标尚未与 exe 同源）`bin/rustbox_v0.3.7_old.exe`（v0.3.7：窗口 / 任务栏图标与 exe 同源；投屏列表未按最近投屏排序）`bin/rustbox_v0.3.8_old.exe`（v0.3.8：投屏最近置顶 / 老设备兼容默认不勾选并记住；标题栏未跟随主题）`bin/rustbox_v0.3.9_old.exe`（v0.3.9：标题栏跟随主题 + 控件融合；播放底栏仍是上一集 / 下一集两个独立按钮，无选集入口）`bin/rustbox_v0.3.10_old.exe`（v0.3.10：播放界面选集入口 + 悬停浮窗 + 上一集 / 下一集快捷按钮；无自动跳过片头片尾）`bin/rustbox_v0.3.11_old.exe`（v0.3.11：设置页全局片头 / 片尾秒数自动跳过；偏移是全局设置而非每部片单独记录，播放底栏无「片头」「片尾」按钮）`bin/rustbox_v0.3.12_old.exe`（v0.3.12：每部片单独记录偏移 + 播放底栏「片头」「片尾」按钮；按钮内不显示偏移量，清除要靠「在开头 / 结尾 1 秒内再点」）`bin/rustbox_v0.3.13_old.exe`（v0.3.13：片头 / 片尾按钮左键记录、右键清除、按钮内小字显示偏移量；兼容投屏仍从 0 起转、无播放进度记忆、控制条常驻、无视频信息「i」）`bin/rustbox_v0.3.14_old.exe`（v0.3.14：兼容投屏从当前进度起转 / 播放进度记忆 / 控制条 5 秒自动隐藏 / 视频信息「i」；不记忆窗口大小与位置、点标题栏 × 关窗不记播放进度）`bin/rustbox_v0.3.15_old.exe`（v0.3.15：窗口大小与位置记忆；信息卡片在投屏中只有「播放地址」，没有「转码地址」）`bin/rustbox_v0.3.16_old.exe`（v0.3.16：信息卡片投屏时加显「转码地址」；投屏中不自动跳片头片尾）`bin/rustbox_v0.3.17_old.exe`（v0.3.17：投屏中自动跳片头片尾；剧名底下仍有副标题信息行、选集 / 投屏 / 全屏仍在底栏、标题栏无图标、画面点击不切暂停）`bin/rustbox_v0.3.18_old.exe`（v0.3.18：播放界面优化——剧名旁选集 / 信息行并入视频信息卡片 / 画面点击暂停 / 标题栏图标；图标无悬停提示、全屏无自绘顶栏与退出全屏图标、暂停无大浮标、选集上下集仍在浮窗头部）`bin/rustbox_v0.3.19_old.exe`（v0.3.19：标题栏图标悬停提示 / 全屏自绘顶栏与退出全屏图标 / 暂停大浮标 / 选集底部上下集；标题栏图标仍为小号 0.46 比例、播放界面点关闭仍退出整个应用）保留不动 |

## 3. 信息架构与路由

```
┌──────────────────────────────────────────────────────────────────────────────────────┐
│ ▷ RustBox   [点播] [直播] [设置]                  [ 🔍 搜索片名，回车搜索   ][ 搜索 ] ☾ │ ← 顶栏 58px
├──────────────────────────────────────────────────────────────────────────────────────┤
│ 左侧频道栏 272px                    │  右侧内容区                                       │
│ ┌─────────────────────────────────┐ │  ┌───────────────────────────────────────────┐  │
│ │ ▍点播频道               350 个  │ │  │ ▍点播频道 20px          #标签 · 响应 4ms [刷新]│  │
│ │ [筛选频道（名称 / 标签）       ] │ │  └───────────────────────────────────────────┘  │
│ │ [全部][我的][直播][apple]…      │ │  ▍继续观看                              [清空]  │
│ │ [排序：响应时间 ↑] 测速完成 2 可用│ │  ┌───────────────┐┌───────────────┐             │
│ │ ★ 收藏夹                  3 部  │ │  │▣ 标题        ×││▣ 标题        ×│             │
│ │ ●4ms  索尼资源        #我的     │ │  │  看到第 2 集… ││  看到第 1 集… │             │
│ │ ●1ms  影视•360        #vv       │ │  └───────────────┘└───────────────┘             │
│ │ 不可用 某失效站                 │ │  ▍分类  [电影][剧集][动漫]…                        │
│ └─────────────────────────────────┘ │  ▍推荐  ┌─────┐┌─────┐┌─────┐┌─────┐          │
│                                     │         │     ││     ││     ││     │          │
└──────────────────────────────────────────────────────────────────────────────────────┘
```

| Route | 形态 | 说明 |
| --- | --- | --- |
| `Home` | 顶栏「点播」根页 | 左侧频道栏 + 右侧当前频道首页（继续观看 / 分类 / 推荐） |
| `Fav` | 点播子视图 | 左侧频道栏保留（选中「★ 收藏夹」）+ 右侧收藏网格；`Delete` 移除焦点项 |
| `List` | 点播子页 | 分类列表 + 分页 |
| `Detail` | 点播子页 | 详情 / 线路 / 剧集 / 立即播放 / 收藏 |
| `Search` | 搜索结果页 | 顶栏搜索框触发（回车或「搜索」）；可返回 |
| `Live` | 顶栏「直播」 | 左侧分组面板 + 右侧频道芯片 |
| `Settings` | 顶栏「设置」 | 当前配置 / 外观 / 加载新配置 / 频道列表 / 页脚（版本、数据目录、快捷键） |

- 顶栏「点播」在 `Home / Fav / List / Detail / Search` 下均高亮；点「点播」回到 `Home`（不重复入栈）。
- 返回栈：`Go / OpenDetail / DoSearch` 入栈；`Esc / Backspace / ‹ 返回` 出栈；顶部三页之间切换同样入栈。
- 焦点以 `Act` 语义锚定（列表重排后回到同一个 `Act`，不按行号）；每页 `focus_key` 变化时焦点归零并触发落地定位（`apply_landing`）。

## 4. 顶栏（`draw_topbar`）

- 高度 `TOP_H = 58`，底色 `panel`，底部 1px `line`。**不显示时钟**（右上角位置让给外观按钮）。
- 左：品牌标记 `28×28` 圆角 8 的 `accent` 方块 + 居中 `icon_play`（`accent_text`）；右侧 `Rust` + `Box`（22px，位于 `left+20` 起）。
- 中左：三个标签「点播 / 直播 / 设置」，`78×34`，从 `left+176` 起、步进 86，纵向居中。
  - 激活：`accent_deep` 填充圆角 `R_BTN(10)` + `accent_soft` 文字；悬停 / 焦点：`card_hi` 填充；焦点：`accent` 2.5px 描边环（`expand(1.5)`）。
  - 焦点项 `Act::Go(Route)`。
- 右上角：**外观按钮**（`36×34`，id `top_theme_btn`，位于 `right-18-36`，纵向居中）。
  - 当前深色 → 画 `icon_moon` 月牙（以按钮底色为镂空色）；当前浅色 → 画 `icon_sun` 太阳（`accent` 描边与射线）。
  - 悬停 / 焦点：`card_hi` 圆角 `R_BTN` 底；焦点 2.5px `accent` 环。悬停提示：`切换为浅色主题（右键恢复跟随系统）` / `切换为深色主题（右键恢复跟随系统）`。
  - **左键** → `Act::ToggleTheme`：把偏好写成显式的 `Light` / `Dark` 并保存（`native.json` 的 `theme`），立即整窗重绘；**不再保留「跟随系统」状态**，需要时右键恢复。
  - **右键**（当前偏好不是 `System` 时）→ `Act::SetTheme(System)` + toast「外观已设为跟随系统」。
  - 焦点项 `Act::ToggleTheme`。
- 搜索条（在外观按钮左侧，v0.3.9 融合式）：`search_right = tbtn.left() - 12`；整条为**一个圆角输入条**（高 38，宽 = `clamp(0.30 × 宽, 190, 320)` + 按钮 60 + 6，圆角 `R_BTN`，底色 `pal.input_bg` + 1px `pal.line` 描边，由 `theme::draw_field_group` 绘制）；内部左侧放大镜图标（`icon_search`，14px）+ 透明背景的 `TextEdit`（`frame(false)`，左侧 34px 内边距，占位「搜索片名，回车搜索」），右侧内嵌主按钮「搜索」（`accent` 底，60×32，四边内缩 3px）——输入区与按钮同处一张底框，视觉上连成一个整体；聚焦（输入中或键盘焦点在输入框）时在整条外画 `accent` 2.0px（输入态）/ 2.5px（焦点态）描边。
- 搜索交互：
  - 任意非设置页**直接敲字**（或按 `/`）→ 自动聚焦搜索框并输入，首字符不丢；设置页敲字则聚焦设置输入框。
  - 输入态 `Enter` → 聚合搜索并进入 `Search`；`Esc` 放弃输入（保留文字）。
  - 键盘导航选中搜索框按 `Enter`（`Act::FocusTopSearch`）进入输入态。
  - 空关键词回车 → toast「请先输入要搜索的片名」。
- 焦点：顶栏内 `←/→` 只在顶栏内按几何顺序移动（点播 → 直播 → 设置 → 搜索框 → 搜索 → 外观按钮），不跳到下方内容（`bar_lr` 约束）。

## 5. 点播页（Home / Fav）

区域：`area = content.shrink2(16, 10)`；`side_layout`：左栏宽 272（窗口宽 < 900 时 230），间距 12，其余为 `main`。

### 5.1 左栏 `draw_channel_side`

整块为一张面板卡（`panel` 底、圆角 `R_PANEL`、1px `line` 描边、`soft_shadow`），从上到下：

1. **标题行**：`section_head` 竖条 + `点播频道`（15.5px）+ 右侧计数 `N 个`；筛选生效时显示 `匹配 / 总数 个`。
2. **筛选输入框**（`TextEdit`，id `rb_site_filter`，高 34）：按子串（不区分大小写）实时匹配 显示名 / 标签 / 原始站名；获得焦点 2px `accent` 描边。
   框内 `Enter`：结束输入并把焦点落到第一条结果频道（再 `Enter` 即切台）。任意位置按 `Tab` 一键聚焦筛选框（**Tab → 输入 → Enter → Enter** 完成筛选并切台）。
3. **标签筛选行**：水平滚动（`ScrollArea::horizontal`，id `rb_site_tags`，高 26）的芯片：`全部` + 标签（按出现次数降序、同次数按首次出现）。
   URL 形式的标签清洗为域名展示并归并计数；与文本筛选为「与」关系。焦点芯片被横向滚出时 `ensure_visible` 滚回。
4. **排序 + 测速状态行**：排序芯片 `排序：响应时间 ↑`（激活 `accent_deep`）或 `排序：默认顺序`（`Act::ToggleSiteSort`，持久化）；
   右侧小字 `测速中 d/t` 或 `测速完成 N 可用`。
5. **频道列表**（`ScrollArea::vertical`，id `("rb_site_list", 筛选词, 标签, 排序)`——条件变化即换新滚动状态、回到顶部）：
   - 首行（无文本 / 标签筛选时）：`★ 收藏夹  N 部`（`Act::Go(Route::Fav)`；`Fav` 路由下高亮，左侧 3px `accent` 竖条）。
   - 频道行（高 46，圆角 `R_CHIP`）：状态圆点（颜色同延迟档位）+ 徽标（`≤300ms` `ok` / `≤900ms` `warn` / `>900ms` `bad` / 测速中 `faint`「测速中」/ 失败 `bad`「不可用」）；
     第一行显示名（14px），第二行 `#标签`（11px `dim`）。当前频道：`accent_deep` 底 + `accent_soft` 字 + 左竖条；焦点：`card_hi` + 2.5px `accent` 环。
   - 列表滚动只由「显式焦点变化」驱动（ADR #29）：`ensure_visible` 仅在 `focused && focus.moved && !clip.contains(rect)` 时最小滚动到可见；滚轮 / 滚动条滚走后不会被拉回。
   - 空结果：`没有匹配的频道` + `清空筛选条件` 按钮（`Act::ClearSiteFilter`，同时清空文本与标签筛选；可点击或键盘回车）。
6. **站名解析**：`[80ms|我的] 索尼资源` → `name = 索尼资源`、`tag = 我的`；自报延迟不作为排序依据。

### 5.2 右栏 — Home

- **频道头**（高 44）：`section_head` 竖条 + 显示名（20px）+ 右侧 `#标签 · 响应 4ms`（或 `测速中…` / `响应超时`）+ 最右「刷新」按钮（`Act::ReloadHome`）。
- **滚动区**（`ScrollArea`，id `("home_scroll", site_idx)`）：
  - `Loading/Idle` → `draw_loading_or_err`：动态点「正在加载…」；`Err` → 错误文案 + 「重试」按钮（`Act::Retry`）。
  - **继续观看**（≤10 条，`native.history` 顺序）：标题行由 `section_title_action` 绘制——左侧竖条 + 「继续观看」+ 右端「清空」小按钮（id `hist_clear`，`Act::ClearHistory`）。
    - 卡片 `246×106`（`focus_cell`，`Act::OpenDetail{site, id}`）：`R_CARD` 圆角 + `soft_shadow`（焦点态不画阴影，改画环）；底色 `card`，悬停 / 焦点 `card_hi`；非焦点时 1px 描边（悬停用 `mix(line, accent, 0.5)` 过渡）。
    - 内容：左侧 `58×86` 封面（`draw_poster`：细描边 + 占位圆角边框）位于 `(left+8, top+10)`；标题（14.5px）与副标题 `看到第 N 集 · 点击继续`（12px `dim`）；文字宽度避让右上角删除按钮。
    - **删除按钮**：卡片右上角 `22×22` 命中区（`rect.right()-28, rect.top()+7`，id `("hist_del", site, id)`），圆直径 11 的圆形底：平时 `mix(card, text, 0.10)` + `dim` 的 `icon_close`，悬停整圆变 `pal.bad` + 白叉；悬停提示「删除这条观看记录（选中卡片按 Delete 也可删除）」。
    - **删除行为**：`Act::RemoveHistory{site,id}` / `Act::ClearHistory` 统一走 `App::drop_history`（纯函数按 `(site, id)` 同时匹配删除，返回是否删除）并 `save_native()`；toast「已删除该观看记录」/「已清空观看历史」。删除只影响历史，不影响收藏与正在播放。
    - **键盘**：`Route::Home` 下按 `Delete`：优先删「鼠标悬停的那张历史卡片」（`App::hover_hist`，每帧由 `view_home` 重新统计），否则删「焦点所在且 `Act::OpenDetail` 命中 history 的项」。
  - **分类**：`section_title("分类")` + 流式换行的分类芯片（高 40，`Act::PickCategory`）。
  - **推荐**：`section_title("推荐")` + `item_grid`（自适应列数：`cols = (可用宽 + 12) / (168 + 12)`；海报宽高比 1:1.6136；卡片 = 海报 + 52 副标题区；`soft_shadow`、悬停 `card_hi`、封面细描边、角标 `tag`；点击进详情）。
  - 分类与推荐皆空 → `这个站点没有返回任何内容，试试左侧其他频道`。
- 无可用站点：居中卡片「当前配置里没有可用的点播频道」+ 说明 + 「去设置加载配置」按钮。

### 5.3 右栏 — Fav

- 频道头 `我的收藏（N）`，右侧提示 `选中后按 Delete 可移除`；空态卡片说明如何收藏；非空用 `hit_grid`（卡片带站点角标）。
- 左侧频道栏保留：收藏页点击 / 回车某频道 = 切到该频道的点播首页（`PickSite` 在 `Fav` 下 `go(Home)`）；`Esc` 退回收藏页。

### 5.4 List / Detail / Search / Live

- `List`：`‹ 返回` + 标题 + `item_grid` + 分页按钮（不可用时灰底灰字 `draw_disabled_btn`）。
- `Detail`：`‹ 返回`；封面 `196×286`（带 `soft_shadow`）；标题 26px；`类型 · 年份 · 地区 · 备注`；简介最多 5 行；`draw_label` 竖条小标题分「线路」「剧集」两段（芯片高 38）；按钮行：`▶ 立即播放`（primary）/ `☆ 收藏` / `★ 已收藏`（`accent_deep` 底）。
  - 落地：焦点放「立即播放」但不自动滚动（长剧集页停在顶部，直接回车即可播）。
- `Search`：`‹ 返回` + `搜索「关键词」` + 右侧状态（搜索中 `正在搜索 x/y 个站点 · 已找到 n 条`；结束 `共找到 n 条结果（来自 m 个站点）`）；
  - 逐站流式：`Msg::SearchOne` 到达即用 `hit_grid` 显示（先到先看），`Msg::SearchDone` 收尾；`SearchState.seq` 递增，过期序号的结果一律丢弃。
  - 未搜索时显示「最近搜索」历史芯片（≤8 条，`search_hist`）与首次引导；无结果给出错误 / 空态。
- `Live`：左侧分组面板卡（宽 212，列出直播源分组与数量），右侧频道芯片（`178×40`，选中 `accent_deep`；无地址频道用 `overlay` 底并标注「（无地址）」）；点播即进入播放器 Live 模式（上下换台）。

### 5.5 Settings

卡片式（每张卡 `panel` 底 + `R_PANEL` 圆角 + `soft_shadow` + 1px `line`，标题用 `section_head`）：

1. **当前配置**：来源（文件路径 / URL / 内置）+ 摘要 `频道 N 个（受支持 x，实测可用 y 个） · 直播源 a 个 · 解析器 b 个`。
2. **外观**：说明文案（默认跟随系统；右上角按钮一键切换深浅；右键恢复跟随系统；播放画面始终暗色）+ 三档芯片 `跟随系统 / 浅色 / 深色`（`Act::SetTheme`）。
3. **加载新配置**（v0.3.9 融合式表单）：整行一条圆角输入条（高 44，宽 `w - 36`，`theme::draw_field_group`）：左侧透明 `TextEdit`（`frame(false)`，提示「粘贴配置地址，回车或点右侧「加载」」，支持 TVBox 订阅地址、本地 JSON 路径、内联 JSON、裸 CMS 地址）+ 右端内嵌 92×36「加载」主按钮（`cfg_load_btn`）；输入聚焦时整条画 `accent` 2.0px 描边；成功自动保存并下次沿用，远程失败回退上次成功缓存。
4. **频道列表**：每行状态标记（绿 = 可用，红 = 不支持）+ 站点名（拆分为名称与 `#标签`）+ 地址（`dim`）+ 右对齐实测响应时间徽标；超过 120 个时标题注明「此处仅列出前 120 个」。
5. 页脚：`RustBox v0.3.17 原生客户端 · 数据目录 …` + 快捷键一行：`方向键移动 · Enter 确认 · Esc/Backspace 返回 · Tab 筛选频道 · 直接输入或按 / 搜索 · F 全屏 · 播放中按 ↑ 选中控制条按钮（进度条可点/拖、全屏、投屏）· 首页历史卡片悬停或选中后按 Delete 删除记录`。

## 6. 频道测速与排序（ADR #19 / #20 / #21）

- **定义**：对每个受支持站点计时调用 `cms::home(&http, &site)`，墙钟耗时记为 `ms`；外层 `tokio::time::timeout(5s)` 超时记「不可用」。
- **并发与流式**：`buffer_unordered(28)`，结果逐条 `Msg::Probe{epoch, key, out}` 回传；当前站点排最前；刷新配置递增 `epoch` 丢弃旧批次。350 个受支持站全量约 14s，首屏 2s 内已有结果。
- **缓存**：测速到的 `ListPage` 存入 `probe_home[key]`，切频道瞬间显示；刷新 / 加载新配置时失效。
- **排序**（`SortMode::Latency` 默认）：`Ok(ms)` 升序 → 未测 → 失败，稳定排序；`Default` 保持配置顺序；两种模式都先应用筛选。
- **重绘频率**：测速进行中 / 播放中 / 投屏面板打开或扫描中 → 80ms；空闲 400ms。**老设备兼容投屏中（中继未结束或已有电视连上）**：`poll_cast_relay` 额外 `request_repaint_after(300ms)`，保证转码进度 / 连接状态刷新（即使本机播放器已停）。

## 7. 主题与视觉规范

### 7.1 主题状态

- `ThemePref`：`System`（默认）/ `Light` / `Dark`，持久化在 `native.json.theme`。
- 系统主题由 egui 0.29 + egui-winit 托管（`WM_SETTINGCHANGE` / `ThemeChanged` 自动跟随）；每帧 `theme::set_dark(ctx.theme() == Theme::Dark)` 同步自绘调色板。
- `Act::SetTheme` / `Act::ToggleTheme` 写偏好 → `save_native()` → `ctx.set_theme(..)` → 下一帧整窗重绘，不重启、不丢页面与播放状态。
- `apply_visuals` 用 `set_visuals_of(Dark/Light, …)` 双写 egui 控件配色；控件圆角取 `R_CHIP`，可交互控件悬停描边用 `pal.accent` 混合并带 open 态。
- 播放层固定暗色：`theme::PLAYER_PAL = DARK_PAL`（观影环境不随浅色主题变亮）。

### 7.2 调色板（`Palette`，深色 / 浅色）

| 语义 | 深色 | 浅色 |
| --- | --- | --- |
| `bg` / `panel` / `card` / `card_hi` | `#080A10` / `#0E121C` / `#141A28` / `#1F283C` | `#F1F3F8` / `#FDFEFF` / `#FFFFFF` / `#E8EEFB` |
| `line` / `input_bg` | `#262F42` / `#0B0F18` | `#DFE4EE` / `#FFFFFF` |
| `text` / `card_title` / `content` | `#EAEEF6` / `#E0E6F1` / `#C6CEDD` | `#191F2D` / `#262E3E` / `#404A5C` |
| `dim` / `faint` | `#8E9AAF` / `#5E6A80` | `#606C81` / `#8A95A7` |
| `accent` / `accent_deep` / `accent_soft` / `accent_text` | `#FFC640` / `#5C4412` / `#FFE29C` / `#1A1306` | `#DE8206` / `#FFECC4` / `#7C4800` / `#241804` |
| `ring_strong` | `#FFF2CE` | `#965A00` |
| `ok` / `warn` / `bad` | `#5ED694` / `#FFC640` / `#F36A6A` | `#14945A` / `#BC7000` / `#CE3232` |
| `poster_bg` / `poster_fg` / `toast_bg` | `#1A2132` / `#4C5C7A` / `#222A3C` | `#E5EAF4` / `#9EABBE` / `#FFFFFF` |
| `overlay` / `tag_bg`（半透明） | `rgba(4,5,8,140)` / `rgba(0,0,0,175)` | `rgba(228,231,238,195)` / `rgba(12,16,24,175)` |
| `sel_bg` / `sel_fg` | `#5C4412` / `#FFE29C` | `#FFE2A0` / `#482E00` |

### 7.3 形状与层次

- 圆角常量：`R_PANEL = 14`（面板卡 / 引导卡）、`R_CARD = 12`（历史卡 / 内容卡）、`R_BTN = 10`（按钮 / 输入框 / 标签页 / 芯片按钮）、`R_CHIP = 8`（频道行 / 列表内小元素）；海报角标 `6`。
- 阴影 `soft_shadow(painter, rect, radius)`：3 层黑色低透明度圆角矩形向下递增偏移，模拟柔和投影；仅用于卡片态（焦点态改用焦点环，避免「阴影 + 环」发糊）。
- `mix(a, b, t)`：颜色线性插值，用于悬停 / 选中过渡（按钮与芯片的悬停底色、边框、文字色）。
- 组件规范：
  - `draw_button / draw_button_with`：`hovered` 参数参与过渡——普通按钮 `card` → 悬停 / 焦点 `card_hi`，描边 `line` → `mix(line, accent, 0.5)`，焦点再叠 2.5px `accent` 环（`expand(1.5)`）；主按钮 `accent` → 悬停 `mix(accent, white, 0.10)`，焦点用 3px `ring_strong` 环（`expand(2.0)`）；禁用态灰底灰字。
  - `draw_chip / draw_chip_with`：圆角 `R_CHIP`，非激活 1px `line` 描边（浅色主题下白底不「消失」），悬停底色插值，激活 `accent_deep` + `accent_soft`；`tag / tag_left`（海报角标）圆角 6、`tag_bg` 底 + `tag_fg` 字。
  - `section_head / section_title / section_title_action`：左侧 3px `accent` 竖条 + 标题（15.5–16px，500 字重视觉）、可选右侧动作（如「清空」）。
  - `panel_box`：统一面板卡绘制（填充 + 焦点环），配合 `soft_shadow`。
  - `draw_poster`：封面按 1:1.6136 比例绘制；有图 → 圆角裁切 + 1px 半透明描边；无图 / 加载中 → `poster_bg` 圆角块 + 细边框 + 首字母 / 占位。
  - `draw_loading_or_err`：加载中「正在加载…（动态省略号）」；错误红字 +「重试」按钮。
- 矢量图标（`theme::icon_*`，全部自绘 `Shape`，无外部资源）：`icon_search / icon_sun / icon_moon / icon_close / icon_play / icon_cast`。
- 滚动条：`spacing.scroll.floating = true`、`floating_width = 7`、`bar_width = 9`、`bar_inner_margin = 4`、`bar_outer_margin = 2`（细、悬浮、不抢视觉）。
- 手型光标：所有可点击控件经 `theme::hit` / `theme::focus_cell` 统一设置 `CursorIcon::PointingHand`。
- toast：居中浮层，`toast_bg` 底 + `accent` 描边 + `R_BTN` 圆角，2.6s 自动消失；**播放器打开时**：窗口模式位于 `bottom - 76`（压在控制条上沿、可读），全屏模式位于 `bottom - 35`（控制条内，且 toast 显示期间强制保持控制条可见，见 §8.4）。

### 7.4 窗口 / 任务栏图标（v0.3.7）

- **要求**：标题栏左上角小图标（`ICON_SMALL`）、任务栏与 Alt-Tab 大图标（`ICON_BIG`）与资源管理器里 `rustbox.exe` 的图标一致（黄底白色播放三角），且 Windows DPI 下按系统尺寸档取图不缩糊。
- **根因**：eframe / winit 建窗时未传 `.with_icon(...)` → 窗口无图标，标题栏 / 任务栏落回系统默认或由 exe 资源兜底；且 winit 在首帧后可能再次 `WM_SETICON` 覆盖为缩放过的预览图。
- **实现（双层）**：
  1. `gui/mod.rs::app_icon()`：`image::load_from_memory(include_bytes!("../../assets/rustbox_preview.png"))` → `to_rgba8()` → `egui::IconData { rgba, width, height }`（未预乘 RGBA）；`run()` 的 `ViewportBuilder::default()...with_icon(app_icon())`，首帧即有图标。
  2. `win.rs::ensure_window_icon(hwnd)`：`static WINDOW_ICONS: OnceLock<(isize, isize)>` 缓存一次 `LoadImageW(GetModuleHandleW(null), 1 as *const u16 /* MAKEINTRESOURCEW(1) RT_GROUP_ICON id=1 */, IMAGE_ICON, GetSystemMetrics(SM_CXSMICON / SM_CYSMICON), LR_DEFAULTCOLOR)` 与 `SM_CXICON / SM_CYICON` 两个系统尺寸的 `HICON`（本机 `SM_CXSMICON=32`、`SM_CXICON=64`）；`SendMessageW(hwnd, WM_GETICON, ICON_SMALL / ICON_BIG, 0)` 与缓存句柄比对，不一致才 `SendMessageW(hwnd, WM_SETICON, ICON_SMALL / ICON_BIG, h)` 并 `SetClassLongPtrW(hwnd, GCLP_HICONSM(-34) / GCLP_HICON(-14), h)`（同步窗口类句柄，模态框 / 后续窗口一致）；一致时只做只读查询（开销可忽略）。
  3. 调用点：`gui/player.rs::bind_native` 拿到 `main_hwnd` 后先调一次；`App::update` 每帧 `#[cfg(windows)] if let Some(h) = self.main_hwnd { crate::win::ensure_window_icon(h as HWND) }`，覆盖 winit 后续的任何覆盖。
- **实测**：见 §11 v0.3.7；`WM_GETICON` small / big 与 `GCLP_HICONSM / GCLP_HICON` 三个句柄相同；64px 大图标渲染与 `LoadImageW(0, exe, IMAGE_ICON, 64, 64, LR_LOADFROMFILE)` 逐像素一致（diff 0）；32px 小图标与从 exe 文件按 32px 加载的参考渲染存在细微像素差，但并排放大目检视觉一致。标题栏左上角与任务栏截图均为黄底白播放图标。

### 7.5 标题栏主题与控件融合（v0.3.9）

- **要求**：原生标题栏不再与界面割裂——切换深色主题时标题栏一起变深；进入播放界面（无论当前主题，播放层固定暗色）标题栏也变暗色；同时把顶栏搜索、设置页表单等控件融合成统一风格。
- **标题栏（`src/win.rs::ensure_titlebar`）**：
  - 每帧在 `App::update` 里（与 `ensure_window_icon` 同一处、拿到 `main_hwnd` 后）调用；`static LAST: Mutex<Option<(dark, cap, txt, brd)>>` 缓存上次状态，状态不变时只做一次比较、不调 DWM。
  - 用 `DwmSetWindowAttribute`（`windows-sys` 的 `Win32_Graphics_Dwm`）设置：`DWMWA_USE_IMMERSIVE_DARK_MODE`(20；返回失败时回退旧编号 19，兼容 Win10 1809–1909) + `DWMWA_CAPTION_COLOR`(35) + `DWMWA_TEXT_COLOR`(36) + `DWMWA_BORDER_COLOR`(34)。颜色为 `COLORREF`（`0x00BBGGRR`，即 `r | g<<8 | b<<16`）。
  - **配色**：普通页面（`self.player.is_none()`）`dark = theme::is_dark()`（「跟随系统」已由 egui 解析完毕），`caption = pal.panel`（与 egui 顶栏完全同色 → 原生标题栏 + 顶栏连成一整块，中间没有色差）、`text = pal.text`、`border = pal.line`；**播放界面**（`self.player.is_some()`）固定 `dark = true`、`caption = (0,0,0)`（与视频黑边 / 播放层纯黑底无缝）、`text = PLAYER_PAL.text`、`border = (22,27,40)`。退出播放器后下一帧自动恢复当前主题对应的标题栏；全屏时标题栏本来就不显示，调用无副作用。
  - 三项颜色属性需要 Win11 22H2（build 22621+）；旧系统上 `DwmSetWindowAttribute` 返回错误被忽略，仍保留沉浸式深色模式开关（标题栏至少能随深浅变深 / 浅，只是底色用系统色）。
- **控件融合**：
  - `theme::draw_field_group(p, rect, focused)`：圆角 `R_BTN` 的输入条底框（`pal.input_bg` 填充 + 1px `pal.line` 描边，聚焦时 2px `pal.accent`）；顶栏搜索条（§4）与设置页「加载新配置」（§5.5）都用它 + `TextEdit::frame(false)` + 内嵌主按钮，按钮不再单独散落在输入框旁边。
  - `LIGHT_PAL.input_bg` 由纯白 `255,255,255` 改为淡冷灰 `242,245,250`（深色保持 `11,15,24`）：输入条、侧栏筛选框、输入框在白色顶栏 / 卡片 / 面板上都有清晰但柔和的填充，不再出现白底白框。
- **标题栏图标按钮（v0.3.18；v0.3.19 扩展悬停提示 / 全屏顶栏 / 退出全屏图标）**：播放界面下放「投屏」「全屏」两个自绘图标按钮——窗口模式在原生标题栏右侧（系统「最小化」按钮左侧），全屏模式在鼠标移到屏幕顶部时出现的自绘顶栏右上角（此时第二个图标变为「退出全屏」）：
  - 为什么是覆盖窗：Win32 子窗口会被裁剪在父窗口客户区内，画不到非客户区（标题栏）；DWM 也无法在原生标题栏里塞 egui 控件。做法是 `win::create_title_icons_window(main)` 创建 owner = 主窗口的 `WS_POPUP | WS_CLIPSIBLINGS`、`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` 弹出窗（类名 `RustBoxTitleIcons`，永远压在 owner 之上、随 owner 最小化隐藏、不进 Alt-Tab、点它不抢焦点）；`win::main_title_hook` 用 `SetWindowLongPtrW(GWLP_WNDPROC, …)` 子类化主窗口（`CallWindowProcW` 转发），在 `WM_WINDOWPOSCHANGED / WM_MOVE / WM_SIZE / WM_SHOWWINDOW` 后调 `reposition_title_icons` 同步位置（拖动过程中跟手）。
  - 几何（`title_overlay_rect`）：标题栏高 `cap_h = 客户区顶 - 可见外框顶`（`DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS)` 取可见外框，避开 Win10 的透明边框）；系统按钮按每个宽 `cap_h × 1.4375` 计，图标窗贴最右三个系统按钮左侧、每个图标格宽 `cap_h × 1.5`（v0.3.20 从 1.25 加宽）、右边距 `cap_h × 0.156`；窗口太窄放不下（`x < 可见左 + 8`）就不显示。**全屏时（v0.3.19）**：`title_overlay_rect` 读 `TITLE_FS: AtomicBool`（`sync_title_icons` 每帧写入）为真则用 `GetWindowRect` + 纯函数 `fs_icon_rect(left, top, right, ppp)` 求右上角矩形：`btn_h = FS_TOP_H × ppp`、`btn_w = FS_ICON_BTN × ppp`（v0.3.20：`FS_ICON_BTN = 56`，原 48）、`margin = FS_ICON_MARGIN × ppp`，两按钮并排贴右 `(right - margin - 2*btn_w, top, 2*btn_w, btn_h)`；屏幕太窄（`right - left < 2*btn_w + 2*margin`）返回 `None` 不显示；`pixels_per_point().to_bits()` 存于 `TITLE_PPP: AtomicU32`，`TITLE_MAIN: AtomicIsize` 记住主窗口；`reposition_title_icons` 用 `TITLE_LAST_RECT: Mutex<Option<(i32,i32,i32,i32)>>` 去重（位置没变不再 `SetWindowPos`），位置变化且该格正悬停时会把提示窗跟着移动。
  - 外观：`paint_title_icons` 用 32 位 `Vec<u32>` 逐像素填充 + 覆盖率抗锯齿（24×24 网格按 `ip = title_icon_px(h)` 缩放；v0.3.20 起 `TITLE_ICON_SCALE = 0.68`，原来 0.46——200% 缩放的 58px 标题栏里字形由约 27px 放大到约 39px），`StretchDIBits` 自顶向下输出（`bcHeight = -h`，`BI_RGB | DIB_RGB_COLORS`，底色纯黑与播放界面标题栏一致）；投屏图标 = 屏幕框 + 圆点 + 两条 1/4 圆弧，全屏图标 = 四角折线；普通色 `(228,233,242)`（v0.3.20 提亮，原 `(204,211,224)`）、悬停纯白 `(255,255,255)` + 格底 `(40,46,62)`（原 `(244,247,252)` / `(32,35,46)`）、**投屏中投屏图标用强调色 `(255,198,64)`（悬停 `(255,226,148)`）**；`TrackMouseEvent(TME_LEAVE)` 处理移出清悬停；全屏时右侧图标（`kind = 2`）画「退出全屏」符号——四角向中心的箭头（`exit_fullscreen_cov`：箭杆 + 两翼，`draw_title_icon` 按 `kind` 分派 0 投屏 / 1 全屏 / 2 退出全屏）。
  - 交互：`WM_LBUTTONDOWN / DBLCLK` 吞掉、`WM_LBUTTONUP` 按 x 落在左 / 右格写入 `static TITLE_ACTION: AtomicU8`（`TITLE_ACT_CAST / TITLE_ACT_FULLSCREEN`）并 `ctx.request_repaint()`；`App::update` 在 `draw_player` 之后调 `win::take_title_action()`：`CAST → self.cast_open()`、`FULLSCREEN → player::set_fullscreen(self, ctx, !self.fullscreen)`（全屏顶栏的「退出全屏」图标走同一动作，`!fullscreen` 即退出全屏）；每帧 `win::sync_title_icons(main, ctx, visible, cast_active, fullscreen)`（v0.3.19 多一个 `fullscreen` 参数，把 `fullscreen` 写入 `TITLE_FS`、`pixels_per_point().to_bits()` 写入 `TITLE_PPP`），`visible = self.player.is_some() && (!self.fullscreen || self.fs_top_bar)`（全屏下只有顶栏出现时才显示图标）；负责创建 / 定位 / 显隐与投屏高亮刷新；`fs_changed / cast_changed` 时清悬停、`InvalidateRect` 并 `title_tooltip_hide()`；不可见时同时隐藏覆盖窗与提示窗；可见且 `fs_changed || IsWindowVisible(h) == 0` 时先清 `TITLE_LAST_RECT` 再 `reposition_title_icons`。
- **悬停文字提示（v0.3.19）**：`RustBoxTitleTip` 是 owner = 主窗口的 `WS_POPUP`、`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT` 独立弹窗（`WM_NCHITTEST → HTTRANSPARENT` 鼠标穿透，不抢焦点、不进 Alt-Tab），`TITLE_TIP_HWND: AtomicIsize` / `TITLE_TIP_IDX: AtomicI32` 记录当前提示与所指图标格：
  - 文案纯函数 `title_tip_text(idx, cast_on, fullscreen) -> &'static str`：`idx 0`（投屏）→ 投屏中 `"投屏中 · 点击查看"`，否则 `"投屏 (C)"`；`idx 1`（全屏位）→ `fullscreen` 时 `"退出全屏 (Esc)"`，否则 `"全屏 (F)"`（单测覆盖）；
  - 显示 `title_tooltip_show(main, idx)`：用 `GetTextExtentPoint32W`（`CreateFontW(-13 × ppp, "Microsoft YaHei UI", CLEARTYPE_QUALITY)`，失败时按字数估算）量字宽，`w = max(文字宽 + 2 × pad_x, 54 × ppp)`、`h = max(28 × ppp, 字高 + 8 × ppp)`，水平居中在图标下方 `orc.bottom + 6 × ppp` 并夹在主窗口内；`CreateRoundRectRgn` + `SetWindowRgn` 圆角 7px；`SetWindowPos(..., SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW)` + `InvalidateRect`；
  - 绘制 `paint_title_tip`：`FillRect` 底 `(34,39,52)`、`FrameRgn` 1px 描边 `(74,86,116)`、`SetBkMode(TRANSPARENT)` + `SetTextColor(240,244,252)` + `DrawTextW(DT_CENTER | DT_VCENTER | DT_SINGLELINE)`；
  - 触发：`title_icons_proc` 的 `WM_MOUSEMOVE` 在悬停格变化时 show / hide，`WM_MOUSELEAVE`（`TrackMouseEvent(TME_LEAVE)`）隐藏；`reposition_title_icons` 在位置变化且仍悬停时重新 show（拖动窗口 / 全屏顶栏跟随）；全屏切换、显隐变化时收起。
- **实测**：见 §11 v0.3.9（窗口截图采样：浅色标题栏 = 253,254,255 与顶栏同色；深色标题栏 = 14,18,28；播放界面标题栏 = 0,0,0）；v0.3.18（整窗截图标题栏右侧两个图标、点投屏图标弹出投屏面板、点全屏图标进入全屏且图标隐藏、`Esc` 退出全屏后图标恢复）；v0.3.19（悬停两个图标分别弹出「投屏 (C)」「全屏 (F)」提示、移开消失；全屏后鼠标移到顶部出现顶栏 + 右上角两图标，悬停右图标提示「退出全屏 (Esc)」，点击退出全屏回到窗口模式；全屏顶栏点左图标弹出投屏面板；光标移到画面中间顶栏与图标隐藏）；v0.3.20（图标放大：窗口标题栏覆盖窗 146×58 → 174×58 物理像素、全屏顶栏覆盖窗 192×96 → 224×96，字形明显更大更醒目；悬停提示仍居中在放大后的图标下方）。

### 7.6 窗口大小与位置记忆（v0.3.15）

- **要求**：关闭窗口后记住上次窗口的大小和位置，重新打开时原样还原；最大化关闭的重开仍最大化，取消最大化即回到上次正常大小与位置。
- **数据**：`NativeData.window: Option<WindowGeom>`（`#[serde(default, skip_serializing_if = "Option::is_none")]`，缺省 `None`，旧 `native.json` 直接可读；§9）。`WindowGeom { w: f32, h: f32, x: f32, y: f32, max: bool }`：`w / h` = egui 逻辑点下的**客户区**尺寸（不含标题栏与边框），`x / y` = 外层窗口左上角的桌面逻辑坐标，`max` = 关闭时是否最大化。`WindowGeom::sanitized()` 清洗保存值：`w/h` 非有限或 `< 1` → `None`；`x/y` 非有限或 `< -20000`（最小化时 Windows 给的 `-32000`）→ `None`；尺寸夹到 `[WIN_MIN_W = 960, WIN_MIN_H = 600]`（与 `min_inner_size` 一致）与上限 `[WIN_MAX_W = 8000, WIN_MAX_H = 6000]`。
- **启动还原**（`gui::run`）：读出 `native.json` 的 `window` → `sanitized()`；有效则 `ViewportBuilder::with_inner_size([g.w, g.h]).with_position([g.x, g.y])`，无有效记录则默认 `1280×720`（`WIN_DEF_W / WIN_DEF_H`）；`min_inner_size = [960, 600]`。**不用 `with_maximized(true)`**：实测 Windows 上建窗时同时设位置 / 尺寸会把最大化冲掉（重开后点还原得到的是默认摆放的 `1946×1271` 而不是上次正常几何）→ 改为启动始终按正常几何建窗，`App.pending_maximize`（初始 = 保存的 `max`）在拿到 `main_hwnd` 后的第一次 `track_window_geom` 里发 `ViewportCommand::Maximized(true)` 并 `return`（不拿此刻还没生效的 viewport 状态覆盖保存值）；用户点还原后窗口回到上次正常几何，关闭时落盘 `max: false`。
- **每帧跟踪**（`App::track_window_geom(ctx)`，`update` 中 `ensure_titlebar` 之后调用）：读 `i.viewport()` 的 `maximized / minimized / fullscreen / inner_rect / outer_rect`；首次拿到 `main_hwnd` 时调 `win::ensure_on_screen`（见下）；`pending_maximize` 且有 `main_hwnd` → 发 `ViewportCommand::Maximized(true)` 后 `return`；`!fullscreen && !minimized` 时更新 `win_max = maximized`，且 `!maximized` 时把 `inner_rect` 宽高与外层 `outer_rect` 左上角记入 `win_geom`（全屏 / 最小化期间不覆盖正常几何，`win_max` 也保持原值）；目标快照 `want = WindowGeom { max: win_max, ..base }`（`base` = `win_geom`，没有则用清洗后的 `native.window`）与 `native.window` 不同 → 按 350ms 节流（`geom_saved_at`）写 `native.window` 并 `save_native()`，否则 `request_repaint_after(360ms)` 保证稍后补写最后一次变化。必须持续跟踪而不是只在退出时读一次：外部 `SetWindowPos` / 拖动后 egui 的 `inner_rect / outer_rect` 要过几帧才更新，而且进程被强杀 / 崩溃时至少已保存最近一次稳定几何。
- **退出落盘**（`App::persist_window_geom`，由 `eframe::App::on_exit` 调用）：按最终 `win_geom / win_max` 再写一次（最大化时保留最后一次正常几何 + `max: true`）；`on_exit` 同时调 `player::save_progress_quiet(self)` —— 点标题栏 × / Alt+F4 关窗也记下当前集播放进度（v0.3.14 的退出记忆原本只走播放器「退出」按钮）。
- **离屏兜底**（`win::ensure_on_screen(hwnd) -> bool`）：保存的位置所在显示器被拔掉 / 分辨率变小 / 坐标落在屏幕外时，`GetWindowRect` → `MonitorFromRect(&rc, MONITOR_DEFAULTTONULL)` 判断窗口是否压在任何显示器上；为 0 则取 `MonitorFromPoint((0,0), MONITOR_DEFAULTTOPRIMARY)` 的主显示器 `GetMonitorInfoW(MONITORINFO)` 工作区 `rcWork`，`SetWindowPos(..., SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER)` 把窗口居中挪回（不改尺寸）；`track_window_geom` 随后把新坐标落盘。实例：保存 `(5000, 3000)` 离屏坐标 → 启动后窗口落到 `(427, 226) 2026×1371`（物理像素），落盘 `x/y` 更新为 `213.5 / 113.0`（逻辑点）。
- **实测**：见 §11 v0.3.15。

## 8. 播放器

`player.rs` 负责：解析（直链 / 解析器并发）→ libmpv 嵌入子窗口播放 → 进度轮询 → 换集 / 换线路 / 换解析 / 全屏 / 投屏。视频画面是独立 mpv 子 HWND（D3D11，`vo=gpu`，`hwdec=auto-safe`），**永远盖在 egui 画布之上**——所有需要盖在视频区之上的 egui 内容（全屏控制条、投屏面板、选集浮窗、toast）都必须先让视频子窗口让出对应区域或隐藏子窗口。

### 8.1 控制条（窗口模式，高 92px）

- 底栏底色 `rgb(7,9,15)` + 顶部 1px `line`；左侧信息区宽 `clamp(0.30 × 宽, 240, 400)`（全屏 `clamp(0.24 × 宽, 170, 320)`）：**v0.3.18 起只留一行剧名（窗口 18px，垂直中心与按钮行对齐 `bar_top + 44 - 12.5`；全屏 15.5px，`bar_top + 38`）+ 紧挨剧名右侧的「选集 X/N」小标签**（`ep_chip_geom`：窗口高 28 / 全屏高 24、宽 `clamp(文字宽 + 20, 58, 136)`，圆角 7，`pal.card` 填充 + `pal.line` 描边，悬停或浮窗打开时 `pal.card_hi` + `pal.accent`，13px 级文字居中；`ep_label` 为空——单集 / 直播 / 控制条隐藏——时只有剧名；剧名按剩余宽度截断）；原剧名底下的副标题行（`第 k / N 集 · 剧集名 · 站点名 · 线路（via）· 解析#k · 投屏中：设备名` / 直播 `直播 · 第 k / N 台 · 频道列表来自当前直播源`）已**去掉**，改由视频信息卡片「来源行」显示（§8.10）。
- 按钮（窗口：高 42、中心 `bar.top + 44`、字号 15、间隙 10、宽 `clamp(文字宽 + 30, 56, 132)`；全屏：高 34、中心 `bar.top + 46`、间隙 8、宽 `clamp(文字宽 + 22, 48, 118)`；总宽超出时等比缩放；全部按钮矩形由 `layout_player_buttons(screen, fullscreen, bar_top, list)` 统一计算，绘制与「选集」按钮悬停判定共用同一份）：
  - 点播（v0.3.18）：`« 10秒 · 暂停/播放 · 10秒 » · 片头 · 片尾 · 换线路* · 换解析* · 退出`（**底栏不再有「选集」「投屏」「全屏」**：选集入口在剧名旁；投屏 / 全屏在标题栏图标——窗口模式在原生标题栏，全屏时鼠标移到屏幕顶部出现自绘顶栏（图标在右上角，第二个变为退出全屏，v0.3.19），键盘 `C` 投屏、`Esc` / `F` 退出全屏照旧；`*` 仅当线路数 > 1 / 解析器数 > 0 才出现；**「片头」「片尾」始终出现**——单集电影、全屏控制条同样有，直播没有；**左键**把当前播放进度记为本片的片头 / 片尾偏移、**右键**清除该偏移；已记录时按钮显示激活态并在主文字下方加一行小字显示偏移量（`mm:ss`，不额外占宽），见 §8.7）；整排按钮右侧另留出 `INFO_RESERVE = 36` 放视频信息「i」圆（见下条与 §8.10）；`btn_list` 的 `_ep_total` 参数保留但不再产生 `Episodes` 按钮；
  - 直播：`上一频道 · 暂停/播放* · 下一频道 · 退出`（直播暂停仅本地有效，投屏中不可用并 toast 提示）。
  - **画面点击暂停 / 播放（v0.3.18）**：本机播放（点播 / 直播，`PlayStatus::Playing` 且未投屏）时鼠标左键点视频画面切换暂停 / 播放（`toggle_pause`）。mpv 子窗口会吃掉画面区的所有鼠标事件（主窗口收不到点击），所以在 `draw_player` 每帧用 `win::left_button_state()`（`GetAsyncKeyState(VK_LBUTTON)` 的高位当前按下 / 低位自上次调用以来按下过）配合 `PlayerState.video_click_down` 取**按下沿**，再用轮询到的系统光标（`app.fs_cursor` 换算逻辑坐标）判断是否落在 `video_rect` 内；判定收在纯函数 `video_click_toggles(down, prev_down, playing, overlay_open, cursor, video)`。守卫：投屏中 / 解析中 / 缓冲中 / 失败 / 投屏面板 / 选集浮窗 / 信息卡片打开时不触发（浮窗 / 面板 / 卡片打开时点空白只负责收起它们）；点在底部控制条（`video_rect` 之外）不触发；进入播放器时 `video_click_down` 初始为 `true`，进入那一下点击不会立刻切暂停。暂停 / 恢复后底栏「暂停 / 播放」按钮文字同步（`poll_player` 轮询 mpv `pause`）。
  - **暂停大浮标（v0.3.19）**：本机播放暂停时在画面正中显示一个大号圆形浮标（直径 `PAUSE_BADGE_D = 136` 逻辑像素）：深色半透明圆底（`(8,10,17)` 约 62% 不透明度）+ 浅色圆环（`(234,239,249)`）+ 中央白色向右播放三角——明确表示「已暂停，点一下继续播放」，并接收点击恢复播放。实现：`win::create_pause_badge_window(main)` 创建 owner = 主窗口的 `WS_POPUP`、`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT` 分层窗（类 `RustBoxPauseBadge`，`WM_NCHITTEST → HTTRANSPARENT` 鼠标穿透，实际点击仍由上面的 `GetAsyncKeyState(VK_LBUTTON)` 轮询判定，点在浮标中心等价于点在画面内 → `toggle_pause`）；`draw_player` 每帧调 `win::sync_pause_badge(main, show, (video_rect.center().x, video_rect.center().y), PAUSE_BADGE_D, ppp)`，`show = pause_badge_wanted(status, paused, casting, app.cast.open || ep_open || info_open)`（纯函数：仅本机 `Playing && paused` 且无浮窗 / 面板 / 信息卡片时显示）；`render_pause_badge` 用 `paint_pause_pixels(&mut buf, w, h)` 生成预乘 alpha 的 ARGB 位图（圆底 / 圆环 / 三角各带覆盖率抗锯齿），再 `CreateDIBSection` + `UpdateLayeredWindow(hwnd, screen_dc, &pt_dst, &size, mem_dc, &pt_src, 0, &blend{AC_SRC_OVER, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA}, ULW_ALPHA)` 输出真 alpha 透明；位置 / 大小没变（`PAUSE_RECT` 相同）不重画；播放结束后 `App::update` 在 `player.is_none()` 时调 `hide_pause_badge()`。
- **自动隐藏（v0.3.14）**：播放中鼠标在播放界面上静止 5 秒（`CTRL_IDLE_MS = 5000`，窗口与全屏同一套判定）自动隐藏整条控制条（`base_bar_h = 92 → 0`，视频子窗口扩展到整窗）；移动鼠标 / 任意按键 / 暂停 / 缓冲 / 投屏面板打开 / 选集浮窗打开 / 信息卡片显示 / 弹出提示 / 按钮有键盘焦点 / 鼠标按下 / 指针位于底部 120px 内时立即重新出现（§8.9）。隐藏时视频子窗口盖住整窗，鼠标点到控制条原位置的第一下只是唤出控制条（先显示、需再点一次才触发按钮）。
- **视频信息「i」圆（v0.3.14）**：控制条最右侧的圆圈小写 i（半径 14，`info_btn_center`：窗口 `screen.right()-16-14, bar.top+44`，全屏 `screen.right()-22-140-14, bar.top+46`）；悬停时隐藏 mpv 子窗口、在控制条上方弹出信息卡片（§8.10）。
- 右侧时间标签：点播 `mm:ss / mm:ss`（右上角，`bar.top + 46`），直播显示「直播」。
- 键盘：`↑` 进入按钮条（默认焦点在播放 / 暂停按钮 `btn_idx = 1`，焦点环 2.5px），`←/→` 移动，`Enter / Space` 触发；`↓` 回到画面；`Esc` 关闭（全屏时先退全屏；选集浮窗打开时先只收起浮窗，见 §8.6）；`F` 切换全屏；**`C` 打开投屏面板（v0.3.18：投屏按钮移到标题栏后，全屏没有标题栏也能投屏）**；点播 `←/→`（未进入按钮条时）为 ±10s；`Space` 播放 / 暂停；`PgUp / PgDn` 上一集 / 下一集（点播任何模式均可用）。

### 8.2 进度条（点击 / 拖动，ADR #30）

- 命中区：点播且已取到时长且 `Playing`（暂停时 `PlayStatus` 仍为 `Playing`，暂停也可拖）；轨道 `x = 22 .. right-22`、`cy = bottom - 13`，可见高 4px（悬停 / 拖动 6px）；命中区高 ~28px、左右各外扩 10px，`click_and_drag` + 手型光标，不与按钮条重叠。
- **悬停预览（v0.3.5）**：鼠标移到进度条命中区（`hovered && can_seek`）即可预览——按 `ui.input(|i| i.pointer.hover_pos())` 算 `hover_frac = clamp((pos.x - track.left()) / track.width(), 0, 1)`；可见进度轨道随悬停变粗 4 → 6px、拖柄 5.5 → 7.5px 并出现手型光标；窗口模式在 `track.left() + track.width() * pf`（夹在 `left+32 .. right-32`）上方 `cy - 25` 画 64×24 时间气泡（`accent` 1.5px 描边 + 深底，文字 `fmt_time(pf × dur)`），与拖动共用同一个气泡；右侧时间标签 `preview_frac = drag_frac.or(hover_frac)` 同步预览 `fmt_time(f × dur) / 总时长`（全屏模式不画气泡，只靠该标签预览）。鼠标离开后预览消失、恢复当前播放时间。
- 按下 / 拖动：`f = clamp((x - left) / w, 0, 1)`，时间标签与已播轨道即时跟随（`drag_frac`），拖柄 5.5 → 7.5px，拖柄上方 64×24 目标时间气泡（在控制条内，`cy - 25`，随拖柄移动）；松手 / 单击才发 `PlayerBtn::SeekTo(f × dur)`。即 `preview_frac = if dragging { Some(frac) } else { hover_frac }`，同一时刻只有一个预览来源（拖动优先）。
- `seek_abs`：仅点播、`dur > 0`、`Playing`；目标夹在 `[0, dur - 0.3]`；先更新 `p.time` 再 `seek <秒> absolute`，随后由 `time-pos` 校正。
- **老设备兼容投屏中**（`cast.active.is_some() && cast.compat && cast.relay.is_some()`）：进度条点击 / 拖动、`←/→`、`±10 秒` 不走 mpv，统一走 `cast_seek_to(app, sec)` → `App::cast_seek(sec)`：以目标位置为片源起点重建本机中继，电视从该位置重新播放（见 §8.5）。命中与拖动逻辑同上；`can_seek` 放宽为 `!casting || cast_seekable`（`cast_seekable = casting && compat && relay_status.is_some()`）。普通投屏（非兼容）仍不可拖动；`cast_seek` 返回 false（中继不在）时退回本地 mpv 绝对跳转。

### 8.3 全屏播放

- **状态**：`App.fullscreen: bool` + `ViewportCommand::Fullscreen(on)`；`set_fullscreen(app, ctx, on)` 统一切换并刷新 `fs_last_activity`、清 `fs_cursor`。
- **进入 / 退出**：
  - 播放器内：窗口模式点标题栏的「全屏」图标（v0.3.18，`TITLE_ACT_FULLSCREEN` → `set_fullscreen`；此前是底栏 `PlayerBtn::Fullscreen` 按钮，v0.3.18 起底栏不再有该按钮）或按 `F`；**全屏后鼠标移到屏幕顶部 48px 内出现自绘顶栏（v0.3.19），右上角第二个图标变为「退出全屏」（四角向内的箭头），点击即 `TITLE_ACT_FULLSCREEN` → `set_fullscreen(!fullscreen)` 退出全屏**，也可用 `Esc` / `F` 退出；投屏在窗口模式点标题栏「投屏」图标、在全屏顶栏显示时点顶栏「投屏」图标，或任何模式按 `C`；
  - `Esc`：全屏下**第一次只退出全屏**，再按一次才关闭播放器（`handle_keys`：`if fullscreen { set_fullscreen(false) } else { close_player }`）；
  - 关闭播放器（`close_player`）时若在全屏，先退回窗口模式；
  - **播放界面点窗口关闭按钮（×）/ Alt+F4（v0.3.20）**：不退出整个应用，而是关闭播放器回到播放前的页面。`App::update` 开头检测 `ctx.input(|i| i.viewport().close_requested())`，在播放器里（`close_request_returns_to_previous(self.player.is_some())`）→ `ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose)` 取消 eframe 的退出（eframe 只有在本帧没发 `CancelClose` 时才会关窗退出）+ `player::close_player(self, ctx)`（保存当前集进度、`save_progress(app, false, true)` toast「已记住播放进度 mm:ss」、`m.stop()`、隐藏视频子窗口、`cast_forget()` 结束投屏、若全屏先 `ViewportCommand::Fullscreen(false)`）；路由不变，所以窗口停留在进入播放器前的那一页（详情 / 首页 / 直播 / 搜索等）。不在播放器里（`player.is_none()`）点关闭照常退出（`on_exit` 写窗口几何与进度）。全屏中 Alt+F4 同样回到播放前的页面并恢复窗口模式；
  - 主界面（无播放器）按 `F` 同样切换窗口全屏；之后打开播放器沿用该全屏状态。
- **窗口模式**：布局与 §8.1 完全一致（v0.3.14 起控制条同样随鼠标静止 5 秒自动隐藏：显示时 92px，隐藏时视频区占满整窗，见 §8.9）。
- **全屏模式**：画面铺满整屏，控制条改为 **70px 高**，并且只在「有操作」时显示（v0.3.14 起窗口模式也按同一套规则自动隐藏，只是控制条高 92px、静止阈值统一为 5 秒，见 §8.9）：
  - 显示条件（v0.3.14，窗口与全屏共用）：`show_ctrl = !playing || cast.open || ep_open（含本帧刚收起） || info_open || toast_visible || btn_focus || pointer_down || near_bottom || fs_last_activity.elapsed() < CTRL_IDLE_MS（5s）`（`ep_open` = 选集浮窗展开中，v0.3.10；`info_open` = 视频信息卡片正在显示，v0.3.14；浮窗 / 面板 / 卡片开着时控制条不自动隐藏）：
    - `playing` = `Playing && !paused && !casting`（暂停 / 缓冲 / 出错 / 投屏中时控制条常驻）；
    - `near_bottom`：光标位于屏幕底部 120px 内；
    - `fs_last_activity`：最近一次「有操作」（任意按键 / 鼠标按下 / 光标位置变化）的时刻，v0.3.14 起活跃窗口为 5 秒（`CTRL_IDLE_MS`），窗口模式同样刷新它。
  - **光标位置轮询**：全屏时鼠标可能停在 mpv 子窗口上（父窗口收不到移动事件），因此在 `draw_player` 每帧用 `win::client_cursor_pos(main_hwnd)`（`GetCursorPos` + `ScreenToClient`，物理像素）轮询，与 `fs_cursor` 不同即刷新 `fs_last_activity`。
  - **让出 70px**：`show_ctrl` 为真时 `bar_h = 70`、视频子窗口高 = 屏高 − 70（控制条可读可点，进度条在 `bar.top + 14`、命中区 `bar.top+1 .. bar.top+30`，按钮中心 `bar.top + 46`）；为假时 `bar_h = 0`，画面恢复整屏。**全屏顶栏（v0.3.19）**：每帧由纯函数 `fs_top_bar_visible(fullscreen, cursor_y, screen_top) -> bool`（全屏且光标位于屏幕顶部 `FS_TOP_H = 48` 逻辑像素内）算出 `App.fs_top_bar`，为真时 `top_h = FS_TOP_H`，屏幕顶部画 48px 纯黑条 + 底部 1px `pal.line` + 左侧 24px 处 15.5px 剧名（按右侧两图标占用的宽度截断），同时 `video_rect.top = screen.top + top_h`（视频子窗口整体下移 48px 不被顶栏遮挡）；顶栏与图标只在光标靠近顶部时出现，光标移回画面即隐藏、视频恢复整屏。
  - 全屏控制条同样只有「剧名 + 选集入口」：`ep_chip_geom` 在全屏下 `left_pad = 24`、入口高 24、中心 `bar_top + 46`（v0.3.18）；全屏没有原生标题栏，v0.3.19 起鼠标移到屏幕顶部出现自绘顶栏与右上角两图标（投屏 / 退出全屏，§7.5），键盘 `C` 投屏、`Esc` / `F` 退出全屏照旧。
  - 全屏控制条：左侧标题（15.5px，投屏中显示 `片名 · 投屏中：设备`），右侧按钮（`h 34`，宽 `clamp(48, 118)`，间隙 8），最右时间标签 `mm:ss / mm:ss` 位于 `RIGHT_CENTER @ btns_cy`（全屏下不画拖动气泡，改由该时间标签实时显示目标时间）；底部进度条横贯全宽（`x = 24 .. right-24`）。
- **投屏中的全屏**：视频子窗口不可见（由电视播放），全屏画面区显示居中的投屏图标 + 「正在投屏到 X」+ 提示（点「投屏中」可切换设备或断开）；控制条按 `!playing`（casting 时）常驻。

### 8.4 投屏（DLNA / UPnP AVTransport）

新模块 `src/dlna.rs`，只用 `std` 网络 + `regex` + `url` + `html_escape`（不新增依赖；同步阻塞 IO，放在独立线程跑，不占界面线程）。

#### 协议流程

1. **网卡枚举** `local_ipv4s()`（Windows：`GetAdaptersAddresses(AF_INET, GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER)`；返回 `ERROR_BUFFER_OVERFLOW`(111) 时按返回大小扩容重试至多 4 次）：
   只保留 `OperStatus == 1`（已连接）且 `IfType` 非 24（回环）/ 131（隧道）的适配器，取其 IPv4 单播地址，跳过 `127.0.0.0/8` 回环与 `169.254.0.0/16` 链路本地（APIPA：蓝牙 / 未接线网卡），去重。
   非 Windows 或枚举失败返回空 → 回退单个 `0.0.0.0:0` socket（兜底）。实测本机（Wi-Fi + VirtualBox Host-Only + WSL + VPN）枚举到 `172.16.234.21 / 172.25.0.1 / 192.168.56.1 / 192.168.3.24`，其中只有 `192.168.3.24`（Wi-Fi）能到达电视。
2. **逐接口 SSDP 发现** `discover(timeout)`（界面用 **2600ms**）：
   - `scan_sockets()`：为每个接口地址各建一个 `UdpSocket::bind((ip, 0))`，并在 Windows 上 `setsockopt(IPPROTO_IP, IP_MULTICAST_IF, ip)` 把**组播出口固定到该接口**（只 bind 不设出口时，Windows 仍可能按路由表把组播从虚拟网卡发出——这正是 v0.3.2 搜不到电视的根因），再 `set_nonblocking(true)`；
   - 对**每个 socket** 各发两种 `ST` 的 `M-SEARCH`：`urn:schemas-upnp-org:device:MediaRenderer:1` 与 `upnp:rootdevice`（部分电视 / 盒子只应答其中一种），发往 `239.255.255.250:1900`，`MX: 1`、`MAN: "ssdp:discover"`、`USER-AGENT: Windows/10 UPnP/1.0 RustBox/1.0 DLNADOC/1.50`；
   - 约 `timeout / 3` 后对全部 socket 再补发一次（防 UDP 丢包、电视应答慢）；非阻塞轮询所有 socket（每次 drain 到 `WouldBlock` + sleep 20ms）直到 deadline；
   - 解析 `HTTP/1.x 200` 响应的 `LOCATION`（键名大小写不敏感，值仅接受 `http://`），去重后最多保留 24 个地址。
3. **设备描述** `probe_device(location)` → `GET location`（要求 200）→ `parse_device_desc(xml, location)`：
   - 各 `LOCATION` **并行**探测（`std::thread::scope`，单台慢不串联累加总耗时）；扫描阶段用短超时（连接 0.9s、读写 1.5s），避免个别慢设备拖长整次扫描；
   - `device.friendlyName` → 名称、`modelName` → 型号、`UDN` → 唯一标识（均支持命名空间前缀，取首个匹配标签）；
   - 遍历 `<service>`：取 `serviceType` 含 `AVTransport` 的服务的 `controlURL`，相对路径用 `url::Url::join` 按描述地址解析为绝对地址；
   - 找不到 AVTransport 服务 → 该设备不作为投屏目标（例如三星电视的 RCR / dialreceiver、路由器 IGD 描述会被筛掉）；
   - 结果按 `udn` 或 `control_url` 去重，按名称排序。
4. **SOAP 控制** `soap_action(dev, action, args)`：`POST control_url`，头 `Content-Type: text/xml; charset="utf-8"`、`SOAPACTION: "<service>#<action>"`，
   Body 为标准 `s:Envelope` + `u:<action>`；非 2xx 时取响应 XML 的 `errorCode / errorDescription` 拼成「设备拒绝（code desc）」。
   - `play(dev, url, title)`（v0.3.4 起容错重写，ADR #52）：① `Stop` 清掉上一轮 `TRANSITIONING` / `PLAYING` 状态（失败忽略）→ ② `SetAVTransportURI`（失败等 250ms 重试一次）→ ③ 轮询 `GetTransportInfo` 的 `CurrentTransportState`（`transport_state`，读不到返回空串），直到状态不是 `TRANSITIONING` 或 1.2s 超时（每 120ms 查一次）→ ④ `Play`（`Speed=1`），对含 `701` / `705` 的「状态未就绪」类错误最多重试 3 次（间隔 300、550、800ms）。原因：真实三星电视 `[TV] UA65JU6800` 在旧流程（SetURI → 150ms → Play）下会停在 STOPPED 并返回 `701 Transition not available`，加 Stop / 等状态就绪后稳定成功。
   - `transport_state(dev)`：`GetTransportInfo` 取 `CurrentTransportState`，失败或解析不到返回空串（调用方视为「未知，可继续」）。
   - `stop(dev)`：`Stop`（`InstanceID=0`）。
   - `didl_meta(title, url)`：`DIDL-Lite` 的 `item`，`dc:title`、`upnp:class = object.item.videoItem`、`res protocolInfo="http-get:*:<mime>:*"`；
     `mime_of(url)` 按后缀猜：`.m3u8` → `application/vnd.apple.mpegurl`、`.flv` → `video/x-flv`、`.ts` → `video/mp2t`、`.mkv` → `video/x-matroska`，其他 `video/mp4`。
   - `http_request_t(url, method, headers, body, connect_to, io_to)`：自实现的最小 HTTP/1.1（`Connection: close`，`Transfer-Encoding: chunked` 解码、截断的不完整块丢弃）。
     响应**读到「头里写明的 `Content-Length` 字节」或 chunked 结束块（`0\r\n\r\n`）即收尾**，不依赖设备主动断开（不少电视的描述 / 控制响应保持 keep-alive，等断开会白等到读超时）；读超时 / 出错时用已读到的数据。
     SOAP 控制（`http_request` 包装）用连接 1800ms、读写 3500ms；扫描阶段描述探测用连接 900ms、读写 1500ms。

#### 状态机（`CastState`，`gui/mod.rs`）

```
cast: CastState {
  open: bool, scanning: bool, devices: Vec<CastDevice>, sel: usize,
  active: Option<CastDevice>, busy: bool, err: String,
  scan_seq: u64, req_seq: u64,
  // v0.3.4 老设备兼容
  compat: bool, relay: Option<Arc<castrelay::Relay>>, relay_err: String, relay_warned: bool,
  // v0.3.4 进度 / 自动续播
  pos_base_ms: i64, pos_t0: Option<Instant>, relay_client: bool,
  resume_tries: u32, resume_since: Option<Instant>, resume_at: Option<Instant>, resume_failed: bool,
}
```

- 打开 `cast_open()`：`open = true`，清错误；`devices` 为空且未在扫描 → `cast_scan()`（后台 `discover(2600ms)` → `Msg::CastScan{seq, res}`）。
- 结果：`CastScan` 序号不匹配丢弃；成功写 `devices` 并把 `sel` 夹在范围内。
- **老设备兼容开关（默认不勾选 + 记住上次选择，v0.3.8）**：`compat` 初值来自 `native.cast_compat`（`NativeData`，持久化于 `native.json`；字段缺省 / 旧文件无此字段时为 `false` = 不勾选）；面板复选框点击（非 busy / 非扫描）→ `cast_toggle_compat()`：取反并写回 `native.cast_compat` + `save_native()`，所以选中与取消都会被记住、下次启动沿用上一次勾选状态。开启时投屏走下面的「§8.5 本机转码中继」。
- **中继句柄与释放 `drop_relay()`**：`relay` 用 `Arc<Relay>` 保存（后台预热线程也克隆一份），因此不能只把 `Option` 置 `None`——必须先 `old.stop()`（停 ffmpeg、`shutdown` 在途连接、停监听）再丢弃。`reset_cast_session`、`spawn_cast_relay`、`cast_stop`、`cast_forget`、`CastRelayReady` 失败 / 过期分支、`CastPlayed` 失败分支都经 `drop_relay()` 或 `Relay` 的 Drop 释放。
- **会话重置与异步准备（v0.3.6）**：`reset_cast_session()` 停旧中继并清 `relay_err / relay_warned / pos_base_ms / pos_t0 / relay_client`；`spawn_cast_relay(dev, title, src, ua, referer, start_ms)`（`cast_connect` 兼容模式 / `cast_play_at` / `cast_seek` / `try_resume_cast` 共用）：先 `reset_cast_session()`，`req_seq += 1`、`busy = true`，后台线程 `cast-prepare` 调 `castrelay::Relay::start_from(src, ua, referer, dev.addr, start_ms)`（内部 `ffmpeg -i` 探测最长 6 秒，**不得在界面线程调用**），成功后回 `Msg::CastRelayReady { seq, dev, title, start_ms, res: Ok(Arc<Relay>) }`，失败回 `Err(原因)`。`handle_msg` 收包：`seq != req_seq` 丢弃（Drop 停 ffmpeg）；`Ok` → `cast.relay = Some(relay)`、`pos_base_ms = start_ms.max(0)`、清 `pos_t0 / relay_client / relay_err / relay_warned`、`cast.err.clear()` → `spawn_cast_play(dev, relay.url(), title, "cast-play")`（再次 `req_seq += 1` 保持 busy）；`Err` → `busy = false`、`cast.err = "本机转码启动失败：…"` + toast（自动续播途中 `resume_tries > 0 && !resume_failed` 改排 `resume_at = now + 1.5s` 重试、不 toast）。普通投屏（`!compat`）不经探测：`cast_connect` 直接 `reset_cast_session()` + `spawn_cast_play(dev, src, title, "cast-play")`。
- **预热再播** `spawn_cast_play(dev, target, title, name)`（`cast_connect` / `cast_play_at` / `cast_seek` / `try_resume_cast` / `CastRelayReady Ok` 共用）：`req_seq += 1`、`busy = true`，后台线程：若 `relay` 存在先 `wait_ready(1_200_000 字节, 3500ms 媒体, 25s 超时)`（拖动 / 快进 / 续播时 ffmpeg 要定位起转 5–9 秒才有首字节，电视若过早连上又收不到数据会主动断开 10053）；返回后若 `r.is_stopped()`（已被新跳转 / 断开取代）直接放弃不下发；出错回 `Err(st.err)`；否则 `dlna::play(&dev, &target, &title)`；回 `Msg::CastPlayed{seq, dev, res}`。各路径记调试日志 `wait_ready ok=.. stop=.. ms=.. produced=.. out_ms=.. err=..`。
- 连接 `cast_connect(dev)`（**调用立即返回，不阻塞界面**）：`busy` 时忽略；取 `player.resolved`，为空 → toast「片源地址尚未解析完成，请稍候再投屏」；重置续播计数（`resume_*` 清零）、清 `err`；`compat == false` → `reset_cast_session()` + `spawn_cast_play(dev, url, title, "cast-play")`；`compat == true` → `spawn_cast_relay(dev, title, url, ua, referer, 0)`（`busy` 立刻为真，设备行显示「连接中…」；`live` / 探测 / 中继启动都在后台，完成后按上条继续）。
  - `CastPlayed Ok` 且**不是**当前已投屏设备（首次投屏 / 换设备）：`active = Some(dev)`、关面板、`mpv.stop()`；兼容模式保留中继时长 `dur` 并把 `time = pos_base_ms/1000`（随后由 `poll_cast_relay` 持续更新为真实位置），普通模式 `time = dur = 0`；toast「已投屏到 设备名」；界面切到「投屏中」（视频子窗口隐藏、画面区投屏图标 + 提示、副标题追加 `· 投屏中：X`、按钮变「投屏中」）。
  - `CastPlayed Ok` 且是同一设备（换集 / 换线路 / 换台同步 / 拖动 / 续播）：静默成功；兼容模式下若电视还没连上本会话（`!relay.status().client`）设 12 秒看门狗 `resume_at = now + 12s`（拖动后电视起播偏慢时重试）。
  - `CastPlayed Err`：`drop_relay()`；若在自动续播途中（`resume_tries > 0 && !resume_failed`）不打扰用户，记 `auto_resume play_err=…` 并 1.5 秒后重试（次数用尽统一提示）；否则按旧规则写 `err`（面板开着）或 `err + toast`「投屏失败：原因」（面板已关）。
- **投屏中操作**：
  - 换集 / 换线路 / 换解析 / 换台 / 自动连播：`start_current`（Live 分支）与 `on_resolved` 不再本机 `load_media`，改为 `p.status = Playing` + `cast_play_remote(url, title)`（重置续播计数 → `cast_play_at(url, title, 0)`）：兼容模式 `p.time = 0` + `spawn_cast_relay(..., 0)` 后台重建中继（旧中继被 `stop` 杀旧 ffmpeg、关端口），就绪后再把新中继 URL 推给电视；普通模式 `reset_cast_session()` + `spawn_cast_play`。v0.3.17：老设备兼容投屏时 `cast_play_remote` 先经 `player::cast_start_plan(app)` 求起点——本片设了片头偏移且新一集起点还在片头内则中继直接从片头之后起转（`cast_play_at(url, title, start_ms)`）并 toast「已自动跳过片头 mm:ss」，不再总是从 0 起转。
  - 暂停 / 继续：toast「投屏中由电视控制播放；在「投屏」面板可断开投屏」。
  - **拖动进度 / 跳转**（老设备兼容模式可用；普通投屏不可拖）：进度条点击 / 拖动、`←/→`、`±10 秒` → `cast_seek(sec) -> bool`：要求 `compat && relay.is_some()` 且 `active` 存在；`start_ms = clamp(round(sec*1000), 0, dur_ms - 1000)`（`dur_ms` 取中继总时长，否则 `p.dur`）；记 `cast_seek from=.. to=..`；重置续播计数；`p.time = start_ms/1000`（界面立刻跳到位）；`spawn_cast_relay(..., start_ms)` 后台重建中继（旧中继被 `stop`，在途预热被 `is_stopped` 拦截，新端口新 token；过期的准备回包按 `req_seq` 丢弃），就绪后 `spawn_cast_play(..., "cast-play")` 预热再 `dlna::play` 新 URL（电视从目标位置起播）。返回 false 时（普通投屏 / 中继不在）调用方退回旧逻辑。
  - 点「投屏中」：打开面板（`devices` 已缓存时不重新扫描），显示绿色状态「已投屏到：X」、该设备行高亮 + 右侧「已投屏」，底部出现「断开投屏」按钮。
- **中继轮询** `poll_cast_relay(ctx)`（每帧 `update` 中在 `poll_player` 之后调用）：
  - 读 `cast.relay.status()`：`err` 变化 → toast「本机转码出错：…」；`active && !client && !relay_warned && !had_client && elapsed_ms >= 10_000 && resume_tries == 0` → toast「电视还没连上本机转码服务：若弹出 Windows 防火墙提示请选择「允许访问」」并置 `relay_warned`（每次会话一次）。
  - **界面时间**（`active && compat`）：`p.dur = dur_ms/1000`（`dur_ms > 0` 时）；非直播时 `p.time = clamp((start_ms + out_ms)/1000, 0, dur)`——即「本会话起点 + 已转出媒体时间」（片源真实位置）。
  - **连接状态与自动续播**：`st.client` 上升沿（电视连上本会话）→ `relay_client = true`、`pos_t0 = Some(now)`，清零 `resume_tries / resume_since / resume_at / resume_failed`；下降沿（连上后断开）且 `active && !finished && err 为空 && had_client` → `resume_at = now + 1200ms`（`resume_since` 首次置 now）。`pos_t0` 保留到 `try_resume_cast` 算完位置（由 `reset_cast_session` 清）。
  - 到期且 `active && !resume_failed && !busy` → `try_resume_cast()`：`target = clamp(pos_base_ms + (pos_t0.elapsed() - 300ms).max(0), pos_base_ms, min(start_ms + out_ms, dur_ms - 1000))`；`resume_tries += 1`，超过 6 次 → `resume_failed = true` + toast「投屏连接反复断开，自动重连已停止：请点「投屏中」重新连接」；否则记 `auto_resume try=.. from=.. to=..`、`p.time = target/1000`，兼容模式 `spawn_cast_relay(..., target)` 后台重建中继（失败由 `CastRelayReady Err` 按 1.5s 退避重试），普通模式 `reset_cast_session()` + `spawn_cast_play(dev, url, title, "cast-resume")`。
  - `alive || resume_at.is_some() || busy || active` 时 `request_repaint_after(300ms)`。
- 断开 `cast_stop()`：`active.take()` → `drop_relay()`、清 `relay_err / relay_warned / pos_base_ms / pos_t0 / relay_client / resume_*` → 后台 `dlna::stop(dev)` → `Msg::CastStopped`；toast「已断开投屏」；若播放器仍在 → `start_current` 本机从头续播当前集 / 频道。
- 关闭播放器 `cast_forget()`（由 `close_player` 调用）：关面板、清 busy / scanning / err、`drop_relay()`、清 `relay_* / pos_* / resume_*`、递增 `scan_seq` 与 `req_seq`（作废在途回包）、若有 `active` 则后台 `Stop`。

#### 投屏面板 `draw_cast_modal`

- 独立前景层 `Area("rb_cast_modal")`（Foreground，居中）；**打开时隐藏视频子窗口**（mpv 子 HWND 会盖住 egui 面板），所以面板可见。
- 整屏 `from_black_alpha(150)` 压暗遮罩，点空白处关闭。
- 卡片：宽 `min(566, 屏宽-40)`、高 `201 + list_h`（`list_h = max(行数,1) × 48 - 4`，最多显示 6 行；v0.3.4 比 v0.3.3 多出下方 30px 的「老设备兼容」开关行，`toggle_y = list_top + list_h + 8`，按钮行 `btn_y = toggle_y + 30 + 10`），圆角 16，底 `rgb(18,22,33)`、1px 描边 + 底部 6px 投影。
- 内容：
  - 标题「投屏到电视 / 盒子」（18px）+ 右上角 30×30 的 × 关闭按钮（悬停显示圆形底）；
  - 状态行：错误（`bad` 红；`cast.relay` 的 `err` 非空时优先显示「本机转码出错：…」）/ 已投屏（`ok` 绿「已投屏到：X」；中继运行中追加 ` · 本机转码 00:12 / 45:10`，见 `relay_progress`）/ 搜索中（「正在搜索局域网里的投屏设备. . .」+ 右侧「搜索中…」胶囊）/ 无设备（「未发现投屏设备，可点击「重新搜索」」）/ 发现 N 台（「发现 N 台设备，点击设备或按 Enter 连接」）；
  - 设备列表（每行高 44、步进 48，圆角 10）：左侧 `icon_cast`（20px，`accent`）；名称（14.5px）+ `addr · model`（12px `dim`）；右侧标签：已投屏（绿色字 + 绿色描边 + 绿底）/ 连接中…（`busy`）/ 选中行（`sel`）**`accent` 2.0px 描边 + `rgb(32,43,68)` 填充**（未选中 `rgb(42,50,68)` 描边 1px；悬停未选中行描边 `rgb(62,76,108)`）；
  - **点哪台选中哪台 + 立即反馈（v0.3.5 / v0.3.6）**：单击任意设备行 → `CastIntent::Connect(i)` 处理时**先 `app.cast.sel = i`** 再 `app.cast_connect(dev)`，处理完意图立即 `ctx.request_repaint()` 再画一帧——选中高亮、该行右侧「连接中…」与底部灰显的「连接中…」按钮**下一帧（毫秒级）就出现**。`cast_connect` 自身**不阻塞**：只更新状态并启动后台准备（见 §8.5「异步中继准备」），因此从点击到出高亮不会等片源探测。连接失败后选中项仍停在用户点的那台，可直接重试；重开面板时 `sel` 保持上次点击的设备而非归零（「连接所选」按钮与 `Enter` 也作用于同一台）。`cast_connect` 在 `busy` 时忽略新连接，但 `sel` 仍会更新为最后点击的行。
  - **老设备兼容开关**（列表下方一行，高 30，id `("cast_compat")`，`Sense::click`）：`18×18` 方框——选中 `accent` 底 + 白色对勾，未选深底灰描边；文案「老设备兼容：本机转码后投屏（电视不支持 HLS 时勾选）」，悬停提示说明原理；点击（`!busy`）→ `CastIntent::ToggleCompat`（不改键盘焦点，键盘仍只在设备行间移动）；
  - 底部按钮行：`重新搜索`、`断开投屏`（仅已投屏时出现，红色描边）、`连接所选`（primary，无设备 / 扫描中 / busy 时禁用）、`关闭`；
  - 底部提示（随开关切换）：关闭 →「电视与电脑需在同一局域网，且电视能直接访问片源地址（部分有防盗链的片源无法投屏）。旧电视不支持 HLS 可勾选上方「老设备兼容」。」；开启 →「已开启老设备兼容：本机转码为 MPEG-TS 边转边播（支持 HLS / 防盗链片源）；首次使用请在 Windows 防火墙弹窗点「允许访问」。」（超出宽度截断）。
- 键盘（面板打开时 `handle_keys` 最优先处理）：`↑/↓` 移动选中设备，`Enter` 连接所选（`!busy && !scanning`），`Esc` 关闭面板。

#### 最近投屏优先与设备键（v0.3.8）

- **目标**：投屏设备列表把最近投屏过的设备排在最前；开关「老设备兼容」默认不勾选并记住上一次勾选状态（后者见上条）。
- **设备键 `cast_dev_key(dev)`**：优先 `udn:` + 小写 UDN（设备唯一标识，电视 IP 变化不影响识别）；UDN 为空时退回 `url:` + `control_url`；再为空用 `name:名称@地址`。
- **记录 `note_cast_recent(&mut native.cast_recent, key, CAST_RECENT_CAP)`**：去重后插到最前、截断到 `CAST_RECENT_CAP = 8` 条；`cast_connect` 在确认可投屏（片源地址已解析）后调用并立即 `save_native()` 落盘，因此「发起投屏的那台」就是最近投屏设备。
- **排序 `order_cast_devices(&mut devices, &native.cast_recent)`**：`sort_by_key` 稳定排序——在 `cast_recent` 里的设备按记录顺序（最近的在前）排前，其余设备保持扫描顺序（`dlna::discover` 先按名称排序）。在 `Msg::CastScan` 收到扫描结果后调用，也在 `cast_open` 面板再次打开时调用（上次投屏成功后设备列表还在内存中，重开即按最新记录重排）；两处都先记下当前选中设备的 `cast_dev_key`，重排后让 `sel` 跟回同一台设备（不在列表里则选第 0 个，即最近投屏的那台）。
- **面板显示**：设备行按 `cast.devices` 的新顺序绘制；被点 / 被选中的行仍按 `sel` 下标高亮，`CastIntent::Connect(i)` 的 `i` 与重排后的列表一致；已投屏设备行的绿色「已投屏」标记随设备对象一起移动。
- **实测**：见 §11 v0.3.8。

#### 连接 / 拖动 / 续播的异步准备（v0.3.6）

- **问题**：v0.3.5 及之前 `cast_target_url` 在**界面线程同步**调用 `Relay::start_from`，其内部 `probe_source` 运行 `ffmpeg -i <片源>`（最长 6 秒；本机真实 HLS 片源实测 4.3–5.6 秒）并额外起转。期间 egui 事件循环被阻塞：点设备行后 `sel` / `busy` 虽已改，但下一帧画不出来，高亮与「连接中…」迟迟不出现、鼠标悬停无反应，用户感知就是「点了没选中 + 卡顿」。同根因还影响兼容模式拖进度条（`cast_seek`）、投屏中换集（`cast_play_at`）、断线自动续播（`try_resume_cast`）。
- **拆分**：`App` 用 `reset_cast_session()`（停旧中继 + 清 `pos_base_ms / pos_t0 / relay_client / relay_err / relay_warned`）与 `spawn_cast_relay(dev, title, src, ua, referer, start_ms)` 取代原 `cast_target_url`。`spawn_cast_relay`：`req_seq += 1`、`busy = true`，起后台线程 `cast-prepare` 执行 `Relay::start_from(...)`，结果经 `Msg::CastRelayReady { seq, dev, title, start_ms, res: Result<Arc<Relay>, String> }` 回传。
- **回包处理**（`handle_msg`）：
  - `seq != req_seq` → 丢弃（已被新请求 / 断开 / 关闭取代；`Relay` 的 Drop 会停掉 ffmpeg）；
  - `Ok(relay)` → 写入 `cast.relay`、`pos_base_ms = start_ms.max(0)`、清 `pos_t0 / relay_client / relay_err / relay_warned`，随后 `spawn_cast_play(dev, relay.url(), title, "cast-play")`（后台 `wait_ready` + `dlna::play`，再递增 `req_seq` 并保持 `busy`）；
  - `Err(e)` → `busy = false`、`cast.err = "本机转码启动失败：{e}"` + toast；若处于自动续播途中（`resume_tries > 0 && !resume_failed`）不 toast，改排 `resume_at = now + 1.5s` 退避重试（与 `CastPlayed` 失败一致，用尽 6 次统一提示）。
- **四条路径统一**：`cast_connect`（兼容模式走 `spawn_cast_relay`；普通投屏无需探测，直接 `reset_cast_session` + `spawn_cast_play`）、`cast_play_at`（投屏中换集 / 换线）、`try_resume_cast`（断线自动续播）、`cast_seek`（兼容模式拖动 / `←/→` / ±10 秒）。`p.time` 在发起时即更新为目标位置，UI 立刻跳到位。
- **取消与去重**：`cast_stop`（断开投屏）、`cast_forget`（关闭播放器）、新的投屏 / 拖动都会递增 `req_seq`，过期准备结果被丢弃并停掉对应 ffmpeg（拖动时多次点击只保留最后一次有效）；`busy` 期间设备行点击被忽略、底部按钮显示「连接中…」。
- **量化**：本机真实片源（「广州风云」第 10 集）点击设备行后 **0.9 秒内**截图已见被点行黄框 +「连接中…」+ 底部灰显，且播放器时间继续走（`00:33 → 00:34`）；后台 `relay_start … start_ms=0` 在点击后 5.6 秒才出现（修复前这 5.6 秒窗口完全冻结）。兼容模式点进度条约 54.8% 处后 0.9 秒内界面时间已跳到 `25:19 / 46:10`，后台 4.3 秒后 `relay_start … start_ms=1519801`。

### 8.5 老设备兼容：本机转码中继（`src/castrelay.rs`，v0.3.4）

旧电视 / 盒子不支持 HLS（m3u8）、或片源带防盗链 / 只能由本机代理访问时，投屏面板勾选「老设备兼容」后，
由本机调用 `ffmpeg.exe` 把片源**边转边封装成一段连续的 MPEG-TS 流**，再经本机 HTTP 服务分块喂给电视：
电视的 `GET` 一连上就从第一块开始播，后续块转好即无缝接上——**不落临时文件、不整片转完再投**。
只用标准库 + 外部 `ffmpeg.exe`（`bin/ffmpeg.exe` 由 `.gitignore` 排除，不入库）。

#### 启动与策略选择（`Relay::start`）

1. **找 ffmpeg** `find_ffmpeg()`：环境变量 `RUSTBOX_FFMPEG`（是文件即用）→ `rustbox.exe` 同目录 `ffmpeg.exe` / `ffmpeg\ffmpeg.exe` / `ffmpeg\bin\ffmpeg.exe` → 开发构建向上两级 `bin/ffmpeg.exe` → Windows `where ffmpeg.exe` 首个结果。找不到 → 报错「未找到 ffmpeg：请把 ffmpeg.exe 放到 rustbox.exe 同目录（bin\ffmpeg.exe），或加入 PATH 后重试」。
2. **探测片源** `probe_source(...) -> Result<(Mode, bool, i64, Option<String>), String>`：`ffmpeg -nostdin -hide_banner -i <src>`（HTTP 源在 `-i` 前加 UA / Referer / `-rw_timeout 15000000`），最多 6 秒；`parse_probe(stderr)` 解析：
   - 视频编码取首个非 `mjpeg` / `png` 的 Video 流；音频取首个 Audio 流；
   - **分段流一律转码**：`Input #0, hls` / `Input #0, dash`（HLS / DASH 切片流）即使视频是 h264、音频是 aac / mp3 也走 `Mode::Transcode`。原因：切片列表中间可能插播广告（分辨率 / 帧率 / PTS 突变，带 `#EXT-X-DISCONTINUITY`），直拷原样拼接会让旧电视在广告边界处解码卡死断流（用户片源 4:58 插 1080p30 广告，实测电视 ~5 分钟断）；
   - **直拷 `Mode::Copy`**：单一文件源（mp4 / flv / ts 等，非 hls / dash）且 h264 + aac / mp3 / 无音频（只换封装，几乎不占 CPU）；
   - **转码 `Mode::Transcode`**：其余情况（分段流、HEVC / MPEG-4 / VC-1 视频、AC3 / DTS 音频等）；
   - `parse_probe_fps(stderr)`：取含 `Video:` 行的 `<N> fps`（5..=120 才采用，如 `"25"`）存入 `Shared.fps`；
   - 时长取 `Duration:`，`N/A` 或解析不到 → `live = true`、`dur_ms = 0`；探测失败 / 超时兜底 `(Transcode, true, 0, None)`。
3. **ffmpeg 输出参数** `build_ffmpeg_args(mode, src, ua, referer, start_ms, fps)`：
   - 公共：`-nostdin -hide_banner -loglevel error -progress pipe:2 -nostats`；输入选项（`-user_agent` / `-referer` / `-rw_timeout 15000000`，仅 http(s) 源）必须在 `-i <src>` 之前；`start_ms > 0` 时也在 `-i` 之前加 `-ss <秒.毫秒>`（拖动 / 续播从该处起转，对 HLS 输入同样生效）；结尾 `-f mpegts -muxdelay 0 -muxpreload 0 -flush_packets 1 pipe:1`（每写完一个包即吐出，边转边发；`-progress pipe:2` 的 `out_time_us/ms` 行解析为已转出媒体时间，其他 stderr 行记为 `last_log`，失败时作错误文案）；
   - 直拷：`-c copy`；
   - 转码：`-c:v libx264 -preset veryfast -crf 23 -maxrate 5M -bufsize 10M -pix_fmt yuv420p -profile:v high -level 4.0`；有 `fps` 时加 `-vf fps=<fps>`（恒定帧率：把插播广告的 30fps 归一为与正片一致的 25fps）；`-af asetpts=N/SR/TB`（音频按采样点重新计时，消除不连续点造成的非单调 DTS）；`-c:a aac -b:a 128k -ac 2 -ar 44100`。
4. **中继地址**：`TcpListener::bind("0.0.0.0:0")` 取随机端口；`pick_local_ip(dev_addr)` 选电视能访问的本机 IPv4：`dlna::local_ipv4s()`（v0.3.4 改为 `pub(crate)`）中优先与电视同 `/24` 的 → 到电视的 UDP 路由出口 → 第一个非回环；URL 为 `http://<ip>:<port>/cast/<token>.ts`（token 16 位十六进制）。`status().mode` 在探测完成前为 `None`。

#### 分块 / 流式与背压（无缝播放的关键）

- ffmpeg 的 stdout 由读线程 `pump_output` 以 32KB 为单位持续读出、追加进共享缓冲 `st.buf`，并累加 `produced`；**不等文件转完**，第一个 `flush_packets` 出来的 TS 包即可被电视读到。
- **双水位背压**（`Condvar` 唤醒）：无客户端时缓冲上限 `PREBUF_MAX = 2MB`（启动即预转一小段，电视 GET 一到就有数据）；有客户端时 `produced - sent ≤ AHEAD_MAX = 8MB`——电视播到哪、转码就转到哪，内存有界、也不会因转得太超前占满内存或磁盘（全程不写盘）。读线程在 `produced >= sent + limit` 时 `wait_timeout(200ms)` 等待。
- **HTTP 服务**：`accept_loop` 非阻塞 accept，每连接独立线程 `serve_client`；请求头读到 `\r\n\r\n` 或 8KB；`parse_request_line` 取方法 + 去 query 的路径：
  - 路径不等于 `/cast/<token>.ts` → `404`；`HEAD` → 只回头（200，`Content-Type: video/mp2t`、`transferMode.dlna.org: Streaming`、`Accept-Ranges: none`、`Cache-Control: no-cache`、`Connection: close`）；非 `GET` → `405`；
  - `GET` → 写同一响应头后循环：`mem::take(&mut st.buf)` → `write_all` → `sent += 写出字节` → `notify_all`；转码结束且缓冲写空即收尾关闭。`set_nodelay(true)`，读超时 5s（只用于读请求头）。
- **连接模式修复** `prepare_conn(sock)`：`set_nonblocking(false)` + `set_nodelay(true)` + 读超时 5s + **写超时不设（None）**。原因：
  - Windows 上从非阻塞监听套接字 accept 出来的连接会继承非阻塞模式，不切回阻塞时写缓冲满会直接报 `WSAEWOULDBLOCK (10035)` 断流——真实电视表现为「连上 1 秒即断、反复重连、界面一直等待电视连接」（见测试 `nonblocking_listener_conn_is_blocking`）。
  - 写超时不能设：电视播放器缓冲满（约 20–40 秒数据）后会**暂停读 socket**（TCP 窗口归零），这并非断线；若设了写超时，Windows 写满超时报 `10060`（且连接不可再用），中继误判电视断开——初版 v0.3.4 实测每约 30 秒写超时一次、触发重连重启，播放闪断。现在写为阻塞写，电视恢复读取即续写；需要退出阻塞写时由 `shutdown_clients` 叫醒（见下）。
- **在途连接登记与叫醒**：客户端 `GET` 写完响应头后把克隆句柄登记进 `Shared.clients`（`(peer, TcpStream)`）；`begin_session`（换会话）与 `Relay::stop` / `Drop` 调 `shutdown_clients()` 对所有已登记连接 `shutdown(Both)`，阻塞在写上的连接线程立即返回错误退出（日志 `write_err … superseded=… stopped=true`）；连接线程退出时注销自己。`write_err` 日志现附带 `superseded=… stopped=…`，用于区分「电视真断开（10054）」与「被新会话 / 停止叫醒」。
- **会话与世代号 `gen`**：启动时 `begin_session(shared, fresh=true, has_client=false)` 预缓冲并 `gen=1`；**首个 `GET`** 发现 `fresh && !has_client && !finished` → 接管当前缓冲（`fresh=false, has_client=true, peer=…`），电视从第一块开始收，几乎零等待；若电视中途断开（写失败）→ 置 `has_client=false, fresh=false`，后续 `GET` 走 `begin_session(shared, false, true, peer)`：`gen+1`、`shutdown` 旧连接、清空缓冲与统计、杀掉旧 ffmpeg、重新 `spawn_ffmpeg` 从头转码；旧连接线程与旧读 / 进度线程发现 `st.gen != gen` 即自行退出 / 丢弃数据（世代号保证旧线程不会污染新会话）。
- **预热再播** `Relay::wait_ready(min_bytes, min_out_ms, timeout) -> bool`：等 `produced >= min_bytes || out_ms >= min_out_ms || finished || err 非空 || stop`（每 100ms 醒来检查 stop）；已停止返回 false。GUI 的 `spawn_cast_play` 用 `(1_200_000 字节, 3500ms 媒体, 25s)` 预热后才 `dlna::play`；返回后 `is_stopped()` 为真则放弃下发（被新的拖动 / 断开取代）。实测 `-ss` 起播首字节延迟：0s→4.9s、288s→5.9s、600s→7.4s、1385s→8.5s。
- **拖动进度（从 `start_ms` 起转）**：`Relay::start_from(src, ua, referer, dev_addr, start_ms)` 把起点夹在 `[0, dur_ms - 1000]`（直播忽略）并写入 `Shared.start_ms`；`build_ffmpeg_args` 在 `-i` 前加 `-ss`；`status().start_ms` 回传 GUI 用来把 `out_ms` 换算成片源绝对位置。每次拖动都新建中继（新端口 / 新 token / 新 ffmpeg），旧中继 `stop`。
- **运行状态 `Relay::status() -> Status`**：`url / mode / out_ms / dur_ms / produced / sent / client / had_client / start_ms / peer / finished / live / err / elapsed_ms`。`Relay` 被 Drop 或 `stop()`：置停止标志、`shutdown_clients`、`kill_child`（`Child::kill` + `wait`，Windows 用 `CREATE_NO_WINDOW 0x0800_0000` 不弹黑窗）、`notify_all`；进程退出不残留 ffmpeg。
- **调试日志**：环境变量 `RUSTBOX_CAST_LOG=<文件路径>` 时，`dbg_log` 追加记录中继连接详情（请求行与主要请求头、接管 / 重开会话、`relay_start … start_ms=… fps=…`、`cast_seek from=… to=…`、`wait_ready ok=…`、`auto_resume try=… from=… to=…`、写失败错误码与已写字节、结束原因），排障用；不设置则无任何输出。

#### 界面显示（`gui/player.rs` / `gui/mod.rs`）

- 投屏中画面覆盖层（`relay_overlay_text`）：投屏图标 + 「正在投屏到 X」下方 14px 一行「本机封装 / 本机转码 <位置> / <总时长> · 状态」（不再重复模式词），状态依次为 `已全部发送` / `电视已连接，边转边播`（`client`）/ `转码完成，等待电视连接…` / `电视连接中断，正在自动续播…`（`had_client && !client && !finished`）/ `等待电视连接…`；出错红字「本机转码出错：…」。再下一行 12.5px `dim` 提示：正常为「老设备兼容：由本机边转边播，可拖动进度条 / 按 ← → 跳转；首次使用如弹出 Windows 防火墙提示请选「允许访问」」；断线续播中改为「电视连接中断：正在按当前位置自动续播，请稍候…（若长时间无反应，点「投屏中」重新连接）」。非老设备兼容时保持原提示。
- `relay_progress(r)`：直播 / 时长未知 → `<直拷|转码> · 已转 mm:ss`（绝对位置）；否则 `<直拷|转码> <位置> / <总时长>`（`fmt_ms`；位置 = `start_ms + out_ms`）。
- 控制条副标题追加 ` · 本机<进度>`；投屏面板状态行同（见 §8.4 面板）；进度条时间（`p.time`）与总时长（`p.dur`）由 `poll_cast_relay` 按 `start_ms + out_ms` / `dur_ms` 每帧同步（拖动后立刻显示目标位置）。
- **投屏从当前进度起转 / 断开后接着播（v0.3.14）**：`cast_connect` 开头 `player::save_progress_quiet`（记下本机位置，普通投屏断开 / 失败也能续播）；点播时 `App::cast_start_ms(p.time, p.dur)` 算出起点（非法或 <2 秒 → 0；否则四舍五入到毫秒并夹在 `(总时长-1s)` 内）传给 `spawn_cast_relay(..., start_ms)`，老设备兼容中继以该位置 `-ss` 起转（日志 `relay_start ... start_ms=`；普通投屏不由本机起转，仍由电视从片源开头拉流）；投屏期间 `cast_watch_pos()` = `pos_base_ms` + 电视连上（`pos_t0`）后经过的时间，夹在已转出媒体（`start_ms + out_ms`）与片源总时长内，作为「电视大概播到哪里」的估算（`save_progress` 在兼容投屏中用它代替 `p.time`，因为 `p.time` 是中继已转出的媒体时间，本地片源 / 快网络下一瞬间就跑到片尾）；`cast_stop` 在 take 掉 `cast.active` **之前**用该估算值存进度并把 `p.time` 清零，随后 `start_current` 通过进度记录让本机回到该位置继续播并提示「已回到上次播放位置 mm:ss」。
- **投屏起点的片头跳过（v0.3.17）**：`cast_connect`（开始投屏）与 `cast_play_remote`（投屏中换集 / 换线 / 换台 / 自动连播）在兼容投屏时用 `player::cast_start_plan(app) -> (i64, Option<f64>)` 求起点：`cast_intro_start(pos, dur, intro, intro_done)` 命中（本片有片头偏移、`pos < intro`、本集未跳过一次；`dur > 0` 时须 `dur > intro + 5`，`dur` 未知视为可跳——投屏中刚换集还没拿到新一集时长）→ `(round(intro × 1000), Some(intro))`，否则退回 `(App::cast_start_ms(p.time, p.dur), None)`（仅点播）；调用方命中后置 `p.skip_intro_done = true` 并 toast「已自动跳过片头 mm:ss」，中继直接从片头之后起转。
- `poll_cast_relay` 两处 toast：`err` 变化 →「本机转码出错：…」；10 秒仍无电视连上 →「电视还没连上本机转码服务：若弹出 Windows 防火墙提示请选择「允许访问」」（每次会话一次）。防火墙实测：Win11 的 `rustbox.exe` 规则仅对 Public 阻止，WLAN 为 Private 时入站默认允许，本机实测电视可直接连上中继端口；其他机器若为 Public 网络需在弹窗点允许或放行 `rustbox.exe`。

### 8.6 选集浮窗（v0.3.10）

- **入口（v0.3.18 移到剧名旁）**：点播原来的「上一集」「下一集」两个按钮合并为一个「选集 X/N」入口（文案 `ep_btn_label`；>999 集只显示「选集」）；**v0.3.18 起不再是底栏按钮**：`btn_list` 不再产生 `PlayerBtn::Episodes`，入口由 `ep_chip_geom(screen, fullscreen, bar_top, title, ep_label) -> (截断后的剧名, Option<Rect>)` 画在剧名右侧（`ep_label` 仅在点播且当前线路 `ep_total > 1` 且控制条显示时非空，否则为 `None` 只有剧名；窗口高 28 / 全屏高 24、宽 `clamp(文字宽 + 20, 58, 136)`、`x = 剧名起点 + 截断剧名宽 + 12` 并夹在左侧信息区内）；`ep_btn_rect` 即该入口矩形（`ep_open` / 悬停判定 / 点击 `ep_toggle` / 点空白收起 / 键盘焦点全部照旧，全屏同样可用）；`PlayerBtn::Episodes` 枚举值保留（`on_btn` 仍映射 `ep_toggle`），只是底栏不再绘制它。
- **打开 / 关闭状态机**（`PlayerState` 新增 `ep_pinned / ep_hover_until / ep_hover_off / ep_reveal / ep_scroll / ep_cursor / ep_kbd`，`ep_open = ep_pinned || ep_hover_until.is_some()`）：
  - **悬停展开**：鼠标停在「选集」按钮上、或停在已展开的浮窗上，每帧把 `ep_hover_until` 续期到 `now + EP_HOVER_GRACE`（280ms）；指针离开按钮与浮窗超过 280ms 自动收起。刚从悬停展开时 `ep_cursor = ep_idx`、`ep_reveal = true`（滚到当前集）、`ep_kbd = false`。
  - **悬停判定用系统光标轮询**：`over_btn / over_panel` 取 `app.fs_cursor`（`win::client_cursor_pos` 每帧轮询并经 `ppp` 换算逻辑像素），**不用** `ctx.input(|i| i.pointer.latest_pos())`——画面区被 mpv 子 HWND 盖住时鼠标在视频上移动，主窗口收不到移动消息，egui 指针坐标停在旧位置，会把「已离开按钮」误判为「仍在按钮上」，导致收起后指针移开再回来无法重新展开。
  - **点击固定 / 收起**（`ep_toggle`）：点「选集」按钮（或键盘焦点在按钮上回车）——未固定 → `ep_pinned = true`、`ep_reveal = true`、`ep_cursor = ep_idx`（悬停展开中点击则转为固定）；已固定 → 收起（清 `ep_pinned / ep_hover_until`）并置 `ep_hover_off = true` 抑制「指针仍在按钮上被悬停立刻重开」，指针离开按钮即解除抑制。
  - **点空白关闭**：浮窗打开期间 `pointer.any_pressed()` 的按下点不在浮窗与「选集」按钮内 → `ep_close`。
  - **Esc**：浮窗打开时 `Esc` 只收起浮窗（`ep_close`），不退出播放；再按才按原优先级（全屏先退全屏 / 关闭播放器）。
- **浮窗几何**（纯函数 `ep_panel_geom(screen, bar_top, anchor, ep_total) -> EpPanelGeom`，单测覆盖）：宽 `min(560, 屏宽 - 32)`；水平中心对齐「选集」按钮并夹在 `[screen.left + 16, screen.right - 16 - 宽]`；底边在控制条上方 10px（`bar_top - 10`）；高 = 头部 62（`EP_HEAD_H`）+ 底部 48（`EP_FOOT_H`，v0.3.19：底部放「上一集」「下一集」按钮与提示）+ 网格高（可见行数 = `min(总行数, EP_MAX_ROWS=7, 可用高度能容纳的行数)`，每行 36 + 行间 8，可用高度 `bar_top - 10 - screen.top() - 16` 且至少 200——矮窗口自动减少可见行）；网格 6 列（`EP_COLS`），chip 宽 `(网格宽 - 8×5) / 6`；`max_scroll = max(0, 全部内容高 - 可见网格高)`；`chip_rect(idx, scroll)` 给出每集 chip 矩形；`scroll_to_row(row)` 把某行滚到视野中央（夹在合法滚动范围）。测试辅助函数 `ep_move_cursor(cur, n, dx, dy, 6)`：网格内方向键移动光标（上下整行 ±6、左右 ±1，贴边夹住、末行不满贴末格）。
- **浮窗绘制**（`draw_ep_panel`，egui `Area` id `rb_ep_panel`，`Order::Foreground`，`fixed_pos(g.panel.min)`，`movable(false)`，`set_clip_rect(screen)`，配色 `theme::PLAYER_PAL` 暗色）：
  - 卡片：`soft_shadow(panel, 16)` + 填充 `rgb(18,22,33)` 圆角 14 + 1px 描边 `rgb(54,64,86)`。
  - 头部（v0.3.19 精简）：只有左侧标题「选集」（16px）+ `第 X / N 集`（12.5px `dim`）+ 副标题「正在播放：集名」（无集名显示「共 N 集」，v0.3.19 起副标题可用宽为整行 `panel.width() - EP_PAD * 2`，不再给按钮让位）；头部下方 1px 分隔线 `rgb(36,43,60)`；原来放在头部右侧的「上一集」「下一集」按钮已挪到底部（见下）。
  - 剧集网格：每集 chip 高 36、圆角 8、13px 居中截断；空集名显示 `第N集`；普通 `rgb(24,29,44)` 填充 / `pal.btn_text` / `rgb(42,50,68)` 描边；悬停 `pal.card_hi` + `accent` 混合描边；**当前集** `accent_deep` 填充 / `accent_soft` 字（悬停混入 0.16 `accent`）；键盘光标环（`ep_kbd` 时）2px `pal.accent`（光标停当前集时描边为 `pal.accent`）；只绘制可见行内的 chip 并用网格裁剪。
  - 滚动条：仅 `max_scroll > 0` 时画在网格右侧（track `rgb(30,36,52)` 宽 4、thumb `rgb(86,100,136)`，高按 `grid_h² / content_h` 夹在 `[28, grid_h]`）。
  - 底部（v0.3.19）：左侧两个 80×30 快速按钮「上一集」「下一集」——`ep_quick_rects(panel) -> (prev, next)` 给出矩形（`prev.left = panel.left() + EP_PAD`，各 80×30、间隔 8、距底 9）；`ep_quick_btn` 样式：可用态 `rgb(28,34,50)` 填充 / `rgb(58,69,94)` 描边 / `pal.text`，悬停 `pal.card_hi` + `pal.accent` 描边，禁用态 `rgb(22,26,38)` / `rgb(38,45,62)` / `pal.faint`——第一集禁用「上一集」、最后一集禁用「下一集」；按钮右侧 `RIGHT_CENTER` 画小字提示（`滚轮滚动列表 · 点击剧集切换 · PgUp / PgDn 上一集 / 下一集`，不可滚动时省去「滚轮滚动列表 · 」，宽 `panel.right() - EP_PAD - 12 - next.right()` 截断）；按钮紧挨浮窗底部，从剧名旁「选集」入口展开浮窗后鼠标下移即可就近点到上下集。
- **交互**：
  - 悬停：指针在网格上时滚轮（`smooth_scroll_delta.y`）上下滚动列表；点某集 chip → `EpIntent::Pick(idx)` → `ep_pick`：更新 `ep_idx / ep_cursor`、`app.detail.ep_idx`，**收起浮窗**（`ep_pinned=false`、`ep_hover_until=None`、`ep_hover_off=true`、`ep_kbd=false`）；`idx != 原 ep_idx` 才 `start_current`（点当前集只收起不重播）。
  - 底部「上一集 / 下一集」→ `EpIntent::Prev / Next` → `ep_step(app, ±1)`（复用 `step_ep`，切集后 `ep_cursor = ep_idx`、`ep_reveal = true`；到头分别 toast「已经是第一集」「已经是最后一集」）；`ep_step` 不清固定态，切集后浮窗保持展开。
  - **键盘**：浮窗打开时（VOD 且 `ep_open`）`handle_keys` 优先处理——方向键在网格移动 `ep_cursor`（`ep_move_cursor`），置 `ep_kbd = true`（显示光标环）与 `ep_reveal = true`；`Enter` → `ep_pick(app, cur)`；`Esc` → `ep_close`；鼠标悬停到某个 chip 后 `ep_kbd` 复位（回鼠标模式）。
  - **全局快捷键**：点播下 `PgUp / PgDn` 任何模式（浮窗开或关、全屏与否）都是上一集 / 下一集（`ep_step(app, ∓1)`）；浮窗打开时按 `PgUp / PgDn` 仍走此路径并同步 `ep_cursor / ep_reveal`。
  - 键盘焦点移到「选集」按钮后 `Enter` 也走 `ep_toggle`（先固定展开，光标回到当前集并滚到可见）。
  - 自动连播切集（`auto_next`）与换线路（`switch_source`）同样同步 `ep_cursor / ep_reveal`，浮窗开着时当前集与滚动跟随。
- **与视频子窗口的关系**：浮窗展开期间视频子窗口临时隐藏（`want_visible` 加 `!ep_open`），因为 mpv 子 HWND 永远盖在 egui 之上；收起后下一帧恢复显示，播放与声音不中断。全屏时浮窗展开期间控制条不自动隐藏（`show_ctrl` 加 `ep_open`）。
- **实测**：见 §11 v0.3.10 / v0.3.19。

### 8.7 片头 / 片尾偏移标记与自动跳过（v0.3.13；投屏中自 v0.3.17 起同样生效）

> v0.3.11 曾把「片头 / 片尾秒数」作为**全局设置**放在设置页（`skip_intro / skip_outro: u32`、`views.rs::skip_row`、`Act::SetSkipIntro / SetSkipOutro`、`MAX_SKIP_SECS`）。用户指出「每部片的偏移量不同，放在设置里面不对，要放在播放界面」→ v0.3.12 把上述全局设置全部移除，改为**每部片单独记录的偏移** + 播放底栏「片头」「片尾」两个按钮：点击按钮即把当前播放进度记为偏移。v0.3.13 起：左键 = 记录、**右键 = 清除**（不再靠「在开头 / 结尾 1 秒内点一下」），已记录时按钮文字下方以小字显示偏移量（`mm:ss`）。

- **数据**（§9）：`NativeData.skip_marks: HashMap<String, SkipMark>`，`SkipMark { intro: Option<f64>, outro: Option<f64> }`（秒，四舍五入到 0.1 秒；`skip_serializing_if = "Option::is_none"`，两项皆无时整条移除）。键 `skip_mark_key(p)` = `format!("{}|{}", p.site_key, p.detail_id)`（与观看历史同键；`detail_id` 为空则无键、不能标记）。
- **按钮**（§8.1）：`PlayerBtn::MarkIntro`（文案「片头」）/ `PlayerBtn::MarkOutro`（文案「片尾」），`btn_list` 点播分支在「选集」之后插入（单集电影同样有）；直播没有；全屏控制条同样显示。已记录本片对应偏移时：按钮显示激活态（`Snap.intro_mark / outro_mark: Option<f64>`，与「选集」浮窗打开时同款激活色），并在主文字下方加一行小字显示偏移量——`btn_sub_label(btn, intro, outro)` → `fmt_mark_time`（`mm:ss`，≥1 小时 `h:mm:ss`；未记录不显示）；`theme::draw_button_with_sub` 负责两行绘制：窗口控制条（按钮高 42px）主文字 14.5px 上移 7px + 小字 10px 下移 10px，全屏（高 34px）主文字 13.5px 上移 5.5px + 小字 9px 下移 8.5px，小字用 `mix(tc, fill, 0.45)` 弱化；按钮宽度 `clamp(文字宽+30, 56, 132)` 不变（主文字 + 小字仍落在 56px 最小宽内），不额外占空间。
- **左键记录 / 右键清除**（左键：`on_btn` → `mark_intro(app, false)` / `mark_outro(app, false)`；右键：`draw_player` 返回 `(左键点击的按钮, 右键点击的按钮)` → `on_btn_right` → `mark_intro(app, true)` / `mark_outro(app, true)`，右键只响应「片头」「片尾」）：
  - 守卫：投屏中（`cast.active`）→ toast「投屏中无法记录或清除片头片尾偏移（断开投屏、在本机播放时再操作）」；左键非点播或非 `PlayStatus::Playing` → toast「开始播放后才能记录片头偏移 / 片尾偏移」；缺影片标识 → toast「无法记录片头偏移 / 无法清除片头偏移（缺少影片标识）」。
  - **左键 · 片头**：`intro_mark_at(pos) -> Option<f64>`：非法 / 负数 → `None`；四舍五入到 0.1 秒，`< 1.0` 秒 → `None`（太靠前、没有可跳的片头：toast「当前位置太靠前，无法记录片头偏移（先拖到片头结束后再点）」，不改动已记录的偏移）；否则 `Some(sec)` → 写 `skip_marks[key].intro` + `save_native()` + toast「片头偏移已记录：mm:ss（本片每集自动跳过片头）」+ 置 `skip_intro_done = true`（当前位置就是片头点，本集不再回跳；只记录、不回跳，下一集 / 下次播放起生效）。
  - **左键 · 片尾**：先判总时长（`!dur.is_finite() || dur <= 0` → toast「总时长未知，暂时无法记录片尾偏移」）；`outro_mark_at(pos, dur) -> Option<f64>`：`tail = round((dur - max(pos, 0)).max(0) × 10) / 10`，`tail < 1.0` → `None`（已在结尾 1 秒内：toast「当前位置在结尾 1 秒内，无法记录片尾偏移（先拖回一点再点）」，不改动已记录的偏移）；否则 `Some(tail)` → 写 `skip_marks[key].outro` + `save_native()` + toast「片尾偏移已记录：距结尾 mm:ss（本片每集自动跳过片尾）」+ 置 `skip_outro_done = false`（当前位置就是新的片尾点，下一次判定满足条件即自动切下一集）。记录的是**距结尾的秒数**（各集时长不同也能用）。
  - **右键清除**（`clear_skip_mark(app, key, intro)`；只要求点播 + 有影片标识，不要求正在播放）：清掉对应字段（另一项还在就保留，两项皆无则整条移除）+ `save_native()` + toast「已清除本片片头偏移 / 已清除本片片尾偏移」；本来就没有该项 → toast「本片尚未设置片头偏移 / 本片尚未设置片尾偏移」（不落盘）；清除片头后置 `skip_intro_done = true`、清除片尾后置 `skip_outro_done = true`。v0.3.12 的「在开头 / 结尾 1 秒内点一下 = 清除」取消。
  - `fmt_mark_time(sec)`：`mm:ss`（≥1 小时 `h:mm:ss`）；按钮内小字与 toast 都用它（记录值保留 0.1 秒精度，显示截断到秒）。
- **判定**（纯函数 `player.rs::skip_action(pos, dur, intro: f64, intro_done, outro: f64, outro_done, has_next) -> SkipAct`，单测覆盖；v0.3.12 参数由 u32 改为 f64）：
  - 非法输入（`dur <= 0` / `pos < 0` / NaN）→ `SkipAct::None`；
  - **片尾优先**：`outro > 0 && !outro_done && has_next && dur > outro + 5 && pos >= dur - outro` → `SkipAct::NextEp`（最后一集 / 单集电影 `has_next = false` 不跳片尾，让其自然播完；总时长比片尾长不到 5 秒的短片也不跳）；
  - **片头**：`intro > 0 && !intro_done && dur > intro + 5 && pos < intro` → `SkipAct::SeekTo(intro)`（跳过片头后至少还剩 5 秒正片，避免短片段被整段跳掉）。
- **执行**（`apply_auto_skip(app)` 在 `poll_player` 每帧轮询 `time-pos / duration` 之后调用；点播 + `PlayStatus::Playing`；本机播放与**老设备兼容投屏**（`cast.compat && cast.relay.is_some() && cast.pos_t0.is_some()`，即中继在跑且电视已连上）生效，普通投屏不参与；按当前影片 `skip_mark_key` 取 `native.skip_marks` 中的 `intro / outro`（缺省 0；两项皆无则直接返回））：
  - 位置：本机播放用 `p.time`；投屏中用 `app.cast_watch_pos()`（电视播放位置估算 = 中继起点 + 电视连上后经过的时间，夹在已转出媒体时长与片源总时长内）——兼容投屏时 `p.time` 是中继已转出的媒体时间、比电视超前，不能拿来判片尾；
  - `SeekTo(sec)` → 置 `skip_intro_done = true` → 本机 `seek_abs(app, sec)`（复用进度条跳转路径：本机 mpv `seek absolute`）；投屏中 `cast_seek_to(app, sec)`（置 `p.time` 后调 `app.cast_seek(sec)` 让中继以片头之后为起点后台重建，电视重新 `Stop / SetAVTransportURI / Play` 从该处接着播）→ toast「已自动跳过片头 mm:ss」；
  - `NextEp` → 置 `skip_outro_done = true` → `advance_next_episode(app)`（`ep_idx + 1`、同步 `detail.ep_idx` / `ep_cursor` / `ep_reveal` 后 `start_current`；与 `EndFile` 自然播完自动连播共用同一函数，历史随之更新）：本机播放 → toast「已自动跳过片尾 mm:ss，播放下一集」；投屏中 `start_current` → `on_resolved` → `cast_play_remote` → 兼容投屏下一集中继直接以片头之后为起点起转（`cast_start_plan`，并 toast「已自动跳过片头 mm:ss」）。
- **投屏中的片头起点（v0.3.17）**：见 §8.5「投屏起点的片头跳过」——`cast_connect` / `cast_play_remote` 经 `cast_start_plan` → `cast_intro_start(pos, dur, intro, intro_done)`；因此投屏中切到下一集时电视直接从片头之后开始播，不会先放片头再被重建一次。
- **每集一次**：`PlayerState` 的 `skip_intro_done / skip_outro_done` 在 `start_current`（新一集 / 换线路 / 重新解析加载）复位。因此用户手动把进度条拖回片头区间不会再次被跳走（只有切集 / 重新加载才复位）；刚跳过片头时 mpv 的 `time-pos` 可能短暂仍回报旧值，`skip_intro_done` 保证不会重复 seek。
- **实测**：见 §11 v0.3.13 / v0.3.17。

### 8.8 播放进度记忆（v0.3.14）

- **数据**（§9）：`NativeData.resume: HashMap<String, ResumePos>`，`ResumePos { pos: f64, dur: f64, ts: u64 }`（秒 / 秒 / 时间戳，均 `#[serde(default)]`，旧 `native.json` 可直接读）。键 `resume_key_for(site_key, detail_id, ep_idx) -> Option<String>` = `"{site}|{detail}|{ep}"`（`detail_id` 为空 → `None`；**不含线路 / 解析序号**：换线路或换解析后仍续播当前集）。上限 `RESUME_CAP = 300` 条，超出按 `ts` 淘汰最旧。
- **写入 / 清除**（`player::save_progress(app, completed, notify) -> Option<f64>`）：
  - 守卫：仅点播（`PlayerKind::Vod`）且有 `resume_key`；`allowed = status == Playing || (cast.active.is_some() && cast.compat)`（投屏中不把中继进度写成本机进度，改用 `cast_watch_pos()` 估算；非兼容投屏时 `p.time = 0` 不会写入）。
  - `completed = true`（这一集已播完）：直接删掉该集记录（`clear_resume_entry`，`notify` 不弹）。
  - 否则交给纯函数 `pos_action(pos, dur) -> PosAct`：非法 / 负数 → `Skip`；`pos < 3.0` → `Skip`（开头 3 秒还没看，不覆盖旧记录）；`dur > 0 && dur - pos <= 3.0` → `Clear`（已看到结尾 3 秒内，视为看完：删记录，下次从头播）；其余 → `Save(round(pos × 10) / 10)`（0.1 秒精度）→ 写 `resume[key]`、超上限淘汰、`save_native()`；`notify` 时 toast「已记住播放进度 mm:ss」。
  - 调用点：`close_player` 开头 `save_progress(app, false, true)`（退出播放，弹 toast）；`start_current` 开头 `save_progress(app, false, false)`（换集 / 换线路 / 换解析 / 断开投屏重新起播前，先记下上一段）；`poll_player` 点播播放中每 5 秒（`progress_saved_at.elapsed() >= 5s`）静默保存；`on_mpv_event` 的 `EndFile`（`REASON_EOF` 点播）→ `save_progress(app, true, false)` + `p.resume_key = None` 后再 `advance_next_episode`；`advance_next_episode`（含自动跳过片尾）先 `save_progress(app, true, false)` 再切下一集；`cast_connect` / `cast_stop` 开头 `player::save_progress_quiet(app)`（即 `save_progress(app, false, false)`）。
  - 删除历史 / 清空历史（`drop_history` / `Act::ClearHistory`）同时清掉该片全部集的 `resume`（`purge_resume_for`，前缀 `site|id|`）。
- **续播**（`start_current` → `on_mpv_event(FileLoaded)`）：`start_current` 先 `save_progress(app, false, false)` 记旧段，再按 `resume_key_for` 取 `resume_to = resume[key].pos`（要求 ≥ 1.0 秒），重置 `info / info_probed / info_at / info_hover_until`、`skip_intro_done / skip_outro_done`；mpv 报告 `FileLoaded` 时 `resume_to.take()` → `p.time = sec` + `m.command(&["seek", "sec", "absolute"])` + toast「已回到上次播放位置 mm:ss」；若本片有片头偏移且 `sec >= intro`，置 `skip_intro_done = true`（已越过片头，不再回跳）；置 `info_probed = false` 重新探测信息。
- **首页「继续观看」**（`views.rs`）：卡片副标题在原先「第 N 集 · 站点」基础上，若该片当前集有 `resume` 记录则显示「看到第 N 集 mm:ss · 点击继续」（`fmt_time` 改为 `pub(crate)` 复用）。
- **实测**：见 §11 v0.3.14。

### 8.9 控制条自动隐藏（v0.3.14）

- **规则**：`CTRL_IDLE_MS = 5000`；`base_bar_h = if fullscreen { 70 } else { 92 }`、`base_bar_top = screen.bottom() - base_bar_h`；`show_ctrl = !playing || cast.open || ep_was_open || info_open || toast_visible || btn_focus || pointer_down || near_bottom || fs_last_activity.elapsed() < CTRL_IDLE_MS`；`bar_h = if show_ctrl { base_bar_h } else { 0.0 }`，窗口与全屏共用（窗口模式此前常驻，v0.3.14 起同样自动隐藏；全屏此前 2.8 秒，统一改为 5 秒）。
  - `playing` = `Playing && !paused && !casting`；`near_bottom` = 指针在屏幕底部 120px 内；`btn_focus` = 键盘焦点在控制条按钮上；`pointer_down` = 鼠标按下；`toast_visible` = 有提示正在显示；`ep_was_open` = 选集浮窗本帧仍展开或刚收起（避免收起瞬间闪一下）；`info_open` = 信息卡片显示中。
  - `fs_last_activity` 由 `draw_player` 每帧轮询 `win::client_cursor_pos(main_hwnd)`（光标位置变化即刷新）与任意按键 / 鼠标按下刷新（键盘输入在 `handle_keys` / egui 输入事件读取时刷新）。
- **效果**：`bar_h = 0` 时控制条整条不画、视频子窗口高度扩到整窗（隐藏时不占位）；鼠标一旦移动 / 按键，`fs_last_activity` 刷新 → 下一帧控制条重新出现。
- **交互细节**：控制条隐藏时第一下点击只唤出控制条（视频子窗口原地点到的是 mpv 子窗口 / 或面板尚未画出按钮），要再点一次才触发按钮。
- **实测**：见 §11 v0.3.14。

### 8.10 视频信息「i」卡片（v0.3.14）

- **按钮**：`INFO_BTN_R = 14.0`；`info_btn_center(screen, fullscreen, bar_top)`：窗口 `(screen.right() - 16 - 14, bar_top + 44)`，全屏 `(screen.right() - 22 - 140 - 14, bar_top + 46)`（让开右侧 `mm:ss / mm:ss` 时间标签 140）。`layout_player_buttons` 的按钮区右边界减 `INFO_RESERVE = 36.0`（`gap` 随 `scale` 缩放），按钮才不会盖到圆圈。`draw_info_icon(p, center, r, pal, hot)`：圆填充 `accent_deep`（未悬停 `(24,29,44)`）、描边 `accent`，内部小写 i = 上方圆点 + 圆角竖条。
- **悬停**：`ui.interact(info_rect, ui.id().with("pinfo"), Sense::hover())`（手型光标）；指针在圆圈（`expand(2.0)`）或卡片内时把 `info_hover_until = Some(now + 260ms)` 续期；`info_open = info_hover_until 未过期`。`info_open` 时 `want_visible = false`（隐藏 mpv 子窗口，卡片才可见），其余时间照常显示视频。
- **卡片几何**：`info_card_rect(screen, anchor, bar_top, h)`：宽 `min(480, 屏宽 - 32).max(240)`，右边对齐 `anchor.x + 8`、左边夹在 `[12, right - 12 - w]`，底边在 `bar_top - 12`、顶边夹到 `screen.top() + 12`。`info_card_height(tech_rows, url_line_counts) = 62 + rows × 20 + (有地址 ? 6 + 行数 × 16.5 : 0) + 12`（`INFO_HEAD_H = 62`、`INFO_ROW_H = 20`、`INFO_LABEL_W = 62`、`INFO_URL_LINE_H = 16.5`、`INFO_PAD = 16`）。`wrap_chars(s, max_chars, max_lines)` 按字符折行、超出 `max_lines` 末行以 `…` 收尾；`url_chars = floor((card_w - 32) / 6.9).max(16)`；播放地址最多 3 行，转码地址 / 原始地址最多 2 行。
- **地址行（v0.3.16）**：纯函数 `info_url_rows(resolved, raw_url, cast_url: Option<&str>) -> Vec<(&'static str, String, usize)>`（标签 / 地址 / 最多折行数）：
  - `播放地址`（最多 3 行）：解析后的片源地址；为空时用原始地址；都为空给占位「（尚未解析出播放地址）」；首尾空白会去掉；
  - `转码地址`（最多 2 行）：仅当 `cast_relay`（`castrelay::Status`）存在且 `url` 非空时——老设备兼容投屏中本机中继的地址 `http://<本机 IP>:<端口>/cast/<token>.ts`，就是 `SetAVTransportURI` 下发给电视的地址；普通投屏（无中继、电视直接拉片源地址）不显示该行，中继还没起来 / 已断开时也不显示；
  - `原始地址`（最多 2 行）：只在解析出最终地址、且与原始地址不同时另列（没有最终地址时「播放地址」本身就是原始地址，不再重复）。
  调用处：`let cast_url = snap.cast_relay.as_ref().map(|r| r.url.clone()).filter(|u| !u.trim().is_empty()); let info_url_src = info_url_rows(&snap.resolved, &snap.raw_url, cast_url.as_deref());`；地址行数照旧计入 `info_card_height`（每多一行地址 +16.5px，卡片自动长高）。
- **内容**（`read_media_info(m)` → `MediaInfo { video_codec, video_format, audio_codec, width, height, fps, hwdec, video_bitrate, audio_bitrate, sample_rate, channels }`）：读 mpv 属性 `video-codec` / `video-format` / `audio-codec` / `width|height|dwidth|dheight` / `container-fps|estimated-vf-fps` / `hwdec-current` / `video-bitrate` / `audio-bitrate` / `audio-params/samplerate` / `audio-params/channel-count`（新增 `mpv.get_prop_i64`）。`poll_player` 在点播 `Playing` 且未投屏时 `!info_probed || 距上次 ≥ 1500ms` 重新读取。
- **技术行**（`info_tech_rows(&MediaInfo, casting) -> Vec<(&'static str, String)>`）：投屏中只返回 `("状态", "投屏中：由电视播放，本机不解码")`；否则依次为：
  - 「视频编码」：`video_codec`；`video_codec` 为空用 `video_format`；`video_format` 不包含 `video_codec`（忽略大小写）时写成 `codec（format）`；
  - 「画面」：`W × H · fps`（`fmt_fps`：整数帧率 `15 fps`，否则 `{:.2} fps`；缺项省略）；
  - 「音频编码」：`audio_codec · kHz · N 声道`（`fmt_hz`：`hz % 1000 == 0` → `44 kHz` 风格整数 kHz，否则 `44100 Hz`；声道 `N 声道`；缺项省略）；
  - 「解码方式」：`hwdec` 为空或 `"no"` → `软件解码`，否则 `硬件解码（hwdec）`（如 `硬件解码（d3d11va）`）；`hwdec` 为空但当有视频编码 / 宽高时也显示 `软件解码`；
  - 「码率」：`视频 x Mbps · 音频 y kbps`（`fmt_bitrate`：≥ 1e6 → `{:.2} Mbps`，否则 `kbps` 四舍五入且最少 1；缺项省略）；空项整行不出现。
- **来源行（v0.3.18：原剧名底下的信息行并入卡片）**：纯函数 `info_source_rows(kind, &SourceCtx) -> Vec<(&'static str, String)>`（`SourceCtx { ep_idx, ep_total, ep_name, site_name, via, parse_no, cast_name, live_ch, live_total }`）：
  - 点播：`剧集` → `第 k / N 集`；`集名` → 当前集名（空则省略）；`站点` → 站点名；`线路` → `via`（直链 / 线路名）；`解析` → `解析#n`（仅手动指定解析器且存在解析器时）；
  - 直播：`频道` → `第 k / N 台`；`来源` → `频道列表来自当前直播源`；
  - 投屏中：末尾追加 `投屏` → `投屏中：设备名`；
  - 这些行排在技术行之前，与 `info_tech_rows` 合并后一起计入 `info_card_height`（每行 20px，卡片自动长高）；卡片副标题改为只留剧名（`info_sub = snap.title`，集数已在「剧集」行，不再重复）。
- **绘制**（`draw_info_card`）：`soft_shadow` + 底 `(18,22,33)` + 描边 `(54,64,86)`；标题「视频信息」15.5px；副标题 = 剧名（截断）；分隔线；`标签`（`dim`，宽 62）+ `值`（`text`）；地址块用 `FontId::monospace(11.5)` 分色显示（「播放地址」/「转码地址」/「原始地址」标签 + 折行后的 URL 行）。
- **实测**：见 §11 v0.3.14 / v0.3.16 / v0.3.18。

## 9. 数据模型与持久化

`data/native.json`（`NativeData`，全部字段带默认值，旧文件可直接读）：

```jsonc
{
  "last_site": "cms_demo",
  "favs": [ /* {site, id, name, pic, ...} */ ],
  "history": [ /* {site, id, name, pic, ep_idx, src_idx, ts}，≤30，按最近观看排序 */ ],
  "volume": 100.0,
  "theme": "system",          // "system" | "light" | "dark"
  "sort_latency": true,       // 是否按响应时间排序
  "search_hist": ["长夜"],    // 最近搜索，≤8
  "cast_compat": false,       // v0.3.4：老设备兼容（投屏时本机转码）开关，默认不勾选；每次切换立即写回，记住上一次勾选状态
  "cast_recent": [            // v0.3.8：最近投屏过的设备键（最新在前，≤8）；投屏面板按它把最近投屏的设备排在最前
    "udn:uuid:mock-tv-0001"
  ],
  "skip_marks": {             // v0.3.12：每部片单独的片头 / 片尾偏移（键 "站点键|影片 id"，与观看历史同键；没记录过的片无条目）
    "cms_demo|12345": { "intro": 92.5, "outro": 65.0 }
  },
  "resume": {                 // v0.3.14：每集播放进度（键 "站点键|影片 id|集序号"，≤300 条按 ts 淘汰最旧）
    "cms_demo|12345|0": { "pos": 754.2, "dur": 2712.0, "ts": 1798264360 }
  },
  "window": {                 // v0.3.15：窗口大小与位置（egui 逻辑点；w/h = 客户区，x/y = 外层窗口左上角，max = 最大化关闭）；没记录过时整个字段省略
    "w": 1000.0, "h": 650.0, "x": 20.0, "y": 15.0, "max": false
  }
}
```

- 内存态（不落盘）：`site_probe`、`probe_home`、`probe_epoch`、`site_filter`、`site_tag`、`site_sort`、`site_labels`、`last_open`、`hover_hist`、`cast: CastState`（含 `relay` 中继句柄）、`fullscreen / fs_cursor / fs_last_activity`。
- 历史维护：播放起播与换集时更新（同一 `(site, id)` 去重并置顶）；删除 / 清空经 `drop_history` / `Drop` 后立即 `save_native()`。
- 最近投屏维护（v0.3.8）：`cast_connect` 记录 `cast_recent`（见 §8.4「最近投屏优先与设备键」）；`cast_compat` 由 `cast_toggle_compat` 每次勾选 / 取消立即写回。两者缺省均为空 / `false`，旧 `native.json` 可直接读。
- 片头 / 片尾偏移（v0.3.12）：`skip_marks` 缺省为空 map（旧 `native.json` 可直接读；v0.3.11 写入的 `skip_intro / skip_outro` 字段不再识别，读取时被忽略、下次保存即丢弃）。由播放底栏「片头」「片尾」按钮经 `mark_intro / mark_outro` 写入并立即 `save_native()`：`intro` = 从片头起跳到该秒数（开播跳到此处），`outro` = 距结尾多少秒（播到「总时长 - outro」自动切下一集）；两项均为 `Option<f64>`（0.1 秒精度），为 `None` 时序列化省略，两项皆无则整条移除。v0.3.13 起字段含义不变，只是写入靠左键点「片头」「片尾」、清除靠右键。
- 播放进度（v0.3.14）：`resume` 缺省为空 map（旧 `native.json` 可直接读），`ResumePos { pos, dur, ts }` 均为 `#[serde(default)]`；写入 / 清除规则见 §8.8（开头 3 秒不覆盖、结尾 3 秒内 / 自然播完 / 自动跳片尾 / 手动切下一集都清该集记录；删除 / 清空历史连带清掉该片全部集）；最多 300 条，超出按 `ts` 淘汰最旧；每次写入立即 `save_native()`。
- 窗口几何（v0.3.15）：`window` 缺省 `None`（序列化时省略该字段，旧 `native.json` 可直接读）；`WindowGeom { w, h, x, y, max }` 各字段 `#[serde(default)]`；写入 / 清洗 / 还原规则见 §7.6（运行中每帧跟踪 + 350ms 节流、退出时 `on_exit` 再写最终快照；读到非法值一律按「没记录」处理）。

## 10. 关键决策记录（ADR #19 – #77，续 v2 的 #11 – #18）

- **#71 投屏从当前进度起转 / 播放进度记忆 / 控制条 5 秒自动隐藏 / 视频信息「i」（v0.3.14）**：用户四点要求（兼容投屏从当前进度、「退出当前播放时，需要记住播放的进度，下次播放能回到上一次的进度」、鼠标静止 5 秒自动隐藏底部控制信息、控制条放一个圆圈 i 悬停显示播放地址与编码等）。① 兼容投屏起点：`cast_connect` 用 `App::cast_start_ms(p.time, p.dur)`（<2 秒 → 0；否则毫秒取整、`dur>0` 时夹到 `(dur-1s)`）传给 `spawn_cast_relay(..., start_ms)` → 中继 `-ss` 从该位置起转；普通投屏不变（电视从片源开头拉流）。② 进度记忆：`NativeData.resume` + `ResumePos`，键 `site|id|ep_idx`（不含 src_idx，换线路仍续播当前集），`RESUME_CAP = 300`、`purge_resume_for` 随历史删除；`pos_action(pos, dur)`：<3s → Skip、`dur-pos<=3s` → Clear（看完）、否则 Save(0.1s)；`save_progress(app, completed, notify)` 在 `close_player`（toast「已记住播放进度 mm:ss」）、`start_current`（先记旧段）、每 5 秒轮询、`EndFile` EOF / `advance_next_episode`（completed = 清记录）、`cast_connect` / `cast_stop` 调用；`FileLoaded` 按 `resume_to` seek + toast「已回到上次播放位置 mm:ss」；首页「继续观看」副标题「看到第 N 集 mm:ss · 点击继续」。③ 控制条自动隐藏：`CTRL_IDLE_MS = 5000` 统一窗口 / 全屏（原仅全屏 2.8s），`show_ctrl` 汇总 `!playing || cast.open || ep_open || info_open || toast_visible || btn_focus || pointer_down || near_bottom || fs_last_activity < 5s`，`bar_h = show_ctrl ? base_bar_h : 0` 视频子窗口随之占满；隐藏时第一下点击只唤出控制条。④ 信息圆：`INFO_BTN_R = 14`、`INFO_RESERVE = 36`（`layout_player_buttons` 右侧预留，`gap` 随 `scale` 缩放修正了窗口模式缩放时按钮溢出预留区的问题）、`info_btn_center` / `info_card_rect` / `info_card_height` / `wrap_chars` / `info_tech_rows` / `read_media_info` / `draw_info_icon` / `draw_info_card`；`info_open` 时隐藏 mpv 子窗口（否则卡片被视频盖住）、`info_hover_until` 续期 260ms；`mpv.get_prop_i64` 读声道数。**投屏中位置估算的坑**：兼容投屏时 `poll_cast_relay` 把 `p.time` 设为 `start_ms + out_ms`（中继已转出的媒体时间），本地片源 / 快网络下 ffmpeg 瞬间转完 → `p.time` 直接到 `dur`；若拿它存进度会被 `pos_action` 判成「看完」而 `Clear` 掉刚记的进度（实测第一次断开投屏后 `resume` 变 `{}`）。改为 `App::cast_watch_pos()` = `pos_base_ms` + 电视连上后经过时间（夹在已转出与总时长内）作为电视播放位置估算，`save_progress` 在兼容投屏中用估算值；`cast_stop` 必须**先** `save_progress_quiet` 再 take `cast.active`（否则 `allowed` / 估算都失效），并在保存后把 `p.time` 清零（否则随后 `start_current` 开头的保存又把中继时间当成播完而清掉记录）。实测：20 秒测试片播到 7.7s 点投屏 → 中继 `start_ms=7667`；投屏中信息卡片显示「状态 投屏中：由电视播放，本机不解码」+ 播放地址；断开投屏 → `resume` 记 `7.1`、本机 toast「已回到上次播放位置 00:07」、时间 00:08/00:20。`cargo test --release` 75 passed。
- **#72 窗口大小与位置记忆：native.json 的 `window` + 启动还原 + 每帧跟踪 + on_exit 落盘 + 离屏兜底（v0.3.15）**：用户要求「关闭窗口后，要记住上次的大小和位置，以便重新打开时还原」。① 数据：`WindowGeom { w, h, x, y, max }`（egui 逻辑点：`w/h` 客户区、`x/y` 外层窗口左上角、`max` 最大化关闭）存入 `native.json` 的 `window: Option<WindowGeom>`（缺省省略字段），`sanitized()` 丢弃非有限 / `<1` 尺寸 / `-32000` 之类坐标并夹到 `[960×600, 8000×6000]`。② 启动：`ViewportBuilder::with_inner_size([w,h]).with_position([x,y])`，`min_inner_size = [960,600]`，默认 `1280×720`。**踩坑**：一开始用 `with_maximized(true)` 建窗，实测 Windows 上同时给位置 / 尺寸会把最大化冲掉——重开后窗口是默认摆放的 `1946×1271`，点还原也回不到上次正常几何、`native.json` 里 `max` 写回 false；且 `SetWindowPos` 缩小窗口后 egui 的 `viewport.inner_rect / outer_rect` 数帧内仍是旧值（读到的还是 `(60,40) 537×314.5`），拿它落盘会把上次几何写坏。改为**启动永远按正常几何建窗** + `pending_maximize`（初始 = 保存的 `max`）在拿到 `main_hwnd` 的第一次 `track_window_geom` 里 `send_viewport_cmd(Maximized(true))` 并 `return`（此时不拿未生效的 viewport 状态覆盖保存值），还原后窗口自然回到上次正常几何。③ 跟踪：`track_window_geom` 每帧（`ensure_titlebar` 之后）读 `i.viewport()` 的 `maximized / minimized / fullscreen / inner_rect / outer_rect`；仅 `!fullscreen && !minimized` 时更新 `win_max = maximized`，`!maximized` 时更新 `win_geom`（全屏 / 最小化不覆盖正常几何）；`want = WindowGeom { max: win_max, ..base }` 与 `native.window` 不同则 350ms 节流 `save_native()`（未到点 `request_repaint_after(360ms)` 补写）。④ 退出：`persist_window_geom` 由 `eframe::App::on_exit`（eframe 0.29 glow 特性下无 `save`，只有 `on_exit`）调用写最终快照，并顺手 `player::save_progress_quiet(self)` —— 点 × / Alt+F4 关窗也记当前集进度（此前只在「退出」按钮里记）。⑤ 离屏兜底：`win::ensure_on_screen(hwnd)`（`MonitorFromRect(MONITOR_DEFAULTTONULL)` 为空 → `MonitorFromPoint((0,0), MONITOR_DEFAULTTOPRIMARY)` 的 `rcWork` 居中 + `SetWindowPos(SWP_NOSIZE|SWP_NOZORDER|SWP_NOACTIVATE|SWP_NOOWNERZORDER)`），首次拿到 `main_hwnd` 调一次。实测：默认 1280×720 居中 → 挪到 `(160,120) 2300×1400` 物理关窗 → 重开外框 `(160,120,2300,1400)` 完全还原；最大化关窗 → `native.window = {1137,664.5,80,60,max:true}`（保留上次正常几何）→ 重开即最大化、取消最大化回到 `(160,120) 2300×1400`、关闭后 `max:false`；改成离屏 `(5000,3000)` 启动 → 自动落到 `(427,226) 2026×1371` 且落盘 `x:213.5,y:113.0`；播放 4.5 秒后 `WM_CLOSE` 关窗 → `history` 记 `mockep/1`、`resume` 记 `"mockep|1|42": {"pos": 4.3, "dur": 20.0}` 且 `window` 仍为 `{1000,650,20,15,max:false}`；`cargo test --release` 76 passed（新增 `window_geom_sanitizes_and_round_trips`）。
- **#73 投屏中信息卡片加显「转码地址」（v0.3.16）**：用户问「那个I的小图标在投屏状态时显示的播放地址是原始的地址吧？是否可以把转码后的地址也加上？」——投屏时卡片里的「播放地址」确实是片源地址（解析后的最终地址）；老设备兼容投屏时电视实际拉的是本机中继的 MPEG-TS 地址（`castrelay::Status.url` = `http://<本机 IP>:<端口>/cast/<token>.ts`），原来卡片里看不到。改动：把地址行拼装从 `draw_player` 抽成纯函数 `info_url_rows(resolved, raw_url, cast_url)`，顺序为 `播放地址` → `转码地址`（仅 `cast_relay` 存在且 `url` trim 后非空）→ `原始地址`（仅解析出最终地址且与原始不同；顺手修了原先 `resolved` 为空时会与「播放地址」重复列原始地址的问题）；`draw_player` 从 `snap.cast_relay` 取 `url` 传入；行数照旧计入 `info_card_height`（每行 16.5px，卡片自动长高）；普通投屏（未勾选老设备兼容）电视直接拉片源地址、没有转码地址，不显示该行。实测（`.tools/v316data` + `.tools/ep_mock.py 18641` + `.tools/cast_mock.py 18611`，`.tools/drive_v316_cast.py`）：兼容投屏到 mock「客厅电视」后悬停信息圆 → 卡片「状态 投屏中：由电视播放，本机不解码 / 播放地址 `http://127.0.0.1:18641/ep/1.mp4` / 转码地址 `http://172.16.234.21:53524/cast/91f38f07dab36a85.ts`」（`.tools/v316_compat_cast_info.png`），与 mock 日志 `SetAVTransportURI` 的 `<CurrentURI>http://172.16.234.21:53524/cast/91f38f07dab36a85.ts</CurrentURI>` 完全一致；普通投屏（`cast_compat: false`）卡片只有「状态 + 播放地址」（`.tools/v316_normal_cast_info.png`）；新增单测 `info_url_rows_lists_source_and_cast_relay_addresses`，`cargo test --release` 77 passed。
- **#74 投屏中也自动跳片头片尾（v0.3.17）**：用户反馈「投屏时没有按照设定的，自动跳片头片尾」——根因两条：① `apply_auto_skip` 开头 `if app.cast.active.is_some() { return; }`，投屏中完全不判定；② 投屏中换集 / 换线 / 换台的 `cast_play_remote` 总是 `cast_play_at(url, title, 0)`，新一集不是从片头偏移之后起转。改动：`player.rs` 新增纯函数 `cast_intro_start(pos, dur, intro, intro_done) -> Option<f64>`（`intro > 0`、`pos < intro`、`!intro_done`、`pos` 非负有限；`dur > 0` 时须 `dur > intro + 5`，`dur` 未知视为可跳）与 `cast_start_plan(app) -> (i64, Option<f64>)`（命中 → `(round(intro × 1000), Some(intro))`，否则 `(App::cast_start_ms(p.time, p.dur), None)`；仅 `PlayerKind::Vod`）；`cast_connect` 的兼容投屏起点与 `cast_play_remote` 改用 `cast_start_plan`，命中后置 `p.skip_intro_done = true` + toast「已自动跳过片头 mm:ss」；`apply_auto_skip` 改为：本机播放照旧，老设备兼容投屏且中继在跑、电视已连上（`cast.compat && cast.relay.is_some() && cast.pos_t0.is_some()`）时用 `app.cast_watch_pos()`（电视播放位置估算）判定（**不能用 `p.time`**：兼容投屏时它是中继已转出的媒体时间，超前电视，会提前触发片尾），片头 `SeekTo` → `cast_seek_to(app, sec)`（置 `p.time` 后 `cast_seek` 让中继从片头之后重建、电视重新加载），片尾 `NextEp` → `advance_next_episode` → `cast_play_remote` → 新一集中继直接从片头之后起转；普通投屏不参与；`fmt_mark_time` 改 `pub(crate)`。新增单测 `cast_intro_start_only_skips_when_inside_intro_and_not_done`，`cargo test --release` 78 passed；原生 GUI 实测（`.tools/drive_v317_cast.py` + `.tools/v317data`（`cast_compat: true`、`skip_marks {"mockep|1": {"intro": 3.0, "outro": 5.0}}`）+ `.tools/ep_mock.py 18641` + `.tools/cast_mock.py 18611` 假 DLNA + 新写的 `.tools/tv_pull.py` 假电视慢速长连接拉流）：第 1 集播到约 9.4 秒点投屏 → 中继 `relay_start ... start_ms=9400`；电视连上后播到约 15.6 秒（9.4 + 6.2）自动跳片尾切第 2 集，中继 `relay_start ... start_ms=3000`、界面「3 / 60 集 · 第03集」+ toast「已自动跳过片头 00:03」（`v317_cast_ep2.png`）；之后每集约 12 秒（3.0 → 15.0 片尾点）自动切下一集，中继 `start_ms=3000` 又两次、截图「第04集」（`v317_cast_ep3.png`）；mock 日志 SOAP 时间 15:02:17（首次投屏）/ 15:02:24 / 15:02:37 / 15:02:49 四组 `Stop / SetAVTransportURI / Play`。
- **#77 标题栏投屏 / 全屏图标放大 + 播放界面关闭窗口回到播放前的页面（v0.3.20）**：用户两点要求「1、播放界面的投屏按钮和全屏按钮再放大一些，现在看起来不是很明显 2、播放界面，点击右上角的关闭按钮，改为不是退出整个应用程序，而是回到播放前的页面」。① **图标放大**：原字形只占条高 46%（200% 缩放的 58px 标题栏里约 27px，看着很小）→ 抽出 `TITLE_ICON_SCALE = 0.68` 与纯函数 `title_icon_px(bar_h)`（窗口标题栏与全屏顶栏共用），`draw_title_icon` 改用它（约 39px / 33px）；窗口模式图标格宽 `cap_h × 1.25 → 1.5`（悬停高亮格跟着变大、图标间距更舒展），全屏 `FS_ICON_BTN = 48 → 56`；颜色把普通态从 `(204,211,224)` 提亮到 `(228,233,242)`、悬停纯白 + 格底 `(40,46,62)`、投屏中悬停 `(255,226,148)`，黑底标题栏上更显眼。另一个考虑是图标本来就由矢量覆盖率函数绘制（`cast_cov / fullscreen_cov / exit_fullscreen_cov` 24×24 网格），放大只需改比例，不会糊；悬停提示窗按覆盖窗宽度（`TITLE_BTN_W`）居中，放大后自动跟随。单测更新 `fs_icon_rect_sits_at_top_right_and_hides_when_too_narrow`（每格 56）并新增 `title_icon_glyph_is_large_enough_in_title_bar`。② **关闭按钮回上一页**：eframe 0.29 提供 `ViewportCommand::CancelClose` 与 `ViewportInfo::close_requested()`——在 `App::update` 开头检测关闭请求，若 `self.player.is_some()`（纯函数 `close_request_returns_to_previous`）就发 `CancelClose` 并调既有的 `player::close_player(self, ctx)`：它会保存当前集进度（toast「已记住播放进度 mm:ss」）、停 mpv、隐藏视频子窗口、结束投屏、退出全屏，而 `self.route` 没变，自然回到进入播放器前的那一页（详情 / 首页 / 直播 / 搜索）；不在播放器里（`player.is_none()`）不取消，窗口正常关闭、`on_exit` 照常落盘窗口几何与进度。相比在主窗口子类化里拦截 `WM_CLOSE`，用 eframe 的 `CancelClose` 不碰 Win32 消息循环、跨平台一致，也自动覆盖点 × / Alt+F4 / 任务栏关闭所有入口。实测：播放约 6.7 秒时 `WM_CLOSE` → 应用存活、覆盖窗隐藏、详情页出现 toast「已记住播放进度 00:06」、`native.json` 写入 `resume["mockep|1|0"].pos = 6.7`；全屏中 `WM_CLOSE` → 回到详情页且窗口从 2880×1920 恢复为 1280×720；在详情页再 `WM_CLOSE` → 进程正常退出（exit 0）。单测新增 `close_request_returns_to_previous_page_only_in_player`，`cargo test --release` 89 passed。
- **#76 标题栏图标悬停提示 + 全屏顶部标题栏与退出全屏图标 + 暂停大浮标 + 选集浮窗上下集挪到底部（v0.3.19）**：用户三点要求。① **图标悬停提示**：标题栏图标是独立覆盖窗（#75），在它自己的 `title_icons_proc` 里已有 `WM_MOUSEMOVE / WM_MOUSELEAVE`（`TrackMouseEvent(TME_LEAVE)`），直接加 owner 弹窗 `RustBoxTitleTip`（`WS_POPUP`、`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT`，`WM_NCHITTEST → HTTRANSPARENT` 鼠标穿透，不抢焦点、不拦点击）；文案收在纯函数 `title_tip_text(idx, cast_on, fullscreen)` 里（投屏 / 投屏中 / 全屏 / 退出全屏四种状态，单测覆盖）；`title_tooltip_show` 用 `GetTextExtentPoint32W` 量字宽（Microsoft YaHei UI 13 × ppp）算自适应宽高、`CreateRoundRectRgn` 圆角 7px、`SetWindowPos(SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW)`；`paint_title_tip` 用 `FillRect` + `FrameRgn` + `DrawTextW(DT_CENTER | DT_VCENTER | DT_SINGLELINE)` 画深色圆角提示（底 `(34,39,52)` / 描边 `(74,86,116)` / 字 `(240,244,252)`）；悬停格变化才 show / hide，`reposition_title_icons` 在位置变化且仍悬停时重 show 让提示跟随拖动，状态切换与图标隐藏时收起。② **全屏顶部标题栏 + 退出全屏**：全屏下原生标题栏不可见，改为鼠标移到屏幕顶部 48px 内时出现自绘顶栏——纯函数 `fs_top_bar_visible(fullscreen, cursor_y, screen_top)` 决定 `App.fs_top_bar`，`draw_player` 在屏幕顶部画 48px 纯黑条 + 底线 + 剧名，并把 `video_rect.top` 下移 48px（mpv 子窗口永远盖在 egui 之上，不腾位置顶栏会被视频挡住）；图标覆盖窗改由 `fs_icon_rect(left, top, right, ppp)` 贴屏幕右上角（`FS_TOP_H = 48`、`FS_ICON_BTN = 48`、`FS_ICON_MARGIN = 12` 逻辑像素 × `TITLE_PPP`），全屏时右侧图标由 `draw_title_icon` 的 `kind = 2` 画成「退出全屏」（`exit_fullscreen_cov`：四角向中心的箭头），点击复用 `TITLE_ACT_FULLSCREEN` → `set_fullscreen(!fullscreen)`；`sync_title_icons` 增加 `fullscreen` 参数并写入 `TITLE_FS`，`visible = player.is_some() && (!fullscreen || fs_top_bar)`（只有顶栏出现时才显示图标），并用 `TITLE_LAST_RECT` 去重避免每帧 `SetWindowPos`。③ **暂停大浮标**：mpv 子窗口盖住画面，EGUI 无法在画面中央画东西，所以用 owner 分层窗 `RustBoxPauseBadge`（`WS_POPUP`、`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT`，`WM_NCHITTEST → HTTRANSPARENT` 鼠标穿透）——**透明 + 鼠标穿透 + 点击仍由 #75 的画面左键轮询接管**（浮标在画面正中，点在浮标上必然落在 `video_rect` 内 → `toggle_pause`），无需给浮标单独做命中测试，也不影响画面点击 / 双键语义；`paint_pause_pixels` 逐像素生成预乘 alpha 的 ARGB 位图（圆底 `(8,10,17)` 约 0.62 + 圆环 `(234,239,249)` + 白三角 `(250,252,255)`，各带覆盖率抗锯齿），`render_pause_badge` 用 `CreateDIBSection` + `UpdateLayeredWindow(ULW_ALPHA)` 输出真 alpha 透明（不用截图 / 黑底矩形），`PAUSE_RECT` 相同不重画；显示条件收在纯函数 `pause_badge_wanted(status, paused, casting, overlay_open)`（仅本机 `Playing && paused` 且投屏面板 / 选集浮窗 / 信息卡片都未打开，投屏中电视在播不显示）；`draw_player` 每帧 `sync_pause_badge(main, show, video_rect.center(), PAUSE_BADGE_D = 136, ppp)`，`App::update` 在 `player.is_none()` 时 `hide_pause_badge()`。④ **选集浮窗上下集挪到底部**：头部删掉两个按钮，只留标题 / 计数 / 正在播放集名（副标题改为整行可用宽）；新增纯函数 `ep_quick_rects(panel) -> (prev, next)`（80×30、间隔 8、距底 9、左起 `panel.left + EP_PAD`）在底部画「上一集」「下一集」，右侧小字提示按剩余宽度截断；`EP_HEAD_H` 66 → 62、`EP_FOOT_H` 40 → 48（总 chrome 仍 110，`ep_panel_geom` 自动适配），`ep_step` 不清固定态，切集后浮窗保持展开。单测 +6：`gui::player::tests` 3 项（`fs_top_bar_shows_only_in_fullscreen_when_cursor_near_top`、`pause_badge_only_when_local_playback_is_paused_and_clear`、`ep_panel_quick_buttons_move_to_footer_next_to_bar`）、`win::tests` 3 项（`title_tip_texts_cover_cast_and_fullscreen_states`、`fs_icon_rect_sits_at_top_right_and_hides_when_too_narrow`、`pause_badge_pixels_are_transparent_outside_and_bright_in_center`），`cargo test --release` 87 passed。
- **#75 播放界面优化：剧名旁选集 / 信息行并入视频信息卡片 / 画面点击暂停 / 标题栏图标（v0.3.18）**：用户四点要求。① **去掉剧名底下的信息行，内容并入视频信息卡片**：`src/gui/player.rs` 新增 `SourceCtx` + `info_source_rows(kind, &ctx)` 纯函数（点播 `剧集 / 集名 / 站点 / 线路 / 解析`，直播 `频道 / 来源`，投屏中追加 `投屏 投屏中：设备名`），`Snap` 删 `sub` 改带 `ep_name / site_name / via / parse_no / live_ch / live_total`，`info_tech` = 来源行 + `info_tech_rows`，`info_sub` 只留剧名；`ep_btn_label` 仍在。② **选集移到剧名旁**：新增纯函数 `ep_chip_geom(screen, fullscreen, bar_top, title, ep_label) -> (截断剧名, Option<Rect>)`，`btn_list` 去掉 `Episodes / Cast / Fullscreen`（点播底栏 = `« 10 秒 · 暂停/播放 · 10 秒 » · 片头 · 片尾 · 换线路* · 换解析* · 退出`，直播 = `上一频道 · 暂停/播放 · 下一频道 · 退出`）；`draw_player` 用 `ep_btn_rect` 画剧名右侧的圆角小标签（悬停 / 浮窗打开高亮），悬停展开 / 点击固定 / 点空白收起 / `Esc` / 方向键 / `Enter` / `PgUp·PgDn` 状态机原样保留，浮窗锚点即该标签。③ **画面点击暂停 / 播放**：mpv 子 HWND 吃掉画面区鼠标事件 → `win::left_button_state() -> (bool, bool)` 轮询 `GetAsyncKeyState(VK_LBUTTON)`，`PlayerState.video_click_down` 做按下沿（初始化 `true`，进入播放器的那一下点击不算），纯函数 `video_click_toggles(down, prev_down, playing, overlay_open, cursor, video)` 判定「按下沿 + Playing + 非投屏 + 无面板 / 浮窗 / 卡片 + 光标在 `video_rect` 内」→ `toggle_pause(app)`。④ **投屏 / 全屏移到标题栏图标**：`src/win.rs` 新增 owner 覆盖窗 `RustBoxTitleIcons`（`WS_POPUP | WS_CLIPSIBLINGS`、`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`，`SetWindowLongPtrW(GWLP_WNDPROC)` 子类化主窗口跟随 `WM_WINDOWPOSCHANGED / WM_MOVE / WM_SIZE / WM_SHOWWINDOW`），`title_overlay_rect` 用 `DWMWA_EXTENDED_FRAME_BOUNDS` + 客户区顶求标题栏高、按系统按钮宽 `cap_h × 1.4375` 贴在最小化按钮左侧；`paint_title_icons` 自绘 32 位位图（抗锯齿覆盖率，投屏 / 全屏两种 24 网格图标，悬停高亮、投屏中强调色）`StretchDIBits` 输出；`WM_LBUTTONUP` 写 `TITLE_ACTION` 原子变量 + `ctx.request_repaint()`，`App::update` 每帧 `win::sync_title_icons(main, ctx, player.is_some() && !fullscreen, cast.is_some())` 并 `take_title_action()` → `cast_open()` / `set_fullscreen(…, !fullscreen)`；全屏时标题栏不可见 → 图标隐藏，`handle_keys` 新增 `C` → `cast_open()`，`Esc`（先退全屏）/ `F` 照旧；`Cargo.toml` 增 `Win32_UI_Input_KeyboardAndMouse` 特性。单测：删除 `vod_button_list_merges_prev_next_into_episodes`，新增 `bottom_bar_omits_episodes_cast_and_fullscreen`、`ep_chip_sits_next_to_title_and_stays_in_left_block`、`info_card_carries_source_rows_moved_from_title_area`、`video_click_toggles_pause_only_on_press_inside_picture`，`cargo test --release` 81 passed / 0 failed / 1 ignored；原生 GUI 实测（`.tools/drive_v318_play.py` + `.tools/drive_v318_keys.py` + `.tools/drive_v318_dbg2.py`，数据目录 `--data-dir ../.tools/v318data`（无 `skip_marks`、`resume` 空）+ `.tools/ep_mock.py 18641`）：整窗截图标题栏右侧两个图标（`.tools/v318_play_full.png`）；剧名旁「选集 1/60」悬停展开浮窗（`.tools/v318_ep_hover.png`）、点击固定（`.tools/v318_ep_pinned.png`）、点画面空白收起且不暂停（`.tools/v318_ep_closed.png`）；点画面暂停 → 按钮变「播放」时间停住（`.tools/v318_paused.png`），再点恢复（`.tools/v318_resumed.png`）；悬停「i」卡片显示 `剧集 第 1 / 60 集 / 集名 第01集 / 站点 本地测试站 / 线路 直链` + 技术行 + 播放地址（`.tools/v318_info.png`）；点标题栏左侧图标弹出投屏面板（`.tools/v318_cast_panel.png`）、`Esc` 关闭仍在播放（`.tools/v318_cast_closed.png`）；点右侧图标进入全屏、覆盖窗隐藏（`title icons visible = False`，`.tools/v318_fullscreen.png`），`Esc` 退出全屏回 1280×720 窗口、图标恢复（`.tools/v318_unfull.png`）；`C` 打开投屏面板（`.tools/v318_cast_key.png`）、`Esc` 关闭；底栏截图确认无选集 / 投屏 / 全屏按钮。
- **#19 频道 = 站点，测速直接测首页**：以 `cms::home` 成功耗时作为响应时间，并发 28、单站 5s 超时，`Ok(升序) → 未测 → 失败`。
- **#20 测速顺带缓存首页**：同一次请求复用为切频道数据；「刷新」按钮显式失效。
- **#21 解析 `[延迟|标签] 名称` 站名**：显示名与标签分离，标签用于筛选；自报延迟不参与排序；URL 标签只展示域名。
- **#22 主题由 egui 托管、调色板由 `Palette` 提供**：自绘颜色统一走 `theme::palette()`，egui 控件 `set_visuals_of` 双写。
- **#23 播放器不随主题变浅**：播放层固定 `PLAYER_PAL = DARK_PAL`。
- **#24 搜索框常驻顶栏**：取消独立搜索入口；`Route::Search` 为可返回的结果页；任意页面敲字即可开搜。
- **#25 焦点按 `Act` 锚定**：列表重排后把焦点移回同一 `Act`（`Focus::reanchor`），且不触发滚动。
- **#26 聚合搜索逐站流式**：`buffer_unordered(24)` + 单站 8s 超时，`SearchOne` 逐站回传、`SearchDone` 收尾。
- **#27 测速并发 28 / 超时 5s**：350 站约 14s；未测站点排在已测之后，不阻塞先选站。
- **#28 键盘一键直达筛选**：`Tab` 聚焦筛选框、框内 `Enter` 焦点交给第一条结果。
- **#29 滚动只由「显式焦点变化」触发**：`Focus::reveal_next`；`reanchor` 不置滚动标志；`ensure_visible` 只在 `focused && moved && !contains` 时最小滚动。
- **#30 进度条点击 / 拖动 = 绝对跳转**：`PlayerBtn::SeekTo` + `seek_abs`；拖动只更新 UI，松手才 seek；兼容暂停态。
- **#31 列表滚动状态随筛选条件重置**：`id_salt` 含 `(筛选词, 标签, 排序)`。
- **#32 搜索按序号丢弃旧回包**：`SearchState.seq` 随 `SearchOne / SearchDone` 回传，不匹配即丢。
- **#33 投屏用 DLNA/UPnP AVTransport 自实现（零新依赖）**：`dlna.rs` 只依赖 `std` 网络 + 已有 crate（regex / url / html_escape），同步阻塞 IO 跑在独立线程，经 `Msg` 回主线程；不引入异步 UPnP 框架。
  理由：投屏只需「发现 → SetAVTransportURI → Play → Stop」四个动作，实现约 490 行；避免为局域网控制链路引入整套 UPnP 栈。
- **#34 投屏发现 = SSDP M-SEARCH + 描述解析取 AVTransport 控制地址**：只认 `MediaRenderer:1`；描述里找 `serviceType` 含 `AVTransport` 的 `controlURL` 并按描述地址解析相对路径；去重后按名称排序。
- **#35 投屏的「片源地址」就是本机已解析出的播放地址**：`player.resolved` 直接交给电视（电视需能访问该地址）；因此仅在已解析出地址后可投；解析器得到的地址若非电视可达（如带本机代理 / 防盗链）则投屏失败由设备或播放端暴露。
- **#36 投屏中本机停止解码、界面进入「投屏中」态**：`mpv.stop()` + 隐藏视频子窗口 + 居中投屏提示；换集 / 换台通过 `cast_play_remote` 同步到电视；暂停由电视控制并 toast 说明；断开 / 关闭播放器时发 `Stop`。
- **#37 投屏面板用 egui 前景层 + 临时隐藏视频子窗口**：mpv 子 HWND 永远盖在 egui 之上，面板打开期间 `want_visible` 为假，画面区露出 egui 层（被遮罩压暗），面板得以可见；关闭面板后子窗口恢复。
- **#38 全屏 = ViewportCommand::Fullscreen + 自绘控制条**：`App.fullscreen` 同时驱动窗口全屏与播放器布局；`close_player` 自动退全屏；`Esc` 在全屏时只退全屏。
- **#39 全屏控制条自动隐藏 + 底部 120px 感应区 + 2.8s 活跃窗口**：全屏时画面为第一优先，控制条只在「有操作」时出现；鼠标可能停在 mpv 子窗口上（父窗口收不到移动），所以用 `GetCursorPos + ScreenToClient` 轮询光标变化作为「有操作」信号。
- **#40 全屏控制条不能盖住视频子窗口，必须让出 70px**：子 HWND 的 Z 序问题无法靠 egui 层序解决；`show_ctrl` 时视频区高度 = 屏高 − 70，隐藏时 = 屏高（画面整屏）。同理全屏 toast 画在控制条内并强制保持控制条可见。
- **#41 顶栏去掉时钟，右上角放外观按钮（左键切换 / 右键跟随系统）**：时钟信息价值低；深浅切换是高频需求，一键完成；左键写显式偏好（可预期），右键恢复 System 保留「跟随系统」能力，提示文案写清。
- **#42 历史记录删除的三种入口共用一条纯函数路径**：卡片 ×（`RemoveHistory`）、清空（`ClearHistory`）、`Delete` 键（悬停卡片优先，否则焦点卡片）都走 `drop_history(site, id)` 并立即持久化。
- **#43 精致化 = 统一圆角 / 柔和阴影 / 悬停过渡 / 矢量图标 / 调色板微调**：新增 `R_PANEL/R_CARD/R_BTN/R_CHIP` 四档圆角、`soft_shadow` 三层阴影、`mix` 悬停过渡、`section_head` 竖条标题与 6 个矢量图标；卡片用阴影、焦点用环，二者不叠加；滚动条改悬浮细条。
- **#44 文档约定：正文永远是最新设计要求，变更过程统一进「变更记录」**：本文正文不保留「v0.3.x 改了什么」的痕迹；每轮迭代修订正文 + 末尾追加一行变更记录；旧版本文档只增不改（新版本另起 `DESIGN_V3_x.md`）。
- **#45 投屏发现必须「逐网卡接口」发 SSDP，不能只用一个默认 socket**：多网卡机器上 `0.0.0.0:0` 的组播出口由路由表决定——实测本机（Wi-Fi 192.168.3.24 + VirtualBox + WSL + VPN）只从 VPN 虚拟网卡发出，只收到 VPN 段 1 台设备，局域网里的三星电视完全收不到。改为 `GetAdaptersAddresses` 枚举已连接的非回环 / 非隧道 IPv4 接口，每接口 `bind((ip,0))` + `IP_MULTICAST_IF` 固定组播出口、各发 M-SEARCH，收到结果合并去重；枚举为空才回退 `0.0.0.0`。
- **#46 扫描限定在 2.6s：双 ST + 1/3 超时补发 + 并行短超时探测 + 按长度收尾**：每个 socket 发 `MediaRenderer` 与 `upnp:rootdevice` 两种 ST（覆盖只应答一种的设备）；`timeout/3` 后补发一次防丢包；所有 `LOCATION` 并行 `GET`（连接 0.9s / 读写 1.5s），单台慢不串联；HTTP 读到 `Content-Length` 或 chunked 结束块即停，不等设备断开（keep-alive 设备否则白等到 3.5s 读超时）。
- **#47 设备描述按「带 AVTransport 服务」过滤**：同一台电视会应答多个 `LOCATION`（如三星的 `/dmr`、RCR、MainTVServer2、dialreceiver；路由器 IGD），只有描述里存在 `serviceType` 含 `AVTransport` 的设备才作为投屏目标，避免列表出现连接必败的条目；再按 `udn` 或 `control_url` 去重、按名称排序。
- **#48 老设备兼容 = 本机 ffmpeg 边转边播中继（MPEG-TS over HTTP），而不是先转完再投**：旧电视不支持 HLS / 防盗链片源时由本机 `ffmpeg.exe` 把片源实时封装 / 转码成一段连续 MPEG-TS（`-f mpegts pipe:1 -flush_packets 1`），经本机随机端口 HTTP 服务边转边喂给电视；公用一个 `GET /cast/<token>.ts` 流，电视连上即从第一块播，后续块无缝接上。理由：整片转码耗时随片长线性增长、起播体验差，流式转封装则几乎即点即播（直拷时 CPU 占用极低）。ffmpeg 为外部可选依赖，不引入 Rust 新 crate，也不入库（`bin/` 被 `.gitignore` 忽略）。
- **#49 「直拷优先、必要时转码」+ 双水位背压**：`ffmpeg -i` 探测片源，H.264 + AAC/MP3 走 `-c copy`（只换封装，零重编码）；其余走 libx264 `veryfast` CRF 23 / 5M 封顶 + AAC 128k 立体声。读线程把 stdout 追加进内存缓冲，无客户端时上限 `PREBUF_MAX=2MB`（预转一点保证电视 GET 一到就有数据），有客户端时 `produced - sent ≤ AHEAD_MAX=8MB` 用 `Condvar` 阻塞 ffmpeg 输出——电视播到哪转到哪，内存有界、全程不落盘。
- **#50 中继 HTTP 会话设计：首个 GET 接管预缓冲、重连重开会话、世代号防串写**：中继启动即预转；首个 `GET` 接管 `fresh` 会话（不清缓冲、不重启 ffmpeg），保证快速起播；电视断开后再 `GET`（重连 / 拖动 / 换片）则 `begin_session`：`gen+1`、清缓冲、杀掉旧 ffmpeg 重新从头转，旧线程凭 `gen` 不匹配自行退出，不会污染新会话。响应 `Content-Type: video/mp2t` + `transferMode.dlna.org: Streaming` + `Accept-Ranges: none` + `Connection: close`，支持 `HEAD`（部分电视先 HEAD 再 GET，实测三星发 2 次 HEAD + 1 次 GET）。中继 IP 用 `dlna::local_ipv4s()` 选与电视同 /24 的地址（其次路由出口），不使用回环。
- **#51 Windows 上必须把 accept 的连接显式切回阻塞模式**：监听套接字为非阻塞（为了停止标志轮询）；Windows 上 accept 出的连接会继承非阻塞模式，`write_all` 发送缓冲区一满就报 `WSAEWOULDBLOCK (10035)`，中继随即关连接 —— 真实三星电视表现为连 1 秒即断、连 3 次都被断、界面永远「等待电视连接…」。修复：`prepare_conn` 在每连接开头 `set_nonblocking(false)`（并设 `TCP_NODELAY`、读 5s / 写 20s 超时），随后 `write_all` 的阻塞写天然形成对 ffmpeg 读线程的背压。补回归测试 `nonblocking_listener_conn_is_blocking`（阻塞连接上未就绪的 `read` 会等满超时，非阻塞会立即返回）。
- **#52 `dlna::play` 容错重写：Stop → SetURI（重试一次）→ 等状态脱离 TRANSITIONING（≤1.2s）→ Play（对 701 / 705 重试 3 次）**：真实三星 `[TV] UA65JU6800` 在「SetURI → 150ms → Play」下会停在上轮残留状态并返回 `701 Transition not available`（直连脚本单次 Stop → SetURI → Play 均 200）。改为先 Stop 清状态、等设备就绪后再 Play，并在播放动作上对 701 / 705 做 300 / 550 / 800ms 退避重试；失败仍返回设备 `errorCode + errorDescription`。
- **#53 老设备兼容是投屏选项（持久化到 `native.json.cast_compat`），并带排障可观测性**：面板复选框一键开关、下次启动沿用；开启后所有投屏路径（首次投屏 / 换集同步 / 换设备）都经 `cast_target_url` 建中继，断开 / 退出 / 失败即清 `relay`（Drop 杀 ffmpeg、关端口）。界面在覆盖层 / 面板 / 控制条显示「直拷 / 转码 + 已转时长 / 总时长」与连接状态；10 秒仍无电视连接则 toast 提醒检查 Windows 防火墙；环境变量 `RUSTBOX_CAST_LOG` 可把中继连接的请求行 / 会话 / 写错误记入文件用于排障（默认关闭）。
- **#54 HLS / DASH 分段流一律本机转码并归一帧率 / 音频时间戳（不直拷）**：用户片源（电影天堂 `dyttm3u8` → `play.dyttzyv.com/.../index.m3u8`，700 分片 / 46:10 / 5 处 `#EXT-X-DISCONTINUITY`）在 4:58 起插播 1920x1080 30fps 广告（PTS 从 1.4s 重开），随后正片 PTS 跳到 299.7s。直拷 `-c copy` 把不同参数 / PTS 突变原样拼进一条 TS，真实电视 `[TV] UA65JU6800` 解码卡死后断开（「播到快 6 分钟就断了，没有再继续转」：中继没客户端后被背压刹住）。修复：`parse_probe` 见 `Input #0, hls` / `dash` 即 `Mode::Transcode`（仅单一文件源 H.264 + AAC/MP3 保留直拷）；转码加 `-vf fps=<片源帧率>`（`parse_probe_fps` 取 Video 行 `N fps`，5..=120）与 `-af asetpts=N/SR/TB`。实测 ffmpeg 穿越不连续点：视频 1733 帧 PTS 单调、音频包增量 1023/1024/1025 无回退、输出恒 1920x800 25fps。
- **#55 中继写不设超时：电视缓冲满后暂停读 socket 不是断线**：初版 v0.3.4 给连接设了 20s 写超时；真实电视把缓冲（约 20–40 秒数据）填满后会暂停读 HTTP（TCP 窗口归零），20 秒后 Windows 写报 `10060` 且连接不可再用，中继误判电视断开 → 每约 30 秒重连重启一次（日志 `write_err … (os error 10060) written=6.5MB chunks=5 after=26546ms`）。改为 `set_write_timeout(None)` 阻塞写；在途连接登记进 `Shared.clients`，换会话 / `stop()` 时 `shutdown_clients()` 对它们 `shutdown(Both)` 叫醒阻塞线程退出（`write_err … superseded=… stopped=true`）。实测同片源旧连接连续 114.8 秒写出 29MB 无超时，直到拖动被 `stopped=true` 叫醒。
- **#56 预热再播 `wait_ready` + 后台下发，放弃过期下发**：`-ss` 起转（拖动 / 续播）首字节要 5–9 秒；若先 `dlna::play` 让电视来连，电视等不到数据会 10053 断开。改为 `spawn_cast_play`：`wait_ready(1.2MB 或 3.5s 媒体，25s 超时)` 后再 `dlna::play`；期间中继被新跳转 / 断开 `stop()` 则不发（`is_stopped` 检查，日志 `wait_ready ok=false stop=true`）；`busy` 互斥（进行中忽略新请求，最后一次用户操作生效）。
- **#57 兼容模式拖动进度 = 以目标位置 `-ss` 重建中继 + 电视重新播放**：`Relay::start_from(..., start_ms)` 把 `-ss` 放在 `-i` 前；`cast_seek(sec)` 重置续播计数、`cast_target_url(..., start_ms)` 新建中继（新端口 / token）、`p.time = start_ms/1000`、`spawn_cast_play` 下发新 URL；旧中继 `stop()`，在途预热被 `is_stopped` 拦截。`seek_abs` / `seek_rel`（进度条点击拖动、`←/→`、±10 秒）与 `can_seek`（`!casting || cast_seekable`）都走此路径；普通投屏仍不可拖。拖动后 `CastPlayed Ok` 且电视 12 秒没来连 → `resume_at` 看门狗重试。
- **#58 电视中途断开自动续播 + 界面时间改为片源真实位置**：`poll_cast_relay` 检测 `relay_client` 下降沿（`had_client && !client && !finished && err 空`）→ 1.2 秒后 `try_resume_cast`：以 `pos_base_ms + (pos_t0.elapsed() - 300ms)`（夹在 `[pos_base_ms, min(start_ms + out_ms, dur - 1000)]`）为起点重建中继并重新 `dlna::play`，最多 6 次，用尽 toast 提示手动重连；电视连上（上升沿）清零计数；`CastPlayed Err` 在续播途中静默重试（1.5s 后）。界面时间改为 `p.time = (start_ms + out_ms)/1000`、`p.dur = dur_ms/1000`（`relay_progress` 同用 `start_ms + out_ms`），控制条 / 面板 / 覆盖层显示一致，均为片源绝对位置。
- **#59 进度条悬停即显示所在位置时间点（v0.3.5）**：鼠标只需移到进度条上（不必按下）就给出时间预览——单帧内读 `pointer.hover_pos()` 求 `hover_frac`，与拖动共用同一 `preview_frac = drag_frac.or(hover_frac)` 与同一个 64×24 时间气泡（拖动优先）；窗口模式气泡位于光标比例处、全屏模式不画气泡而由右上角时间标签 `fmt_time / 总时长` 预览。理由：拖动时才出现气泡无法回答「鼠标现在指的位置是第几分钟」；复用拖动气泡不新增绘制分支，预览与真正 seek 的映射（`clamp((x-left)/w,0,1) × dur`）完全一致，所见即所得。
- **#60 release 改 Windows GUI 子系统 + 接管父控制台 + 失败弹窗（v0.3.5）**：双击弹黑窗的根因是 Rust 在 `x86_64-pc-windows-gnu` 上默认 `SUBSYSTEM:CONSOLE`（链接器分配控制台）。`src/main.rs` 顶层加 `#![cfg_attr(all(windows, not(debug_assertions), not(test)), windows_subsystem = "windows")]` → release 产物 `Subsystem = IMAGE_SUBSYSTEM_WINDOWS_GUI (2)`，双击直接进主界面；debug / test 仍为 CONSOLE（`cargo test` 输出不受影响）。为保留命令行可用性，`main()` 开头调用 `attach_parent_console()`：`GetStdHandle(STD_OUTPUT/STD_ERROR)` 无效（NULL / INVALID_HANDLE_VALUE）时 `AttachConsole(ATTACH_PARENT_PROCESS)`（双击无父控制台即失败返回，无副作用），再 `CreateFileW("CONOUT$")` + `SetStdHandle` 接上 stdout / stderr——从终端运行时 `--version` / `--web` / 日志照常打印。GUI 启动失败（`gui::run` 返回 Err）时 `fatal_box()` 用 `MessageBoxW(MB_OK|MB_ICONERROR)` 弹窗，否则无控制台会静默退出。`windows-sys` 增加 `Win32_Security`、`Win32_Storage_FileSystem`、`Win32_System_Console`。
- **#61 用 `build.rs` 手写 `.rsrc` 资源对象内嵌 exe 图标（无 rc.exe / windres）（v0.3.5）**：工具链为 GNU 目标 + rust-lld，本机无 Windows SDK `rc.exe` / `windres`。方案：`scripts/make_icon.py`（PIL，8× 超采样）生成 `assets/rustbox.ico`——黄色竖向渐变（`#FFD640 → #FFA600`）圆角方块 + 顶部高光 + 白色播放三角，9 档尺寸（16 / 20 / 24 / 32 / 40 / 48 / 64 / 128 / 256，PNG 压缩条目）+ 预览图 `assets/rustbox_preview.png`；`build.rs`（`Cargo.toml` `build = "build.rs"`，仅 `target_os=windows && target_env=gnu` 生效，`cargo:rerun-if-changed=assets/rustbox.ico`）解析 ICO → 构造资源树（root → `RT_ICON(3)` 每尺寸一个 id 1..N、`RT_GROUP_ICON(14)` id 1，`GRPICONDIR` 每项 14 字节 + `planes=1`，语言 0x0409）→ 生成单节 `.rsrc` 的 x86_64 COFF 对象（`IMAGE_RESOURCE_DATA_ENTRY.OffsetToData` 写 RVA，用 4 条 `IMAGE_REL_AMD64_ADDR32NB(3)` 重定位指向 `.rsrc` 节符号；节 Characteristics `0x40000000|0x00300000|0x40`）→ 输出 `OUT_DIR/rustbox_rsrc.o` 并 `cargo:rustc-link-arg=<path>` 交给链接器。验证：PE `.rsrc` 节 0x6034 字节、`ExtractIconExW(..., -1, ...)` 返回 1 组、`Subsystem=2`；零新增 crate。
- **#62 投屏设备列表「点哪台就选中哪台」（v0.3.5）**：设备行单击发 `CastIntent::Connect(i)`；旧实现只调 `cast_connect(devices[i])` 不写 `cast.sel`，`sel` 只在 `↑/↓` 或首次扫描后保持默认 0，于是列表高亮与「连接中…」永远停在第一行，用户点第二台时界面看起来没反应。修复：处理 `Connect(i)` 时**先 `app.cast.sel = i`** 再 `cast_connect(dev)`（`busy` 时连接被忽略但选中仍跟随点击）；同时加强选中态样式（`accent` 2.0px 描边 + `rgb(32,43,68)` 填充，悬停未选中 `rgb(62,76,108)` 描边），使「选中 / 连接中」一眼可辨。
- **#63 投屏连接准备全部异步化：点击设备行立即反馈、界面永不因探测片源冻结（v0.3.6）**：用户反馈「投屏的列表点击之后没有马上把点击项选中，给人感觉就是卡顿的状态」。根因不是选中逻辑（v0.3.5 已先改 `sel`），而是 `cast_connect` → `cast_target_url` 在界面线程同步执行 `Relay::start_from` → `ffmpeg -i` 探测（真实 HLS 片源实测 4.3–5.6s，最长 6s）；egui 事件循环被阻塞期间点击后的下一帧画不出来，`sel` / `busy` 的变化看不见、鼠标悬停也无反应。修复：拆除同步的 `cast_target_url`，改为 `reset_cast_session()` + `spawn_cast_relay()`——后者只改状态（`req_seq += 1`、`busy = true`）并起后台线程 `cast-prepare` 做探测 / 中继启动，结果经新消息 `Msg::CastRelayReady{seq, dev, title, start_ms, res}` 回到 UI 线程再交给 `spawn_cast_play`（预热 + `dlna::play`，本身已是后台线程）；`CastIntent` 处理完立即 `ctx.request_repaint()` 保证选中高亮 /「连接中…」下一帧出现。失败路径保持原提示（`cast.err` + toast「本机转码启动失败：…」），自动续播途中失败改为 1.5s 退避重试（与原策略一致）；`req_seq` 序号保证断开 / 关闭 / 重复点击时过期回包被丢弃且对应 ffmpeg 被 `Relay::Drop` 停掉。同根因的 `cast_seek`（兼容拖进度）、`cast_play_at`（换集 / 换线）、`try_resume_cast`（自动续播）全部改走同一后台准备，`p.time` 在发起时立即更新。实测点击后 0.9s 内已显示选中 +「连接中…」且播放器时间继续走，后台 5.6s 才 `relay_start`；兼容拖进度点击后 0.9s 内时间已跳到目标位置，后台 4.3s 完成 `relay_start start_ms=1519801`。
- **#70 片头 / 片尾偏移：左键记录、右键清除，偏移量以小字显示在按钮内（v0.3.13）**：用户要求「片头片尾左键点击是把当前播放进度记录为偏移量，右键点击是清除偏移设置。设置偏移量后，在片头片尾按钮内显示偏移量，不要占用过大空间，比如在片头的文字下面加小字的偏移量，偏移量使用mm:ss方式显示」。① 清除从「在开头 / 结尾 1 秒内点一下」改为**右键**：位置判断与清除解耦，不会出现「想记录却把旧偏移清掉」的歧义；`draw_player` 改为返回 `(左键点击, 右键点击)`，`on_btn_right` 只响应「片头」「片尾」→ `mark_intro(app, true)` / `mark_outro(app, true)` → `clear_skip_mark`（清对应字段、两项皆无移除条目、`save_native`；只要求点播 + 有影片标识，不要求正在播放），本来没有该项时 toast「本片尚未设置片头偏移 / 本片尚未设置片尾偏移」；② 左键仍只记录：`intro_mark_at` / `outro_mark_at` 返回 `Option<f64>`，开头 / 结尾 1 秒内返回 `None` → 只 toast「当前位置太靠前 / 当前位置在结尾 1 秒内…」，不动已有偏移；③ 按钮内显示偏移量：`Snap.intro_mark / outro_mark` 由 `bool` 改为 `Option<f64>`，`btn_sub_label(btn, intro, outro)` → `fmt_mark_time`（`mm:ss`，≥1 小时 `h:mm:ss`）；新增 `theme::draw_button_with_sub`：有两行时主文字略上移、字号略缩、小字贴下（窗口 42px：14.5px @ -7 / 10px @ +10；全屏 34px：13.5px @ -5.5 / 9px @ +8.5），小字 `mix(tc, fill, 0.45)`，按钮宽度公式不变（最小 56px 放得下「片头」+ 小字）；未记录时不显示小字、按钮与原来一致。实测：00:03 点「片头」、14.467s 点「片尾」后按钮显示小字 `00:03` / `00:05`（窗口与全屏放大截图清晰）；右键「片头」→ toast「已清除本片片头偏移」、按钮恢复单行、`native.json` 只剩 `outro: 5.5`；右键「片尾」→ `skip_marks` 变 `{}`；再右键 → 「本片尚未设置片尾偏移」；00:00.067 左键「片头」→ 「当前位置太靠前…」且不写入；重记后恢复播放越过 14.5s 自动切第 2 集并跳片头到 00:03；`cargo test --release` 69 passed。
- **#69 片头 / 片尾偏移改为「每部片单独记录」+ 播放底栏「片头」「片尾」按钮（v0.3.12，取代 #68 的设置页全局秒数）**：用户纠正 v0.3.11「片头片尾的偏移时长放在设置里面是不对的，因为每部片的偏移量不同，要放在播放界面，增加两个按钮叫“片头”和“片尾”，点击按钮的时候，把当前播放进度记录为偏移量」。① 全局秒数是错的：不同剧集片头 / 片尾长度各不相同，改为**每部片一份** `skip_marks: HashMap<"site|id", SkipMark{intro, outro}>`（与观看历史同键，各集共用；`outro` 记「距结尾的秒数」而非绝对时间，各集时长不同也能套用），旧 `skip_intro / skip_outro` 与设置页卡片 / `Act::SetSkipIntro` / `MAX_SKIP_SECS` 全部删除；② 标记入口放在播放底栏：「片头」「片尾」两个按钮（在「选集」之后，单集电影也有，全屏同样显示），点击时取当前 `p.time` 作为偏移——「片头」= 当前位置秒数，「片尾」= `dur - pos`（总时长未知时提示无法记录），四舍五入到 0.1 秒；③ 清除语义复用「点一下就是标记」：片头在开头 1 秒内点、片尾在结尾 1 秒内点即视为清除该偏移（`intro_mark_at / outro_mark_at` 纯函数，单测覆盖）；④ 只记录不回跳：标记片头后置 `skip_intro_done = true` 让本集不再回跳（用户可能停在片头中间调整），标记片尾后置 `skip_outro_done = false` 让已到位时下一帧即自动切下一集；⑤ 按钮激活态（`Snap.intro_marked / outro_marked`）让用户一眼看出本片是否已记录；⑥ 判定 / 执行沿用 v0.3.11 的 `skip_action`（参数 u32 → f64）与 `apply_auto_skip`，改为读当前影片的 `skip_marks`。实测 20 秒测试片 + 选集测试剧：00:03 点「片头」→ toast「片头偏移已记录：00:03（本片每集自动跳过片头）」+ 按钮激活 + `native.json` 写入 `{"mockep|1": {"intro": 3.0}}`；14.47 秒点「片尾」→ `outro: 5.5`；恢复播放越过 14.5 秒自动切第 3 集并跳到 00:03（toast「已自动跳过片头 00:03」）；00:00.13 再点「片头」→ toast「已清除本片片头偏移」，重播不再跳；单集电影 / 全屏同样有这两个按钮；`cargo test --release` 69 passed。
- **#68 自动跳过片头片尾：按「片头秒数 / 片尾秒数」固定偏移自动跳（v0.3.11；设置页全局秒数部分已被 #69 取代）**：用户要求「增加自动跳片头片尾」。① 不做逐帧 / 跨集画面比对式的片头识别（成本高且对任意片源不可靠），采用 TVBox 生态通行的固定偏移：片头 N 秒 / 片尾 M 秒，每集开播跳到 N 秒之后、播到「总时长 - M」自动切下一集；② 设置放设置页新卡片「播放 · 自动跳过片头片尾」（步进 5 秒 + 预设 30/60/90/120 秒，0 = 关闭，最大 600 秒，写 `native.json` 的 `skip_intro / skip_outro`，缺省 0 不影响既有用户）；③ 判定抽成纯函数 `skip_action`（单测覆盖守卫：短片不整段跳、最后一集 / 单集不跳片尾、每集只自动触发一次、手动拖回片头不重复跳、非法输入不动作）；④ 执行复用 `seek_abs` 与 `advance_next_episode`（与 EOF 自动连播共用，切集后选集浮窗光标 / 详情页选中集 / 观看历史同步）；⑤ `skip_intro_done / skip_outro_done` 在 `start_current` 复位，投屏中（`cast.active`）与直播不生效。实测 20 秒测试片 + 片头 5 / 片尾 5：开播即跳 5 秒并 toast「已自动跳过片头 5 秒」，之后每集约 10 秒自动切下一集（mock 日志 `/ep/1.mp4 → 2.mp4 → 3.mp4 → 4.mp4` 间隔 10–11s）、单集电影不自动切集、手动拖回 2.4 秒不再被跳走；`cargo test --release` 68 passed。
- **#67 播放界面选集：上一集 / 下一集合并为一个「选集」入口 + 悬停浮窗 + 头部快捷按钮（v0.3.10）**：用户要求「播放界面增加选集，我的想法是把上一集和下一集都融合为一个入口，叫选集，鼠标移到选集入口时，以浮窗的形式列出选集列表，同时增加“上一集”和“下一集”两个快捷入口。如果你有更好的实现方式，可以用你的」。设计取舍：① 入口合并——点播底栏去掉 `PrevEp / NextEp` 两个按钮，变为 `PlayerBtn::Episodes`（`选集 X/N`，仅剧集数 > 1 时出现，单集电影不留空按钮）；② 打开方式——**悬停即展开**（指针在按钮或浮窗上每帧续期 `ep_hover_until = now + 280ms`，离开宽限 280ms 后收起）+ **点击固定**（`ep_toggle`：点按钮固定展开 / 收起；固定后移开鼠标不收起，便于连续切集与键盘操作）；收起后置 `ep_hover_off`，指针仍在按钮上时不会被悬停立刻重开，移开再回来恢复悬停；③ 快捷入口——用户要的「上一集 / 下一集」放在浮窗头部右侧两个 80×30 小按钮（第一集 / 最后一集自动禁用），同时点播任何模式 `PgUp / PgDn` 都能直接上 / 下一集，浮窗内方向键 + Enter 切换（键盘光标环 + 自动滚到可见）；④ 布局——浮窗是 egui `Foreground` 层 `Area`（`rb_ep_panel`），固定 6 列 × 最多 7 行 + 滚轮滚动 + 细滚动条，底边贴控制条上方 10px、水平对齐选集按钮并夹在屏幕内，纯函数 `ep_panel_geom` 算几何便于单测；展开期间临时隐藏 mpv 子窗口（子 HWND 永远盖在 egui 上），全屏时浮窗打开控制条不自动隐藏；⑤ 排障结论——悬停判定必须用每帧轮询的 `app.fs_cursor`（`win::client_cursor_pos`）换算逻辑像素，不能用 egui 的 `pointer.latest_pos()`：鼠标在视频区（mpv 子窗口）移动时父窗口收不到移动消息，egui 指针停在旧坐标，导致「收起后移开再回来」判定失效；⑥ `Esc` 优先级：浮窗打开时 `Esc` 只收起浮窗，再按才退全屏 / 关播放器；点浮窗与按钮之外的空白也收起（固定态同样收起）。实测：悬停展开、点剧集切集（`/ep/5.mp4`）、头部下一集、`PageDown`、滚轮滚动、方向键 + Enter、点击固定后移开保持、收起后不重开 / 移开重开、Esc 关浮窗不退出播放、点空白关闭、全屏 7 行浮窗与 Esc 逐级退出、单集电影无选集入口、键盘焦点进按钮条 Enter 打开浮窗；`cargo test --release` 65 passed。
- **#66 原生标题栏跟随应用外观（含播放界面）+ 搜索 / 表单控件融合（v0.3.9）**：用户要求「标题栏改成和整体风格是一样的，比如切换成深色时也一起深色，比如切换到播放界面时，因为播放界面都是深色的，现在标题栏是浅色的，显得非常突兀。标题栏改成整体风格一致时，有些按钮、布局或表单也可以考虑融合一下」。① 不自己做无边框标题栏（需重写拖动 / 吸附 / 缩放 / 系统菜单，风险高），而是用 Windows 11 22H2+ 的 DWM 标题栏定制：`DWMWA_USE_IMMERSIVE_DARK_MODE` + `DWMWA_CAPTION_COLOR` / `DWMWA_TEXT_COLOR` / `DWMWA_BORDER_COLOR`；普通页面用调色板 `panel / text / line`（与顶栏同色无缝），播放界面（`player.is_some()`）用 `dark=true` + 纯黑 `(0,0,0)`，退出播放器恢复主题色；`ensure_titlebar` 用 `Mutex<Option<...>>` 缓存，每帧调用不产生额外 DWM 开销；旧 Windows 只有 20/19 深色开关、颜色属性失败忽略。② 融合：新增 `theme::draw_field_group`，把顶栏「搜索框 + 搜索按钮」与设置页「配置输入框 + 加载按钮」分别合并为一张圆角输入条（透明 `TextEdit::frame(false)` + 内嵌主按钮 + 整体聚焦描边），浅色 `input_bg` 改淡冷灰提升输入框在白色顶栏 / 卡片上的可辨识度。实测：浅色标题栏采样 (253,254,255) = 顶栏 `panel`，深色 (14,18,28)，播放界面 (0,0,0)，退出播放器与切换主题都实时生效无需重启；`cargo test --release` 60 passed。
- **#65 投屏列表按最近投屏排序 + 老设备兼容默认不勾选并记住上次选择（v0.3.8）**：用户要求「投屏列表，最近投屏的排在前面」「老设备兼容，默认不勾选，同时记住上一次勾选的状态」。① 最近投屏：`NativeData.cast_recent: Vec<String>` 存设备键（`udn:` / `url:` / `name:`，最多 8 条）；`cast_connect` 发起投屏时 `note_cast_recent` 并立即 `save_native()`；扫描结果到达与面板重开时 `order_cast_devices` 稳定排序把记录内设备按最近顺序排前、其余保持扫描顺序（按名称），并用设备键把 `sel` 跟回原选中设备，避免重排后点错行；用设备键而非下标 / IP，电视换 IP 仍能识别。不新建持久化文件，沿用 `native.json` 带默认值的新字段，旧数据不受影响。② 老设备兼容：开关语义 = `native.cast_compat`，缺省 `false`（默认不勾选），每次 `cast_toggle_compat()` 取反后立即写回 `save_native()`（取消也落盘，所以「记住上一次勾选状态」包含关闭），启动时 `CastState.compat` 从 `native.cast_compat` 恢复；用户此前遗留的 `true` 属于已保存的选择，清一次或取消一次即回到不勾选。实测：默认未勾选；点「客厅电视」投屏后重开面板它排第一且 `cast_recent=["udn:uuid:mock-tv-0001"]`；勾选老设备兼容后重启仍勾选；取消后投「卧室盒子」重启面板顺序 `卧室盒子(已投屏) → 客厅电视 → XU-Home → [TV] UA65JU6800` 且不勾选；`cargo test --release` 60 passed（新增 2 项单测）。
- **#64 窗口标题栏 / 任务栏图标与 exe 内嵌图标同源（v0.3.7）**：用户要求「任务栏的图标以及窗口左上角的图标，和exe的图标保持一致」。原先只做了 exe 的 `.rsrc` 图标资源，窗口未传 `with_icon`，且 `winit` 会在首帧后 `WM_SETICON` 写入缩放过的图标（实测未修复时 `WM_GETICON` 句柄与类句柄不同，32px 渲染是 256px 预览图缩糊版，与 exe 同尺寸参考差异巨大）。方案分两层：① `ViewportBuilder::with_icon(app_icon())`（`assets/rustbox_preview.png` → RGBA `IconData`）保证首帧即有正确图标、不闪默认图标；② `win::ensure_window_icon(hwnd)` 在 `bind_native` 与 `App::update` 每帧校验——`LoadImageW(GetModuleHandleW(null), MAKEINTRESOURCEW(1), IMAGE_ICON, SM_CXSMICON / SM_CXICON, LR_DEFAULTCOLOR)` 直接从 exe 自身的 `RT_GROUP_ICON` id 1 按系统尺寸取档（不再自行缩放），句柄不一致才 `WM_SETICON`（`ICON_SMALL` / `ICON_BIG`）并用 `SetClassLongPtrW(GCLP_HICONSM / GCLP_HICON)` 同步类图标；一致时纯只读查询。选「每帧 ensure」而非只设一次：实测只设一次会被 winit 后续覆盖回缩放图，每帧比对开销可忽略且幂等。实测修正后 `WM_GETICON small = big = class` 句柄一致、64px 与 exe 同尺寸参考逐像素相同（diff 0）、图标组数 1、标题栏 / 任务栏截图为黄底白播放图标。为何 `LoadImageW` 用 `GetModuleHandleW(null)`：取当前进程 exe 自身模块而非 dll，保证与资源管理器显示的 exe 图标是同一份资源；图标资源只嵌在 `target_os=windows && target_env=gnu` 的 release 构建里，测试 / 非 Windows 构建 `ensure_window_icon` 不编译（`#[cfg(windows)]` 调用点）。

## 11. 测试

- 单元测试（`cargo test --release`，**89 项全部通过**；另有 1 项 `#[ignore]` 的真实局域网手动验证 `manual_lan_discover`，用 `cargo test --release manual_lan_discover -- --ignored --nocapture` 运行）：
  - `gui::theme::tests`：焦点几何导航（顶栏 ↔ 内容、侧栏 ↔ 内容、落地辅助 `skip_tabs/focus_act/reanchor`）、`reveal_only_on_explicit_focus_changes`、`ThemePref` 序列化、`mix_blends_between_colors`、调色板亮度 / 对比自检等（沿用 v3.1 并补 mix）。
  - `gui::sites::tests`：站名解析、标签统计、URL 标签清洗、`channel_order`（延迟 / 默认 / 文本 / 标签 / 组合）。
  - `dlna::tests`（10 项）：`parse_device_desc_finds_avtransport_and_resolves_relative_url`、`parse_device_desc_without_avtransport_is_none`、`absolute_control_url_is_kept`、`parse_search_response_reads_location_case_insensitively`、`msearch_targets_media_renderer`、`mime_and_didl_meta`、`chunked_body_is_decoded`、`parse_samsung_tv_description`（真实三星电视描述：命名空间前缀 + AVTransport 排在第三 + 站内绝对路径）、`http_request_stops_at_content_length_without_waiting_for_close`（keep-alive 设备读满正文 <1s 返回）、`local_ipv4s_are_usable_addresses`（不含回环 / 链路本地、不重复、`scan_sockets()` 非空）。
  - `castrelay::tests`（12 项，v0.3.4）：`parse_probe_hls_is_transcoded_to_normalize_discontinuities`（HLS 分段流即使 H.264+AAC 也转码）、`parse_probe_fps_extracts_video_rate`、`parse_probe_other_codecs_transcode`、`parse_probe_live_without_duration`、`ffmpeg_args_put_input_options_before_i`（UA / Referer / 超时 / `-ss` 位于 `-i` 之前；转码带 `-vf fps=25` 与 `-af asetpts=N/SR/TB`；直拷无滤镜）、`progress_line_parsing`（`out_time_us/ms` → 毫秒，N/A 忽略）、`request_line_parsing`（方法大写、去 query）、`local_ip_prefers_same_subnet`、`same_subnet24_checks_first_three_octets`、`nonblocking_listener_conn_is_blocking`（回归：非阻塞监听 accept 的连接经 `prepare_conn` 切回阻塞且写超时为 None，否则慢客户端下写报 10035 / 缓冲满被误判断流）、`relay_streams_progressively_with_real_ffmpeg`（真实 ffmpeg：生成 12s HLS → 中继选 `Mode::Transcode` → HTTP GET 边读边验 TS 0x47 同步字节 ≥99%、分 ≥5 次到达、`finished`、`out_ms > 8000`）、`relay_transcodes_incompatible_source_with_real_ffmpeg`（真实 ffmpeg：MPEG-4 Part 2 源自动选 `Mode::Transcode` → libx264/AAC 输出可读 TS 至片尾）、`relay_starts_from_offset_with_real_ffmpeg`（真实 ffmpeg：`start_ms > 0` 经 `-ss` 起转、状态 `start_ms` 正确且输出为片源中段）。真实 ffmpeg 测试在 `bin/ffmpeg.exe` 不存在时自动跳过。
  - `gui::mod::tests`：`drop_history_removes_only_matching_item`（按 `(site, id)` 同时匹配才删除，其余保留顺序）；`cast_recent_moves_to_front_dedupes_and_caps`（最近投屏记录：已存在则移到最前、不重复、空键忽略、超 8 条只留最近 8 条）；`cast_devices_sorted_recent_first_then_scan_order`（设备列表按最近投屏记录重排：记录内按最近顺序排前、其余保持扫描顺序；无 UDN 回退控制地址；空记录顺序不变）；v0.3.14 新增 2 项——`resume_key_is_per_episode_and_tolerates_missing_id`（`resume_key_for`：按集区分、`detail_id` 为空 → `None`）、`cast_start_ms_uses_current_position`（`<2 秒` / 非法 → 0；毫秒取整；`dur>0` 时夹到 `(dur-1s)`；`dur=0` 不夹）；v0.3.15 新增 1 项——`window_geom_sanitizes_and_round_trips`（正常值原样通过；小于最小客户区夹到 960×600、超上限夹到 8000×6000；默认值 / NaN / INFINITY / 最小化坐标 -32000 → `None`；旧 `native.json` 无 `window` 字段 → `None`；默认 `NativeData` 序列化不含 `"window"`；带 `window` 的 JSON 序列化往返一致）；v0.3.16 新增 1 项——`info_url_rows_lists_source_and_cast_relay_addresses`（地址行：仅「播放地址」；与原始不同时加「原始地址」；兼容投屏中继在跑时在两者之间插入「转码地址」并 trim 首尾空白；中继地址为空不显示；未解析出地址给占位说明、只有原始地址时用它且不重复）；v0.3.20 新增 1 项——`close_request_returns_to_previous_page_only_in_player`（播放器里点窗口关闭按钮 → 只关闭播放器回到播放前的页面；非播放界面 → 正常退出）。
  - `gui::player::tests`（21 项）：v0.3.10 的 5 项——`ep_panel_anchors_above_bar_and_clamps_inside_screen`（浮窗底边贴控制条上方 10px、水平锚定选集按钮并夹在屏幕内）、`ep_panel_scrolls_only_when_rows_overflow`（剧集超过 7 行才出现滚动，滚动范围 = 内容高 - 可见网格高）、`ep_cursor_moves_in_grid_and_clamps`（6 列网格方向键移动：左右 ±1、上下 ±6、边界与末行不满夹住）、`ep_button_label_shows_progress_and_caps_width`（`选集 3/24` 文案，>999 集只显示「选集」）、`vod_button_list_merges_prev_next_into_episodes`（点播按钮列表把上一集 / 下一集合并为单个「选集」，单集时不出现；「片头」「片尾」紧跟「选集」之后、单集电影也有；直播列表不含，v0.3.12 扩展）；v0.3.11 的 3 项——`skip_action_skips_intro_only_once_per_episode`（片头内跳到片头后、已跳过不再跳、片头 0 / 短片（总长 ≤ 片头 + 5 秒）/ 非法时长不跳）、`skip_action_jumps_outro_only_with_next_episode`（到「总长 - 片尾」切下一集、未到不跳、最后一集无下一集不跳、已跳过不重复、片尾 0 / 短片不跳）、`skip_action_handles_intro_and_outro_together`（片头 + 片尾同时开启、片尾条件优先；v0.3.12 起追加由 `intro_mark_at / outro_mark_at` 生成的标记驱动判定）；`intro_and_outro_marks_from_playback_position`（v0.3.12 新增、v0.3.13 按新语义更新：`intro_mark_at`：非法 / 负数 → `None`、开头 1 秒内 → `None`（0.96 秒四舍五入到 1.0 → 记录）、1.0 秒起记录并四舍五入到 0.1 秒；`outro_mark_at`：总时长未知 → `None`、末尾 1 秒内 → `None`、`dur - pos` 四舍五入到 0.1 秒、pos 超出 dur 夹到 0；另断言 `btn_sub_label`：已记录显示 `mm:ss`（`Some(92.5)` → `01:32`；≥1 小时 `1:02:05`）、未记录 / 非标记按钮返回 `None`）；v0.3.14 新增 4 项——`pos_action_classifies_and_rounds_resume_position`（非法 / 负数 / `<3s` → `Skip`；`dur-pos<=3s` → `Clear`；其余 `Save` 四舍五入到 0.1 秒）、`info_rows_format_codecs_resolution_and_bitrates`（`info_tech_rows` 输出：视频编码 / 画面 / 音频编码 / 解码方式（软解 / 硬解 + hwdec）/ 码率，缺项省略；投屏中只给「状态」行）、`info_url_wraps_and_card_stays_on_screen`（`wrap_chars` 折行与超行尾 `…`；`info_card_height / info_card_rect` 在窗口与全屏下都落在屏幕内、卡片底边贴控制条上方）、`info_circle_does_not_overlap_control_buttons`（窗口 / 全屏：`layout_player_buttons` 的最后一个按钮右边界都落在 `INFO_RESERVE` 预留区内，信息圆位置不与按钮重叠）；v0.3.16 的 1 项——`info_url_rows_lists_source_and_cast_relay_addresses`（信息卡片地址行：仅「播放地址」；与原始不同时加「原始地址」；兼容投屏中继在跑时在两者之间插入「转码地址」并 trim 首尾空白；中继地址为空不显示；未解析出地址给占位说明、只有原始地址时用它且不重复）；v0.3.17 的 1 项——`cast_intro_start_only_skips_when_inside_intro_and_not_done`（`cast_intro_start`：0 / 1.5 秒在 3.0 秒片头内 → `Some(3.0)`；≥ 3.0 → `None`；`intro_done` → `None`；`intro = 0` / 负 `pos` / `NaN` → `None`；`dur = 8` 太短 → `None`；`dur = 0` 未知 → `Some(3.0)`）；v0.3.18 的 4 项——`bottom_bar_omits_episodes_cast_and_fullscreen`（点播底栏 = `Rew / PlayPause / Fwd / MarkIntro / MarkOutro / Close`，多线路 + 解析器时插 `Source / Reparse`；直播 = `PrevCh / PlayPause / NextCh / Close`；三类都不含 `Episodes / Cast / Fullscreen`）；`ep_chip_sits_next_to_title_and_stays_in_left_block`（无 `ep_label` 只有剧名；有入口时 `chip.left = 22 + 剧名宽 + 12`、中心 `bar_top + 44`、不越出左侧信息区；超长剧名截断后入口仍在区内；全屏入口中心 `bar_top + 46` 且可作浮窗锚点）；`info_card_carries_source_rows_moved_from_title_area`（点播来源行依次 `剧集 / 集名 / 站点 / 线路 / 解析 / 投屏` 且文案正确、空字段省略；直播 `频道 / 来源` + 投屏行）；`video_click_toggles_pause_only_on_press_inside_picture`（只有按下沿 + 画面内 + 播放中 + 无遮挡才触发；按住 / 抬起 / 点在控制条 / 光标未知 / 未起播 / 面板打开都不触发；控制条隐藏时整屏都算画面）。（删除 `vod_button_list_merges_prev_next_into_episodes`：该版断言底栏含「选集」按钮，与 v0.3.18 底栏改为剧名旁入口矛盾。）
  - v0.3.19 新增 6 项：`gui::player::tests`（3 项）——`fs_top_bar_shows_only_in_fullscreen_when_cursor_near_top`（全屏且光标 y ≤ 屏幕顶 + `FS_TOP_H` 才显示顶栏，非全屏 / 光标在画面中部 / 光标未知都不显示）；`pause_badge_only_when_local_playback_is_paused_and_clear`（仅本机 `Playing && paused` 且投屏面板 / 选集浮窗 / 信息卡片都未打开时为真；播放中 / 投屏中 / 非 Playing / 被遮挡均为假）；`ep_panel_quick_buttons_move_to_footer_next_to_bar`（`bottom - grid.bottom == EP_FOOT_H`、两按钮 80×30、间隔 8、左起 `panel.left + EP_PAD`、位于网格下方且在面板内）；`win::tests`（3 项）——`title_tip_texts_cover_cast_and_fullscreen_states`（「投屏 (C)」「投屏中 · 点击查看」「全屏 (F)」「退出全屏 (Esc)」四种文案）；`fs_icon_rect_sits_at_top_right_and_hides_when_too_narrow`（ppp 1.0 / 2.0 时右上角矩形尺寸 = 2 × 56 逻辑像素（v0.3.20 放大）+ 边距 12，太窄返回 `None`）；`pause_badge_pixels_are_transparent_outside_and_bright_in_center`（240×240 位图四角全透明，圆心 alpha ≥ 200 且 RGB ≥ 200，左侧深色圆底半透明）；v0.3.20 新增 1 项——`title_icon_glyph_is_large_enough_in_title_bar`（`title_icon_px(58) == 39`、`title_icon_px(48) == 33`，比原 0.46 明显大；`FS_ICON_BTN == 56`）。
- `--web` 回归：`scripts/e2e_check.py 19527 18601` → **passed=67 failed=0**（当前构建重跑）。
- 原生 GUI 实测（`--data-dir .tools/v32data`，mock 3 站 + 本地直播源 + `.tools/cast_mock.py` 假 DLNA 设备 + 真实局域网三星电视）：
  - 顶栏：无时钟，右上角月牙 / 太阳；左键切换 `dark ↔ light` 并写入 `native.json`；右键 → `theme = "system"` + toast「外观已设为跟随系统」；
  - 继续观看：点卡片 × 删 1 条 → 剩 2 条 + toast；悬停卡片按 `Delete` → 剩 1 条；点「清空」→ 历史为空 + 空态；每步核对 `native.json` 立即落盘；
  - 全屏：点「全屏」→ 窗口变 2880×1920 全屏、控制条 70px 显示于底部、按钮变「退出全屏」；光标移到画面中静止 3.4s → 控制条隐藏、画面铺满；移动鼠标 → 控制条重新出现；`Esc` → 回到 1280×720 窗口播放器（仍在播放，按钮变回「全屏」）；
  - 投屏：点「投屏」→ 面板先显示「正在搜索…」→ 2.6s 后列出「卧室盒子 / 客厅电视」（地址 · 型号）；鼠标点「连接所选」或 `↓ + Enter` 连接 → `cast_mock.log` 记录到 `POST /avt2`（或 `/avt1`）`SetAVTransportURI`（`CurrentURI` = `https://test-streams.mux.dev/x36xhzz/x36xhzz.m3u8`，`CurrentURIMetaData` 含 `dc:title` 与 `application/vnd.apple.mpegurl`）及 `Play`；界面切换为「正在投屏到 卧室盒子」+ toast「已投屏到 卧室盒子」+ 按钮「投屏中」+ 副标题 `· 投屏中：…`；
  - 投屏中：点「下一集」→ `2 / 2 集 · 第2集` 且 mock 日志新增一次 `SetAVTransportURI + Play`；点「投屏中」→ 面板显示「已投屏到：卧室盒子」、设备行绿色高亮 +「已投屏」、底部出现「断开投屏」；点「断开投屏」→ 日志 `Stop`、toast「已断开投屏」、关闭面板后本机从 00:00 继续播放；点「退出」→ 日志 `Stop`、回详情页、历史保存为第 2 集；
  - 直播投屏：直播播放中点「投屏」→ `Enter` 连接 → 日志 `SetAVTransportURI`（直播 m3u8）+ `Play`，点「暂停」→ toast「投屏中由电视控制播放；在「投屏」面板可断开投屏」；退出 → `Stop`；
  - 界面巡检（浅色 / 深色）：首页、详情、收藏夹、搜索、直播、设置、播放器（窗口 / 全屏）逐页截图；确认无时钟、右上角外观图标随主题切换、卡片阴影 / 圆角 / 悬停反馈正常；`--version` → `rustbox 0.3.3`。
  - **v0.3.3 投屏发现（真实局域网）**：`cargo test --release manual_lan_discover -- --ignored --nocapture` → `local_ipv4s = [172.16.234.21, 172.25.0.1, 192.168.56.1, 192.168.3.24]`，发现 2 台：`XU-Home`（172.16.234.1:2869 · Windows Digital Media Renderer）与 `[TV] UA65JU6800`（192.168.3.23:9197 · UA65JU6800 · control `http://192.168.3.23:9197/upnp/control/AVTransport1`），耗时 2.78s；
    GUI 点「投屏」→ 面板「发现 2 台设备」列出上述两台；点「重新搜索」→ 发现 4 台（另有 mock 的 卧室盒子 / 客厅电视 `127.0.0.1:18611`），`cast_mock.log` 记录 `M-SEARCH from ('192.168.3.24', …)` 证明按 WLAN 接口发出；点真实电视行 → toast「已投屏到 [TV] UA65JU6800」、按钮变「投屏中」、副标题 `· 投屏中：…`；点「投屏中」→ 面板「已投屏到：[TV] UA65JU6800」+ 该行绿底「已投屏」+ 底部「断开投屏」；点「断开投屏」→ toast「已断开投屏」、本机续播。
  - 对照（修复前）：同一台机器旧算法只用一个 `0.0.0.0:0` socket，只收到 VPN 段的 `XU-Home`，局域网三星电视 0 条（排查脚本实测：`0.0.0.0` socket 收 1 条，绑定 WLAN 地址的 socket 收 5 条含三星 `/dmr`）。
- **v0.3.4 老设备兼容投屏（真实旧电视 `[TV] UA65JU6800` 实测，`--data-dir .tools/v34data`，mock apple HLS 站 `http://127.0.0.1:18601`，`RUSTBOX_CAST_LOG=.tools/cast_dbg.log`）**：
  - 播放 Apple HLS 测试片（`x36xhzz`，10:34，H.264/AAC）→ 点「投屏」→ 面板出现设备列表与复选项「老设备兼容：本机转码后投屏（电视不支持 HLS 时勾选）」，底部提示随开关切换；勾选后 `native.json` 写入 `"cast_compat": true`，重启沿用；
  - 点 `[TV] UA65JU6800` → `dlna::play` 的 Stop → SetURI → 等状态 → Play 成功（**不再返回 701**），toast「已投屏到 [TV] UA65JU6800」，覆盖层「正在投屏到 [TV] UA65JU6800 / 本机封装 直拷 00:00 / 10:34 · 电视已连接，边转边播」；`ffmpeg.exe` 随投屏启动、断开即退出；
  - 调试日志：电视先发 2 次 `HEAD /cast/<token>.ts`（`getcontentFeatures.dlna.org: 1`）再发 `GET`（`transferMode.dlna.org: Streaming`）；首个 GET 接管预缓冲会话后持续写出（一次连续投屏写入 82.6MB / 297 块 / 91.6s，无中途断流）；`netstat` 可见 `192.168.3.24:<中继端口> ↔ 192.168.3.23:<临时端口> ESTABLISHED`；
  - 电视端只读查询 `GetTransportInfo / GetPositionInfo`：投屏后 `state=PLAYING`、`position 0:00:00 → 0:00:16.267 → 0:01:12.322`（持续播放 1 分 12 秒，位置随墙钟推进），`TrackURI` 为 `http://192.168.3.24:<端口>/cast/<token>.ts`；
  - 点「投屏中」→ 面板状态行「已投屏到：[TV] UA65JU6800 · 本机直拷 01:23 / 10:34」、设备行「已投屏」→ 点「断开投屏」：toast「已断开投屏」、`ffmpeg.exe` 退出、电视 `GetTransportInfo` 变为 `STOPPED`、本机继续播放；控制条副标题与覆盖层随状态刷新；
  - 排障记录：① 初始版本电视连上中继 1.2 秒即断、连 3 次都断（日志 `write_err=os error 10035`）→ 定位为 Windows accept 继承非阻塞模式，加 `prepare_conn` 修复后一次成功；② 修复前 `dlna::play` 旧流程两次返回 701 → 重写后成功；③ 本机 WLAN 为 Private 网络、`rustbox.exe` 无阻止规则，未弹防火墙提示即可入站；
  - **v0.3.4 修订（断流 / 拖动，真实旧电视 `[TV] UA65JU6800`，片源「广州风云」第 10 集 `dyttm3u8` 线路 46:10，`--data-dir .tools/v35data`，`RUSTBOX_CAST_LOG=.tools/cast_dbg6.log`）**：
    - 片源分析：HLS 692 分片、5 处 `#EXT-X-DISCONTINUITY`（0s / 298.32s / 317.39s / 1515.39s / 1532.85s）；74–78 分片（298–317s）是插播广告：正片 1920x800 25fps ~1–2Mbps，广告 1920x1080 30fps 2.7–3.1Mbps 且 PTS 重开、正片 PTS 跳至 299.7s。旧实现直拷 → 电视在 ~4:58–5:03 卡死断开（用户「播到快 6 分钟就断了」）。
    - 修复后投屏（`start_ms=0`、`mode=Transcode`、`fps=Some("25")`）：`wait_ready ok=true ms=4930 out_ms=4899` → 电视 `GET` 后 `PLAYING` 连续 122 秒（pos 0:00:06 → 0:01:40 → 0:02:02）无 `write_err`、无重连；初版 v0.3.4 同场景每 26–34 秒 `write_err … (os error 10060)` 重连一次。
    - 拖动进度：点进度条约 10.4% 处 → 日志 `cast_seek from=0ms to=289166ms` → `relay_start … start_ms=289166` → `wait_ready ok=true ms=7832 out_ms=9055` → 电视 `GET` 新 URL `PLAYING`；60 秒后电视 `pos=0:01:17`（片源位置 ≈ 06:06），已跨过 298.32s / 317.39s 两处不连续点持续播放、无 `write_err` / `auto_resume`；旧连接被 `shutdown_clients` 叫醒（`write_err … (os error 10054) written=29045116 chunks=10 after=114853ms superseded=false stopped=true`），不再有 20 秒写超时。界面显示「本机转码 <位置> / 46:10 · 电视已连接，边转边播」/ 右下角时间同步为片源位置。
    - 其它：自动续播在初版测试中触发并成功恢复过（`auto_resume try=1..2` → 电视重新 `PLAYING`）；本次修复后不再需要（不再误判断线）。
  - 回归：`cargo test --release` → **58 passed / 0 failed / 1 ignored**；`--web` e2e → **passed=67 failed=0**；`--version` → `rustbox 0.3.4`。
- **v0.3.6 投屏点击即时反馈 / 异步准备（原生 GUI 实测，`--data-dir .tools/v35data`，`RUSTBOX_CAST_LOG=.tools/cast_dbg8.log`，mock DLNA `.tools/cast_mock.py 18611`，`MOCK_DELAY=2`）**：
  - 点设备行即时选中：打开投屏面板（4 台设备，老设备兼容已开）→ 单击第 3 行「卧室盒子」，**0.9 秒**后截图：第 3 行黄框 + 深蓝填充 +「连接中…」、底部按钮灰显「连接中…」（`.tools/w6_imm.png`），播放器时间 `00:33 → 00:34` 正常推进；1 秒后再截图仍保持选中并可悬停（`.tools/w7_hover.png`）。日志：点击后约 5.6 秒后台才 `relay_start … start_ms=0`（修复前这 5.6 秒界面冻结），随后 `wait_ready ok=true ms=5272`，mock 依次收到 `Stop / SetAVTransportURI / GetTransportInfo / Play`（`POST /avt2` ×4）→ 「正在投屏到 卧室盒子」（`.tools/w8_connected.png`）；
  - 兼容投屏中拖进度不卡：点进度条约 54.8% 处 → `cast_seek to=1519801ms`，0.9 秒后界面时间已为 `25:19 / 46:10`（`.tools/w9_seek_imm.png`）；后台 4.3 秒后 `relay_start … start_ms=1519801`，`wait_ready ok=true` 后重新向 mock 下发 4 条 `POST /avt2`，覆盖层「本机转码 25:30 / 46:10」（`.tools/w11_seek_done.png`）；
  - 断开 / 普通投屏：「投屏中」→ 面板「已投屏到：卧室盒子 · 本机转码 25:19 / 46:10」→「断开投屏」→ toast + mock `Stop` + 本机从 00:00 续播、选中保持（`.tools/w13_stopped.png`）；取消勾选老设备兼容 → 单击第 4 行「客厅电视」→ 立刻黄框 +「连接中…」（`.tools/w15_plain_imm.png`）→ 约 8 秒后「正在投屏到 客厅电视」（4 条 `POST /avt1`，`.tools/w16_plain_done.png`）；
  - 回归：`cargo test --release` → **58 passed / 0 failed / 1 ignored**；`--version` → `rustbox 0.3.6`。
- **v0.3.5 进度条悬停 / GUI 子系统 / 图标 / 投屏列表选中（原生 GUI 实测，`--data-dir .tools/v35data`，`RUSTBOX_CAST_LOG=.tools/cast_dbg7.log`，mock DLNA `.tools/cast_mock.py 18611`，`MOCK_DELAY=2` 模拟慢电视）**：
  - 进度条悬停：播放「广州风云」第 10 集（46:10）窗口模式，鼠标移到进度条左段 `(300, 707)` → 气泡显示「10:24」、右上角标签 `10:24 / 46:10`（`.tools/v4.png`）；移到右段 `(900, 708)` → 气泡「32:49」、标签 `32:49 / 46:10`（`.tools/v5.png`）；鼠标在条上时轨道变粗、拖柄放大；
  - 双击不弹黑窗 + 终端输出：release 产物 PE 头 `Subsystem = 2 (WINDOWS_GUI)`、含 `.rsrc` 节 0x6034 字节、`ExtractIconExW` 图标组数 = 1；从 Git Bash 启动 `./target/release/rustbox.exe --version` 打印 `rustbox 0.3.5`（`attach_parent_console` 生效）；`assets/rustbox_preview.png` 为黄色圆角方块 + 白色播放三角；
  - 投屏列表选中（4 台设备：`XU-Home` / `[TV] UA65JU6800` / `卧室盒子`(mock) / `客厅电视`(mock)）：打开面板默认高亮第 1 行（`XU-Home`，黄框）→ 单击第 3 行「卧室盒子」→ 连接成功，覆盖层「正在投屏到 卧室盒子」，`cast_mock.log` 收到 `POST /avt2`（`.tools/v10_cast_now.png`）；点「投屏中」重开面板 → 第 3 行保持绿色「已投屏」，状态行「已投屏到：卧室盒子 · 本机转码 00:19 / 46:10」（`.tools/v13_modal_cast.png`，选中项不再归零到第一行）→ 单击第 4 行「客厅电视」立即截图：第 4 行 `accent` 2px 描边 + 深蓝填充 + 右侧「连接中…」、底部按钮变灰「连接中…」，第 3 行同时保留「已投屏」绿标（`.tools/v15_connecting2.png`）→ 约 8 秒后切换成功「正在投屏到 客厅电视」，`cast_mock.log` 新增 4 条 `POST /avt1`（`.tools/v16_cast_ok.png`）；
  - 回归：`cargo test --release` → **58 passed / 0 failed / 1 ignored**；`--version` → `rustbox 0.3.5`。
- **v0.3.7 窗口 / 任务栏图标与 exe 同源（原生 GUI 实测，`--data-dir .tools/v35data`，工具 `.tools/icon_check.py <pid> <exe>`）**：
  - 修复前（仅 `with_icon` 预览图）：`WM_GETICON small=0x522a0dc3 big=0x72470bf9`，与类句柄不同；32px 渲染为 256px 预览图的缩糊版（`diff_s 3706` / `diff_b 2951`）。
  - 修复后（每帧 `ensure_window_icon`）：`WM_GETICON small=big=class` 三个句柄相同（实测 small/big 均为 `0x2dd916d9` / `0x22cf0225` 对类句柄一致）；`LoadImageW` 从 exe `RT_GROUP_ICON` id 1 取档：`SM_CXSMICON 32 SM_CXICON 64`；`big(64) == exe icon(64): True`（`diff_b 0`，opaque 3653 = 3653）；`small(32)` 与从 exe 文件按 32px 加载的参考渲染存在细微像素差（`diff_s 3860`，opaque 1808 vs 1832），但并排 4 倍放大目检视觉一致（`.tools/ic_compare2.png`：exe 32 / 窗口 32 / exe 64 / 窗口 64）。图标资源本身含 9 档（16 / 20 / 24 / 32 / 40 / 48 / 64 / 128 / 256）。
  - 标题栏左上角截图 `.tools/titlebar.png` 与任务栏截图 `.tools/taskbar.png`：均为黄底白色圆角播放图标，与资源管理器 exe 图标一致。`--version` → `rustbox 0.3.7`。
  - 回归：`cargo test --release` → **58 passed / 0 failed / 1 ignored**。
- **v0.3.13 片头 / 片尾：右键清除 + 按钮内小字显示偏移量（原生 GUI 实测，`--data-dir .tools/v313data`（新数据目录），`.tools/ep_mock.py 18641`：60 集「选集测试剧」+ 1 集「单集电影」，20 秒彩条测试片）**：
  - 窗口播放「选集测试剧」第 1 集（暂停），拖到 `00:00:03.000` 左键点「片头」→ toast「片头偏移已记录：00:03（本片每集自动跳过片头）」，按钮变为两行：主文字「片头」+ 下方小字 `00:03`、激活描边，`native.json` 写 `"skip_marks": {"mockep|1": {"intro": 3.0}}`（`.tools/v313_mark_intro.png`，放大 `.tools/v313_win_crop.png`）；
  - 拖到 `00:00:14.467` 左键点「片尾」→ toast「片尾偏移已记录：距结尾 00:05（本片每集自动跳过片尾）」，两个按钮都显示小字 `00:03` / `00:05`（`.tools/v313_mark_outro.png`）；全屏控制条（按钮高 34px）同样两行显示（`.tools/v313_fs2.png`，放大 `.tools/v313_fs_crop.png`）；
  - 右键「片头」→ toast「已清除本片片头偏移」、按钮恢复单行常态、`native.json` 只剩 `"outro": 5.5`（`.tools/v313_rclick_intro.png`）；右键「片尾」→ toast「已清除本片片尾偏移」、`skip_marks` 变 `{}`（`.tools/v313_rclick_outro.png`）；再右键一次 → toast「本片尚未设置片尾偏移」（`.tools/v313_rclick_outro_again.png`）；
  - 开头 1 秒内左键点「片头」（画面时间码 `00:00:00.067`）→ toast「当前位置太靠前，无法记录片头偏移（先拖到片头结束后再点）」，`skip_marks` 保持为空（`.tools/v313_too_early.png`）；
  - 重新记录 `intro 3.0 / outro 5.5` 后恢复播放：越过 14.5 秒自动切到第 2 集（mock 日志 `13:01:03 GET /ep/2.mp4`），起播自动跳到 00:03 并 toast「已自动跳过片头 00:03」（`.tools/v313_auto_next.png`：2 / 60 集 · 00:05 / 00:20，按钮仍显示 `00:03` / `00:05`）；
  - 回归：`cargo test --release` → **69 passed / 0 failed / 1 ignored**（`intro_and_outro_marks_from_playback_position` 按新语义更新并加 `btn_sub_label` 断言）；`--version` → `rustbox 0.3.13`。
- **v0.3.12 片头 / 片尾偏移标记（原生 GUI 实测，`--data-dir .tools/v312data`（新数据目录，空历史），`.tools/ep_mock.py 18641`：60 集「选集测试剧」+ 1 集「单集电影」，20 秒彩条测试片）**：
  - 设置页只剩 当前配置 / 外观 / 加载新配置 / 频道列表 / 页脚（`RustBox v0.3.12`），v0.3.11 的「播放 · 自动跳过片头片尾」卡片已消失（`.tools/v312_settings.png`）；
  - 播放「选集测试剧」第 1 集：控制条为 `« 10 秒 · 暂停 · 10 秒 » · 选集 1/60 · 片头 · 片尾 · 投屏 · 全屏 · 退出`（`.tools/v312_play1.png`）；没有全局设置时起播不跳片头；
  - 暂停并拖到 `00:00:03.000` 点「片头」→ toast「片头偏移已记录：00:03（本片每集自动跳过片头）」，按钮变激活态，`native.json` 立即写入 `"skip_marks": {"mockep|1": {"intro": 3.0}}`（`.tools/v312_mark_intro.png`）；
  - 拖到 `00:00:14.467` 点「片尾」→ toast「片尾偏移已记录：距结尾 00:05（本片每集自动跳过片尾）」，`skip_marks` 变为 `{"intro": 3.0, "outro": 5.5}`（`.tools/v312_mark_outro.png`）；
  - 恢复播放：越过 14.5 秒自动切下一集（mock 日志 `12:31:11 GET /ep/3.mp4`），第 3 集起播自动跳到 00:03 并 toast「已自动跳过片头 00:03」（`.tools/v312_auto_next.png`：3 / 60 集 · 00:05 / 00:20）；
  - 清除：第 4 集暂停在 `00:00:00.133` 点「片头」→ toast「已清除本片片头偏移」、按钮恢复常态、`native.json` 只剩 `"outro": 5.5`（`.tools/v312_clear_intro.png`）；重进第 4 集从 `00:00:00.733` 正常开始播放、不再跳到 00:03（`.tools/v312_ep4_from0.png`）；
  - 单集电影控制条同样有「片头」「片尾」（`« 10 秒 · 暂停 · 10 秒 » · 片头 · 片尾 · 投屏 · 全屏 · 退出`，无「选集」，`.tools/v312_single_play.png`）；全屏控制条同样有（`.tools/v312_fs2.png`）；
  - 回归：`cargo test --release` → **69 passed / 0 failed / 1 ignored**（新增 `intro_and_outro_marks_from_playback_position`）；`--version` → `rustbox 0.3.12`。（注：该版的「开头 / 结尾 1 秒内再点 = 清除」在 v0.3.13 已改为右键清除。）
- **v0.3.11 自动跳过片头片尾（原生 GUI 实测，`--data-dir .tools/v311data`（新数据目录，空历史），`.tools/ep_mock.py 18641`：60 集「选集测试剧」+ 1 集「单集电影」，20 秒彩条测试片）**（v0.3.12 起该设置页卡片已移除，实测记录保留）：
  - 设置页新增卡片「播放 · 自动跳过片头片尾」（`.tools/v311_settings2.png`）：两行「片头」「片尾」各为 `-` 按钮 / 当前值框（初始「关闭」）/ `+` 按钮 / 预设 `30 秒` `60 秒` `90 秒` `120 秒`；点 `+` 各一次 → 两行显示 `5 秒`（`.tools/v311_settings3.png`），`native.json` 立即写入 `"skip_intro": 5, "skip_outro": 5`；
  - 播放「选集测试剧」第 1 集：起播后自动跳到 00:05 并弹出 toast「已自动跳过片头 5 秒」，右上角时间 `00:06 / 00:20`、画面时间码 `00:00:06.800`（`.tools/v311_play_intro.png`）；mock 日志仅 `GET /ep/1.mp4`；
  - 片尾自动切集：播放到 00:15（20 - 5）自动切下一集；mock 日志 `12:15:59 /ep/1.mp4` → `12:16:09 /ep/2.mp4` → `12:16:20 /ep/3.mp4` → `12:16:30 /ep/4.mp4`（间隔 10–11 秒 = 20 秒片长 − 片头 5 − 片尾 5），每集重新跳到 00:05（`.tools/v311_play_outro.png` 为第 3 集 00:07 / 00:20，toast「已自动跳过片头 5 秒」）；「继续观看」同步显示「看到第 5 集」；
  - 手动拖回片头不重复跳：播放中点进度条起点附近 → 画面时间码 `00:00:02.400`，停留 1.6 秒后仍在 00:02（未被再次跳到 00:05，`.tools/v311_manual_seek_back.png`）；
  - 单集电影（没有下一集）：开播仍自动跳过片头 5 秒，播过 00:15 后**不切集**，到 00:16 / 00:20 仍在正常播放，mock 日志仅 1 次 `GET /ep/1.mp4`（`.tools/v311_single_play.png`）；
  - 回归：`cargo test --release` → **68 passed / 0 failed / 1 ignored**（新增 3 项 `skip_action_*`）；`--version` → `rustbox 0.3.11`。
- **v0.3.10 选集入口与悬停浮窗（原生 GUI 实测，`--data-dir .tools/v310data`，本地 mock 站点 `.tools/ep_mock.py` 端口 18641：60 集「选集测试剧」+ 1 集「单集电影」，片源 `.tools/ep_test.mp4` 20 秒彩条）**：
  - 入口：详情页「选集测试剧」→ 播放第 1 集 → 底栏按钮为 `« 10 秒 · 暂停 · 10 秒 » · 选集 1/60 · 投屏 · 全屏 · 退出`（无独立的上一集 / 下一集按钮）；鼠标移到「选集 1/60」→ 浮窗在控制条上方展开（`.tools/v310_panel_hover.png`）：标题「选集」「第 1 / 60 集」「正在播放：第01集」、右侧「上一集」（禁用灰）/「下一集」（可用）、6 列网格 1–24 集、第 1 集橙色、底部提示含「滚轮滚动列表」；
  - 点第 5 集 chip → mock 日志 `GET /ep/5.mp4`，浮窗收起、按钮变「选集 5/60」；再悬停 → 头部「第 5 / 60 集」「正在播放：第05集」、第 5 集橙色（`.tools/v310_panel2.png`、`.tools/v310_after_pick5.png`）；
  - `PageDown` → `GET /ep/6.mp4`（`v310_pgdn.png`）；点头部「下一集」→ 切到下一集并继续自动连播（`v310_nextbtn.png`）；点按钮固定展开 → 移开鼠标 1 秒后仍保持（`v310_pinned.png`）；网格上滚轮滚动 → 列表滚到后面的剧集（`v310_scrolled.png`）；
  - 键盘（固定展开、暂停后测）：方向键移动光标环（`v310_kbd_right.png` / `v310_kbd_down.png` / `v310_kbd_down2.png`），`Enter` 切到光标集（`v310_kbd_pick_before.png` / `v310_kbd_pick_after.png`，mock 收到对应 `/ep/<n>.mp4`）；鼠标悬停到 chip 后光标环消失；
  - 收起：再点按钮 → 浮窗收起（`v310_toggle_close.png`）；指针停在按钮上不重开，移开再悬停 → 重新展开（`v310_rehover.png`）；再次点击固定 → 移开保持（`v310_b_pinned2.png`）；
  - `Esc`（固定展开时）→ 只收起浮窗、播放继续（`.tools/esc_after.png` 画面区仍为彩条）；点画面空白（不在浮窗 / 按钮内）→ 浮窗收起（`.tools/out_after.png`）；
  - 全屏：按 `F` 进全屏，控制条 70px 布局按钮「选集 X/60」；悬停展开 7 行高浮窗（19–60 集，右侧细滚动条，当前集橙色，`.tools/v310_fs2_small.png`）；`Esc` 第一次关浮窗、第二次退全屏（窗口回到 1280×720 仍播放）、第三次关播放器回详情页（`.tools/v310_after_fs_exit.png` / `.tools/v310_back_detail.png`）；
  - 单集电影：详情页「单集电影」→ 播放 → 底栏按钮为 `« 10 秒 · 暂停 · 10 秒 » · 投屏 · 全屏 · 退出`，**没有「选集」入口**（`.tools/v310_single_play.png`）；
  - 键盘焦点进按钮条（`↑` 后 `→` 到「选集」按钮显示焦点环）→ `Enter` 打开浮窗（`.tools/kb_focus.png` / `.tools/kb_enter.png`，标题「第 X / 60 集」、光标环在当前集）；
  - 最终二进制复测（去掉调试代码重建后的 `bin/rustbox.exe` 候选产物）：播放到第 48 集，悬停选集按钮 → 浮窗 7 行 19–60 集、第 48 集橙、上一集 / 下一集可用、头部「第 48 / 60 集」、控制条按钮激活态（`.tools/final_hover.png`）；
  - 回归：`cargo test --release` → **65 passed / 0 failed / 1 ignored**（新增 5 项 `gui::player::tests`）；`--version` → `rustbox 0.3.10`。
- **v0.3.9 标题栏跟随主题（含播放界面）+ 控件融合（原生 GUI 实测，`--data-dir .tools/v38data`，整窗截图 `.tools/win_shot.py` 采样标题栏中部像素）**：
  - 浅色主页面：窗口标题栏底色采样 `(253,254,255)` = `LIGHT_PAL.panel`，与 egui 顶栏同色无缝；exe 图标 / 标题文字 / 最小化最大化关闭按钮正常（`.tools/v39_light_home.png`）；顶栏搜索条已是「放大镜 + 输入框 + 内嵌搜索按钮」一张圆角输入条；左侧筛选框为淡冷灰填充；设置页「加载新配置」为一张圆角输入条内嵌「加载」按钮（`.tools/v39_settings_light.png`）。
  - 点右上角外观按钮切深色：标题栏底色采样 `(14,18,28)` = `DARK_PAL.panel`，与深色顶栏连成一体，标题文字与按钮变亮色（`.tools/v39_dark_home.png`、`.tools/v39_settings_dark.png`）；无需重启，下一帧即换色。
  - 浅色主题下进入播放界面：标题栏底色采样 `(0,0,0)`，与黑色视频区无缝，不再出现浅色标题栏（`.tools/v39_player_light_theme.png`）；按 `Esc` 退出播放器后标题栏恢复 `(253,254,255)` 浅色（`.tools/v39_after_player.png`）；设置页切深色时标题栏同样为 `(14,18,28)`。
  - 搜索框聚焦：整条输入条画 `accent` 描边（含内嵌按钮），光标显示正常（`.tools/v39_search_dark.png`）。
  - 回归：`cargo test --release` → **60 passed / 0 failed / 1 ignored**；`--version` → `rustbox 0.3.9`。
- **v0.3.8 最近投屏排序 / 老设备兼容默认不勾选并记住（原生 GUI 实测，`--data-dir .tools/v38data`，mock DLNA `.tools/cast_mock.py 18611`（`MOCK_DELAY=0`）+ 真实局域网设备 `XU-Home` / `[TV] UA65JU6800`，片源「广州风云」第 10 集）**：
  - 默认不勾选：新数据目录（`native.json` 无 `cast_compat` / `cast_recent`）启动 → 打开投屏面板：4 台设备（按扫描顺序 `XU-Home` / `[TV] UA65JU6800` / `卧室盒子` / `客厅电视`），「老设备兼容」复选框**未勾选**，底部提示为未开启文案（`.tools/v38_cast1.png`）；
  - 投屏后最近置顶：不勾选老设备兼容，点第 4 行「客厅电视」→ 直接投屏成功（`cast_mock.log` 收到 `POST /avt1` 的 `Stop / SetAVTransportURI / GetTransportInfo / Play`，界面「正在投屏到 客厅电视」，`.tools/v38_cast2.png`）；`native.json` 立即写入 `"cast_recent": ["udn:uuid:mock-tv-0001"]`；点「投屏中」重开面板 → **「客厅电视」排到第 1 行**并绿底「已投屏」，其后 `XU-Home` / `[TV] UA65JU6800` / `卧室盒子` 保持扫描顺序（`.tools/v38_cast3.png`）；
  - 勾选记住：点复选框 → 立即变黄底对勾 + 底部提示变为已开启文案（`.tools/v38_cast4.png`），`native.json` 写入 `"cast_compat": true`；结束进程后同一数据目录重启 → 打开面板：「客厅电视」仍在第 1 行且被选中（黄框），**复选框仍为勾选**（`.tools/v38_restart.png`）；
  - 取消也记住 + 再次投屏置顶：在面板里取消勾选（`cast_compat: false`）→ 此时顺序为 客厅电视 / XU-Home / [TV] UA65JU6800 / 卧室盒子，点第 4 行「卧室盒子」→ 投屏成功（`POST /avt2`）；`native.json` `"cast_recent": ["udn:uuid:mock-box-0002", "udn:uuid:mock-tv-0001"]`、`cast_compat: false`；点「投屏中」重开面板 → 顺序为 **卧室盒子（绿底已投屏）→ 客厅电视 → XU-Home → [TV] UA65JU6800**，复选框未勾选（`.tools/v38_cast5.png`）；
  - 回归：`cargo test --release` → **60 passed / 0 failed / 1 ignored**（新增 2 项单测）；`--version` → `rustbox 0.3.8`。

- **v0.3.17 投屏中自动跳片头片尾（原生 GUI 实测，`.tools/v317data`（`cast_compat: true`、`skip_marks {"mockep|1": {"intro": 3.0, "outro": 5.0}}`、`cast_recent` 把两台 mock 设备置顶）+ `.tools/ep_mock.py 18641`（60 集「选集测试剧」，20 秒彩条测试片）+ `.tools/cast_mock.py 18611` 假 DLNA 两台（「客厅电视 / 卧室盒子」）+ 新写的 `.tools/tv_pull.py`（假电视：盯 mock 日志里最新的 `http://…/cast/<token>.ts` 地址，发慢速长连接 GET——每 4096 字节睡 0.5 秒——让中继认可电视已连上并保持，从而 `poll_cast_relay` 开始计 `pos_t0`（电视位置估算））；`.tools/drive_v317_cast.py` 驱动：首页卡片 (390,400) →「立即播放」(327,535) → 等 1.6 秒 → 点「投屏」(998,672) → 点面板第 1 行 (641,272) mock「客厅电视」→ 定时截图）**：
  - 第 1 集播到约 9.4 秒时点投屏：中继日志 `relay_start url=http://172.16.234.21:56702/cast/8feb06d9f89394a7.ts mode=Copy live=false dur_ms=20000 start_ms=9400`（从当前进度接着转）；
  - 电视连上后播到约 15.6 秒（9.4 + 6.2）自动跳片尾切第 2 集：中继日志新会话 `relay_start ... start_ms=3000`（片头 3.0 秒之后起转），界面显示「3 / 60 集 · 第03集」、toast「已自动跳过片头 00:03」、底栏按钮小字 `片头 00:03` / `片尾 00:05`（`.tools/v317_cast_ep2.png`）；
  - 每集约 12 秒（3.0 → 15.0 到片尾点）自动切下一集：中继再两次 `relay_start ... start_ms=3000`，截图「4 / 60 集 · 第04集」（`.tools/v317_cast_ep3.png`）；cast_mock 日志 SOAP 四组：15:02:17（首次投屏）/ 15:02:24 / 15:02:37 / 15:02:49，每组 `Stop / SetAVTransportURI / GetTransportInfo / Play`；
  - 回归：`cargo test --release` → **78 passed / 0 failed / 1 ignored**；`--version` → `rustbox 0.3.17`。
- **v0.3.20 标题栏图标放大 / 播放界面关闭窗口回到上一页（原生 GUI 实测，`.tools/v320data`（从 v315data 复制 `config_cache.json` / `source.json`，`native.json` 新写：`cast_compat: false`、`skip_marks` / `resume` 空、窗口 1280×720@(40,30)）+ `.tools/ep_mock.py 18641`（60 集「选集测试剧」，20 秒彩条测试片）；`.tools/drive_v320.py` 驱动：进播放器 → 整窗 / 客户区截图 → 悬停投屏图标看提示 → 播放约 6.7 秒时 `PostMessageW(WM_CLOSE)`（等价点窗口右上角 × / Alt+F4）→ 截图详情页并核对 `native.json` → 再次进播放器按 `F` 全屏、鼠标移到顶部截图 → 全屏中 `WM_CLOSE` → 回详情页并核对窗口尺寸 → 详情页 `WM_CLOSE` 退出应用）**：
  - 窗口标题栏图标放大：`RustBoxTitleIcons` 覆盖窗 `(2183,30,2357,88)` = 174×58 物理像素（每格 87；v0.3.19 为 146×58 / 每格 73），整窗截图 `v320_play_full.png` 中「投屏」「全屏」两个图标明显更大更亮；悬停投屏图标 → `RustBoxTitleTip` `(2157,100,2296,156)` 仍居中在放大后的图标下方，文案「投屏 (C)」（`v320_tip_cast.png`）；
  - 播放界面关闭按钮回上一页：播放约 6.7 秒时 `WM_CLOSE` → 1.5 秒后进程仍存活（`alive = True`）、覆盖窗 `(2183,30,2357,88)` 可见性变 `False`、窗口停在进入播放器前的详情页（`v320_after_close_client.png`：详情页剧集网格 + toast「已记住播放进度 00:06」），`native.json` 写入 `resume {"mockep|1|0": {"pos": 6.7, "dur": 20.0}}`、窗口几何 `1280×720@(20,15)` 正常落盘；
  - 全屏图标放大与全屏关闭：再次进播放器按 `F` 全屏（2880×1920），鼠标移到顶部 `(640,8)` → 覆盖窗 `(2632,0,2856,96)` = 224×96（每格 112；v0.3.19 为 192×96），`v320_fs_topbar.png` 顶栏 48px + 右上角放大后的「投屏」「退出全屏」图标；全屏中 `WM_CLOSE` → 进程存活、窗口恢复 `(40,30,2626,1541)`（1280×720 窗口模式）、覆盖窗隐藏，回到详情页（`v320_after_fs_close_full.png`）；
  - 详情页（非播放界面）`WM_CLOSE` → 应用正常退出，exit code 0；
  - 回归：`cargo test --release` → **89 passed / 0 failed / 1 ignored**；`cargo build --release` 无错误；`--version` → `rustbox 0.3.20`。
- **v0.3.19 标题栏提示 / 全屏顶栏 / 暂停大浮标 / 选集底部上下集（原生 GUI 实测，`.tools/v319data`（从 v315data 复制 `config_cache.json` / `source.json`，`native.json` 新写：`cast_compat: false`、`skip_marks` 空、`resume` 空、窗口 1280×720@(40,30)）+ `.tools/ep_mock.py 18641`（60 集「选集测试剧」，20 秒彩条测试片）；`.tools/drive_v319.py` 驱动：进播放器 → 整窗截图 → 悬停标题栏两个图标 → 点画面暂停 → 点浮标恢复 → 悬停 / 点击选集入口 → 点底部「下一集」「上一集」→ 点画面收起 → 点标题栏全屏图标 → 鼠标移中间 / 移到顶部 → 悬停退出全屏图标 → 全屏点投屏图标 → `Esc` → 全屏点退出全屏图标；窗口 1280×720 逻辑 = 2560×1440 物理，全屏 2880×1920）**：
  - 悬停提示：鼠标移到投屏图标 → 下方弹出深色圆角提示「投屏 (C)」（`RustBoxTitleTip` 可见 `(2178,100,2317,156)`，`v319_tip_cast.png`）；移到全屏图标 → 「全屏 (F)」（`(2252,100,2388,156)`，`v319_tip_full.png`）；移开后提示隐藏；
  - 暂停大浮标：点画面 (640,300) → 暂停、底栏按钮变「播放」，画面正中出现直径约 272 物理像素的圆形浮标（深色半透明圆底 + 浅色圆环 + 白色播放三角，`RustBoxPauseBadge` 可见 `(1197,580,1469,852)`，`v319_paused_client.png` 四角无黑框 → 真 alpha 透明）；点浮标中心 (1333,716) → 恢复播放、浮标隐藏（`v319_resumed.png`）；
  - 选集浮窗底部按钮：悬停选集入口 → 浮窗头部只显示「选集 · 第 1 / 60 集 · 正在播放：第01集」，底部左侧「上一集」「下一集」两按钮、右侧小字提示（`v319_ep_panel.png`）；点击入口固定展开（`v319_ep_pinned.png`）；点底部「下一集」(160,594) → 第 2 / 60 集、第02集高亮、浮窗保持展开、底栏入口变「选集 2/60」（`v319_ep_next.png`）；点「上一集」(72,594) → 回第 1 集（`v319_ep_prev.png`）；点画面 (900,300) → 浮窗收起（`v319_ep_closed.png`）；
  - 全屏顶栏 / 退出全屏：点标题栏全屏图标 → 全屏 2880×1920，覆盖窗出现在屏幕右上角 `(2664,0,2856,96)`（`v319_fs_topbar.png`：顶部 48px 纯黑顶栏 + 左侧剧名 + 右上角两图标，右为四角向内的「退出全屏」）；鼠标移到画面中间 (640,360) → 顶栏与图标隐藏、视频铺满整屏（`v319_fs_plain_client.png`）；移回顶部 (640,8) → 顶栏与图标重新出现（`v319_fs_reveal.png`）；悬停右图标 → 提示「退出全屏 (Esc)」（`v319_fs_tip_exit.png`）；全屏点左图标 (2712,48) → 投屏面板打开（`v319_fs_cast.png`），`Esc` 关闭；再到顶部点右图标 (2808,48) → 退出全屏，窗口回 `(40,30,2626,1541)`、覆盖窗回 `(2211,30,2357,88)`（`v319_unfull.png`）；
  - 回归：`cargo test --release` → **87 passed / 0 failed / 1 ignored**；`cargo build --release` 无错误；`--version` → `rustbox 0.3.19`。
- **v0.3.18 播放界面优化（原生 GUI 实测，`.tools/v318data`（新目录：`skip_marks` 空、`resume` 空、`cast_compat: false`）+ `.tools/ep_mock.py 18641`（60 集「选集测试剧」，20 秒彩条测试片）；`.tools/drive_v318_play.py` 驱动：首页卡片 (390,400) →「立即播放」(327,535) → 等 2.8 秒 → 整窗截图（标题栏 + 客户区）→ 悬停 / 点击剧名旁选集入口 → 点画面 → 悬停「i」→ 点标题栏两个图标 → 键盘 `Esc` / `C`；`.tools/drive_v318_dbg2.py` 另用 `keybd_event`（带扫描码 + 前台窗口）复核 `C` / `F` / `Esc` / `Space`）**：
  - 整窗截图 `v318_play_full.png`（2586×1511 物理像素，200% 缩放）：标题栏纯黑，右侧系统「最小化」左边出现两个自绘图标（投屏 = 屏幕框 + 信号弧，全屏 = 四角折线），`RustBoxTitleIcons` 覆盖窗 `GetWindowRect = (2211,30,2357,88)`、`IsWindowVisible = true`；客户区底栏 `选集测试剧  [选集 1/60]  « 10 秒  暂停  10 秒 »  片头  片尾  退出  …  ⓘ`，剧名底下的副标题行已消失，底栏没有「选集 / 投屏 / 全屏」按钮；
  - 剧名旁「选集 1/60」：悬停 (166,672) → 浮窗在入口上方展开（6 列网格，第 01 集高亮，`v318_ep_hover.png`）；点击入口 → 固定展开（`v318_ep_pinned.png`）；点画面 (640,300) → 浮窗收起且**不暂停**（`v318_ep_closed.png`，时间照走、按钮仍「暂停」）；
  - 画面点击暂停 / 播放：点画面 (640,300) → 底栏按钮变「播放」、时间停住（`v318_paused.png`）；再点 → 恢复「暂停」继续播（`v318_resumed.png`）；
  - 视频信息卡片：悬停「i」(1250,672) → 卡片依次显示 `剧集 第 1 / 60 集`、`集名 第01集`、`站点 本地测试站`、`线路 直链`、`视频编码 …`、`画面 320 × 180 · 15 fps`、`音频编码 …`、`解码方式 硬件解码（d3d11va）`、`码率 …`、`播放地址 http://127.0.0.1:18641/ep/1.mp4`（`v318_info.png`）；
  - 标题栏图标：点左侧图标 (2247,59) → 投屏面板弹出（`v318_cast_panel.png`），`Esc` 关闭后仍在播放（`v318_cast_closed.png`）；点右侧图标 (2320,59) → 进入全屏（2880×1920，控制条 70px 全屏样式无投屏 / 全屏按钮，`v318_fullscreen.png`），期间覆盖窗 `IsWindowVisible = false`（图标隐藏）；`Esc` → 退回 1280×720 窗口继续播放（`v318_unfull.png`，`RustBoxTitleIcons` 窗口矩形恢复 `(2211,30,2357,88)`、可见）；`C` → 投屏面板打开（`v318_cast_key.png`），`Esc` 关闭（`v318_cast_key_closed.png`）；
  - 回归：`cargo test --release` → **81 passed / 0 failed / 1 ignored**；`cargo build --release` 无错误；`--version` → `rustbox 0.3.18`。
- **v0.3.16 信息卡片投屏时加显「转码地址」（原生 GUI 实测，`.tools/v316data` / `.tools/v316normal` + `.tools/ep_mock.py 18641`（20 秒彩条测试片）+ `.tools/cast_mock.py 18611` 假 DLNA 两台「客厅电视 / 卧室盒子」（`.tools/drive_v316_cast.py` 驱动：首页卡片 →「立即播放」→「投屏」→ 点 mock 设备行 → 悬停信息圆））**：
  - 老设备兼容投屏（`cast_compat: true`）到 mock「客厅电视」（中继 `本机封装 00:20 / 00:20 · 转码完成，等待电视连接…`）→ 悬停信息圆，卡片：「状态 投屏中：由电视播放，本机不解码」「播放地址 `http://127.0.0.1:18641/ep/1.mp4`」「转码地址 `http://172.16.234.21:53524/cast/91f38f07dab36a85.ts`」（`.tools/v316_compat_cast_info.png`）；mock 日志 `14:53:09 SetAVTransportURI` 的 `<CurrentURI>http://172.16.234.21:53524/cast/91f38f07dab36a85.ts</CurrentURI>` 与卡片上的转码地址一字不差（`cast_mock_v316c.log`）；
  - 普通投屏（`cast_compat: false`）到同一 mock → 卡片只有「状态 投屏中：由电视播放，本机不解码」「播放地址 `http://127.0.0.1:18641/ep/1.mp4`」，没有「转码地址」行（`.tools/v316_normal_cast_info.png`）；
  - 回归：`cargo test --release` → **77 passed / 0 failed / 1 ignored**；`--version` → `rustbox 0.3.16`。
- **v0.3.15 窗口大小与位置记忆（原生 GUI 实测，`--data-dir .tools/v315data`（新数据目录：从 v314data 复制 `config_cache.json` / `source.json`，`native.json` 全新无 `window`），`.tools/test_geom_v315.py` 驱动 `target/release/rustbox.exe`，用 `GetWindowRect / GetClientRect / IsZoomed` 读窗口并核对 `native.json`；屏幕 2880×1920、本机缩放 200%（逻辑点 × 2 = 物理像素））**：
  - 默认（无 `window` 记录）：启动窗口 `outer = (49, 49) 2586×1511`、`client = 2560×1440`（= 1280×720 逻辑 × 2，系统默认位置）；约 1.8 秒后 `native.json` 自动补上 `"window": {"w": 1280.0, "h": 720.0, "x": 24.5, "y": 24.5, "max": false}`；
  - 挪到 `(160, 120)` 并缩放到 `2300×1400`（物理）关闭 → 重开 `outer = (160, 120, 2300, 1400)`、`client = (2274, 1329)`、`max = False`，完全还原；
  - 最大化后关闭 → `native.window = {"w": 1137.0, "h": 664.5, "x": 80.0, "y": 60.0, "max": true}`（保留最后一次正常几何）；重开即最大化（`IsZoomed True`，`outer = (-13, -13, 2906, 1850)`）；取消最大化 → 回到 `(160, 120, 2300, 1400)`、`max = False`；
  - 把保存坐标改到屏幕外 `(5000, 3000)`、尺寸 `1000×650` → 启动后窗口自动挪到主显示器中央 `outer = (427, 226, 2026, 1371)`、`client = (2000, 1300)`，落盘 `{"w": 1000.0, "h": 650.0, "x": 213.5, "y": 113.0, "max": false}`；
  - 播放中关窗（`.tools/test_geom_v315_s7.py`：`.tools/ep_mock.py 18641`，首页点卡片 →「立即播放」播到第 43 集 4.5 秒时 `WM_CLOSE` 关窗）→ `history = [{"site": "mockep", "id": "1", "name": "选集测试剧", "ep_idx": 42, ...}]`、`resume = {"mockep|1|42": {"pos": 4.3, "dur": 20.0, ...}}`（`.tools/v315_p2.png`：`43 / 60 集 · 第43集 · 00:04 / 00:20`），`window` 保持 `{1000, 650, 20, 15, max: false}` 不被播放状态影响；
  - 回归：`cargo test --release` → **76 passed / 0 failed / 1 ignored**；`--version` → `rustbox 0.3.15`。
- **v0.3.14 投屏从当前进度起转 / 播放进度记忆 / 控制条自动隐藏 / 视频信息「i」（原生 GUI 实测，`--data-dir .tools/v314data`（新数据目录，`native.json` 里 `cast_compat: true`），`.tools/ep_mock.py 18641`：60 集「选集测试剧」+ 1 集「单集电影」，20 秒彩条测试片；`.tools/cast_mock.py 18611` 假 DLNA 两台「客厅电视 / 卧室盒子」）**：
  - **进度记忆**：第 2 集自动连播到 14.7 秒时 `native.json` 写 `"mockep|1|1": {"pos": 14.7, "dur": 20.0}`（5 秒静默保存）；正常连播到片尾（EOF）后该集记录被清掉、不残留；第 5 集播到 7.7 秒鼠标唤出控制条点「退出」→ toast「已记住播放进度 00:07」、回详情页（`.tools/v314_exit.png`），`"mockep|1|4": {"pos": 7.7, "dur": 20.0}`；再点「立即播放」→ 约 1.3 秒后画面时间码 `00:00:08.733`、toast「已回到上次播放位置 00:07」（`.tools/v314_resume.png`）；
  - **控制条自动隐藏**：播放中鼠标移到画面中部 (640,300) 静止 5.8 秒 → 截图只见画面铺满、控制条（含进度条）完全隐藏（`.tools/v314_hidden.png`）；`move 700 330` → 控制条立即重新出现（`.tools/v314_shown.png`）；
  - **视频信息「i」**：鼠标移到控制条最右侧信息圆 (1250,672) → 视频子窗口隐藏、控制条上方弹出卡片：标题「视频信息」、副标题「选集测试剧 · 第 3 / 60 集」，技术行「视频编码 H264 / AVC · MPEG-4 AVC / MPEG-4 part 10 (h264)」「画面 320 × 180 · 15 fps」「音频编码 AAC (Advanced Audio Coding) · 44100 Hz · 1 声道」「解码方式 硬件解码（d3d11va）」「码率 音频 69 kbps」「播放地址 `http://127.0.0.1:18641/ep/3.mp4`」，右下角圆圈高亮（`.tools/v314_info.png`）；
  - **兼容投屏从当前进度起转**：播到约 7.7 秒点「投屏」→ 面板（等 2.6 秒扫描结束再点设备行）选「卧室盒子」→ 中继日志 `relay_start url=http://172.16.234.21:64362/cast/7e06ec17e6661fa9.ts mode=Copy live=false dur_ms=20000 start_ms=7667 fps=Some("15")`，`cast_mock_v314.log` 依序 `Stop → SetAVTransportURI → GetTransportInfo → Play`（另两次复测 `start_ms=7067` / `start_ms=14733` 均等于本机当时位置）；投屏中悬停信息圆 → 卡片只显示「状态 投屏中：由电视播放，本机不解码」+「播放地址 `http://127.0.0.1:18641/ep/6.mp4`」（`.tools/v314_c_cast_info.png`）；
  - **断开投屏接着播**：投屏中点「投屏中」→ 面板「断开投屏」→ mock 收到 `Stop`，本机 toast「已回到上次播放位置 00:07」、时间 `00:08 / 00:20` 继续播（`.tools/v314_r_resumed.png`），`native.json` 写 `"mockep|1|0": {"pos": 7.1, "dur": 20.0}`（mock 电视不真拉流，`pos_t0` 为空 → 估算值 = 起转点 7.067；接真实电视时按连上后的时间推进）；
  - 修复过程（见 ADR #71）：修复前断开投屏后 `resume` 被清空、本机从 00:00 重播（中继已转出时间跑满 20/20 被当成「看完」）；
  - 回归：`cargo test --release` → **75 passed / 0 failed / 1 ignored**；`--version` → `rustbox 0.3.14`。
- **v0.3.13 片头 / 片尾：右键清除 + 按钮内小字显示偏移量（原生 GUI 实测，`--data-dir .tools/v313data`（新数据目录），`.tools/ep_mock.py 18641`：60 集「选集测试剧」+ 1 集「单集电影」，20 秒彩条测试片）**：
  - 窗口播放「选集测试剧」第 1 集（暂停），拖到 `00:00:03.000` 左键点「片头」→ toast「片头偏移已记录：00:03（本片每集自动跳过片头）」，按钮变为两行：主文字「片头」+ 下方小字 `00:03`、激活描边，`native.json` 写 `"skip_marks": {"mockep|1": {"intro": 3.0}}`（`.tools/v313_mark_intro.png`，放大 `.tools/v313_win_crop.png`）；
  - 拖到 `00:00:14.467` 左键点「片尾」→ toast「片尾偏移已记录：距结尾 00:05（本片每集自动跳过片尾）」，两个按钮都显示小字 `00:03` / `00:05`（`.tools/v313_mark_outro.png`）；全屏控制条（按钮高 34px）同样两行显示（`.tools/v313_fs2.png`，放大 `.tools/v313_fs_crop.png`）；
  - 右键「片头」→ toast「已清除本片片头偏移」、按钮恢复单行常态、`native.json` 只剩 `"outro": 5.5`（`.tools/v313_rclick_intro.png`）；右键「片尾」→ toast「已清除本片片尾偏移」、`skip_marks` 变 `{}`（`.tools/v313_rclick_outro.png`）；再右键一次 → toast「本片尚未设置片尾偏移」（`.tools/v313_rclick_outro_again.png`）；
  - 开头 1 秒内左键点「片头」（画面时间码 `00:00:00.067`）→ toast「当前位置太靠前，无法记录片头偏移（先拖到片头结束后再点）」，`skip_marks` 保持为空（`.tools/v313_too_early.png`）；
  - 重新记录 `intro 3.0 / outro 5.5` 后恢复播放：越过 14.5 秒自动切到第 2 集（mock 日志 `13:01:03 GET /ep/2.mp4`），起播自动跳到 00:03 并 toast「已自动跳过片头 00:03」（`.tools/v313_auto_next.png`：2 / 60 集 · 00:05 / 00:20，按钮仍显示 `00:03` / `00:05`）；
  - 回归：`cargo test --release` → **69 passed / 0 failed / 1 ignored**（`intro_and_outro_marks_from_playback_position` 按新语义更新并加 `btn_sub_label` 断言）；`--version` → `rustbox 0.3.13`。
- **v0.3.12 片头 / 片尾偏移标记（原生 GUI 实测，

## 12. 已知限制

- 投屏仅支持 DLNA / UPnP AVTransport 的 `http://` 设备描述与控制地址（HTTPS 描述的个别设备不支持）；不支持 Google Cast / AirPlay 协议。
- 投屏要求电视能直接访问片源地址：需要本机代理 / 防盗链 / 非 HTTP 协议的片源无法投屏（面板底部有提示）；投屏后不获取电视端播放进度（本机进度条不显示）。**v0.3.4 起可勾选「老设备兼容」绕过**：由本机转码中继喂给电视（见下条与 §8.5）。
- **老设备兼容投屏（v0.3.4）**：
  - 需要本机有 `ffmpeg.exe`（不入库：放在 `rustbox.exe` 同目录 / PATH / 环境变量 `RUSTBOX_FFMPEG`）；没有时点设备后提示「本机转码启动失败：未找到 ffmpeg：…」；不勾选开关时投屏行为与 v0.3.3 相同、不需要 ffmpeg。
  - 转码模式吃 CPU（HLS / DASH 分段流一律转码；单一文件源为非 H.264 视频或非 AAC / MP3 音频也转码）：libx264 `veryfast` CRF 23、`maxrate 5M`、yuv420p high@4.0 + `-vf fps=<片源帧率>` + AAC 128k 立体声，低配机器可能卡顿；直拷模式（仅单一文件源 H.264 + AAC/MP3）只换封装，几乎不占 CPU。4K / HEVC 重编码性能取决于 CPU。
  - 中继只提供**单个顺序流**（`Accept-Ranges: none`）：电视端原生拖动不可用；v0.3.4 修订起在界面拖进度条 / `←/→` / ±10 秒由本机以目标位置 `-ss` 重建中继、让电视重新播放（拖动后有 6–10 秒定位等待：预热 + 电视重新缓冲）；换集 / 换台同样重建中继会话。直播源可转但不可拖（无总时长，进度显示「已转 mm:ss」）。
  - 界面上的「位置 / 已转时长」= 本会话起点 + 中继（ffmpeg）已转出时间，领先电视实际播放位置（最多约 `AHEAD_MAX` 8MB 对应时长，低码率片源可达数十秒；电视自身也有 20–40 秒缓冲），不代表电视已播到这里。
  - 投屏中自动跳片头片尾（v0.3.17）：仅老设备兼容投屏且本机中继在跑、电视已连上（`pos_t0` 开始计时）后生效，普通投屏不参与；判定用「电视播放位置估算」（中继起点 + 电视连上后经过的时间），受电视自身缓冲与每 120ms 轮询影响，实际跳过时机可能比电视画面早或晚几秒；片头跳过靠「中继从片头之后重建」，电视会重新加载、约 6–12 秒预热后才从新位置播；片尾跳过切下一集时若新一集时长尚未拿到（`dur == 0`）按可跳处理，拿到时长后仍受「总时长 > 片头 + 5 秒」约束；投屏中仍不能记录 / 清除偏移（按钮只给提示）。
  - 中继监听 `0.0.0.0:<随机端口>`、路径含随机 token，仅在投屏期间存在；需要系统防火墙允许 `rustbox.exe` 入站（本机 WLAN 为 Private 时默认允许；Public 网络需在弹窗点允许或手动放行）。中继 IP 优先取与电视同 /24 的网卡，其次到电视的路由出口。
  - `find_ffmpeg` 的 PATH 搜索（`where ffmpeg.exe`）仅 Windows 实现；非 Windows 请用 `RUSTBOX_FFMPEG` 或把 `ffmpeg` 放到可执行文件同目录。
- 投屏中本机无法暂停（设备不支持 `Pause` 语义，暂停由电视遥控器控制）；普通投屏（未勾选老设备兼容）不可拖动进度，老设备兼容模式可拖（见上）。
- **窗口大小与位置记忆（v0.3.15）**：保存的是 **egui 逻辑点**（客户区宽高 + 外层窗口左上角），换显示器 / 改 DPI 缩放后按逻辑点还原——逻辑尺寸不变，物理像素随新缩放变化，换到更小的屏幕时可能超出屏幕但会被系统夹住；坐标只记一块屏上的位置，多显示器拔掉副屏 / 改分辨率导致窗口完全不在任何显示器上时，启动自动居中挪回主显示器工作区（尺寸不变），只压住一部分屏幕时不会挪；只记主窗口，全屏（在播放器 / 主界面按 `F`）与最小化期间不更新正常几何（保留上一次「非最大化」的大小位置，`max` 保持原值）；窗口被外部强行缩放 / 移动到超出逻辑 `[960×600, 8000×6000]` 之外时按夹后值保存；拖动 / 缩放过程中 350ms 节流落盘（进程被强杀最多丢最后 0.35 秒的调整），正常关窗（点 × / Alt+F4 / 退出）由 `on_exit` 写最终值；离屏兜底 `ensure_on_screen` 仅 Windows 实现（非 Windows 交给系统窗口管理器摆放）。
- **控制条自动隐藏（v0.3.14）**：静止阈值 5 秒（`CTRL_IDLE_MS`），窗口与全屏均生效；暂停、缓冲、错误、投屏面板 / 选集浮窗 / 视频信息卡片打开、有 toast、键盘焦点停在控制条按钮上、鼠标按下、指针位于底部 120px 内时不隐藏；直播暂停时常显。隐藏时鼠标点到控制条原位置的第一下只是把控制条唤出来（视频子窗口占满整窗），要再点一次才触发按钮；光标轮询依赖 `win::client_cursor_pos`（Windows），非 Windows 平台改为依赖 egui 的指针移动事件（鼠标停在 mpv 子窗口上时收不到移动事件 → 控制条可能不会自动隐藏）。
- **播放进度记忆（v0.3.14）**：仅点播（直播不记）；只记当前集的位置、不记「看到哪一集」（续播入口靠观看历史定位到上次那一集，历史被清 / 换线路后按当前选中的集去查进度，键 `站点键|影片 id|集序号`，换站点或影片 id 变了不通用）；开头 3 秒内不覆盖旧记录（想从头看就把进度停在 3 秒内退出，或让片尾 3 秒内自动清掉）；结尾 3 秒内退出 / 自然播完 / 自动或手动切下一集都会清掉该集记录，下次从头播；每 5 秒才落盘一次，异常断电最多丢 5 秒；最多记 300 集，超出按最久未更新的淘汰；只有 `FileLoaded` 之后能 `seek`（`resume_to` 在文件加载完成后消费一次，换线路重新加载会再跳一次到同一位置）；投屏中记录的是「电视播放位置估算」（中继起点 + 电视连上后的时间），实际可能比电视慢几秒（电视自身缓冲）。
- **视频信息「i」（v0.3.14）**：只对点播且 `Playing` 时探测（直播 / 等待解析 / 失败时不显示数据行）；编码 / 格式 / 码率取自 mpv 属性（`video-codec`、`video-format`、`hwdec-current` 等），流式片源刚开始播放时部分属性可能还没有值（行会暂时省略，1.5 秒内补齐）；`hwdec-current` 为 `no` 或空时显示「软件解码」；地址最多 3 行、原始地址（与解析后不同时）最多 2 行，超出以 `…` 截断，完整地址需在片源 / 日志里看；投屏中不显示编码信息，只显示投屏状态与地址行（「播放地址」= 片源地址；老设备兼容投屏另有「转码地址」= 本机中继地址，普通投屏没有；中继刚启动 / 已断开时该行不显示；转码地址里的端口与 token 每次中继会话随机，换集 / 拖动 / 重新投屏后会变）；卡片显示期间视频子窗口临时隐藏（画面短暂变黑底，声音继续），移开 260ms 后恢复；仅点播显示，投屏中仍可查看状态与地址。
- 主界面按 `F` 进入的窗口全屏不会随 `Esc` 退出（`Esc` 在顶层页面用于返回 / 清输入），再按一次 `F` 退出。
- 投屏设备列表为每次扫描（2.6s）的瞬时结果，不缓存到磁盘；部分电视响应 SSDP 较慢时需点「重新搜索」。**v0.3.8 起**列表顺序在每次扫描 / 重开面板时按 `native.json` 的 `cast_recent` 重排：最近投屏过的设备（最多记 8 台，按设备键 UDN → 控制地址 → 名称@地址 识别）排在最前，其余设备仍按扫描结果（名称）排在后面；最近列表只保存设备键、不保存地址（电视换 IP 仍能认出）；从未投屏过的新设备永远排在已投屏过的设备之后。
- **老设备兼容开关（v0.3.8）**：默认不勾选；用户每次勾选 / 取消都写入 `native.json` 的 `cast_compat` 并在下次启动沿用（即「记住上一次勾选的状态」）。若旧数据里已经保存过 `true`，程序会按「记住上次选择」显示为勾选；取消一次即恢复不勾选并被记住。
- 投屏的逐接口网卡枚举（`GetAdaptersAddresses`）目前只在 Windows 上实现；非 Windows 平台回退为单个 `0.0.0.0:0` socket（多网卡环境可能漏设备）。VPN / 虚拟机 / WSL 等虚拟网卡会被一起扫描，通常只是多列出几台别的设备，不影响真实电视；同一台设备若在多个接口都应答，会按 `udn` / `control_url` 去重。
- **播放界面关闭窗口（v0.3.20）**：播放时点窗口关闭按钮（×）/ Alt+F4 / 任务栏关闭都只会关闭播放器并回到播放前的页面，不会退出整个应用；要退出应用请在非播放界面关闭窗口（或先按 `Esc` / 底栏「退出」回到上一页再关窗）。关闭时按「退出播放」同样保存当前集进度并 toast「已记住播放进度 mm:ss」（开头 3 秒内 / 已到结尾 3 秒内按既有规则跳过或清除记录）；投屏中关闭会先结束投屏（电视收到 `Stop`）；全屏中关闭会同时退出全屏、窗口恢复上次正常窗口几何；窗口大小 / 位置仍在每帧节流落盘，不依赖退出时的 `on_exit`。只对主窗口关闭请求生效（不拦截其它窗口）。
- **标题栏图标悬停提示（v0.3.19）**：独立弹窗 `RustBoxTitleTip`（仅 Windows），鼠标穿透不拦点击；只在悬停标题栏图标时显示，移开 / 图标隐藏 / 全屏切换 / 投屏状态变化时立即收起（切换后不会残留旧文案）；提示文字随状态变化（投屏中显示「投屏中 · 点击查看」、全屏中右图标显示「退出全屏 (Esc)」）；提示窗宽度按字体实测自适应并夹在主窗口内，字体缺失时用估算宽度；不读屏，仅鼠标悬停触发（键盘焦点不在标题栏图标上）。
- **全屏自绘顶栏 + 退出全屏图标（v0.3.19）**：只在全屏且光标位于屏幕顶部 `FS_TOP_H = 48` 逻辑像素内时出现（`fs_top_bar_visible`，靠轮询系统光标 `win::client_cursor_pos`，仅 Windows）；出现时视频子窗口下移 48px（不盖住顶栏），光标离开顶部即隐藏、视频恢复整屏；屏幕过窄放不下两个图标时图标不显示（`fs_icon_rect` 返回 `None`）；顶栏其它区域不响应鼠标；键盘 `C` / `Esc` / `F` 始终可用。
- **暂停大浮标（v0.3.19）**：仅 Windows（分层窗 `UpdateLayeredWindow(ULW_ALPHA)` + `WS_EX_LAYERED | WS_EX_TRANSPARENT`，需 DWM 合成）；仅本机点播 / 直播暂停时显示——投屏中、解析 / 缓冲 / 失败、投屏面板 / 选集浮窗 / 信息卡片打开时不显示，播放结束 / 关闭播放器立即隐藏；浮标是鼠标穿透的独立弹窗，点击判定仍走画面左键轮询（点在浮标内即点在画面内），不区分点浮标与点画面其它位置；控制条自动隐藏时浮标仍显示在画面正中；非 Windows 不显示。
- **选集浮窗底部按钮（v0.3.19）**：底部「上一集」「下一集」按钮只在浮窗展开时可见，第一集禁用「上一集」、最后一集禁用「下一集」（禁用态灰显）；右侧操作提示在窗口很窄时会被截断；浮窗高度不变（头部少了 4px、底部多了 8px，总 chrome 110）。
- **标题栏图标按钮（v0.3.18）**：仅 Windows（owner 覆盖窗 + 主窗口 `GWLP_WNDPROC` 子类化 + `DwmGetWindowAttribute`）；仅在播放界面显示（主界面没有）；v0.3.19 起全屏时鼠标移到屏幕顶部显示自绘顶栏与右上角图标（第二个为退出全屏），光标离开顶部即隐藏（键盘 `C` / `Esc` / `F` 照旧可用）；窗口过窄（放不下两个图标）时不显示；覆盖窗是独立 HWND，按屏幕像素绘制，系统标题栏高度随 DPI 缩放（`cap_h` 由客户区顶与可见外框顶之差实测），极端自定义标题栏 / 非标准主题下位置可能略有偏差；投屏中图标用强调色表示状态，不显示文字「投屏中」。
- **画面点击暂停 / 播放（v0.3.18）**：靠每帧轮询 `GetAsyncKeyState(VK_LBUTTON)` 的按下沿（Windows；非 Windows 不触发），只有按下沿落在画面区才算，按住拖过不触发；投屏中（由电视播放）、解析中 / 缓冲中 / 失败、投屏面板 / 选集浮窗 / 信息卡片打开时不触发；点在底部控制条上按按钮逻辑走；进入播放器的那一下点击不算；两只鼠标键只认左键，不区分是否双击。
- **视频信息卡片的来源行（v0.3.18）**：剧名底下的信息行（集数 / 集名 / 站点 / 线路 / 解析 / 投屏中）只在悬停「i」时可见，平时不显示（想看投屏状态可看标题栏投屏图标高亮 / 画面中央「正在投屏到 …」）；投屏中技术行仍只给「投屏中：由电视播放，本机不解码」，来源行照常显示。
- **release 版为 GUI 子系统（v0.3.5）**：双击启动时不附带控制台窗口，因此看不到终端日志；需要看 `--version` / `--web` / 排障输出时请从终端（cmd / PowerShell / Git Bash）启动 `rustbox.exe`，`attach_parent_console()` 会把 stdout / stderr 接回该终端。`cargo run` / debug 构建仍是控制台子系统，行为与旧版一致。
- **exe 图标为静态内嵌资源（v0.3.5）**：图标在构建时由 `build.rs` 写入 exe，运行时不再更改；替换图标需改 `scripts/make_icon.py` 重新生成 `assets/rustbox.ico` 后重新构建。`build.rs` 的资源嵌入只在 `target_os=windows && target_env=gnu` 下生效，其它目标（MSVC / 非 Windows）不加图标资源。
- **片头片尾偏移标记与自动跳过（v0.3.13）**：每部片要先自己标记一次（播放时把进度拖到片头结束处点「片头」、拖到片尾开始处点「片尾」）；偏移是每部片一份秒数（`skip_marks`，键 `站点键|影片 id`），不是智能识别片头，各集片头 / 片尾长度不一致的剧集只能取一个折中值，换站点 / 换了影片 id 的同一部片需重新标记；只对点播生效：直播不生效；老设备兼容投屏中自 v0.3.17 起同样自动跳过（按电视播放位置估算，见 §8.5 / 上条），普通投屏不参与；投屏中按钮点击只给提示不出偏移、也不能清除；跳过片头要求总时长 > 片头 + 5 秒、跳过片尾要求总时长 > 片尾 + 5 秒且当前线路还有下一集（最后一集 / 单集电影不跳片尾）；拿不到总时长（`duration` 未知）时不跳片尾、也不能记录片尾；每集只自动跳一次（手动拖回片头不会再次跳走，切集 / 重新加载才复位）；标记只改偏移、当前集不回跳，下一集开播 / 下次播放才生效；左键在开头 1 秒内 / 结尾 1 秒内点击不记录（只提示太靠前 / 已在结尾 1 秒内），清除偏移靠右键「片头」/「片尾」（右键清除只要求点播、不要求正在播放；本来没设置时只提示「本片尚未设置…」）；按钮内小字只显示到秒（`mm:ss`，记录值本身 0.1 秒精度、显示与 toast 截断到秒）；投屏中既不能记录也不能清除。
- **选集浮窗（v0.3.10）**：仅点播且当前线路剧集数 > 1 时出现「选集」入口（单集电影、直播没有）；浮窗固定 6 列、最多 7 行可见，剧集更多时用滚轮滚动（滚动条仅示意位置，不可拖）；悬停展开依赖每帧轮询系统光标（`app.main_hwnd` + `win::client_cursor_pos`，目前仅 Windows 实现；非 Windows 下 `fs_cursor` 始终为空，点「选集」按钮固定展开、键盘操作与 `PgUp / PgDn` 仍可用，但纯悬停不会自动展开）；浮窗展开期间视频子窗口临时隐藏（画面区短暂变为黑底，播放与声音不中断），收起后立即恢复；浮窗打开时方向键 / `Enter` / `Esc` 归浮窗使用，需先 `Esc` 或点空白收起才能继续操作控制条；全屏时浮窗打开控制条不自动隐藏。
- **标题栏主题（v0.3.9）**：Windows 专属实现（`DwmSetWindowAttribute`）；`DWMWA_CAPTION_COLOR / TEXT_COLOR / BORDER_COLOR` 需要 Win11 22H2（build 22621+），旧版 Windows 只应用沉浸式深色开关（标题栏能随深浅变深 / 浅，但底色是系统色、不保证与顶栏同色）；非 Windows 平台标题栏由系统 / 窗口管理器决定。进入播放器时标题栏固定纯黑（与视频黑边一致），全屏时标题栏不可见。DWM 调用失败一律静默忽略，不影响界面。
- **窗口 / 任务栏图标（v0.3.7）**：窗口图标跟随运行时 `App::update` 每帧校验（`ensure_window_icon`），只对 Windows 生效，非 Windows 仅有 `with_icon(app_icon())` 预览图；图标资源 9 档（16 / 20 / 24 / 32 / 40 / 48 / 64 / 128 / 256）；大图标（本机 64px）与 exe 同尺寸参考逐像素一致，小图标（本机 32px）并排放大目检一致，但两种加载途径的渲染结果存在细微像素差，不影响观感。
- **老设备兼容投屏点设备后「连接中…」需持续数秒至十几秒（v0.3.6 起界面不卡但连接本身仍要等）**：后台依次为 `ffmpeg -i` 探测片源（约 1–6 秒；本机 HLS 片源实测 4.3–5.6 秒）+ 预热（通常 2–6 秒；远距离跳转实测可到 17 秒）+ 向电视下发（电视响应慢时更久）；期间被点行显示「连接中…」、底部按钮灰显，界面可继续悬停 / 关闭 / 断开。普通投屏（未勾选老设备兼容）不做探测与预热，通常 1–2 秒完成（取决于电视 SOAP 响应）。
- 其他已知限制：测速只做一次、浅色主题下不提供独立位图图标资源、站名 emoji 依赖内置子集、详情剧集最多绘前 600 集、设置页频道列表最多列出 120 个、小众 Windows 版本不发送 `ThemeChanged` 时「跟随系统」以启动时为准。

## 13. 术语表

| 术语 | 含义 |
| --- | --- |
| SSDP | Simple Service Discovery Protocol：UDP 组播 `239.255.255.250:1900` 上的设备发现协议，本实现用 `M-SEARCH`（每个本机 IPv4 接口各发一份） |
| `IP_MULTICAST_IF` | 套接字选项，指定组播报文的出口接口地址；Windows 上只 `bind` 到接口地址并不能保证组播从该接口发出 |
| `upnp:rootdevice` | SSDP 搜索目标之一；部分设备只应答 `MediaRenderer:1` 或只应答 `upnp:rootdevice`，本实现两种都发 |
| MediaRenderer | UPnP 设备类型 `urn:schemas-upnp-org:device:MediaRenderer:1`，电视 / 盒子 / 音箱等可被投屏的设备 |
| AVTransport | UPnP 服务 `urn:schemas-upnp-org:service:AVTransport:1`，提供 `SetAVTransportURI / Play / Stop` 等动作 |
| DIDL-Lite | `SetAVTransportURI` 携带的元数据 XML（片名、类型、MIME、地址） |
| MPEG-TS | MPEG 传输流（`video/mp2t`，188 字节包、0x47 同步字节）；旧电视 / 机顶盒普遍支持的封装，中继的输出格式 |
| 老设备兼容 / 本机转码中继（Relay） | v0.3.4 投屏选项：本机 `ffmpeg` 把片源实时封装 / 转码为 MPEG-TS，经本机 HTTP（`/cast/<token>.ts`）边转边喂给电视 |
| 直拷 / 转码（Copy / Transcode） | 中继的两种输出策略：`-c copy` 只换封装（仅单一文件源 H.264 + AAC/MP3）；否则 libx264 + AAC 重编码（HLS / DASH 分段流一律转码并归一帧率 / 音频时间戳） |
| 分段流（HLS / DASH） | `Input #0, hls` / `dash` 的切片播放列表源；切片间可能带 `#EXT-X-DISCONTINUITY` 插播广告（分辨率 / 帧率 / PTS 突变），不能直接 `-c copy` 拼给旧电视 |
| 预热（`wait_ready`） | 拖动 / 续播后 ffmpeg `-ss` 定位起转需 5–9 秒才出首字节；等预缓冲到 1.2MB 或 3.5 秒媒体（≤25s）再向电视下发 `SetAVTransportURI / Play`，避免电视空连后主动断开 |
| 自动续播 | 电视中途断开连接时，按 `pos_base_ms + 电视已播时长` 估算位置，1.2 秒后以该位置重建中继并重新下发播放（最多 6 次，用尽提示手动重连） |
| 预缓冲 / 背压 | 无客户端时最多先转 `PREBUF_MAX`(2MB)；有客户端时 `produced - sent ≤ AHEAD_MAX`(8MB)，转码被阻塞等待电视消费——内存有界、不落盘 |
| 世代号 `gen` | 中继每次重开会话 +1；旧连接线程 / 旧读线程发现不匹配即退出，避免旧会话污染新会话 |
| `fs_last_activity` | 全屏播放时最近一次「有操作」的时刻（按键 / 鼠标按下 / 光标移动），用于控制条自动隐藏 |
| 时间气泡 | 悬浮在进度条上方的 64×24 小标签，显示鼠标悬停位置（或拖动位置）对应的片源时间点 `mm:ss` |
| 后台准备投屏（`cast-prepare` / `Msg::CastRelayReady`） | v0.3.6：把 `ffmpeg -i` 探测 + 中继启动从界面线程挪到后台线程，结果按 `req_seq` 校验后再回 UI 线程继续 `spawn_cast_play`；`busy`（「连接中…」）期间界面保持响应，过期回包直接丢弃 |
| GUI 子系统（`windows_subsystem`） | Windows PE 头 `Subsystem=2`：进程不自动分配控制台，双击 exe 不弹黑窗；代价是默认看不到 stdout，需 `AttachConsole(ATTACH_PARENT_PROCESS)` 接管父终端 |
| `WM_SETICON` / `ICON_SMALL` / `ICON_BIG` | 窗口消息与参数：给窗口设标题栏小图标（`ICON_SMALL`）/ 任务栏与 Alt-Tab 大图标（`ICON_BIG`）；`WM_GETICON` 读取当前句柄用于比对 |
| 标题栏主题（`ensure_titlebar`） | v0.3.9：`win::ensure_titlebar` 每帧比对缓存，用 `DwmSetWindowAttribute` 设置 `DWMWA_USE_IMMERSIVE_DARK_MODE` + `DWMWA_CAPTION_COLOR / DWMWA_TEXT_COLOR / DWMWA_BORDER_COLOR`，普通页面取调色板 `panel / text / line`，播放界面取纯黑 + `PLAYER_PAL.text` |
| 融合输入条（`draw_field_group`） | v0.3.9：`theme::draw_field_group` 画圆角 `R_BTN` 输入条底框（`input_bg` 填充 + `line` 描边）；顶栏搜索条与设置页「加载新配置」都是「透明 `TextEdit::frame(false)` + 内嵌主按钮」，聚焦时整条画 `accent` 描边 |
| 片头 / 片尾偏移（`skip_marks` / `SkipMark`） | v0.3.12：`native.json` 中每部片单独的片头 / 片尾偏移——`HashMap<"站点键\|影片 id", SkipMark{intro: Option<f64>, outro: Option<f64>}>`（秒，0.1 秒精度）；`intro` = 从片头起跳到此处，`outro` = 距结尾多少秒切下一集；由播放底栏「片头」「片尾」按钮写入，取代 v0.3.11 的全局 `skip_intro / skip_outro` |
| 片头 / 片尾按钮（`MarkIntro` / `MarkOutro` → `mark_intro` / `mark_outro` / `on_btn_right`） | v0.3.13：播放底栏「片头」「片尾」按钮（点播始终显示，含单集电影与全屏；直播没有）；**左键**把当前播放进度记为偏移：`intro_mark_at(pos)`（四舍五入 0.1 秒，<1 秒不记录）、`outro_mark_at(pos, dur)`（距结尾 `dur - pos`，总时长未知不记录、<1 秒不记录）；**右键**清除该偏移（`clear_skip_mark`，本来没有则提示「本片尚未设置…」）；已记录时按钮显示激活态（`Snap.intro_mark / outro_mark: Option<f64>`）+ 按钮内小字 mm:ss；只记录不回跳 |
| 按钮小字（`btn_sub_label` / `theme::draw_button_with_sub`） | v0.3.13：「片头」「片尾」已记录偏移时在主文字下方加一行小字显示 `mm:ss`（≥1 小时 `h:mm:ss`）：窗口按钮（42px）主 14.5px 上移 7 + 小字 10px 下移 10；全屏（34px）主 13.5px 上移 5.5 + 小字 9px 下移 8.5；小字 `mix(tc, fill, 0.45)`；不加宽按钮（最小 56px 放得下） |
| 自动跳过片头片尾（`skip_action` / `apply_auto_skip`） | v0.3.12：按当前影片 `skip_marks` 的偏移，点播本机播放时每集开播跳到片头秒数之后（`SeekTo`）、播到「总时长 - 片尾秒数」自动切下一集（`NextEp`）；判定纯函数 `skip_action`（参数 f64）返回 `SkipAct::{None, SeekTo(f64), NextEp}`，`apply_auto_skip` 在 `poll_player` 中执行；每集只自动触发一次（`skip_intro_done / skip_outro_done`），投屏 / 直播不生效 |
| 选集浮窗（`draw_ep_panel`） | v0.3.10：点播底栏「选集 X/N」按钮展开的剧集浮窗（egui `Foreground` 层 `Area` `rb_ep_panel`，6 列剧集网格 + 底部「上一集 / 下一集」快捷按钮（v0.3.19 从头部挪到底部）+ 滚轮滚动 + 细滚动条）；展开时临时隐藏 mpv 视频子窗口 |
| 选集状态（`ep_pinned` / `ep_hover_until` / `ep_hover_off`） | v0.3.10：`PlayerState` 的浮窗状态——`ep_pinned` 点击固定、`ep_hover_until` 悬停宽限（280ms）、`ep_hover_off` 收起后抑制指针仍在按钮上被悬停立刻重开；另有 `ep_reveal`（把光标行滚到视野中央）、`ep_scroll`、`ep_cursor`、`ep_kbd`（显示键盘光标环） |
| `ep_panel_geom` / `EpPanelGeom` | v0.3.10：浮窗几何纯函数——宽 `min(560, 屏宽 - 32)`，底边贴控制条上方 10px，水平锚定选集按钮并夹在屏幕内，6 列 × 最多 7 行；给出 `chip_rect(idx, scroll)`、`scroll_to_row(row)`、`max_scroll` |
| 最近投屏（`cast_recent`） | v0.3.8：`native.json` 里保存的最近投屏设备键列表（最新在前，最多 8 条）；投屏面板按它把最近投屏过的设备排在最前，其余保持扫描顺序。设备键见 `gui::mod::cast_dev_key` |
| `ensure_window_icon` | v0.3.7：`win.rs` 中的窗口图标校验函数——用 `LoadImageW` 从当前 exe 的 `RT_GROUP_ICON` id 1 按 `SM_CXSMICON / SM_CXICON` 取两个尺寸的 `HICON`，与 `WM_GETICON` 不一致时 `WM_SETICON` + `SetClassLongPtrW(GCLP_HICONSM / GCLP_HICON)`；`bind_native` 与 `App::update` 每帧调用 |
| `.rsrc` 资源节 / `RT_ICON` / `RT_GROUP_ICON` | PE 内嵌资源目录：`RT_ICON(3)` 存放各尺寸位图（ICO 条目），`RT_GROUP_ICON(14)` 用 `GRPICONDIR` 把多尺寸编成一组图标，资源管理器据此显示 exe 图标 |
| `resume` / `ResumePos`（`resume_key_for` / `pos_action` / `save_progress` / `cast_watch_pos`） | v0.3.14：`native.json` 里每集的播放进度（键 `站点键|影片 id|集序号`，值 `{pos, dur, ts}`，最多 300 条）；`pos_action` 判定「开头 3 秒跳过 / 结尾 3 秒清掉 / 其余记 0.1 秒」；`save_progress` 写入并 `save_native`；`cast_watch_pos` 是兼容投屏中「电视播到哪里」的估算位置（中继起点 + 电视连上后经过的时间） |
| `CTRL_IDLE_MS` / `fs_last_activity` | v0.3.14：控制条自动隐藏的静止阈值 5000ms 与最近一次操作时刻；`show_ctrl` 汇总「暂停 / 投屏面板 / 选集浮窗 / 信息卡片 / toast / 按钮焦点 / 鼠标按下 / 指针贴近底部 120px」等保持显示的例外，`bar_h = show_ctrl ? base_bar_h : 0` |
| 视频信息「i」（`INFO_BTN_R` / `INFO_RESERVE` / `info_btn_center` / `info_card_rect` / `info_tech_rows` / `read_media_info` / `MediaInfo`） | v0.3.14：控制条最右侧的圆圈小写 i（半径 14，按钮区右侧预留 36）；悬停弹出 480px 信息卡片（`wrap_chars` 折行、`info_card_height` 算高、`info_tech_rows` 生成编码 / 画面 / 音频 / 解码方式 / 码率行、`read_media_info` 读 mpv 属性），`info_hover_until` 续期 260ms，`info_open` 时隐藏 mpv 子窗口 |
| `WindowGeom` / `NativeData.window` | v0.3.15：`native.json` 里保存的窗口大小与位置——`{ w, h, x, y, max }`（egui 逻辑点：`w/h` = 客户区尺寸、`x/y` = 外层窗口左上角、`max` = 是否最大化关闭）；`WindowGeom::sanitized()` 清洗非法值并把尺寸夹到 `[960×600, 8000×6000]`、坐标 `< -20000` 视为无效；`#[serde(default, skip_serializing_if = "Option::is_none")]`，没记录过时整个字段省略 |
| `track_window_geom` / `persist_window_geom` / `pending_maximize` | v0.3.15：`App::track_window_geom` 每帧读 egui `viewport` 的 `maximized / minimized / fullscreen / inner_rect / outer_rect` 跟踪窗口几何并 350ms 节流写 `native.json`（全屏 / 最小化不覆盖正常几何）；`pending_maximize` = 上次最大化关闭时，启动首帧发 `ViewportCommand::Maximized(true)` 后直接返回、不用未生效的视口状态覆盖保存值；`persist_window_geom` 在 `eframe::App::on_exit` 写最终快照（同时 `player::save_progress_quiet` 记播放进度） |
| `ensure_on_screen` | v0.3.15：`win.rs` 里的离屏兜底——`MonitorFromRect(MONITOR_DEFAULTTONULL)` 判断窗口是否完全不在任何显示器上，是则用主显示器 `rcWork` 居中 + `SetWindowPos(SWP_NOSIZE | ...)` 挪回（不改尺寸），`track_window_geom` 首次拿到 `main_hwnd` 时调用一次 |
| `info_url_rows` / 「转码地址」 | v0.3.16：信息卡片地址行的纯函数 `info_url_rows(resolved, raw_url, cast_url) -> Vec<(标签, 地址, 最多行数)>`：`播放地址`（3 行，解析后的片源地址）→ `转码地址`（2 行，仅老设备兼容投屏中继运行且 `cast_relay.url` 非空：`http://<本机 IP>:<端口>/cast/<token>.ts`，即下发给电视的 `SetAVTransportURI` 地址）→ `原始地址`（2 行，与解析后不同时）；`draw_player` 从 `snap.cast_relay` 取 `url` 传入 |
| `cast_intro_start` / `cast_start_plan` / `cast_seek_to` | v0.3.17：投屏中自动跳片头片尾——`cast_intro_start(pos, dur, intro, intro_done)` 纯函数判断「投屏起转点是否落在片头内且可跳」；`cast_start_plan(app) -> (起转毫秒, 被跳过的片头秒数)` 供 `cast_connect` / `cast_play_remote` 求兼容投屏起点（命中则中继直接从片头之后起转）；`cast_seek_to(app, sec)` 投屏中跳片头 = 置 `p.time` 后 `cast_seek(sec)` 让中继从该处重建并让电视重新加载 |
| 标题栏图标覆盖窗（`RustBoxTitleIcons`，v0.3.18） | owner = 主窗口的 `WS_POPUP \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE` 覆盖窗口，画在原生标题栏系统按钮左侧，自绘「投屏」「全屏」两个图标；点击写入原子变量由主循环取出执行 |
| 剧名旁选集入口（`ep_chip_geom`，v0.3.18） | 控制条左侧剧名右侧的「选集 X/N」圆角小标签，悬停展开剧集浮窗、点击固定，取代 v0.3.10–v0.3.17 的底栏选集按钮 |
| 来源行（`info_source_rows` / `SourceCtx`，v0.3.18） | 视频信息卡片里显示原剧名底下信息的行：剧集 / 集名 / 站点 / 线路 / 解析 / 频道 / 来源 / 投屏 |
| 标题栏图标悬停提示（`RustBoxTitleTip` / `title_tip_text`，v0.3.19） | owner = 主窗口的鼠标穿透提示弹窗（`WS_EX_TRANSPARENT`），悬停标题栏图标时在图标正下方显示「投屏 (C)」「投屏中 · 点击查看」「全屏 (F)」「退出全屏 (Esc)」 |
| 全屏自绘顶栏（`fs_top_bar_visible` / `App.fs_top_bar` / `FS_TOP_H` / `fs_icon_rect`，v0.3.19） | 全屏时光标移到屏幕顶部 48px 内出现的 48px 纯黑顶栏（剧名 + 右上角投屏 / 退出全屏图标），出现时视频子窗口下移 48px；由 `TITLE_FS` 驱动覆盖窗贴右上角 |
| 退出全屏图标（`kind = 2` / `exit_fullscreen_cov`，v0.3.19） | 全屏顶栏右上角第二个图标（四角向中心的箭头），点击 `TITLE_ACT_FULLSCREEN` → `set_fullscreen(!fullscreen)` 退出全屏 |
| 暂停大浮标（`RustBoxPauseBadge` / `PAUSE_BADGE_D` / `pause_badge_wanted`，v0.3.19） | 本机播放暂停时画面正中的 136px 圆形浮标（深色半透明圆底 + 浅色圆环 + 白色播放三角），分层窗真 alpha 透明且鼠标穿透，点击由画面左键轮询接管恢复播放 |
| 底部上下集按钮（`ep_quick_rects` / `EP_HEAD_H` / `EP_FOOT_H`，v0.3.19） | 选集浮窗底部的「上一集」「下一集」两个 80×30 按钮（各距底 9、间隔 8）与右侧操作提示；浮窗头部只留标题 / 计数 / 正在播放集名 |
| 标题栏图标放大（`TITLE_ICON_SCALE` / `title_icon_px`，v0.3.20） | 图标字形占条高 68%（原 46%）：窗口标题栏图标格宽 `1.5 × cap_h`、全屏 `FS_ICON_BTN = 56`、普通态色 `(228,233,242)`；纯函数 `title_icon_px(bar_h)` 统一换算窗口 / 全屏的字形边长 |
| 播放界面关闭回上一页（`close_request_returns_to_previous`，v0.3.20） | 播放时窗口关闭请求 → `ViewportCommand::CancelClose` + `player::close_player`（保存进度 / 停播 / 断投屏 / 退全屏），留在原路由；非播放界面关闭才退出应用 |

## 14. 变更记录

> 每个版本一行，只记「需求 / 变更」本身；对应的最终设计要求已合并进正文。

| 版本 | 日期 | 变更记录 |
| --- | --- | --- |
| 0.1.0 | 2026-12-25 | 初始需求：写一个 Rust 版 TVBox，先快速出可用版本（HTTP 服务 + 浏览器播放器）；设计文档 `DESIGN.md` |
| 0.2.0 | 2026-12-25 | 用户反馈「为什么是在浏览器看效果？不是在自己的界面」→ 改为纯原生 Rust 界面 + libmpv 嵌入，焦点键盘导航（`DESIGN_V2.md`） |
| 0.3.0 | 2026-12-25 | 更名 RustBox；顶栏三入口（点播 / 直播 / 设置）+ 顶部常驻搜索框；点播左侧频道栏（显示 / 筛选 / 标签 / 响应时间测速排序 / 首页缓存）；浅色·深色·跟随系统（默认跟随）；焦点锚定、搜索历史、返回定位、`Tab` 一键筛选、`/` 开搜；真实 350 站调优：测速并发 28 / 超时 5s、搜索逐站流式（`DESIGN_V3.md`） |
| 0.3.1 | 2026-12-25 | 用户反馈：频道列表滚了又弹回 → 滚动只由显式焦点变化触发（`reveal_next`，`reanchor` 不滚）；进度条不能拖 → 点击 / 拖动绝对跳转 + 目标时间气泡（暂停可用）；其他问题：筛选变化回顶部、空筛选可一键清空、可点击控件手型光标、详情落地不滚过封面、收藏页点频道切首页、搜索序号丢弃旧回包、连播同步详情集数、设置页文案修正（`DESIGN_V3_1.md`） |
| 0.3.2 | 2026-12-25 | 用户需求：① 播放器增加全屏播放 + 投屏（DLNA/UPnP AVTransport 自实现：SSDP 发现、AVTransport 控制、投屏面板、投屏中换集同步、断开 / 退出 Stop、全屏 70px 控制条自动隐藏与光标轮询）；② 首页右上角去掉时钟，改为右上角深浅色切换按钮（左键切换、右键恢复跟随系统）；③ 继续观看支持删除（卡片 ×、清空、悬停 / 选中按 Delete，均立即落盘）；④ 界面精致化（四档圆角、三层柔和阴影、悬停颜色过渡、矢量图标、竖条小标题、悬浮细滚动条、调色板微调、调色板圆角统一）；⑤ 文档约定改版：正文只记最新设计要求，变更过程统一记入文末「变更记录」（本文） |
| 0.3.3 | 2026-12-26 | 用户反馈「投屏没有找到电视，正常应该要有的，检查一下算法吧」→ 修复投屏设备发现算法：根因是旧算法只用一个 `0.0.0.0:0` socket 发 SSDP，多网卡机器上组播出口落到 VPN 虚拟网卡（只收到 VPN 段 1 台设备，局域网三星电视收不到）；改为 `GetAdaptersAddresses` 枚举已连接 IPv4 接口 + 每接口 `bind((ip,0))` 且 `IP_MULTICAST_IF` 固定出口 + 双 ST（`MediaRenderer:1` / `upnp:rootdevice`）+ 1/3 超时补发 + 并行短超时（连接 0.9s / 读写 1.5s）探测设备描述 + HTTP 按 `Content-Length` / chunked 及时收尾 + 描述按 AVTransport 服务过滤、按 `udn` / `control_url` 去重；实测发现并投屏到真实三星电视 `[TV] UA65JU6800`（本文） |
| 0.3.4 | 2026-12-26 | 用户需求「测试投屏到 `[TV] UA65JU6800`（旧电视，可能不支持 HLS）；投屏增加老设备专用选项，借助本机转换视频，不要整片转完再投，要分块转换、分块无缝播放」→ 新增 `src/castrelay.rs` 本机 ffmpeg 转码中继：投屏面板勾选「老设备兼容」后由本机把片源实时封装（H.264+AAC/MP3 直拷）/ 转码（libx264+AAC）为连续 MPEG-TS，经本机 HTTP `http://<同网段IP>:<随机端口>/cast/<token>.ts` 边转边喂给电视（`PREBUF_MAX` 2MB 预缓冲、`AHEAD_MAX` 8MB 背压、首 GET 接管会话、重开 `gen` 世代号、不落盘）；界面显示直拷/转码进度与电视连接状态、10s 未连上提醒防火墙、`RUSTBOX_CAST_LOG` 排障日志；`dlna::play` 容错重写（Stop → SetURI 重试 → 等非 TRANSITIONING → Play 对 701/705 重试）修复真实三星 701；修复 Windows 非阻塞监听 accept 连接继承非阻塞导致中继 10035 断流（`prepare_conn`）；实测真实三星电视 `PLAYING` 连续播放 1 分 12 秒、断开即 `STOPPED`；测试 56 项（+castrelay 11 项，含真实 ffmpeg 直拷 / 转码集成测试）；**同日修订**（用户反馈「播到快 6 分钟的时候就断了，没有再继续转」「这种模式下，我没办法拖动播放条的进度」）→ ① 断流根因：真实片源在 4:58 起插播 1080p30 广告（`#EXT-X-DISCONTINUITY`、PTS 重开），H.264+AAC 直拷原样拼接让旧电视解码卡死；修复：HLS / DASH 分段流一律本机转码 + `-vf fps=<片源帧率>` 恒定帧率 + `-af asetpts=N/SR/TB` 音频重计时；② 中继写超时 20s 在电视缓冲满暂停读 socket 时误报 `10060`、每约 30 秒重连一次 → 写不设超时 + 在途连接登记 `Shared.clients` 与 `shutdown_clients` 叫醒；③ 新增 `Relay::start_from(start_ms)`（`-ss` 置于 `-i` 前）与 `wait_ready` 预热再播（后台 `dlna::play`，已被新跳转取代则放弃）；④ 兼容模式支持拖动进度条 / `←/→` / ±10 秒（`cast_seek` 以目标位置重建中继并重新投屏，`can_seek` 放宽，界面时间 = `start_ms + out_ms`、总时长保留）、电视断线自动续播（1.2s 后按估算位置重建，最多 6 次）与 12 秒看门狗；实测从 0 投屏持续播放 >2 分钟无断流，点进度条跳到 289.166s 后电视从该处播放并跨过 298.32s / 317.39s 不连续点持续 `PLAYING`，旧连接写 29MB / 114.8s 无写超时；测试 58 项（+castrelay 12 项，含 `start_ms` 起点与写超时回归）（本文） |
| 0.3.5 | 2026-12-26 | 用户需求四项：① 「播放进度条，鼠标移到上面时可以显示所在位置的时间点」→ 进度条悬停（`hovered && can_seek`）按 `pointer.hover_pos()` 求 `hover_frac`，与拖动共用同一时间气泡（窗口模式画在光标比例处 `cy-25`，全屏只由右侧 `mm:ss / 总时长` 标签预览），`preview_frac = drag_frac.or(hover_frac)`；轨道 / 拖柄悬停加粗放大 + 手型光标；② 「编译后的 rustbox.exe 双击时先固定弹出一个命令行窗口，而不是直接打开主界面？」→ 根因是 release 默认 `CONSOLE` 子系统；加 `windows_subsystem = "windows"`（release only，debug/test 保留 CONSOLE）+ `attach_parent_console()`（`AttachConsole(ATTACH_PARENT_PROCESS)` + `CreateFileW("CONOUT$")` + `SetStdHandle`，终端启动仍见输出）+ `fatal_box()`（`MessageBoxW` 报启动错误）；`windows-sys` 增 `Win32_Security` / `Win32_Storage_FileSystem` / `Win32_System_Console`；③ 「这个 exe 文件要加图标，比如黄色的播放图标」→ `scripts/make_icon.py` 生成 `assets/rustbox.ico`（9 档 16–256px，黄渐变圆角方块 + 白色播放三角）；`build.rs` 解析 ICO 手写 `.rsrc` 资源对象（`RT_ICON`/`RT_GROUP_ICON` + `ADDR32NB` 重定位）经 `rustc-link-arg` 链接进 exe（无 rc.exe / windres，零新依赖）；④ 「投屏的列表，似乎总是默认选中第一个点，选第二个时没有界面效果」→ `CastIntent::Connect(i)` 先 `app.cast.sel = i` 再 `cast_connect`，设备行选中态改 `accent` 2px 描边 + `rgb(32,43,68)` 填充、悬停描边 `rgb(62,76,108)`，`busy && selected` 显示「连接中…」；GUI 实测悬停气泡 / 投屏列表现场点击第 3、4 台高亮与连接目标一致 / exe subsystem=2 且图标组 = 1；测试 58 passed（本文） |
| 0.3.6 | 2026-12-26 | 用户反馈「投屏的列表点击之后没有马上把点击项选中，给人感觉就是卡顿的状态」→ 根因：`cast_connect` → `cast_target_url` 在界面线程同步调 `Relay::start_from` → `ffmpeg -i` 探测片源（实测 4.3–5.6 秒、最长 6 秒），egui 事件循环冻结期间点击后的下一帧画不出来，选中高亮 /「连接中…」迟迟不出现。修复：删除同步 `cast_target_url`，改为 `reset_cast_session()` + `spawn_cast_relay()`（`req_seq += 1`、`busy = true`，后台线程 `cast-prepare` 做探测 / 中继启动，经新消息 `Msg::CastRelayReady{seq, dev, title, start_ms, res}` 回 UI 线程后再 `spawn_cast_play` 预热 + `dlna::play`）；`CastIntent` 处理完立即 `ctx.request_repaint()` 让高亮 /「连接中…」下一帧即现；失败仍 `cast.err` + toast「本机转码启动失败：…」，自动续播途中失败 1.5s 退避重试；`req_seq` 保证断开 / 关闭 / 重复点击时过期回包丢弃并停 ffmpeg。同根因的 `cast_seek`（兼容拖进度）、`cast_play_at`（换集 / 换线）、`try_resume_cast`（自动续播）一并改后台准备且 `p.time` 立即更新；实测点击后 0.9s 内显示选中 +「连接中…」且播放器时间继续走、后台 5.6s 才 `relay_start`，兼容拖进度 0.9s 内时间已跳到 25:19、后台 4.3s 完成 `relay_start start_ms=1519801`；测试 58 passed（本文） |
| 0.3.7 | 2026-12-26 | 用户要求「任务栏的图标以及窗口左上角的图标，和exe的图标保持一致」「Readme文件的内容明显滞后了，要更新为最新的情况描述，中间的变更就不必提了」→ ① 窗口 / 任务栏图标与 exe 同源：`ViewportBuilder::with_icon(app_icon())`（`assets/rustbox_preview.png` → RGBA `IconData`）保证首帧即有图标；`win::ensure_window_icon(hwnd)` 在 `bind_native` 与 `App::update` 每帧比对 `WM_GETICON`，不一致即 `LoadImageW(GetModuleHandleW(null), MAKEINTRESOURCEW(1), IMAGE_ICON, SM_CXSMICON / SM_CXICON, LR_DEFAULTCOLOR)` 从 exe 自身 `RT_GROUP_ICON` id 1 取系统尺寸档，`WM_SETICON(ICON_SMALL / ICON_BIG)` + `SetClassLongPtrW(GCLP_HICONSM / GCLP_HICON)`；实测 `WM_GETICON = 类句柄`，64px 与 exe 同尺寸逐像素一致（diff 0），32px 视觉一致，标题栏 / 任务栏截图均为黄底白播放图标；② `README_V3_7.md` 重写为**最新情况现状说明**（功能总览 / 用法 / 投屏 / 老设备兼容 / 构建 / 自测 / FAQ / 限制），去掉按版本罗列的「新变化」变更流水；旧版 README / DESIGN 与 `bin/rustbox_v0.3.6_old.exe` 保留不动；测试 58 passed（本文） |
| 0.3.8 | 2026-12-26 | 用户要求「投屏列表，最近投屏的排在前面」「老设备兼容，默认不勾选，同时记住上一次勾选的状态」→ ① 最近投屏置顶：`NativeData` 新增 `cast_recent: Vec<String>`（设备键 `udn:` → `url:` → `name:`，最新在前，最多 8 条）；`cast_connect` 发起投屏即 `note_cast_recent` + `save_native()`；扫描结果到达（`Msg::CastScan`）与重开面板（`cast_open`）时 `order_cast_devices` 稳定排序把最近投屏设备排前、其余保持扫描顺序，并按设备键把 `sel` 跟回原选中设备；② 「老设备兼容」保持 `native.cast_compat` 语义：缺省 / 旧文件无字段 = `false`（默认不勾选），每次点击取反后立即写回 `native.cast_compat`（选中 / 取消都记住），启动时恢复；清理 bin/data 遗留的 `true` 使首次显示不勾选；新增 2 项单测（`cast_recent_moves_to_front_dedupes_and_caps` / `cast_devices_sorted_recent_first_then_scan_order`），测试 60 passed；GUI 实测默认未勾选、投「客厅电视」后重开置顶、勾选重启仍勾选、取消后投「卧室盒子」重启顺序 `卧室盒子→客厅电视→XU-Home→[TV] UA65JU6800` 且不勾选；`README_V3_8.md` 同步更新为最新现状说明（本文） |
| 0.3.9 | 2026-12-26 | 用户要求「标题栏改成和整体风格是一样的，比如切换成深色时也一起深色，比如切换到播放界面时，因为播放界面都是深色的，现在标题栏是浅色的，显得非常突兀。标题栏改成整体风格一致时，有些按钮、布局或表单也可以考虑融合一下」→ ① 新增 `win::ensure_titlebar`（每帧缓存比对）：`DwmSetWindowAttribute` 设 `DWMWA_USE_IMMERSIVE_DARK_MODE`(20/19 回退) + `DWMWA_CAPTION_COLOR`(35) + `DWMWA_TEXT_COLOR`(36) + `DWMWA_BORDER_COLOR`(34)；普通页面标题栏 = 当前调色板 `panel / text / line`（与顶栏同色无缝），播放界面（`player.is_some()`）固定深色 + 纯黑 `(0,0,0)` 标题栏 + `PLAYER_PAL.text`，退出播放器 / 切换主题下一帧恢复；`windows-sys` 增 `Win32_Graphics_Dwm`；② 控件融合：新增 `theme::draw_field_group`，顶栏「搜索框 + 搜索」与设置页「加载新配置」各合并成一张圆角输入条（`TextEdit::frame(false)` + 内嵌主按钮 + 整体 `accent` 聚焦描边），`LIGHT_PAL.input_bg` 改淡冷灰 `(242,245,250)`；实测整窗截图采样：浅色标题栏 `(253,254,255)`、深色 `(14,18,28)`、播放界面 `(0,0,0)`、退出播放器恢复 `(253,254,255)`；测试 60 passed；`README_V3_9.md` 同步更新（本文） |
| 0.3.10 | 2026-12-26 | 用户要求「播放界面增加选集，我的想法是把上一集和下一集都融合为一个入口，叫选集，鼠标移到选集入口时，以浮窗的形式列出选集列表，同时增加“上一集”和“下一集”两个快捷入口。如果你有更好的实现方式，可以用你的」→ 点播底栏删除 `PrevEp / NextEp` 两个按钮，合并为 `PlayerBtn::Episodes`「选集 X/N」（`ep_btn_label`，仅剧集数 > 1 出现，单集电影不出现）；悬停展开剧集浮窗（`draw_ep_panel`，egui `Foreground` 层 `Area` `rb_ep_panel`，6 列网格 × 最多 7 行 + 滚轮 + 滚动条，当前集 `accent_deep` 橙底高亮，头部「第 X / N 集」「正在播放：集名」+ 右侧 80×30「上一集」「下一集」快捷按钮，第一集 / 最后一集禁用）；状态机 `ep_pinned / ep_hover_until(280ms) / ep_hover_off / ep_reveal / ep_scroll / ep_cursor / ep_kbd`（`ep_open = ep_pinned || ep_hover_until.is_some()`）：悬停展开、点击按钮固定 / 收起、点空白或 `Esc` 收起（`Esc` 只关浮窗不退出播放）、收起后指针仍在按钮上不立即重开；悬停判定改用每帧轮询的 `app.fs_cursor`（`win::client_cursor_pos` 换算逻辑像素），修复鼠标经 mpv 视频子窗口移开时 egui 指针停在旧坐标导致无法重开的问题；键盘：浮窗内方向键移动 `ep_cursor`（`ep_move_cursor` 6 列网格）+ `Enter` 切集，点播任何模式 `PgUp / PgDn` 上一集 / 下一集；浮窗展开时视频子窗口临时隐藏（`want_visible && !ep_open`），全屏时控制条不自动隐藏（`show_ctrl` 加 `ep_open`）；按钮矩形统一由 `layout_player_buttons` 计算（绘制与悬停判定共用）；新增 5 项 `gui::player::tests`，`cargo test --release` 65 passed；原生 GUI 实测（`.tools/ep_mock.py` 18641 + `.tools/v310data`）：悬停展开、点第 5 集切到 `/ep/5.mp4`、头部下一集、`PageDown`、滚轮滚动、方向键 + Enter、固定 / 收起 / 移开重开、`Esc`、点空白、全屏 7 行浮窗与逐级 Esc、单集电影无选集入口、键盘焦点 Enter 展开；`README_V3_10.md` 同步更新（本文） |
| 0.3.11 | 2026-12-26 | 用户要求「增加自动跳片头片尾」→ ① `NativeData` 新增 `skip_intro / skip_outro: u32`（缺省 0 = 关闭，最大 `MAX_SKIP_SECS`=600）；设置页新增卡片「播放 · 自动跳过片头片尾」（`views.rs::skip_row`：「片头」「片尾」两行 `-` / 当前值 / `+` 步进 ±5 秒 + 预设芯片 30/60/90/120 秒；`Act::SetSkipIntro / SetSkipOutro` → `save_native()`）；② `PlayerState` 新增 `skip_intro_done / skip_outro_done`（`start_current` 复位），纯函数 `skip_action(pos, dur, intro, intro_done, outro, outro_done, has_next) -> SkipAct::{None, SeekTo(f64), NextEp}`（片尾优先；守卫：总时长须 > 片头 / 片尾 + 5 秒；最后一集 / 单集 `has_next=false` 不跳片尾）；`apply_auto_skip` 在 `poll_player` 末尾执行（仅点播、Playing、未投屏）：片头 `seek_abs` + toast「已自动跳过片头 N 秒」，片尾 `advance_next_episode`（抽出与 `EndFile` 自动连播共用的切下一集函数，同步 `detail.ep_idx` / `ep_cursor` / `ep_reveal` / 历史）+ toast「已自动跳过片尾 N 秒，播放下一集」；③ 新增 3 项 `gui::player::tests`（`skip_action_*`），`cargo test --release` 68 passed；原生 GUI 实测（`.tools/ep_mock.py 18641` + `.tools/v311data`，20 秒测试片，设片头 5 / 片尾 5）：开播跳至 00:05 并 toast、每集约 10 秒自动切下一集（mock 日志 `1.mp4 → 2.mp4 → 3.mp4 → 4.mp4` 间隔 10–11s）、手动拖回 00:02 不重复跳、单集电影过片尾点不切集；`README_V3_11.md` 同步更新（本文） |
| 0.3.12 | 2026-12-26 | 用户纠正 v0.3.11：「片头片尾的偏移时长放在设置里面是不对的，因为每部片的偏移量不同，要放在播放界面，增加两个按钮叫“片头”和“片尾”，点击按钮的时候，把当前播放进度记录为偏移量」→ ① 删除设置页「播放 · 自动跳过片头片尾」卡片（`views.rs::skip_row`）、`Act::SetSkipIntro / SetSkipOutro`、`MAX_SKIP_SECS` 与 `NativeData.skip_intro / skip_outro`；② 新增 `NativeData.skip_marks: HashMap<String, SkipMark{intro: Option<f64>, outro: Option<f64>}>`（键 `站点键|影片 id`，秒，0.1 秒精度；两项皆无移除条目；缺省空 map，旧 `native.json` 直接读）；③ 播放底栏新增 `PlayerBtn::MarkIntro`「片头」/ `PlayerBtn::MarkOutro`「片尾」（`btn_list` 点播分支在「选集」之后，单集电影也有、直播没有，全屏同样显示；已记录时按钮激活态 `Snap.intro_marked / outro_marked`）；`mark_intro / mark_outro` 把当前进度记为偏移：`intro_mark_at(pos)`（<1 秒 = 清除，否则四舍五入 0.1 秒）、`outro_mark_at(pos, dur)`（距结尾 `dur - pos`，总时长未知提示无法记录，<1 秒 = 清除），写 `native.json` + toast；只记录不回跳（置 `skip_intro_done = true` / `skip_outro_done = false`）；投屏中 / 未开始播放 / 缺影片标识给出对应 toast；④ `skip_action`（参数 u32 → f64）与 `apply_auto_skip` 改为按当前影片 `skip_marks` 判定执行；⑤ 新增 1 项单测 `intro_and_outro_marks_from_playback_position`、扩展 `vod_button_list_merges_prev_next_into_episodes` 与 `skip_action_handles_intro_and_outro_together`，`cargo test --release` 69 passed；原生 GUI 实测（`.tools/ep_mock.py 18641` + `.tools/v312data`，20 秒测试片）：设置页已无跳过卡片；停在 00:03 点「片头」→ toast「片头偏移已记录：00:03（本片每集自动跳过片头）」+ 按钮激活 + `skip_marks {"mockep|1": {"intro": 3.0}}`；停在 14.47 秒点「片尾」→ toast「片尾偏移已记录：距结尾 00:05（本片每集自动跳过片尾）」+ `outro: 5.5`；恢复播放越过 14.5 秒自动切第 3 集并跳片头到 00:03（toast「已自动跳过片头 00:03」）；在 00:00.13 点「片头」→ toast「已清除本片片头偏移」、`native.json` 只剩 `outro: 5.5`，重播第 4 集从 00:00.7 正常开始不再跳；单集电影、全屏控制条同样有「片头」「片尾」按钮；`README_V3_12.md` 同步更新（本文） |
| 0.3.13 | 2026-12-26 | 用户要求「片头片尾左键点击是把当前播放进度记录为偏移量，右键点击是清除偏移设置。设置偏移量后，在片头片尾按钮内显示偏移量，不要占用过大空间，比如在片头的文字下面加小字的偏移量，偏移量使用mm:ss方式显示」→ ① 右键清除：`draw_player` 返回 `(左键点击, 右键点击)`，新增 `on_btn_right`（仅响应「片头」「片尾」）→ `mark_intro(app, true)` / `mark_outro(app, true)` → `clear_skip_mark(app, key, intro)`（清对应字段、两项皆无移除条目、`save_native`、toast「已清除本片片头 / 片尾偏移」；本来没有 → toast「本片尚未设置片头 / 片尾偏移」；只要求点播 + 有影片标识，不要求正在播放）；取消 v0.3.12 的「开头 / 结尾 1 秒内再点 = 清除」；② 左键只记录：`intro_mark_at` / `outro_mark_at` 改回返回 `Option<f64>`，开头 / 结尾 1 秒内 → `None`（toast「当前位置太靠前… / 当前位置在结尾 1 秒内…」，不动已有偏移）；③ 按钮内小字：`Snap.intro_marked / outro_marked`（bool）→ `Snap.intro_mark / outro_mark: Option<f64>`；新增 `btn_sub_label(btn, intro, outro)`（→ `fmt_mark_time`，`mm:ss` / `h:mm:ss`）与 `theme::draw_button_with_sub(p, pal, rect, focused, hovered, label, sub: Option<&str>, primary)`（有 sub 时主文字上移略缩、小字贴下：窗口 14.5px@-7 + 10px@+10，全屏 13.5px@-5.5 + 9px@+8.5，小字 `mix(tc, fill, 0.45)`；`draw_button_with` 改为委托 `sub=None`；按钮宽度公式不变）；④ `intro_and_outro_marks_from_playback_position` 按新语义更新并加 `btn_sub_label` 断言，`skip_action_handles_intro_and_outro_together` 适配新返回类型，`cargo test --release` 69 passed；原生 GUI 实测（`.tools/ep_mock.py 18641` + `.tools/v313data`，20 秒测试片）：00:03 左键「片头」→ 按钮两行「片头 / 00:03」+ 激活描边；14.467s 左键「片尾」→「片尾 / 00:05」；全屏 34px 按钮同样两行；右键「片头」→ toast「已清除本片片头偏移」、按钮恢复单行、`native.json` 只剩 `outro: 5.5`；右键「片尾」→ `skip_marks` 变 `{}`；再右键 → 「本片尚未设置片尾偏移」；00:00.067 左键「片头」→ 「当前位置太靠前…」且不写入；重记后恢复播放越过 14.5s 自动切第 2 集并跳片头到 00:03；`README_V3_13.md` 同步更新（本文） |
| 0.3.14 | 2026-12-26 | 用户四点要求：①「兼容老设备的投屏，似乎没有根据当前播放的进度来。比如我当前看到3分钟，这个时候点投屏，投屏是从0开始」→ `App::cast_start_ms(pos, dur)`（<2 秒 → 0，否则毫秒取整、夹到 `(dur-1s)`）传给 `spawn_cast_relay(..., start_ms)`，兼容投屏中继以当前进度 `-ss` 起转（普通投屏不变）；②「退出当前播放时，需要记住播放的进度，下次播放能回到上一次的进度」→ `NativeData.resume: HashMap<String, ResumePos>`（键 `site|id|ep_idx`，`RESUME_CAP = 300`）、`pos_action(pos, dur)`（<3s Skip / 结尾 3s 内 Clear / 否则 Save 0.1s）、`save_progress(app, completed, notify)`（`close_player` toast「已记住播放进度 mm:ss」、`start_current` 先记旧段、每 5 秒静默保存、`EndFile` EOF 与 `advance_next_episode` 清记录、`cast_connect` / `cast_stop` 静默保存）、`FileLoaded` 按 `resume_to` seek + toast「已回到上次播放位置 mm:ss」、`purge_resume_for` 随删除历史清除、首页「继续观看」副标题「看到第 N 集 mm:ss · 点击继续」；③「本机播放时，鼠标有一段时间没在播放界面上移动（比如5秒钟），自动隐藏底部的控制信息，当鼠标移动回播放界面再显示」→ `CTRL_IDLE_MS = 5000`，窗口 / 全屏统一 `show_ctrl`，`bar_h = show_ctrl ? base_bar_h : 0`（原全屏 2.8s、窗口常驻）；④「在播放界面找一个位置，放一个圆圈，里面是一个小“i”的图标。当鼠标移上去时，显示当前播放视频的详细信息，主要包括播放地址、视频的编码等」→ 控制条最右侧信息圆（`INFO_BTN_R = 14`，`layout_player_buttons` 预留 `INFO_RESERVE = 36`，`gap` 随 `scale` 缩放）、悬停隐藏 mpv 子窗口弹出 `draw_info_card`（`info_tech_rows`：视频编码 / 画面 / 音频编码 / 解码方式 / 码率；`wrap_chars` 折行播放地址与原始地址；投屏中只显示状态 + 地址；`mpv.get_prop_i64` 读声道数；`info_hover_until` 续期 260ms）；修两处投屏进度估算 bug（`cast_watch_pos()`：中继已转出时间不能当本机位置；`cast_stop` 先存后 take 并清零 `p.time`）；新增 6 项单测，`cargo test --release` 75 passed；原生 GUI 实测（`.tools/v314data` + `.tools/ep_mock.py 18641` + `.tools/cast_mock.py 18611`）：`relay_start ... start_ms=7667`、断开投屏后 toast「已回到上次播放位置 00:07」、静止 5.8 秒控制条隐藏 / 移动即现、信息卡片显示 H264 / 320×180·15fps / AAC 44100Hz 1 声道 / d3d11va / 69 kbps / `http://127.0.0.1:18641/ep/3.mp4`；`README_V3_14.md` 同步更新（本文） |
| 0.3.15 | 2026-12-26 | 用户要求「关闭窗口后，要记住上次的大小和位置，以便重新打开时还原」→ ① `NativeData.window: Option<WindowGeom>`（`{w, h, x, y, max}`，egui 逻辑点：客户区尺寸 / 外层窗口左上角 / 最大化关闭；`sanitized()` 丢弃非有限 / `<1` / -32000 坐标并夹到 `[960×600, 8000×6000]`；`skip_serializing_if = "Option::is_none"`，旧 `native.json` 直接可读）；② `gui::run` 读 `window` → `ViewportBuilder::with_inner_size([w,h]).with_position([x,y])`（默认 `1280×720`，`min_inner_size = [960,600]`），**不用 `with_maximized`**（实测 Windows 建窗时位置 / 尺寸会把最大化冲掉）→ `pending_maximize` 在拿到 `main_hwnd` 的第一次 `track_window_geom` 发 `ViewportCommand::Maximized(true)` 并 return；③ `App::track_window_geom` 每帧（`ensure_titlebar` 之后）读视口 `maximized / minimized / fullscreen / inner_rect / outer_rect`：`!full && !min` 时更新 `win_max`，`!max` 时更新 `win_geom`，与 `native.window` 不同则 350ms 节流 `save_native()`（否则 `request_repaint_after(360ms)` 补写）；④ `persist_window_geom` 由 `eframe::App::on_exit` 调（同时 `player::save_progress_quiet`：点 × / Alt+F4 关窗也记当前集进度）；⑤ `win::ensure_on_screen(hwnd)`（`MonitorFromRect(MONITOR_DEFAULTTONULL)` 为空 → 主显示器 `rcWork` 居中 + `SetWindowPos(SWP_NOSIZE|...)`），首次拿到 `main_hwnd` 调一次；新增单测 `window_geom_sanitizes_and_round_trips`，`cargo test --release` 76 passed；原生 GUI 实测（`.tools/v315data` + `.tools/test_geom_v315.py` + `.tools/test_geom_v315_s7.py`）：`(160,120) 2300×1400` 关窗重开完全还原、最大化关窗重开即最大化且还原回 `(160,120) 2300×1400`、离屏 `(5000,3000)` 启动挪回 `(427,226) 2026×1371` 并落盘 `x:213.5,y:113.0`、播放 4.5 秒 `WM_CLOSE` 关窗写 `resume {"mockep|1|42": {"pos": 4.3, "dur": 20.0}}`；`README_V3_15.md` 同步更新（本文） |
| 0.3.16 | 2026-12-26 | 用户问「那个I的小图标在投屏状态时显示的播放地址是原始的地址吧？是否可以把转码后的地址也加上？」→ 把信息卡片地址行拼装抽成纯函数 `info_url_rows(resolved, raw_url, cast_url)`（`src/gui/player.rs`）：`播放地址`（解析后的片源地址，为空用原始地址，都空给占位）→ `转码地址`（仅老设备兼容投屏中继运行且 `cast_relay.url` 非空：`http://<本机 IP>:<端口>/cast/<token>.ts`，最多 2 行，trim 首尾空白）→ `原始地址`（仅解析出最终地址且与原始不同时，修了 resolved 为空时重复列原始地址的问题）；`draw_player` 由 `snap.cast_relay` 取 `url` 传入，行数照旧计入 `info_card_height`；普通投屏无中继不显示转码地址；新增单测 `info_url_rows_lists_source_and_cast_relay_addresses`，`cargo test --release` 77 passed；原生 GUI 实测（`.tools/drive_v316_cast.py` + `.tools/v316data` / `.tools/v316normal` + `ep_mock.py 18641` + `cast_mock.py 18611`）：兼容投屏卡片显示「播放地址 `http://127.0.0.1:18641/ep/1.mp4` / 转码地址 `http://172.16.234.21:53524/cast/91f38f07dab36a85.ts`」（与 mock 收到的 `SetAVTransportURI` CurrentURI 一致），普通投屏卡片只有状态 + 播放地址；`README_V3_16.md` 同步更新（本文） |
| 0.3.17 | 2026-12-26 | 用户反馈「投屏时没有按照设定的，自动跳片头片尾」→ 根因两条：`apply_auto_skip` 开头 `if app.cast.active.is_some() { return; }` 投屏中完全不判定；投屏中换集 / 换线 / 换台的 `cast_play_remote` 总是 `cast_play_at(url, title, 0)` 从 0 起转，新一集片头不会被跳过。改动：① `player.rs` 新增纯函数 `cast_intro_start(pos, dur, intro, intro_done) -> Option<f64>`（本片有片头偏移、`pos < intro`、`!intro_done`、`pos ≥ 0` 有限、`dur > 0` 时 `dur > intro + 5`（`dur` 未知视为可跳）→ `Some(intro)`）与 `cast_start_plan(app) -> (i64, Option<f64>)`（命中则 `(round(intro×1000), Some(intro))`，否则 `(App::cast_start_ms(p.time, p.dur), None)`，仅点播）；② `cast_connect`（兼容投屏起点）与 `cast_play_remote`（投屏中换集 / 换线 / 换台 / 自动连播）改用 `cast_start_plan`，命中后置 `p.skip_intro_done = true` + toast「已自动跳过片头 mm:ss」，中继直接从片头之后起转；③ `apply_auto_skip` 改为：本机播放照旧，老设备兼容投屏且中继在跑、电视已连上（`cast.compat && cast.relay.is_some() && cast.pos_t0.is_some()`）时用 `app.cast_watch_pos()`（电视播放位置估算 = 中继起点 + 电视连上后经过的时间，夹在已转出媒体与总时长内；不能用 `p.time`，那是中继已转出、超前电视的时间）判定：片头 `SkipAct::SeekTo` → `cast_seek_to(app, sec)`（置 `p.time` 后 `cast_seek` 让中继从片头之后重建、电视重新 `Stop / SetAVTransportURI / Play`）+ toast；片尾 `SkipAct::NextEp` → `advance_next_episode` → `cast_play_remote` → 新一集中继直接以片头之后为起点（toast「已自动跳过片头 mm:ss」）；普通投屏不参与；`fmt_mark_time` 改 `pub(crate)`；新增单测 `cast_intro_start_only_skips_when_inside_intro_and_not_done`，`cargo test --release` 78 passed；原生 GUI 实测（`.tools/drive_v317_cast.py` + `.tools/v317data` + `.tools/ep_mock.py 18641` + `.tools/cast_mock.py 18611` + 新写的 `.tools/tv_pull.py` 假电视慢速长连接拉流）：`skip_marks {"mockep|1": {"intro": 3.0, "outro": 5.0}}`、播到 9.4 秒点投屏 → 中继日志 `relay_start ... start_ms=9400`；电视播到约 15.6 秒（9.4 + 6.2）自动跳片尾切第 2 集，中继日志 `relay_start ... start_ms=3000`、界面「第03集」+ toast「已自动跳过片头 00:03」；之后每集约 12 秒（3.0 → 15.0 片尾点）自动切到下一集，中继 `start_ms=3000` 再两次、截图「第04集」（`v317_cast_ep1/2/3.png`）；`README_V3_17.md` 同步更新（本文） |
| 0.3.18 | 2026-12-26 | 用户四点播放界面优化：1) 剧名底下的信息行去掉、内容挪到视频信息卡片；2) 选集移到剧名旁边；3) 画面支持点击暂停 / 播放；4) 投屏 / 全屏按钮移到顶部标题栏以图标呈现。改动：① `player.rs` 新增 `SourceCtx` + `info_source_rows(kind, &ctx)`（点播 `剧集 / 集名 / 站点 / 线路 / 解析`，直播 `频道 / 来源`，投屏中追加 `投屏 投屏中：设备名`），`Snap` 去掉 `sub` 改带 `ep_name / site_name / via / parse_no / live_ch / live_total`，卡片内容 = 来源行 + `info_tech_rows`，卡片副标题只留剧名；`draw_player` 删除剧名底下副标题行。② 新增纯函数 `ep_chip_geom(screen, fullscreen, bar_top, title, ep_label) -> (截断剧名, Option<Rect>)`，`btn_list` 去掉 `Episodes / Cast / Fullscreen`（点播底栏 = `« 10 秒 · 暂停/播放 · 10 秒 » · 片头 · 片尾 · 换线路* · 换解析* · 退出`，直播 = `上一频道 · 暂停/播放 · 下一频道 · 退出`），剧名右侧画「选集 X/N」圆角小标签（悬停 / 浮窗打开高亮；悬停展开 / 点击固定 / 空白与 `Esc` 收起 / 方向键 / `Enter` / `PgUp·PgDn` 状态机不变，浮窗锚定该标签）。③ 画面点击暂停 / 播放：`win::left_button_state()` 轮询 `GetAsyncKeyState(VK_LBUTTON)`，`PlayerState.video_click_down` 取按下沿（初始 `true` 避免进入播放器那一下误触），纯函数 `video_click_toggles(down, prev_down, playing, overlay_open, cursor, video)` 判定 → `toggle_pause`；投屏中 / 解析与缓冲 / 面板 / 浮窗 / 信息卡片 / 控制条内不触发。④ 标题栏图标：`win.rs` 新增 owner 覆盖窗 `RustBoxTitleIcons`（`WS_POPUP \| WS_CLIPSIBLINGS`、`WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE`）+ 主窗口 `SetWindowLongPtrW(GWLP_WNDPROC)` 子类化（`CallWindowProcW` 转发，`WM_WINDOWPOSCHANGED / WM_MOVE / WM_SIZE / WM_SHOWWINDOW` 后 `reposition_title_icons`）+ `title_overlay_rect`（`DWMWA_EXTENDED_FRAME_BOUNDS` 求标题栏高，系统按钮宽 `cap_h × 1.4375`）+ `paint_title_icons`（32 位位图抗锯齿自绘投屏 / 全屏图标，`StretchDIBits` 输出，悬停高亮、投屏中强调色）+ `take_title_action` 原子动作；`gui/mod.rs::update` 每帧 `win::sync_title_icons(main, ctx, player.is_some() && !fullscreen, cast.is_some())` 并处理 `TITLE_ACT_CAST → cast_open()` / `TITLE_ACT_FULLSCREEN → set_fullscreen(!fullscreen)`；全屏时图标隐藏，`player::handle_keys` 新增 `C → cast_open()`（`Esc` 先退全屏 / `F` 切换全屏照旧）；`Cargo.toml` 加 `Win32_UI_Input_KeyboardAndMouse` 特性；`version = "0.3.18"`。单测：删 `vod_button_list_merges_prev_next_into_episodes`，新增 `bottom_bar_omits_episodes_cast_and_fullscreen`、`ep_chip_sits_next_to_title_and_stays_in_left_block`、`info_card_carries_source_rows_moved_from_title_area`、`video_click_toggles_pause_only_on_press_inside_picture`，`cargo test --release` → 81 passed / 0 failed / 1 ignored。原生 GUI 实测（`.tools/drive_v318_play.py` + `.tools/drive_v318_keys.py` + `.tools/drive_v318_dbg2.py`，`--data-dir ../.tools/v318data` + `.tools/ep_mock.py 18641`）：整窗截图标题栏右侧两个图标（`v318_play_full.png`）；选集入口在剧名旁、悬停展开（`v318_ep_hover.png`）/ 点击固定（`v318_ep_pinned.png`）/ 点画面空白收起且不暂停（`v318_ep_closed.png`）；点画面暂停（`v318_paused.png`）再点恢复（`v318_resumed.png`）；信息卡片含 `剧集 第 1 / 60 集 / 集名 第01集 / 站点 本地测试站 / 线路 直链`（`v318_info.png`）；标题栏投屏图标弹出投屏面板（`v318_cast_panel.png`）、`Esc` 关闭仍在播放（`v318_cast_closed.png`）；全屏图标进入全屏、覆盖窗隐藏（`v318_fullscreen.png`），`Esc` 退全屏回 1280×720、图标恢复（`v318_unfull.png`）；`C` 打开投屏面板（`v318_cast_key.png`）；底栏无选集 / 投屏 / 全屏按钮；`README_V3_18.md` 同步更新（本文） |
| 0.3.19 | 2026-12-26 | 用户三点要求：1) 标题栏图标悬停要有文字提示（如「投屏」「全屏」），全屏后没有退出全屏按钮——全屏时鼠标移到顶部显示标题栏、全屏按钮可点以退出全屏；2) 点画面暂停时正中显示大的悬浮图标明确暂停效果，点该图标又可恢复播放；3) 选集浮窗的「上下集」那一栏挪到底部以便就近快速切换。改动：① 悬停提示：新增 owner 弹窗 `RustBoxTitleTip`（`WS_POPUP \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE \| WS_EX_TRANSPARENT`，`WM_NCHITTEST → HTTRANSPARENT`）与纯函数 `title_tip_text(idx, cast_on, fullscreen)`（「投屏 (C)」「投屏中 · 点击查看」「全屏 (F)」「退出全屏 (Esc)」）；`title_icons_proc` 的 `WM_MOUSEMOVE / WM_MOUSELEAVE` 驱动 `title_tooltip_show / hide`；`title_tooltip_show` 用 `GetTextExtentPoint32W` 量字宽、`CreateRoundRectRgn` 圆角 7px、`SetWindowPos(SWP_NOACTIVATE \| SWP_NOZORDER \| SWP_SHOWWINDOW)`，`paint_title_tip` 用 `FillRect / FrameRgn / DrawTextW` 画深色圆角提示；拖动时 `reposition_title_icons` 跟随重 show。② 全屏顶栏 / 退出全屏：`player.rs` 新增纯函数 `fs_top_bar_visible(fullscreen, cursor_y, screen_top)` 与 `App.fs_top_bar`，全屏光标位于顶部 48px 内时 `draw_player` 画 48px 纯黑顶栏（底线 + 剧名）并将 `video_rect.top` 下移 48px；`win.rs` 新增 `fs_icon_rect(left, top, right, ppp)`（`FS_TOP_H = 48`、`FS_ICON_BTN = 48`、`FS_ICON_MARGIN = 12`）贴屏幕右上角，全屏时右图标画 `kind = 2`「退出全屏」（`exit_fullscreen_cov` 四角向内箭头）；`sync_title_icons` 增 `fullscreen` 参数并写入 `TITLE_FS / TITLE_PPP / TITLE_MAIN`，`visible = player.is_some() && (!fullscreen \|\| fs_top_bar)`，`TITLE_LAST_RECT` 去重；点击 `TITLE_ACT_FULLSCREEN` → `set_fullscreen(!fullscreen)`。③ 暂停大浮标：新增分层窗 `RustBoxPauseBadge`（`WS_POPUP`、`WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE \| WS_EX_LAYERED \| WS_EX_TRANSPARENT`，`WM_NCHITTEST → HTTRANSPARENT` 鼠标穿透）；`paint_pause_pixels` 生成预乘 alpha ARGB 位图（圆底 + 圆环 + 白三角，覆盖率抗锯齿），`render_pause_badge` 用 `CreateDIBSection + UpdateLayeredWindow(ULW_ALPHA)` 真 alpha 透明，`PAUSE_RECT` 去重；`draw_player` 每帧 `sync_pause_badge(main, pause_badge_wanted(status, paused, casting, overlay_open), video_rect.center(), PAUSE_BADGE_D = 136, ppp)`，`App::update` 在 `player.is_none()` 时 `hide_pause_badge()`；点浮标由画面左键轮询接管（落在 `video_rect` 内 → `toggle_pause`）。④ 选集浮窗：`EP_HEAD_H = 66 → 62`、`EP_FOOT_H = 40 → 48`，新增纯函数 `ep_quick_rects(panel) -> (prev, next)`（80×30、间隔 8、距底 9、左起 `panel.left + EP_PAD`）；头部去掉两按钮（只留标题 / 第 X / N 集 / 正在播放集名，副标题可用宽改为整行），底部画「上一集」「下一集」+ 右侧小字提示；`ep_step` 不清固定态。单测 +6：`gui::player::tests` 新增 `fs_top_bar_shows_only_in_fullscreen_when_cursor_near_top`、`pause_badge_only_when_local_playback_is_paused_and_clear`、`ep_panel_quick_buttons_move_to_footer_next_to_bar`；新增 `win::tests` 3 项 `title_tip_texts_cover_cast_and_fullscreen_states`、`fs_icon_rect_sits_at_top_right_and_hides_when_too_narrow`、`pause_badge_pixels_are_transparent_outside_and_bright_in_center`；`cargo test --release` → 87 passed / 0 failed / 1 ignored；原生 GUI 实测（`.tools/v319data` + `.tools/drive_v319.py`）：悬停提示、暂停浮标（点浮标恢复）、选集底部下一集 / 上一集、全屏顶栏显示 / 隐藏、退出全屏图标点击、全屏投屏图标、`Esc`；`version = "0.3.19"`；`README_V3_19.md` 同步更新（本文）。 |
| 0.3.20 | 2026-12-26 | 用户两点要求：1) 播放界面的投屏按钮和全屏按钮再放大一些（现在看起来不是很明显）；2) 播放界面点右上角关闭按钮不退出整个应用程序，而是回到播放前的页面。改动：① 图标放大：`win.rs` 新增 `const TITLE_ICON_SCALE: f32 = 0.68`（原 0.46）与纯函数 `title_icon_px(bar_h)`，`draw_title_icon` 的 `ip` 改用它（200% 缩放 58px 标题栏约 27px → 39px）；窗口模式 `title_overlay_rect` 图标格宽 `cap_h × 1.25 → 1.5`（悬停格同步变大）；全屏 `FS_ICON_BTN = 48 → 56`；`paint_title_icons` 普通态色 `(204,211,224) → (228,233,242)`、悬停 `(255,255,255)` + 格底 `(40,46,62)`、投屏中悬停 `(255,226,148)`；悬停提示按 `TITLE_BTN_W` 自动跟随放大后的图标。② 关闭回上一页：`gui/mod.rs` 新增纯函数 `close_request_returns_to_previous(playing)`，`App::update` 开头检测 `ctx.input(|i| i.viewport().close_requested())` → 在播放器里发 `egui::ViewportCommand::CancelClose` 并 `player::close_player(self, ctx)`（保存进度 + toast、停 mpv、隐藏视频、`cast_forget`、全屏则回窗口模式），路由不变停留在播放前的页面；不在播放器里不取消，`on_exit` 照常落盘退出。单测：`win::tests` 更新 `fs_icon_rect_sits_at_top_right_and_hides_when_too_narrow`（每格 56）并新增 `title_icon_glyph_is_large_enough_in_title_bar`；`gui::mod::tests` 新增 `close_request_returns_to_previous_page_only_in_player`；`cargo test --release` → 89 passed / 0 failed / 1 ignored；原生 GUI 实测（`.tools/v320data` + `.tools/drive_v320.py`）：窗口覆盖窗 174×58（原 146×58）、全屏覆盖窗 224×96（原 192×96）、悬停提示仍居中；播放 6.7 秒 `WM_CLOSE` → 进程存活、回详情页、toast「已记住播放进度 00:06」、`resume["mockep|1|0"].pos = 6.7`；全屏中 `WM_CLOSE` → 回详情页并恢复 1280×720 窗口；详情页 `WM_CLOSE` → exit 0；`version = "0.3.20"`；`README_V3_20.md` 同步更新（本文）。 |
