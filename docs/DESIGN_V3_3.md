# RustBox 设计文档 v3.3（v0.3.3）

> **文档约定（v0.3.2 起）**：**本文正文只记录「截至当前版本的最新设计要求」**——v3 / v3.1 / v3.2 / v3.3 的全部有效设计已合并进正文，
> 不再在正文里标注「某版本改了什么」；中间过程的需求变更统一按版本记录在文末 **§14 变更记录**。
> 以后每次迭代：直接修订正文 + 在 §14 追加一行。
>
> 前序文档保留不覆盖：[`DESIGN.md`](DESIGN.md)（v1：HTTP 服务 + 浏览器播放器）、[`DESIGN_V2.md`](DESIGN_V2.md)（v2：原生 egui 窗口 + libmpv 嵌入）、
> [`DESIGN_V3.md`](DESIGN_V3.md)（v0.3.0：RustBox 更名 + 三入口顶栏 + 双栏点播 + 浅深主题）、[`DESIGN_V3_1.md`](DESIGN_V3_1.md)（v0.3.1：滚动 / 进度条修复）、
> [`DESIGN_V3_2.md`](DESIGN_V3_2.md)（v0.3.2：全屏 / 投屏 / 外观按钮 / 历史删除 / 精致化）。
> v1 / v2 的内核（配置解析、CMS 适配、解析器、代理、缓存、`--web` 模式）不变，本文不再重复，只描述 v3 起的界面与播放层设计。

## 0. 一句话

**RustBox 是纯原生 Rust 桌面客户端（egui 自绘界面 + libmpv 嵌入播放）。当前界面的基线是：顶栏「点播 / 直播 / 设置 + 常驻搜索框 + 右上角深浅色切换按钮」，
点播页「左侧频道栏（筛选 / 标签 / 响应时间排序 / 测速）+ 右侧内容」双栏，浅色 / 深色主题（默认跟随系统）；
播放器支持进度条点击拖动、全屏播放与 DLNA/UPnP 投屏（按本机每个 IPv4 网卡接口逐接口 SSDP 搜索，多网卡机器也能发现局域网电视）；「继续观看」可单条删除 / 清空。**

## 1. 需求（用户原文要点，全部有效）

**v0.3.3 新增需求**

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
| 设置页脚注 | `RustBox v0.3.3` |
| mpv `user-data` / `title` | `RustBox` |
| 数据模型 | 完全兼容 TVBox 订阅格式与旧 `data/native.json`（新增字段全部带默认值） |
| 文档 | `DESIGN_V3_3.md`（本文）/ `README_V3_3.md`；旧版本文档与 `bin/rustbox_v0.3.0_old.exe` `bin/rustbox_v0.3.1_old.exe` `bin/rustbox_v0.3.2_old.exe` 保留不动 |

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
- 搜索区（在外观按钮左侧）：`search_right = tbtn.left() - 12`；输入框宽 `clamp(0.30 × 宽, 190, 320)`、高 36、圆角 `R_BTN`，左侧 32px 内边距，内置放大镜图标（`icon_search`）与占位「搜索片名，回车搜索」；右侧紧邻主按钮「搜索」（`accent` 底）。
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
3. **加载新配置**：输入框（支持 TVBox 订阅地址、本地 JSON 路径、内联 JSON、裸 CMS 地址）+ 「加载」主按钮；成功自动保存并下次沿用，远程失败回退上次成功缓存。
4. **频道列表**：每行状态标记（绿 = 可用，红 = 不支持）+ 站点名（拆分为名称与 `#标签`）+ 地址（`dim`）+ 右对齐实测响应时间徽标；超过 120 个时标题注明「此处仅列出前 120 个」。
5. 页脚：`RustBox v0.3.3  原生客户端 · 数据目录 …` + 快捷键一行：`方向键移动 · Enter 确认 · Esc/Backspace 返回 · Tab 筛选频道 · 直接输入或按 / 搜索 · F 全屏 · 播放中按 ↑ 选中控制条按钮（进度条可点/拖、全屏、投屏）· 首页历史卡片悬停或选中后按 Delete 删除记录`。

## 6. 频道测速与排序（ADR #19 / #20 / #21）

- **定义**：对每个受支持站点计时调用 `cms::home(&http, &site)`，墙钟耗时记为 `ms`；外层 `tokio::time::timeout(5s)` 超时记「不可用」。
- **并发与流式**：`buffer_unordered(28)`，结果逐条 `Msg::Probe{epoch, key, out}` 回传；当前站点排最前；刷新配置递增 `epoch` 丢弃旧批次。350 个受支持站全量约 14s，首屏 2s 内已有结果。
- **缓存**：测速到的 `ListPage` 存入 `probe_home[key]`，切频道瞬间显示；刷新 / 加载新配置时失效。
- **排序**（`SortMode::Latency` 默认）：`Ok(ms)` 升序 → 未测 → 失败，稳定排序；`Default` 保持配置顺序；两种模式都先应用筛选。
- **重绘频率**：测速进行中 / 播放中 / 投屏面板打开或扫描中 → 80ms；空闲 400ms。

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

## 8. 播放器

`player.rs` 负责：解析（直链 / 解析器并发）→ libmpv 嵌入子窗口播放 → 进度轮询 → 换集 / 换线路 / 换解析 / 全屏 / 投屏。视频画面是独立 mpv 子 HWND（D3D11，`vo=gpu`，`hwdec=auto-safe`），**永远盖在 egui 画布之上**——所有需要盖在视频区之上的 egui 内容（全屏控制条、投屏面板、toast）都必须先让视频子窗口让出对应区域或隐藏子窗口。

### 8.1 控制条（窗口模式，高 92px）

- 底栏底色 `rgb(7,9,15)` + 顶部 1px `line`；左侧信息区宽 `clamp(0.30 × 宽, 240, 400)`：标题（18px）+ 副标题（12.5px `dim`）：
  - 点播：`第 k / N 集 · 剧集名 · 站点名 · 线路（via）`（手动换解析后追加 `· 解析#k`）；
  - 直播：`直播 · 第 k / N 台 · 频道列表来自当前直播源`；
  - 投屏中追加 `· 投屏中：设备名`。
- 按钮（高 42，中心 `bar.top + 44`，字号 15，宽度按字数计算后 `clamp(56, 132)`，总宽超出时等比缩放，间隙 10）：
  - 点播：`上一集 · « 10秒 · 暂停/播放 · 10秒 » · 下一集 · 换线路* · 换解析* · 投屏/投屏中 · 全屏/退出全屏 · 退出`（`*` 仅当线路数 > 1 / 解析器数 > 0 才出现）；
  - 直播：`上一频道 · 暂停/播放* · 下一频道 · 投屏/投屏中 · 全屏/退出全屏 · 退出`（直播暂停仅本地有效，投屏中不可用并 toast 提示）。
- 右侧时间标签：点播 `mm:ss / mm:ss`（右上角），直播显示「直播」。
- 键盘：`↑` 进入按钮条（焦点环 2.5px），`←/→` 移动，`Enter / Space` 触发；`↓` 回到画面；`Esc` 关闭（全屏时先退全屏）；`F` 切换全屏；点播 `←/→`（未进入按钮条时）为 ±10s；`Space` 播放 / 暂停。

### 8.2 进度条（点击 / 拖动，ADR #30）

- 命中区：点播且已取到时长且 `Playing`（暂停时 `PlayStatus` 仍为 `Playing`，暂停也可拖）；轨道 `x = 22 .. right-22`、`cy = bottom - 13`，可见高 4px（悬停 / 拖动 6px）；命中区高 ~28px、左右各外扩 10px，`click_and_drag` + 手型光标，不与按钮条重叠。
- 按下 / 拖动：`f = clamp((x - left) / w, 0, 1)`，时间标签与已播轨道即时跟随（`drag_frac`），拖柄 5.5 → 7.5px，拖柄上方 64×24 目标时间气泡（在控制条内，`cy - 25`）；松手 / 单击才发 `PlayerBtn::SeekTo(f × dur)`。
- `seek_abs`：仅点播、`dur > 0`、`Playing`；目标夹在 `[0, dur - 0.3]`；先更新 `p.time` 再 `seek <秒> absolute`，随后由 `time-pos` 校正。

### 8.3 全屏播放

- **状态**：`App.fullscreen: bool` + `ViewportCommand::Fullscreen(on)`；`set_fullscreen(app, ctx, on)` 统一切换并刷新 `fs_last_activity`、清 `fs_cursor`。
- **进入 / 退出**：
  - 播放器内：点「全屏」按钮（`PlayerBtn::Fullscreen`）或按 `F`；全屏时按钮文字变 `退出全屏`；
  - `Esc`：全屏下**第一次只退出全屏**，再按一次才关闭播放器（`handle_keys`：`if fullscreen { set_fullscreen(false) } else { close_player }`）；
  - 关闭播放器（`close_player`）时若在全屏，先退回窗口模式；
  - 主界面（无播放器）按 `F` 同样切换窗口全屏；之后打开播放器沿用该全屏状态。
- **窗口模式**：布局与 §8.1 完全一致（控制条 92px 常驻，视频区为上方剩余区域）。
- **全屏模式**：画面铺满整屏，控制条改为 **70px 高**，并且只在「有操作」时显示：
  - 显示条件 `show_ctrl = !playing || cast.open || toast_visible || btn_focus || pointer_down || near_bottom || fs_last_activity < 2.8s`：
    - `playing` = `Playing && !paused && !casting`（暂停 / 缓冲 / 出错 / 投屏中时控制条常驻）；
    - `near_bottom`：光标位于屏幕底部 120px 内；
    - `fs_last_activity`：最近一次「有操作」（任意按键 / 鼠标按下 / 光标位置变化）的时刻，2.8s 内视为活跃。
  - **光标位置轮询**：全屏时鼠标可能停在 mpv 子窗口上（父窗口收不到移动事件），因此在 `draw_player` 每帧用 `win::client_cursor_pos(main_hwnd)`（`GetCursorPos` + `ScreenToClient`，物理像素）轮询，与 `fs_cursor` 不同即刷新 `fs_last_activity`。
  - **让出 70px**：`show_ctrl` 为真时 `bar_h = 70`、视频子窗口高 = 屏高 − 70（控制条可读可点，进度条在 `bar.top + 14`、命中区 `bar.top+1 .. bar.top+30`，按钮中心 `bar.top + 46`）；为假时 `bar_h = 0`，画面恢复整屏。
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
   - `play(dev, url, title)`：`SetAVTransportURI`（`InstanceID=0`、`CurrentURI=url`、`CurrentURIMetaData=didl_meta` 实体转义）→ 150ms → `Play`（`Speed=1`）。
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
}
```

- 打开 `cast_open()`：`open = true`，清错误；`devices` 为空且未在扫描 → `cast_scan()`（后台 `discover(2600ms)` → `Msg::CastScan{seq, res}`）。
- 结果：`CastScan` 序号不匹配丢弃；成功写 `devices` 并把 `sel` 夹在范围内。
- 连接 `cast_connect(dev)`：`busy` 时忽略；取 `player.resolved`，为空 → toast「片源地址尚未解析完成，请稍候再投屏」；后台 `dlna::play(dev, url, title)` → `Msg::CastPlayed{seq, dev, res}`。
  - 成功且**不是**当前已投屏设备（首次投屏 / 换设备）：`active = Some(dev)`、关面板、`mpv.stop()`、`p.time = p.dur = 0`、toast「已投屏到 设备名」；界面切到「投屏中」：视频子窗口隐藏，画面区显示投屏图标 + 「正在投屏到 X」+ 提示，副标题追加 `· 投屏中：X`，按钮变「投屏中」。
  - 成功且是同一设备（换集 / 换台后的同步）：静默成功，不重复 toast。
  - 失败：面板开着 → 状态行红字 `err`；面板已关（换集同步失败）→ `err` + toast「投屏失败：原因」。
- **投屏中操作**：
  - 换集 / 换线路 / 换解析 / 换台 / 自动连播：`start_current`（Live 分支）与 `on_resolved` 不再本机 `load_media`，改为 `p.status = Playing` + `cast_play_remote(url, title)`（后台 `play` 同步到电视）。
  - 暂停 / 继续：toast「投屏中由电视控制播放；在「投屏」面板可断开投屏」。
  - 进度条：投屏中不可拖动（`can_seek` 要求 `!casting`）。
  - 点「投屏中」：打开面板（`devices` 已缓存时不重新扫描），显示绿色状态「已投屏到：X」、该设备行高亮 + 右侧「已投屏」，底部出现「断开投屏」按钮。
- 断开 `cast_stop()`：`active.take()` → 后台 `dlna::stop(dev)` → `Msg::CastStopped`；toast「已断开投屏」；若播放器仍在 → `start_current` 本机从头续播当前集 / 频道。
- 关闭播放器 `cast_forget()`（由 `close_player` 调用）：关面板、清 busy / scanning / err、递增 `scan_seq` 与 `req_seq`（作废在途回包）、若有 `active` 则后台 `Stop`。

#### 投屏面板 `draw_cast_modal`

- 独立前景层 `Area("rb_cast_modal")`（Foreground，居中）；**打开时隐藏视频子窗口**（mpv 子 HWND 会盖住 egui 面板），所以面板可见。
- 整屏 `from_black_alpha(150)` 压暗遮罩，点空白处关闭。
- 卡片：宽 `min(566, 屏宽-40)`、高 `163 + list_h`（`list_h = max(行数,1) × 48 - 4`，最多显示 6 行），圆角 16，底 `rgb(18,22,33)`、1px 描边 + 底部 6px 投影。
- 内容：
  - 标题「投屏到电视 / 盒子」（18px）+ 右上角 30×30 的 × 关闭按钮（悬停显示圆形底）；
  - 状态行：错误（`bad` 红）/ 已投屏（`ok` 绿「已投屏到：X」）/ 搜索中（「正在搜索局域网里的投屏设备. . .」+ 右侧「搜索中…」胶囊）/ 无设备（「未发现投屏设备，可点击「重新搜索」」）/ 发现 N 台（「发现 N 台设备，点击设备或按 Enter 连接」）；
  - 设备列表（每行高 44、步进 48，圆角 10，1px 描边）：左侧 `icon_cast`（20px，`accent`）；名称（14.5px）+ `addr · model`（12px `dim`）；右侧标签：已投屏（绿色字 + 绿色描边）/ 连接中…（busy）/ 选中行 `accent` 1.5px 描边（`sel` 高亮）；
  - 底部按钮行：`重新搜索`、`断开投屏`（仅已投屏时出现，红色描边）、`连接所选`（primary，无设备 / 扫描中 / busy 时禁用）、`关闭`；
  - 底部提示：「电视与电脑需在同一局域网，且电视能直接访问片源地址（部分有防盗链的片源无法投屏）。」
- 键盘（面板打开时 `handle_keys` 最优先处理）：`↑/↓` 移动选中设备，`Enter` 连接所选（`!busy && !scanning`），`Esc` 关闭面板。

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
  "search_hist": ["长夜"]     // 最近搜索，≤8
}
```

- 内存态（不落盘）：`site_probe`、`probe_home`、`probe_epoch`、`site_filter`、`site_tag`、`site_sort`、`site_labels`、`last_open`、`hover_hist`、`cast: CastState`、`fullscreen / fs_cursor / fs_last_activity`。
- 历史维护：播放起播与换集时更新（同一 `(site, id)` 去重并置顶）；删除 / 清空经 `drop_history` / `Drop` 后立即 `save_native()`。

## 10. 关键决策记录（ADR #19 – #47，续 v2 的 #11 – #18）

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

## 11. 测试

- 单元测试（`cargo test --release`，**45 项全部通过**；另有 1 项 `#[ignore]` 的真实局域网手动验证 `manual_lan_discover`，用 `cargo test --release manual_lan_discover -- --ignored --nocapture` 运行）：
  - `gui::theme::tests`：焦点几何导航（顶栏 ↔ 内容、侧栏 ↔ 内容、落地辅助 `skip_tabs/focus_act/reanchor`）、`reveal_only_on_explicit_focus_changes`、`ThemePref` 序列化、`mix_blends_between_colors`、调色板亮度 / 对比自检等（沿用 v3.1 并补 mix）。
  - `gui::sites::tests`：站名解析、标签统计、URL 标签清洗、`channel_order`（延迟 / 默认 / 文本 / 标签 / 组合）。
  - `dlna::tests`（10 项）：`parse_device_desc_finds_avtransport_and_resolves_relative_url`、`parse_device_desc_without_avtransport_is_none`、`absolute_control_url_is_kept`、`parse_search_response_reads_location_case_insensitively`、`msearch_targets_media_renderer`、`mime_and_didl_meta`、`chunked_body_is_decoded`、`parse_samsung_tv_description`（真实三星电视描述：命名空间前缀 + AVTransport 排在第三 + 站内绝对路径）、`http_request_stops_at_content_length_without_waiting_for_close`（keep-alive 设备读满正文 <1s 返回）、`local_ipv4s_are_usable_addresses`（不含回环 / 链路本地、不重复、`scan_sockets()` 非空）。
  - `gui::mod::tests`：`drop_history_removes_only_matching_item`（按 `(site, id)` 同时匹配才删除，其余保留顺序）。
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

## 12. 已知限制

- 投屏仅支持 DLNA / UPnP AVTransport 的 `http://` 设备描述与控制地址（HTTPS 描述的个别设备不支持）；不支持 Google Cast / AirPlay 协议。
- 投屏要求电视能直接访问片源地址：需要本机代理 / 防盗链 / 非 HTTP 协议的片源无法投屏（面板底部有提示）；投屏后不获取电视端播放进度（本机进度条不显示）。
- 投屏中本机无法暂停 / 拖动进度；设备不支持 `Pause` 语义，暂停由电视遥控器控制。
- 全屏自动隐藏控制条依赖 2.8s 活跃窗口；若鼠标停在全屏画面底部 120px 内，控制条会保持显示。
- 主界面按 `F` 进入的窗口全屏不会随 `Esc` 退出（`Esc` 在顶层页面用于返回 / 清输入），再按一次 `F` 退出。
- 投屏设备列表为每次扫描（2.6s）的瞬时结果，不缓存到磁盘；部分电视响应 SSDP 较慢时需点「重新搜索」。
- 投屏的逐接口网卡枚举（`GetAdaptersAddresses`）目前只在 Windows 上实现；非 Windows 平台回退为单个 `0.0.0.0:0` socket（多网卡环境可能漏设备）。VPN / 虚拟机 / WSL 等虚拟网卡会被一起扫描，通常只是多列出几台别的设备，不影响真实电视；同一台设备若在多个接口都应答，会按 `udn` / `control_url` 去重。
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
| `fs_last_activity` | 全屏播放时最近一次「有操作」的时刻（按键 / 鼠标按下 / 光标移动），用于控制条自动隐藏 |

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
