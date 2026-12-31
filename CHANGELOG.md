# 更新日志（CHANGELOG）

RustBox 各版本的变更记录，新版本在上。格式参考 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)；版本号以 `Cargo.toml` 的 `version` 为准。

- 每个版本的 GitHub Release 说明自动取自本文件对应的 `## [v<版本>]` 小节，经 `.github/release_notes.py` 只保留按功能归类的「新增 / 优化 / 修复」三类（`调整` / `变更` / `改进` / `重构` 并入优化；`新增文件` / `测试` / `文档` / `说明` 等非功能小节与正文里的测试条目不进 Release 说明）——写新小节时按功能归类（新增文件不算新增功能）；发布包见 [Releases](https://github.com/xyztony1985/RustBox/releases)。
- 完整现状说明看 [`README.md`](README.md)，设计细节看 [`docs/DESIGN.md`](docs/DESIGN.md)——这两份文档各自只有一份，正文永远只保留最新口径（需求冲突 / 反复时直接改写为最终结果）；本文件只记录每个版本改了什么、为什么改。
- 发布流程：推送到 `main` 后由 `.github/workflows/ci.yml` 自动构建、测试；若 `Cargo.toml` 的版本还没有对应 Release，则自动打标签 `v<版本>` 并创建 GitHub Release。

## [v0.3.65] - 2026-12-31

### 优化

- **点播详情页批量下载进一步轻量化：剧集布局不变，只把点击改为选中**：
  - 点「批量下载」后上方剧集区不再换成复选框格，保持常态的 94×38 芯片、每行个数 / 排数 / 间距 / 集名与当前集「▶」前缀完全不变（不出现复选框、不挤压换行、不改变剧集出现与否）。唯一变化是点击语义：可选集点击 = 选中 / 取消选中（`Shift+单击` 连选、「全选」「清空」照旧），已完成 / 下载中 / 合并中 / 排队中 / 已暂停的集点击无反应（不选中、也不播放）。
  - 选中态：强调底色 + 1px 强调描边 + 芯片左上角圆形勾徽标（文字仍居中，芯片大小不变）；按钮行槽位变「开始下载（N）」（未选时置灰），其右为「取消」；剧集标题行右侧仍是「已选 N / M 集」+「全选」「清空」。
  - 剧集芯片内不再显示下载进度 / 排队中 / 已完成 / 失败·可重试 / 上次解析失败等文字，芯片外观始终与常态一致，下载状态只在右上角用颜色圆点表示（绿 = 已完成、黄 = 下载中 / 合并中 / 排队、红 = 失败或上次解析失败、灰 = 已暂停）；进度、状态与管理统一到顶栏「下载」页查看。
  - `Esc` 在勾选模式内只退出模式留在详情页（再按一次返回上一页）；取消 / 离开详情页 / 切换线路 / 重新加载详情时退出勾选模式，剧集区恢复常态。并发解析 2 集、失败任务直接重试、上次解析失败重算与结果 toast 均不变。

## [v0.3.64] - 2026-12-30

### 优化

- **详情页批量下载改为内联勾选模式，入口移到「收藏」右侧**：
  - **入口**：多集剧在「☆ 收藏」右侧 14px 的 152×48 槽位放「批量下载」按钮（单集影片同位置为「下载」按钮，点击直接解析入队）；批量地址解析进行中原位变强调色「⟳ 解析中 x/N」（x = 已返回集数 / N = 需解析总数），点击停止剩余解析（进行中的返回后收尾，已入队任务保留）。
  - **内联勾选**：点「批量下载」后不再弹出浮窗，上方剧集区原位变为复选框格（118×42 流式排布，默认不预选）：左侧 16×16 复选框 + 集名；可选格（无任务 / 失败·可重试 / 上次解析失败）单击切换、`Shift+单击` 从锚点连选（跨行、跳过置灰格）；已完成 / 下载中 / 合并中 / 排队中 / 已暂停的集置灰不可选，显示状态竖条与「已完成」「下载中 xx%」「排队中」「已暂停」副标签。剧集标题行右侧显示「已选 N / M 集」与「全选」「清空」小按钮（全选只选可选格）；按钮行槽位变「开始下载（N）」（N = 0 时置灰、不可点、不进焦点链），其右 10px 出现 84×48「取消」按钮退出勾选模式。
  - **开始与退出**：点「开始下载」即退出勾选模式，选中集按原流程处理——失败任务直接重试，其余进批量解析队列（最多 2 集并发，每解析成功 1 集立即入队，结果 toast 汇总成功 / 失败 / 跳过 / 已停止）；`Esc` 在勾选模式内只退出模式、留在详情页，再按一次才返回上一页；离开详情页、切换线路、重新加载详情时退出勾选模式；剧集芯片右上角的下载状态圆点、失败标记与重新解析逻辑保持不变。
  - **去掉**：选集弹窗（遮罩、居中卡片、6 列网格、底栏摘要与「含 a 集重试 / b 集重新解析」）与「仅未下载」按钮 / 功能。

### 修复

- **空格键激活控件被顶栏搜索框抢焦点**：按空格时系统会同时产生一个空白字符的文本事件，原来「直接敲字自动聚焦搜索框」的判定把空格也当成输入，把焦点抢到搜索框并吞掉本次按键（详情页勾选模式按空格无法勾选）。现在判定排除纯空白 / 控制字符，空格与回车正常激活当前焦点控件。
- **勾选模式下回车 / 空格重复触发上次点过的控件**：鼠标点过的控件会被 egui 记为焦点，之后按空格 / 回车时 egui 会把它当成点击（`fake_primary_click`）再次触发（如再点「批量下载」把已勾选的集清空）。现在详情页勾选模式打开的每一帧在所有绘制之后清除 egui 自带焦点并停止文本输入（同 v0.3.63 弹窗做法，改为只在勾选模式期间生效），按键只由页面焦点系统处理。

## [v0.3.63] - 2026-12-30

### 新增

- **点播详情页批量下载**：
  - **入口**：多集剧在「剧集」小标题行右侧新增「批量下载」小按钮（104×28 次级样式），点击打开选集弹窗；批量地址解析进行中时原位变强调色「⟳ 解析中 x/N」（x = 已返回集数 / N = 需解析总数），点击即停止剩余解析（不再提交新解析，进行中的返回后收尾，已入队任务保留）。单集影片在「☆ 收藏」右侧新增「下载」按钮（112×48），点击直接解析并加入下载队列、不弹窗；已有任务时按状态提示进度 / 已暂停或失败则继续 / 已完成则提示到「下载」页查看。
  - **选集弹窗**：整页遮罩（点遮罩不关闭）+ 居中卡片（宽 `min(720, 宽−48)`、高 `min(560, 高−32)`，圆角面板 + 阴影）：标题「批量下载」+ 副标题「片名 · 线路名 · N 集」+ 右上角关闭 ×；工具行「全选 / 仅未下载 / 清空」+ 右侧「已选 N / M 集」；剧集网格默认 6 列（窄卡片自动 5 / 4 列）、格高 44、独立滚动；底栏摘要「已选 N 集 · 最多同时下载 2 集，其余自动排队」+ 选中含重试 / 重新解析时次行「含 a 集重试 / b 集重新解析」+「取消」与主按钮「开始下载（N）」（N = 0 时置灰、不可点、不进焦点链）。默认不预选。
  - **剧集格状态**：无任务可选；任务失败的集可选并标红「失败·可重试」（勾选后开始 = 直接 `resume` 重试，不重新解析）；上次解析失败的集可选并标红「上次解析失败」（重新解析）；已完成 / 下载中 / 合并中 / 排队中 / 已暂停的集置灰不可选，显示状态竖条与「已完成」「下载中 xx%」「排队中」「已暂停」副标签。
  - **选择交互**：单击切换选中；`Shift+单击` 把锚点到当前格之间所有可选格全选（跨行、跳过置灰格）；全选 = 全部可选格；仅未下载 = 只选无任务格；清空 = 全部取消；点置灰格无反应。键盘：打开弹窗焦点落首个可选格（全部不可选时落 ×），方向键在弹窗内移动，空格 / 回车触发（选格 = 切换选中），`Tab` 在 × → 全选 → 仅未下载 → 清空 → 取消 → 开始下载间轮转，`Esc` / × / 取消关闭；弹窗打开时按键不穿透到底层详情页、顶栏标签或搜索框。
  - **批量解析与入队**：点「开始下载」弹窗立即关闭；选中的失败任务直接重试，其余选中集进批量解析队列，`parse::resolve` 最多 2 集并发（`BATCH_RESOLVE_CONCURRENCY = 2`），每解析成功 1 集立刻 `dl.add` 入队（已有暂停 / 失败任务改为继续，其余已有任务计跳过），解析失败记入本会话标记。解析期间离开详情页不影响后台继续；结果 toast 汇总：全成功「批量下载已加入 N 集（在顶栏「下载」页查看）」、部分失败「批量下载：已加入 N 集，a 集解析失败（第…集）…」、有跳过追加「，k 集已有任务已跳过」、全失败「批量下载失败：N 集地址均解析失败」、被停止「已停止解析（已加入 N 集）」。
  - **状态角标与失败标记**：详情页剧集芯片右上角显示下载状态圆点（绿 = 已完成、黄 = 下载中 / 合并中 / 排队、红 = 失败或上次解析失败、灰 = 已暂停）；解析失败的集在本会话内保留红点，重开弹窗可再次勾选重新解析；重新加载详情或切换线路清空该标记。
  - **下载页空状态**说明补充「批量下载」入口（「在详情页点「批量下载」，或在点播播放器的「更多」菜单里点「下载本集」即可离线下载」）。

### 修复

- **批量下载弹窗打开时按键穿透到背景控件**：egui 0.29 的 `ui.interact(Sense::click())` 控件都参与自带的 Tab 焦点导航，且持有 egui 焦点时按空格 / 回车会被当成点击（`fake_primary_click`）。此前弹窗内按 `Tab`、再按 `Enter / 空格` 会把焦点移到背景顶栏并「点」下去（实测切到「直播」页），直接键入字符也会进入顶栏搜索框。现在弹窗打开期间每帧在所有绘制之后清除 egui 自带焦点并停止文本输入，方向键移动限制在弹窗焦点项内（`Focus::move_dir_where`），弹窗内按键只由弹窗处理；全部不可选时焦点落右上角 × 而不是背景焦点项。
- **`downloads.json` 并发落盘竞态**：`DownloadManager::persist` 原来只在加锁时克隆任务表快照，写 `.tmp` 与改名在锁外进行；两个任务几乎同时完成时，先取到的旧快照（含 `Running`）可能后改名，把已写入的 `Done` 覆盖回 `Running`（实测批量下载 6 集后有一集在 `downloads.json` 里一直停在 `running`）。新增 `save_lock` 把「快照 → 写 `.tmp` → 替换」整体串行化。

## [v0.3.62] - 2026-12-30

### 修复

- **未启用控制条自动隐藏（永不隐藏）时不再遮挡画面**：`ctrl_hide_secs = 0`（设置页「永不隐藏」）下画面区底部让出控制条高度（窗口 104px / 全屏 84px，`player_video_rect`），视频子窗口缩到控制条上方、控制条不透明占底部整条（`ctrl_shown_alpha = 1.0`），不再压住画面；暂停浮标 / 投屏提示等覆盖层随 `video_rect` 居中于视频区；画面点击区同步排除底部控制条。显隐模式（`ctrl_hide_secs > 0`）画面区仍恒定铺满整屏，不因控制条显隐改变尺寸。

### 优化

- **显隐模式下控制条浮窗半透明**：`ctrl_hide_secs > 0` 时控制条显示态整窗不透明度改为 0.8（`CTRL_AUTO_SHOW_ALPHA = 0.8`，`LWA_ALPHA` 约 204/255），淡入淡出在 0 ↔ 0.8 之间约 140ms 渐变，浮在画面上仍能透出背后的播放内容；暂停 / 选集浮窗 / 信息卡片 / 更多菜单 / 拖动进度条等显隐判定与浮窗交互不变。设置页「播放控制」说明同步更新（显隐时半透明、永不隐藏时画面让出底部控制条区域）。

## [v0.3.61] - 2026-12-30

### 优化

- **播放页底部控制条改为独立分层浮窗（`RustBoxCtrlBar`），画面区不再因控制条显隐而缩放**：控制条从 egui 布局整体迁到 `src/win.rs` 的原生分层浮窗（沿用时间气泡 / 信息卡片 / 选集浮窗那套 `OverlaySlot` + GDI `OverlayOp` 机制），视频子窗口恒定铺满整屏（窗口与全屏一致，控制条显示时不再让出 104 / 84px），控制条浮在画面底部之上：
  - 显隐改为整窗透明度淡入淡出（`SetLayeredWindowAttributes(LWA_ALPHA)`，`CTRL_FADE_MS = 140ms`，过渡期每帧请求重绘、静止即停）；隐藏条件（暂停 / 打开投屏面板 / 选集浮窗 / 信息卡片 / 更多菜单、控制条键盘焦点、按住鼠标、指针停在底部、空闲 `ctrl_hide_secs` 秒）不变；控制条可见时底部整条不算画面点击区（点画面切暂停的判定区 `click_rect` 去掉控制条；控制条隐藏后整屏都算画面）；
  - 进度条悬停 / 点击 / 拖动、按钮点击与右键、选集胶囊点击都在浮窗里命中（`ctrl_bar_hit` → `CtrlHit::Btn / EpChip / Progress`）；拖动中每帧按轮询光标更新预览，松开（`win::left_button_state`）提交一次 `SeekTo`；时间气泡 / 信息卡片 / 更多菜单 / 选集浮窗照旧，由播放器帧按同一几何同步；
  - 控制条全部内容由 `player::ctrl_bar_ops` 生成 GDI 指令重绘（背景 + 顶部 1px 线、进度条 / 缓冲段 / 拖柄、时间与速率标签、「i」圆圈、剧名、「选集」胶囊、右侧按钮）；按钮底色 / 悬停 / 焦点环复用 `theme::button_fill_colors` / `theme::button_focus_draws_ring`（主按钮实心无焦点外环，次按钮悬停提亮 + 2px `accent` 外环）；全屏按 84 高规格重绘（按钮文案「退出全屏」、字号 13）；
  - `win::sync_player_bar` / `hide_player_bar` / `take_player_bar_events` 为浮窗接口（直角满宽、`WM_LBUTTONUP` 触发重绘），退出播放器 / 进入小窗 / 关闭时收起浮窗；新增单测 `ctrl_bar_ops_draw_bar_title_chip_buttons_and_progress`、`ctrl_bar_hit_checks_buttons_chip_then_progress`。

## [v0.3.60] - 2026-12-29

### 新增

- **点播频道栏每行新增「i」信息浮窗**：频道行右侧显示 24×24 圆形信息图标，鼠标悬停即在图标右侧弹出频道信息浮层（只读展示，不拦截点击、不触发切台）——显示频道名与 `#标签`、是否支持及原因、实测响应时间、接口地址（长地址最多折 2 行）、分组、是否支持搜索（可快捷搜索）。原设置页「频道列表」卡片的信息（状态 / 名称 / 接口 / 响应时间）整合到这里，设置页不再显示该卡片（「投屏预缓存」后直接接脚注）。新增 `theme::icon_info` 与几何纯函数 `site_info_popup_rect`（贴右侧 / 上下边缘时夹在顶栏下方窗口内）。

### 优化

- **订阅源列表与投屏设备列表的选中 / 加载 / 连接状态**
  - 点选列表项时立即切换为选中态（`accent_deep` 高亮），再执行加载 / 连接逻辑：订阅源目标行与投屏设备目标行在后台处理期间最右侧显示文字「加载中…」「连接中…」。
  - 处理完成后以胶囊显示最终状态：订阅源当前启用行显示「当前配置」，投屏设备已连接行显示「投屏中」（高 20、全圆角、11px，底色 `mix(accent_deep, accent, 0.16)` + 1px 描边 `mix(accent_deep, accent, 0.55)` + `accent_soft` 文字，从选中行底色中可分辨）；两处列表右侧原有的打勾图标去掉。
  - 切换启用 / 连接成功当时不再把选中项立即排到列表顶部：订阅源保持原列表顺序（新订阅源仍插到最前），再次进入设置页时才把当前启用的订阅源移到最前并写回 `sources.json`（新增 `promote_source`）；投屏设备改在连接成功后才记入「最近投屏」，列表顺序不变，再次打开投屏面板时按最近投屏重排；设置页提示行文案同步更新。
  - 新增纯函数 `theme::status_pill_colors` / `status_pill_w` / `draw_status_pill`、`cast_row_status`（替换 `cast_row_mark`）与单测 `status_pill_stands_out_on_selected_row_in_both_themes`、`cast_row_status_shows_connecting_text_then_casting_pill`、`site_info_popup_rect_sits_right_of_anchor_and_clamps_inside_bounds`；更新 `remember_source_keeps_existing_position_and_promote_moves_active_to_top`。

## [v0.3.59] - 2026-12-29

### 优化

- **订阅输入条「加载」按钮与顶栏搜索条风格统一**：设置页订阅地址输入条失焦后，内嵌的「加载」按钮不再出现亮色边框（原先键盘焦点常驻该按钮，失焦后显示内嵌亮环，看起来像多了一圈边框）——实心主按钮（深橙「搜索」「加载」与红色「确认删除」）不再画任何额外的焦点边框（移除 `focus_ring_inset` 内嵌亮环），键盘焦点停在主按钮上时外观保持纯色实心、仅鼠标悬停时底色提亮 10%；次按钮继续使用统一的 2px `focus_ring` 外圈焦点环。顶栏搜索框的键盘焦点描边也由 2.5px 粗环改为统一的 `focus_ring`，与设置页输入条一致。新增纯函数 `button_focus_draws_ring` / `button_fill_colors` 与单测 `solid_primary_button_never_draws_focus_border`。

## [v0.3.58] - 2026-12-29

### 优化

- **投屏面板选中项连上之后才打勾**：点选设备后该行保持高亮并显示「连接中…」，但右侧不再提前画勾；真正连接成功（已投屏）后才显示「已投屏」+ 右侧勾。连接中文字与连上后的勾共用右侧位置（文字位置不跳），新增纯函数 `cast_row_mark(selected, connected, busy)` 与单测 `cast_row_check_appears_only_after_connected`。

## [v0.3.57] - 2026-12-29

### 修复

- **文本框占位（暗）文字垂直居中**：顶部搜索框、点播频道筛选框、本地页搜索框、设置页订阅输入条这四处文本输入框原先文字按行内左上放置（egui 默认 `LEFT_TOP`），占位文字与输入文字比输入框中线偏上约 2px；现统一改为 `vertical_align(Align::Center)`，占位提示、已输入文字与光标均在框内垂直居中（四处墨迹中心与框中心差 0.5~0.75px）。

## [v0.3.56] - 2026-12-29

### 优化

- **下载页任务行精简**
  - 已完成任务不再画进度条（去掉原来行底部那条绿色长条），只保留「已完成 · 大小 · 文件相对路径」的说明；「播放」按钮左侧不再有「位置」按钮，查看保存位置改到信息浮窗里的「打开位置」。
  - 行内「i」信息图标由「点击弹出居中的下载信息弹窗」改为**鼠标悬停（或键盘聚焦）即在图标左侧弹出「下载信息」浮窗**：宽 500、紧贴图标左侧 2px、纵向以行居中；整合下载地址 +「复制地址」、原始地址（与下载地址不同时显示）+「复制原始地址」、保存位置完整路径折行 +「打开位置」；指针可从图标滑进浮窗点「复制地址」/「复制原始地址」/「打开位置」，移出图标与浮窗即自动消失，不再需要点「关闭」/ 点遮罩 / 按 `Esc` 关闭。
  - 键盘：进入下载页焦点落在首行主操作（已完成行为「播放」），按 `←` 到「i」图标同样弹出信息浮窗，`Enter` 等同「复制地址」，焦点移走浮窗收起。
- **全局焦点环统一收细**：按钮 / 顶栏标签 / 主题按钮 / 频道行 / 标签芯片 / 列表行 / 卡片行 / 筛选框 / 搜索框 / 投屏中按钮 / 搬运中按钮 / 确认框按钮等控件的键盘焦点环，由原来的 2.5px 外扩粗环统一改为「贴边外扩 1px 的 2px 细环」；强调色主按钮与红色危险主按钮（「确认删除」）的焦点态改为按钮**内侧** 1.5px 亮色细环（浅色主题的亮环颜色由深棕改为浅暖白），不再向外鼓出一圈粗边，整体更协调。

## [v0.3.55] - 2026-12-29

### 新增

- **下载页任务行新增「查看信息」小图标与「下载信息」弹窗**
  - 每个任务行在操作按钮组左侧多一个 26×26 的圆形「i」信息图标（常态 `card_hi` 底 + `line` 描边 + `dim` 字母 i；悬停 / 聚焦 `accent_deep` 底 + `accent` 描边 + `accent_soft` 图标）。
  - 点击弹出居中的「下载信息」弹窗：标题 + 副行 `{片名} · 集` 与类型（`HLS（m3u8）` / `直链文件`）、**下载地址**（右上「复制地址」主按钮，多行自动折行最多 4 行）、**原始地址**（仅当与下载地址不同时显示，配「复制原始地址」次按钮）、`保存位置：<完整路径>`（单行超出省略）；底部「Esc 关闭」提示与「关闭」次按钮。
  - 复制写入系统剪贴板并 toast「已复制下载地址到剪贴板」/「已复制原始地址到剪贴板」；地址为空时 toast「这条任务没有保存下载地址」/「这条任务没有保存原始地址」，剪贴板写入失败时 toast「复制失败，无法写入剪贴板」。
  - 关闭方式：`Esc`、点「关闭」、点弹窗外的遮罩；离开下载页或任务从列表消失时自动收起。

### 修复

- **HLS 下载合并失败（ffmpeg）：`…out.part: No such file or directory`**：默认数据目录 `data` 是相对路径，下载目录随之成为相对路径 `downloads`；合并时 ffmpeg 子进程的工作目录已切到任务临时目录 `downloads/.dl_tmp/<任务 id>/`，再传相对输出路径 `downloads/.dl_tmp/<任务 id>/out.part` 会被解析成 `…/.dl_tmp/<id>/downloads/.dl_tmp/<id>/out.part` 而找不到文件。现在下载目录与 `downloads.json` 路径在创建下载管理器时统一转为绝对路径（`abs_path`），ffmpeg 的输入 / 输出都只传任务临时目录内的相对文件名（`index.m3u8` / `out.part`）；下载文件与任务表位置不变（仍是运行目录下的 `downloads` 与 `data/downloads.json`），已有任务与本地页「下载」分组照常可用。

## [v0.3.54] - 2026-12-28

### 新增

- **点播视频下载：离线下载当前集并自动加入本地视频**
  - 入口：点播播放器「更多」菜单末尾新增「下载本集」行（直播 / 本地视频没有该行；右侧辅助列显示当前集下载状态：无任务不显示 / 进度 `42%` /「已完成」/「已暂停」/「排队中」/「失败」）；按当前线路与解析结果建任务，建任务时快照解析后地址、原始地址、UA、Referer、片名、集序号、广告过滤开关，之后换线路 / 换解析不影响已建任务；同剧同集按「原始地址 + 集序号」去重（已存在时下载中只提示进度、已暂停 / 失败立刻继续 / 重试、已完成提示到下载页查看）。
  - 后台任务：应用级下载管理器（与播放器视图解耦），同时最多 2 个任务活跃（其余排队），单个 HLS 任务分片并发 4；退出播放器、切换页面、进小窗或关闭程序都不影响已建任务（下次启动恢复）。
  - 直链任务：写 `<目标>.part`，暂停 / 失败 / 重启后带 `Range` 从断点续传（服务端回 200 则从头写、回 416 视为已下完）；网络错误自动重试最多 3 次；`Content-Type` 为 mpegurl 时自动按 HLS 处理。
  - HLS 任务：取 m3u8（master 选最高码率变体）→ 按开关过滤广告分片 → 分片并发下载到 `downloads/.dl_tmp/<任务 id>/`（已下分片跳过，断点续传）→ AES-128 密钥 / `EXT-X-MAP` 初始化段本地化 → 本机 `ffmpeg.exe` `-c copy` 合并为 mp4。无 `ffmpeg.exe` 时明文 TS 分片直接拼接为 `.ts`；加密 / fMP4 列表失败并提示在「设置 → 可选组件」安装 ffmpeg 后点「重试」；SAMPLE-AES / 非 `identity` `KEYFORMAT` 等 DRM 直接拒绝并说明原因。
  - **下载目录与数据目录并行**：固定为数据目录的上级目录下的 `downloads`（默认 `rustbox.exe` 旁 `data` 与 `downloads` 并排；`--data-dir X` 时为 `X` 的上级目录下的 `downloads`）；命名 `<剧名>\<剧名> 第N集.mp4`（单集 `<片名>.mp4`），重名自动追加 ` (2)`、` (3)`…；任务记录存 `data/downloads.json`，临时分片放 `downloads/.dl_tmp/<任务 id>/`，完成后清理。
  - **重启后空闲自动继续**：程序退出时未完成的任务记为「已暂停 · 重启后空闲时自动继续」，下次启动**不立即开始**，避免和可能的正常播放抢资源；手动点播放器「下载本集」、下载页行内「继续」/ 页头「全部继续」时立即开始；或程序空闲约 20 秒（没有活跃任务、没有正在播放 / 投屏）后自动继续，并 toast「程序空闲，已自动继续上次未完成的下载」，从 `.part` / 已下分片断点续传。
  - **沿用广告过滤开关**：建任务时快照当前「更多 → 广告过滤」开关；开启时 HLS 下载与播放共用同一套规则（`adfilter`）删除广告分片——广告分片既不下也不合并，并照常打印 `[adfilter] 已过滤广告分片 …` 日志；关闭时完整保留。
  - 完成时 toast「已下载完成：{名称} · 已加入本地视频」，首次自动把下载目录登记为本地页文件夹分组「下载」（`native.json` 新增 `dl_folder_added` 标记，只自动登记一次，之后用户移出也不会自动加回）；完成后可在下载页点「播放」或到本地页「下载」分组播放 / 投屏。
- **顶栏新增「下载」标签（`点播 / 直播 / 本地 / 下载 / 设置`）与下载管理页**
  - 位于「本地」与「设置」之间；有进行中 / 排队任务时标签右上角显示数量角标（>99 显示 `99+`）。
  - 页头「下载」+ 统计（`N 个下载中 · 合计 速度`、`已暂停 N`、`失败 N`、`已完成 N`，空时「还没有下载任务」）+ 右侧按钮：`打开文件夹`（始终可用，资源管理器打开下载目录）、`清除已完成`（有已完成任务时出现，只清记录不删文件）、`全部暂停`（有活跃任务时，次按钮）或主按钮 `全部继续`（有已暂停 / 失败任务时）。
  - 任务行（高 92）：左侧 48×48 状态图标块（下载中 / 排队中 / 合并中为强调色下载箭头、已暂停为双竖条、已完成为绿色对勾、失败为红色 ×）；第一行片名 + 集胶囊（多集显示「第N集」）；第二行状态与明细（`下载中 42% · 速度 · 已下 / 总计 · 剩余 mm:ss`、`排队中`、`正在合并为 MP4…`、`已暂停` / `已暂停 · 重启后空闲时自动继续`、`已完成 · 大小 · 文件相对路径`、`下载失败：原因`）；第三行进度条（完成 `ok` 绿、失败 `bad` 红、暂停半透明强调色、其余强调色）。行内按钮随状态变化：下载中 / 排队中「取消 · 暂停」、合并中「取消」、已暂停「删除 · 继续」、失败「删除 · 重试」、已完成「位置（资源管理器选中文件）· 播放（本地播放器播放）」，主操作按钮用强调色。
  - 取消 / 删除未完成任务先弹确认框「取消下载并删除临时文件？」（说明临时分片会被删除且无法恢复；「继续下载」次按钮 / 红色「确认删除」主按钮；点遮罩不关闭、`Esc` = 继续下载）；确认后删除任务记录、`.part` 与 `.dl_tmp/<任务 id>/` 并 toast「已取消下载并删除临时文件」；已完成任务删除 / 清除已完成只删记录不删文件。
  - 空状态卡片「还没有下载任务」+ 说明「在点播播放器的「更多」菜单里点「下载本集」即可离线下载」+「去点播」/「打开文件夹」。

### 优化

- 播放器「更多」菜单：点播菜单在「广告过滤」之后追加「下载本集」行，行说明浮窗同步新增 5 行说明（加入后台下载并沿用广告过滤、再点 = 提示 / 继续 / 重试、退出播放器不中断、完成后进入本地视频）；命中区域按行数自适应。
- 本地页：下载完成的视频自动出现在「下载」文件夹分组（同既有文件夹分组，可搜索 / 播放 / 投屏），下载目录里隐藏的 `.dl_tmp` 不会被本地扫描收录。

### 修复

- HLS 下载合并写出本地播放列表时跳过源列表头里的 `#EXTM3U`（`header_tags` 含该行），避免本地 `index.m3u8` 重复 `#EXTM3U` 导致 ffmpeg 报 `Invalid data found when processing input`。
- HLS 下载的分片与 `EXT-X-MAP` 初始化段落盘改用 ffmpeg HLS 解复用器白名单内的扩展名（TS 分片 `.ts`、fMP4 分片 `.m4s`、初始化段 `map_N.mp4`；下载中临时文件仍用 `.tmp`），修复 ffmpeg 报 `URL seg_00000.bin is not in allowed_segment_extensions` 导致 HLS 合并失败。

## [v0.3.53] - 2026-12-28

### 新增

- **顶栏新增「本地」标签（`点播 / 直播 / 本地 / 设置`）：播放本机视频并投屏到电视**
  - 空状态：还没有任何本地内容时整页居中空状态卡片（「还没有本地视频」+ 格式说明 + 主按钮「打开视频…」+ 次按钮「打开文件夹…」），左栏隐藏。
  - 两栏布局：左栏「本地文件夹」面板列「全部视频」（聚合，默认选中）+ 各已添加文件夹 + 「未分组」（底部「+ 打开文件夹…」）；右栏页头为「本地」+ 统计（`共 N 个视频 · 大小`，搜索时 `找到 N 个视频`）+ 搜索框（占位「搜索本地视频（文件名 / 文件夹）」，有内容时右侧 × 清空）+ 主按钮「打开视频…」。
  - 卡片行（76 高）：左侧 44×44 播放图标块，第一行文件名，第二行 `路径 · 大小`（有播放记录再追加 ` · 上次看到 mm:ss`）；**点击整行即播放**（复用现有播放器，列表里不放播放 / 投屏小图标）；右侧「×」只出现在未分组条目（只移出列表、不删硬盘文件，toast「已移出列表（不会删除硬盘上的文件）」）。
  - 添加内容：「打开视频…」系统文件对话框多选（单独的多个文件进「未分组」，最多 200 条、最新在前、路径忽略大小写去重）；「打开文件夹…」递归扫描（跳过隐藏目录、不跟随目录符号链接；单文件夹最多 500 个视频、最多访问 20000 个目录项；支持 mp4 / m4v / mkv / avi / mov / wmv / flv / webm / ts / m2ts / mts / mpg / mpeg / rmvb / rm / 3gp / vob / ogv / asf / f4v / divx；按相对路径不区分大小写排序；最多 30 个文件夹，重复添加会选中已有分组）。
  - 搜索：输入即过滤（不区分大小写，匹配文件名与所在路径，空格分词 AND，只搜当前分组），命中片段在文件名（`accent`）/ 路径（`accent_soft`）上高亮；无结果空状态「没有找到匹配的视频」+「清空搜索」；`Tab` 聚焦搜索框，`Esc` 清空输入，回车离开输入框并聚焦列表第一项（再按回车即播放）。
  - 持久化：`native.json` 新增 `local_files`（未分组）与 `local_folders`（已添加文件夹），旧文件缺字段按空表加载；播放进度写入 `resume` 的 `local|<完整路径>` 键，列表显示「上次看到 mm:ss」，再次播放自动续播（「全部视频」跨文件夹聚合按路径忽略大小写去重）。
- **本地视频播放**：卡片点击进入现有播放器——窗口标题 `<文件名> - RustBox`（空标题 `本地播放 - RustBox`），控制条为 `播放/暂停 · 小窗 · 全屏 · 投屏`（没有「更多」菜单与选集），`←/→` ±10 秒、进度条点击拖动、暂停浮标、控制条自动隐藏、信息卡「来源：本地文件 · 大小」等沿用点播播放器。WebView2 引擎经本机文件服务 `http://127.0.0.1:<随机端口>/local/<令牌>` 播放（只监听 127.0.0.1，支持 Range / HEAD / 206 / 416，64KB 分块流式输出）；WebView2 播不了的本地容器（mkv / avi / ts / rmvb …）在装有 libmpv 时自动切到 MPV 引擎直接打开本地路径。
- **本地视频投屏**：播放本地视频时照常按 `C` / 控制条「投屏」——普通投屏经本机局域网文件服务（`0.0.0.0:<随机端口>` 的 `/local/<令牌>`，按电视地址自动挑选同网段本机 IP）把地址下发给电视，电视直接拉取本地文件；老设备兼容投屏把本地路径直接交给现有 ffmpeg 中继（本地路径不加 UA / Referer / rw_timeout），预缓存、断线续供、断开后续播照常生效；投屏中画面左侧「断开投屏」按钮与右侧「电视控制」卡不变，断开后本机接着播。

### 优化

- `PlayerKind::is_vod()` 统一「点播类」判断（`Vod | Local`）：续播、进度保存、进度条拖动、投屏起点、底栏状态等逻辑对本地视频与点播一致；`load_media` 对非 http(s) 地址一律按本地文件处理（登记令牌 + 本机文件服务）；本机服务端口对 `http://127.0.0.1:<端口>` 开头的地址不再二次包代理（纯函数 `map_load_url`）。
- `win::pick_video_files` / `win::pick_folder` 封装系统文件 / 文件夹选择框（`GetOpenFileNameW` 多选 / `SHBrowseForFolderW`，纯函数 `parse_multiselect` 解析多选缓冲区），「打开视频…」对话框优先从已添加的第一个文件夹打开。

## [v0.3.52] - 2026-12-28

### 新增

- **投屏中：画面左侧直接显示「断开投屏」按钮**：投屏中画面左半区（「正在投屏到 {设备}」与提示行下方）居中新增 136×42 的「断开投屏」按钮，点击直接断开投屏、回到本机接着电视播到的位置继续播，不用再先点控制条「投屏中」进面板找断开。按钮沿用现有普通按钮样式（`card` 底 + 1px `line` 描边 + `btn_text` 15px 文字；悬停 `card_hi` 底 + 混合 `accent` 描边），**不引入新颜色**；位置按提示行实际高度顺延（老设备兼容 / 连接中断 / 切换提示等最多 2 行时不重叠）。控制条右下角绿色「投屏中」保持原功能（打开投屏面板：切设备 / 重新搜索 / 老设备兼容开关），投屏面板里的「断开投屏」也保留。

### 优化

- **投屏提示行文案同步**：普通投屏左侧提示由「电视 / 盒子上正在播放；点「投屏中」可切换设备或断开，断开后本机接着播」改为「断开后本机接着播 · 点「投屏中」可切换设备或重新连接」——断开由独立按钮承担，提示行只说明本机续播与面板入口。

## [v0.3.51] - 2026-12-28

### 修复

- **Release 说明不再把「新增文件」等非功能小节当成新功能**：`.github/release_notes.py` 只认按功能归类的「新增 / 优化 / 修复」三类（`调整` / `变更` / `改进` / `重构` 并入「优化」）；`新增文件`（只列新增了哪些源码文件）、`测试`、`文档`、`说明` 等非功能小节不进 Release 说明。`CHANGELOG.md` 约定：新小节只按功能写「新增」（新功能）/「优化」（体验与实现改进）/「修复」（问题修复），不把文件清单混进功能分类。

## [v0.3.50] - 2026-12-28

### 优化

- **发布包精简为只含运行必备文件**：`RustBox-v<版本>-windows-x64.zip` 只打包 `rustbox.exe` 与 `WebView2Loader.dll`，不再附带 `README.md`、`docs/DESIGN.md`、`CHANGELOG.md`、`configs/demo.json` 等文档与示例（文档在仓库 / GitHub 页面查看）；打包步骤增加产物清单校验，出现非运行必备文件直接报错。
- **Release 说明精简并统一分类**：`.github/release_notes.py` 只保留「新增 / 优化 / 修复」三类（`新增文件` 并入新增，`变更` / `调整` / `改进` / `重构` 并入优化），`测试` / `文档` / `说明` 等小节以及正文里与测试相关的条目（`cargo test` / `passed` / 单元测试 / 真窗口等）一律不写入 Release 说明；发布说明页脚同步改为说明包内只有 `rustbox.exe` 与 `WebView2Loader.dll`。
- **CI 流水线仅在改动涉及代码时触发编译与发布**：`.github/workflows/ci.yml` 的 `push` 增加 `paths` 过滤（`src/**`、`web/**`、`assets/**`、`build.rs`、`Cargo.toml`、`Cargo.lock`、`scripts/**`、`.github/**`）；只改 README / CHANGELOG / docs / configs 等文档或说明的推送不再触发构建、测试与打包；`v*` 标签推送与 `workflow_dispatch` 不受影响，照常触发发版。

## [v0.3.49] - 2026-12-27

### 调整

- **下载速率读数改为每秒刷新一次（1Hz）**：此前采样跟随播放轮询（`poll_player` 每 120ms 一次），界面每帧读取最新值，数字每秒变约 8 次、跳得看不清。现 `RateTracker` 仍按轮询采样，但界面读数每 1 秒才刷新一次（`REFRESH = 1.0`），每次取最近 1 秒的时间加权平均（`WINDOW = 1.0`）：1 秒内数字保持不动，停读后最多两个刷新周期内显示 `↓ 0 KB/s`；累计量回退（换集 / 重转）仍立即归零。
- 窗口裁剪修正：保留窗口左缘之前最后一个样本作为锚点，避免窗口刚滑过速率变化点时把窗口左端的速率贡献一并丢掉、读数过早归零。

### 测试

- `cargo test --release` → **167 passed / 0 failed / 1 ignored**（`rate_tracker_averages_window_and_measures_totals` 补「1 秒内读数保持不变、到刷新周期才更新、窗口裁剪锚点」断言）。
- 真窗口实测 `.tools/drive_v348.py` **9/9 通过**：限速 60KB/s 第 1 集显示 `↓ 60 KB/s`；秒下完第 2 集约 3 秒后回落 `↓ 0 KB/s`。

## [v0.3.48] - 2026-12-27

### 新增

- **播放控制条：进度条右下方显示当前下载速率**（与左侧时间标签同一行、右对齐进度条右缘；格式 `↓ 6.1 MB/s`）：
  - 友好化单位（`components::fmt_speed` 重写）：自适应 `B/s` / `KB/s` / `MB/s` / `GB/s`（1000 进制）——`900 B/s`、`1.2 KB/s`（1~10 KB/s 保留一位小数）、`60 KB/s`、`512 KB/s`、`6.1 MB/s`、`1.25 GB/s`；空闲 / 非法值统一 `0 KB/s`；低于 100 B/s 视作空闲（不显示忽大忽小的个位字节）。
  - 速率来源（`RateTracker`，1.5 秒时间加权滑动平均）：mpv 引擎取 `cache-speed`（读入缓存的 I/O 速率），并用 `demuxer-cache-idle` 判空闲——缓存填满 / 整集下完停读后 `cache-speed` 会停在最后一次读数，空闲时按 0 处理，约 1.5 秒内回落到 `↓ 0 KB/s`（不拖假速率尾巴）；WebView2 引擎由 `web/wv.js` 上报 hls.js 带宽估计 `bandwidthEstimate / 8`（量不到时 `null`，不显示）；老设备兼容投屏按中继已转出字节 `produced` 的增量估算（直连投屏是电视自己拉片源、本机无下载，不显示）；本地文件 / 尚未起播不显示。
  - 布局：`progress_speed_pos` = `(轨道右缘, cy + 17)`，`RIGHT_CENTER`，字号窗口 12.5 / 全屏 13，色 `pal.dim`；轨道宽不足 280px 时让位不画（避免与时间标签挤在一起）。

### 测试

- `cargo test --release` → **167 passed / 0 failed / 1 ignored**（新增 `gui::player::tests` 3 项：`speed_label_sits_right_below_progress_bar_on_time_row`、`speed_label_is_friendly_and_context_aware`、`rate_tracker_averages_window_and_measures_totals`；`components::tests` 补齐 `fmt_speed` 各档位断言）。
- 真窗口实测（`.tools/speed_mock.py` 限速 60KB/s 片源 + `.tools/drive_v348.py`）**9/9 通过**：第 1 集边下边播时控制条右下角显示 `↓ 60 KB/s`（与左侧 `00:03 / 00:20` 同一行、右对齐轨道右缘）；切到秒下完的第 2 集约 3 秒后回落为 `↓ 0 KB/s`；速率区文字像素随速率变化（213 像素差），无 panic。截图 `.tools/v348_speed_slow.png`、`v348_speed_fast.png`（放大裁剪 `v348_speed_slow_crop.png`、`v348_speed_fast_crop.png`）。

## [v0.3.47] - 2026-12-27

### 修复

- **老设备兼容投屏：提前转好整集 / 断线重连时整集缓存被清空重转，电视收不到数据而断连**（实际使用中「上一秒还缓存和转码了 30 分钟，下一秒就断连了」）：
  - 根因：中继供流只在「预缓冲会话还没人连过、且还没转完（`fresh && !has_client && !finished`）」时才接管缓存。换集接管下一集预转码中继时它往往已经整集转完（`finished`，整集都在磁盘缓存里），或曾被短暂连过（`fresh=false`）；电视 GET 落入 `begin_session` → 截断缓存文件、`gen+1`、杀掉已缓存几十分钟的 ffmpeg 从头重转，电视长时间等不到数据而断连。切换失败回退旧地址、电视断线重连同样会把缓存清空重转。另外平滑切换「正在下发」阶段排队时，带来的下一集预转码中继被直接丢弃（既没保留也没停止）。
  - `castrelay` 新增供流会话代号 `epoch`（`State.epoch`，与转码世代 `gen` 分开）：同一转码世代下每次接管 / 续供 / 重看自增，旧连接线程据此判定自己已过期、不再改 `sent` / `has_client` 等会话状态；`serve_client_inner` 供流决策改为四类：
    1. 预缓冲 / 预转码会话（`fresh && !has_client`）→ 直接接管发缓存，**不再要求 `!finished`**（整集已转完也直接发，不重启 ffmpeg）；
    2. 已有缓存且还有没发完的数据（`sent < produced || !finished`，含 `finished` 但未发完）→ **续供**：不截断缓存、不重启 ffmpeg，从上次已发送位置 `sent` 接着发；
    3. 整集已转完且上次已全部发完又再次 GET（重看）→ 直接从已有完整缓存从头重发（`sent` / `played_ms` 归零），不重转；
    4. 仅转码出错时才 `begin_session` 从头重转。
  - `Relay::stop` 置位 `Shared.stopped`：`pump_output` 在背压等待循环（到达提前缓存上限、电视未连 / 暂停时）与读写路径都检查它并及时退出，解决停止 / 换集 / 断开后读线程永不退出、`Arc<Shared>` 不释放导致单集数百 MB 缓存文件永不删除的问题（本机实测临时目录曾残留 157 个文件共 6.0 GB）。
  - `gui`：`CastSwitch.queued_relay` 在下发阶段排队新目标时一并保留带来的预转码中继（替换时停掉旧的），提交后 `cast_switch_to(goal, queued_relay)` 直接接上；`CastSwitchReady` / `CastSwitchDone` 失败与取消路径同步停止未用的 `queued_relay`。
  - 自动续播 `try_resume_cast`：兼容模式中继仍在且还可续供（`!stopped && err.is_empty() && (sent < produced || !finished)`）时**不再重建中继**，只对同一地址重新下发播放，由续供机制从上次已发送位置接着发（已缓存的几十分钟不丢）；中继已不可续供才按原逻辑重建。
  - 断线自动续播条件放宽：提前转完整集（`finished`）但尚未发完（`sent < produced`）时断开也会自动续播（此前要求 `!finished`，预转完的下一集一断就停）。
  - 进度估算 `pos_base_ms`：`poll_cast_relay` 在电视连上 / 断开时按实际已播估算位置 `st.start_ms + st.played_ms` 重置（预转码接管、断线续供都不是从 0 开始），断开瞬间 `pos_t0` 置空冻住进度，自动跳片头片尾 / 续播目标 / 记进度更准。

### 测试

- `cargo test --release` → **164 passed / 0 failed / 1 ignored**（`castrelay::tests` 新增 3 项：`finished_fresh_relay_is_taken_over_without_restart`、`reconnect_resumes_from_sent_offset_without_restart`（含整集发完后再 GET 从缓存重看、不重启 ffmpeg）、`stop_unblocks_throttled_pump_and_removes_cache_file`）。
- 真窗口回归（`.tools/cast_mock.py` 新增 `MOCK_FETCH=1` 模拟电视真实拉流、`MOCK_FETCH_BYTES` 模拟播到一半断线；`.tools/drive_v324.py` 新增 `d` 模式）：
  - `drive_v324.py b`（换集接管预转码整集）**21/21 通过**：第二集中继 `finished=true produced=889240`，电视 GET 日志 `take gen=1 epoch=2 from=0 fresh=true replay=false ... finished=true` → `stream_done written=889240`（2ms 内发完整集，无 `begin_session`、无重转）。
  - `drive_v324.py d`（断线续供）**11/11 通过**：电视收到 250KB 后主动断开 → 1.2s 后自动续播 `auto_resume keep_relay sent=524288 produced=889240 finished=true` → 对同一地址重新 Play → 日志 `take gen=1 epoch=3 from=524288 fresh=false replay=false`（同 gen 不重启 ffmpeg、epoch 递增）→ 电视第二次拉流恰好收到剩余 365328 字节 = 889240 − 524288。

## [v0.3.46] - 2026-12-27

### 修复

- **顶栏品牌「RustBox」两词之间多出一段空白**：原先 `Rust` 与 `Box` 分两次绘制，`Box` 的起点用估算字宽 `text_w("Rust", 22)`（4 字 × 0.56em）+ 1px 计算，比实际字形宽约多 7px，看起来像「Rust Box」。改为把两段（`Rust` 主文字色 / `Box` 强调色）放进同一个 `LayoutJob` 按实际字形宽度紧贴排布，中间无空隙且保留两段配色（`App::brand_galley`）。
- **品牌文字与左侧图标垂直不对齐**：原先文字左上角固定在 `bar.top() + 14`，22px 字形的大写墨迹中心比 28×28 图标中心（顶栏中线 29）高约 3.6px。改为 `App::brand_y`：取 galley 实际基线，按实测大写墨迹视觉中心到基线的比例（`BRAND_CENTER_RATIO = 0.311`，字号 `BRAND_SIZE = 22`）把文字中心落在图标中心上。

### 测试

- `cargo test --release` → **161 passed / 0 failed / 1 ignored**（新增 `gui::tests::brand_text_packs_rust_and_box_without_gap_and_centers_on_mark`：两段字形位置与整串 `RustBox` 逐字一致、`Rust` / `Box` 配色分段正确、文字视觉中心 = 图标中心）。
- 真窗口像素测量 `.tools/check_brand.py`：`Rust` → `Box` 墨迹间距 ≈ 2.5px（与词内字距一致；改前 ≈ 13px）；文字墨迹中心与图标中心差 ≈ 0.25 逻辑像素（改前 ≈ 3.6px 偏高）。截图 `.tools/v346_brand_topbar.png`。

## [v0.3.45] - 2026-12-27

### 新增

- **m3u8 广告过滤（`src/adfilter.rs`）**：在 m3u8 文本层把插播广告分片整条删除（连同它的标签行），播放器 / 转码器根本不会下载广告分片。纯函数、不联网、零延迟；五条独立规则逐条叠加，全部「宁可漏不可误删」：
  - `ad-marker`：分片标签含非标准广告标记注释（`ad-injected` / `ad_insert` / `ppvod-ad` / `广告` 等）→ 所在不连续组整组删除；
  - `discontinuity`：`#EXT-X-DISCONTINUITY` 夹住的短片组（1~8 段、3~35 秒、≤ 全片 10%，全片 ≥12 段）；
  - `key-none`：整体 AES-128 加密（≥80%）的流中途 `METHOD=NONE` 的少数明文段（≤30 段、≤120 秒、≤10%）；
  - `repeat-block`：同一组地址（3~6 段、≤30 秒）在列表中重复出现 ≥2 次（广告素材复用）；
  - `minority-group`：按「主机 + 目录（+ 文件名数字归一样式）」聚类，主体 ≥75% 时少数派组删除（≤12 组、≤15% 段数、2~60 秒、≤主体时长 1/10）。
  - 保守边界：只处理点播媒体列表；直播（无结束标记）/ master / 解析失败 / 无命中时原样返回（无广告的列表字节完全相同）；任一规则使累计删除超过 25% 段数或 20% 时长则整条放弃；重建时把开头被删段数加到 `#EXT-X-MEDIA-SEQUENCE`，保留被删组的 `#EXT-X-DISCONTINUITY` 前导；生效时打印 `[adfilter] 已过滤广告分片 N/M 段（共 X 秒，规则：…）`。
- **播放界面「更多」菜单新增「广告过滤」开关（默认开启）**：位于菜单最后一行（片头 / 片尾 / 换线路 / 换解析之后），右侧 72px 辅助列显示强调色「开」或灰色「关」；左键点击切换并 toast「广告过滤已开启 / 已关闭（下次起播生效）」，写回 `native.json` 的 `ad_filter`（旧文件缺字段按开启）；悬停 / 键盘选中显示 5 行说明浮窗（自动删除 m3u8 插播广告分片、左键切换且默认开启、下次起播 / 换集 / 换线路生效、已烧进画面的广告 / 水印无法去除）。

### 变更

- **三条播放链路统一接入广告过滤**：WebView2 引擎（本就经本机 `/api/proxy`）在重写 m3u8 前先过滤；**mpv 引擎**在开关开启且地址为 http(s) 时改为加载本机代理 `http://127.0.0.1:<端口>/api/proxy?...`（随机端口，与 WebView2 共用本机服务；`User-Agent` / `Referer` 照常传递），关闭或本机服务启动失败时直连；**老设备兼容投屏中继**（`castrelay`）取到 m3u8 后先过滤再解析裁剪（master 取变体媒体列表后过滤），HLS 列表缓存键包含开关状态（切换后不复用旧列表）。
- `adfilter::enabled / set_enabled / filter_if_enabled`（进程级原子开关，默认开）；`App::ad_filter_toggle()` 切换并写回 `native.json`；GUI 启动时按 `native.json.ad_filter` 同步；`NativeData.ad_filter` 用 serde 默认 `true`。

### 测试

- `cargo test --release` → **160 passed / 0 failed / 1 ignored**（新增 `adfilter::tests` 11 项，覆盖 5 条规则、片头广告与 `MEDIA-SEQUENCE` 顺延、直播 / master / 短片不动、无广告字节相同、累计上限、开关；`gui::player::tests` 3 项补广告过滤行与开 / 关显示）。
- 真窗口回归 `.tools/drive_v345.py` **20 项全 PASS**（`.tools/ad_mock.py` 假站点 `mockad`：第 1 集 mp4 直链，第 2 集 m3u8 = 60×6s 正片 + 断点 + 4×5s 广告分片 + 断点 + 40×6s 正片，`MEDIA-SEQUENCE 200`）：更多菜单「广告过滤」默认强调色「开」、悬停 5 行说明；经本机 `/api/proxy` 取列表 104 → 100 段（日志 `已过滤广告分片 4/104 段（共 20 秒，规则：discontinuity）`）；mpv 起播第 1 集走本机代理成功（上游收到 `Referer`）；点「广告过滤」→ 灰色「关」、`native.json.ad_filter=false`、代理返回 104 段；再点 → 开、`true`、100 段；第 2 集起播后 mock 日志只收到 `main_*.ts`、无任何 `ad_*.ts`。截图 `.tools/v345_menu_ad_on.png`、`v345_menu_ad_off.png`、`v345_ep2_ad.png`（菜单裁剪 `v345_menu_ad_on_crop.png`、`v345_menu_ad_off_crop.png`）。

## [v0.3.44] - 2026-12-27

### 变更

- **音量按钮改为 1% 步进**：投屏画面「电视控制」卡的音量 −/+ 按钮文案由「-5%」「+5%」改为「-1%」「+1%」，每次点击 / 长按连发每档由 5% 改为 1%（新增 `CAST_VOL_STEP = 1` 与纯函数 `cast_vol_step(vol, dir)`，结果夹在 0–100）；长按节奏不变（按下即一档，0.45 秒后每 0.12 秒一档）。
- 文档补充「两条进度条」的数据来源说明：老设备兼容模式控制卡与底部进度条同源（本机 `p.time / p.dur`，片源绝对位置；电视自身内置进度按中继流起点计，从第 10 分钟起投时会与界面不同）；普通投屏控制卡用电视回报 `GetPositionInfo`（底部仍显示本机进度，二者可不同），是唯一的电视真实进度与 Seek 入口。

### 测试

- `cargo test --release` → **149 passed / 0 failed / 1 ignored**（新增 `cast_volume_buttons_step_one_percent_and_clamp`）。
- 真窗口回归 `.tools/drive_v344.py` **47 项全 PASS**（场景同 v0.3.43；音量断言改为：+1% → `SetVolume 51`、-1% → 50、长按 +1% 1300ms 连发递增每次 +1（≥3 次）且音量标签更新；其余控制卡 / 进度 / 键盘 / 面板恢复原样项不变）。截图 `.tools/v344_*.png`。

## [v0.3.43] - 2026-12-27

### 新增

- **投屏画面常驻「电视控制」卡（左右分栏覆盖层）**：投屏中且投屏面板未打开时，播放画面改为左右两栏——左半区保留原投屏信息（`icon_cast` 34px 圆底 +「正在投屏到 设备名」20px + 中继状态行 / 提示行，长文居中折行 `centered_wrapped`），中间一条淡竖线，右半区是「电视控制」卡片（宽 452、内边距 32、内容列 388；设备声明 RenderingControl 时高 342，否则 216；1280×616 画面下卡 `(734,137)-(1186,479)`）。卡片自上而下：
  - **标题行 + 状态徽标**：左「电视控制」18px；右 84×24 圆角徽标（3px 状态圆点 + 11.5px 文案）按电视回报状态显示「播放中 / 已暂停 / 缓冲中 / 已停止 / 无媒体 / 投屏中」，状态色 `ok` / `accent_soft` / `accent` / `warn`（`cast_badge_label` / `cast_badge_color`）。
  - **播放控制组**：三格按内容列 118 : 124 : 118 比例（间隔 14、高 46）——左「-10秒」（双三角快退图标在左）、中主按钮（播放中「暂停」+ 双竖条，已暂停「继续」/ 已停止「播放」+ 播放三角，`cast_play_btn_label`）、右「+10秒」（图标在右）；图标 18px + 间隔 8 + 14px 文字整体居中。
  - **进度条**：轨道 6px 圆角（`rgb(30,39,56)`）+ `accent` 填充 + 圆柄 `ring_strong`（半径 8；悬停 / 拖动加粗到 8px、半径 9）；点击 / 拖动松手才发 `SeekMs`，拖动中时间行实时预览；不可 Seek（直播 / 未知时长 / `busy` / 兼容模式无中继）时不接收指针、只读显示。
  - **时间行**：左当前播放位置（`pal.text`）/ 右总时长（`pal.dim`），12px；总时长未知显示「直播」。
  - **分隔线 + 音量区**（仅设备声明 RenderingControl；无则整组隐藏，卡高 342 → 216）：1px 分隔线；「音量」标签行右侧「{vol}%」或「已静音」（`accent_soft`）；音量控制组与播放组同宽同列——左「-5%」（喇叭 + 文字）、中「静音 / 取消静音」（喇叭 + 斜线，已静音时主按钮强调色）、右「+5%」（文字 + 喇叭）；−/+ 按下立即步进 5%，长按 0.45 秒后每 0.12 秒连发一档（`CAST_VOL_HOLD`）。
  - 按钮视觉统一：主按钮 `accent` 底 + `accent_text` 图标文字（悬停提亮 10%）；次按钮 `rgb(21,27,41)` 底 + `rgb(46,58,82)` 描边（悬停 `rgb(31,40,60)` + 偏强调色描边）；禁用 `rgb(22,27,40)` 底 + `rgb(36,44,60)` 描边 + `faint`；圆角 10。控件经 `CastIntent` 统一分发到 `cast_toggle_pause / cast_seek_ms / cast_skip_ms / cast_set_volume / cast_toggle_mute`。
- **投屏中键盘控制**：投屏时空格 / 回车 = 电视暂停 / 继续；`←/→` = 电视 ±10 秒（老设备兼容且有中继仍走中继平滑切换 `cast_seek_to`，普通投屏走 `cast_skip_ms`）；本机点画面仍不暂停。
- **状态轮询常驻**：`poll_cast_remote` 不再要求投屏面板打开——只要 `cast.active` 非空就每约 0.9 秒轮询电视状态（`GetTransportInfo` → `GetPositionInfo` → 有 RenderingControl 再 `GetVolume` / `GetMute`，同一时刻最多一个在途）并约 250ms 重绘一次，覆盖层控制卡实时跟随电视。

### 变更

- **投屏面板恢复 v0.3.41 原样**：删除 v0.3.42 的「投屏中遥控面板」（进度条 / 按钮 / 音量滑块）；投屏中打开面板仍是设备列表（已投屏行 `accent_deep` + 勾 +「已投屏」），动作栏恢复「重新搜索」+「断开投屏」（右侧从右往左，间隔 10），状态行恢复「已投屏到：{设备}〔 · 本机{中继进度}〕」（`ok`），面板高度始终 `166 + 行数 × 44`。投屏中的电视控制统一由画面右侧控制卡（+ 键盘）承担。
- 绘制层（`src/gui/player.rs`）：删除 `cast_active_metrics`、`CastCtlGeom`、`cast_controls_geom`、`cast_state_label` 与 v0.3.42 面板遥控单测；新增 `CAST_CARD_W / CAST_CARD_PAD / CAST_CARD_BTN_H / CAST_CARD_GAP`、`cast_card_height / cast_card_rect / cast_card_geom`（`CastCardGeom`）、`CastBtnIcon / draw_cast_btn_icon / draw_cast_card_btn`、`centered_wrapped`、`CastCardSnap / draw_cast_overlay_card`；`CastSnap` 只留面板与覆盖层所需字段；`CastIntent` 继续作为统一意图枚举供面板与外层分发共用。
- v0.3.42 的 DLNA 控制能力（`Pause / Seek / GetTransportInfo / GetPositionInfo / RenderingControl`、`CastRemote`、`cast_*` 动作、过期回包 `status_seq / ctl_seq` 对账）全部保留，只是入口从投屏面板换成「电视控制」卡 + 键盘。

### 测试

- `cargo test --release` → **148 passed / 0 failed / 1 ignored**（删除 v0.3.42 面板 3 项，新增 `cast_card_geometry_matches_design_rows_and_alignment`、`cast_card_sits_in_right_half_of_video_area`、`cast_badge_and_play_labels_cover_tv_states`）。
- 真窗口回归 `.tools/drive_v343.py` **47 项全 PASS**（`.tools/cast_mock.py` 有状态假 DLNA）：空闲投屏面板为 v0.3.41 设备列表 → 点设备直投（`SetAVTransportURI` + `Play`）→ 面板关闭（`cast.open=false`）后仍持续轮询 → 覆盖层右半区出现控制卡（卡底 `rgb(17,22,34)`）、左半区无卡、左半区图标 +「正在投屏到 设备」+ 提示行居中（x 中心 ≈ 320）；主按钮强调色填充、两侧次按钮暗底、徽标绿色「播放中」、进度条近起点、时间行左右对齐、分隔线、音量标签行、音量三按钮；点「暂停」→ `Pause` → 轮询 `PAUSED_PLAYBACK` → 主按钮文案变化 / 徽标 `accent_soft` / 位置冻结 → 「继续」→ `Play` 回 `PLAYING`；点进度条 50% → `Seek ≈ 00:10:00`、填充列差 ≤ 30、轮询位置 ≈ 600s；拖到 75% → `Seek 880000..920000`；`+10秒` / `-10秒` 相对 Seek（约 ±10s）；`+5%` → `SetVolume 55`、`-5%` → `SetVolume 50`、长按 `+5%` 1300ms 连发递增（≥3 次、每次 +5）、音量标签更新；「静音」→ `SetMute 1` → 中间按钮变强调色、百分比处显示 `accent_soft`「已静音」→ 再点 `SetMute 0`；空格暂停 / 继续、`→` / `←` 相对最新 `GetPositionInfo` 位置约 ±10 秒；`C` 打开面板为设备列表（与空闲同布局 / 行数）、「断开投屏」→ `Stop` → 面板回设备列表、关闭后控制卡消失。
- 截图：`.tools/v343_idle_panel.png`、`v343_cast_overlay.png`、`v343_overlay_playing.png`、`v343_overlay_paused.png`、`v343_overlay_seek.png`、`v343_overlay_vol.png`、`v343_overlay_muted.png`、`v343_panel_while_casting.png`、`v343_after_disconnect.png`、`v343_after_disconnect_closed.png`。

## [v0.3.42] - 2026-12-27

### 新增

- **投屏中面板远程遥控（进度 / 暂停继续 / ±10 秒 / 音量 / 静音 / 状态轮询）**：投屏建立后打开投屏面板（点控制栏「投屏中」或按 `C`），原来的设备列表区替换为遥控面板（面板高 254；设备支持音量时多一行音量控制，面板高 296）：
  - **进度显示与拖动 Seek**：顶部左当前播放位置、右总时长（未知 / 直播显示「直播」）；进度条可点击或拖动到任意位置（按住时显示拖动预览，松开才下发）；普通直投发 AVTransport `Seek`（`REL_TIME`，`HH:MM:SS`）；老设备兼容投屏走本机中继快速切位置（沿用平滑切换，新位置就绪后电视才切过去）。
  - **暂停 / 继续 / 播放 按钮**：中间主按钮（84×36 强调色填充），文案按电视真实状态切换——播放中显示「暂停」（发 `Pause`）、已暂停显示「继续」（发 `Play`）、已停止 / 无媒体显示「播放」；两侧次按钮「-10秒」「+10秒」（64×36）按当前位置相对快退 / 快进 10 秒（夹在 `[0, 总时长−1 秒]`）；老设备兼容模式下同样可用（暂停冻结界面位置、继续恢复计时）。
  - **音量与静音**：设备描述 `<serviceList>` 里声明了 `RenderingControl` 服务时显示音量行——左侧「静音 / 取消静音」按钮（80×32，已静音为主按钮强调色样式）+ 音量滑块（点击 / 拖动 0–100，静音时轨道变暗）+ 右侧百分比；分别发 `SetVolume` / `SetMute`；不支持 RenderingControl 的设备不显示该行（面板高 254），也不会发这些请求。
  - **电视真实状态轮询**：面板打开且投屏中时每约 0.9 秒后台查询一次（同一时刻最多一个在途请求）：`GetTransportInfo`（播放状态）、`GetPositionInfo`（`RelTime` / `TrackDuration`）、`GetVolume` / `GetMute`（仅支持音量的设备）；状态行显示「已投屏到：{设备} · {播放中 / 已暂停 / 缓冲中 / 已停止 / 无媒体}」（播放中 `ok`、已暂停 `accent_soft`、已停止 / 无媒体 `warn`；老设备兼容追加「 · 本机转码」）；位置在 `PLAYING` 时按经过时间平滑推进；指令发出后递增 `ctl_seq`，旧的在途轮询回包丢弃并立即重新查询；失败的指令在顶部 toast 提示「{操作}失败：{原因}」后同样立即重新查询。
  - **投屏中动作栏精简**：只保留左侧「老设备兼容」芯片与最右「断开投屏」；「重新搜索」仅空闲设备列表时显示。
  - 面板打开期间保持重绘（约 250ms 一次），关闭面板即停止轮询；换设备 / 断开 / 退出投屏时清空遥控状态并作废在途结果。
- **DLNA 控制能力扩展（`src/dlna.rs`）**：设备描述解析同时捕获 `RenderingControl` 服务（`CastDevice.rc_control_url` / `rc_service`、`has_rendering_control()`）；通用 `soap_call` / `rc_action`；新增 `pause` / `resume` / `seek(dev, ms)`（`Unit=REL_TIME`，`Target=HH:MM:SS`）/ `set_volume(dev, 0–100)` / `set_mute(dev, bool)` / `query_status(dev, with_volume)`（`RemoteStatus { state, position_ms, duration_ms, volume, muted }`）；`fmt_hms` / `parse_hms` 时间格式互转；`get_transport_state` / `get_position_info` 读取电视状态。

### 变更

- `CastState` 新增 `remote: CastRemote`（电视回报的状态 / 位置 / 总时长 / 音量 / 静音，位置按播放经过时间平滑插值，仅 `PLAYING` 推进）、`status_seq` / `status_inflight` / `last_poll_at` / `ctl_seq`；`Msg` 新增 `CastStatus`、`CastCtlDone`；`App` 新增 `poll_cast_remote` / `cast_control_duration_ms` / `cast_toggle_pause` / `cast_seek_ms` / `cast_skip_ms` / `cast_set_volume` / `cast_toggle_mute`，在 `update()` 中每帧调用 `poll_cast_remote`。
- 投屏面板绘制（`src/gui/player.rs`）：`draw_cast_modal` 投屏中改画遥控面板，新增纯函数 `cast_active_metrics(has_volume)`（高度 / 动作栏 / 状态行位置）、`cast_controls_geom(card, has_volume)`（进度条 / 按钮 / 音量行几何）、`cast_state_label` / `cast_play_btn_label`（状态与按钮文案）；`CastSnap` 新增 `remote_state` / `has_volume` / `pos_ms` / `dur_ms` / `volume` / `muted` / `can_seek`，`CastIntent` 新增 `TogglePause` / `SeekMs` / `SkipMs` / `SetVolume` / `ToggleMute`。

### 测试

- `cargo test --release` → **148 passed / 0 failed / 1 ignored**（新增 `parse_device_desc_without_rendering_control_leaves_rc_empty`、`hms_format_parse_roundtrip_and_tolerance`、`cast_remote_position_interpolates_only_while_playing`、`cast_active_metrics_adds_control_block_and_optional_volume_row`、`cast_controls_geometry_is_inside_card_and_does_not_overlap`、`cast_state_and_play_labels_cover_tv_states`；`parse_device_desc_finds_avtransport_and_resolves_relative_url` 与 `parse_samsung_tv_description` 补充 RenderingControl 断言）。
- 真窗口回归 `.tools/drive_v342.py` **29 项全 PASS**（沙箱 `.tools/run342/` 运行 exe；`.tools/cast_mock.py` 为有状态假 DLNA MediaRenderer：维护播放 / 暂停 / 位置 / 音量 / 静音并响应 `GetTransportInfo` / `GetPositionInfo` / `GetVolume` / `GetMute`）：空闲面板把 mock 设备排在前面（3 台，高 298）→ 点设备行直投（`SetAVTransportURI` + `Play`）→ 重开面板进入遥控页（高 296）→ 轮询读到状态 / 位置 / 音量 / 静音，状态行「播放中」、进度条近起点（8 列）、主按钮强调色填充；点「暂停」→ 电视收到 `Pause` → 轮询回报 `PAUSED_PLAYBACK` → 按钮文案变「继续」、状态行变 `accent_soft`、暂停期间位置冻结（4654 → 4654）；点「继续」→ `Play` → 轮询回 `PLAYING`；点进度条 50% → `Seek` Target `00:10:00` → 进度条填入约 50%（264 列 / 期望 259）、轮询位置约 600s；`+10秒` / `-10秒` → 相对 `Seek`（+13000 / -10000）；点音量滑块 30% → `SetVolume 30` → 轮询 `GetVolume 30`，拖到 70% → `SetVolume 70` → 滑块填充约 70%（271 / 267 列）；点「静音」→ `SetMute 1` → 按钮变主按钮强调色（1049 像素）→ 再点 `SetMute 0`；点「断开投屏」→ `Stop` → 面板回到设备列表（高 298）。
- 截图：`.tools/v342_idle_panel.png`、`v342_active_playing.png`、`v342_active_paused.png`、`v342_active_seek.png`、`v342_active_vol70.png`、`v342_active_muted.png`、`v342_after_disconnect.png`。

## [v0.3.41] - 2026-12-27

### 新增

- **可选组件按需下载（方案 A：设置页「可选组件」卡片 + 投屏面板现场入口）**：`ffmpeg.exe` 与 `libmpv-2.dll` 不随安装包分发，需要时在界面里按需获取，也可继续手动放置。
  - **设置页新增「可选组件」卡片**（固定在「播放引擎」下方，两个组件始终都列两行）：每行显示文件名 + 约大小、用途 + 压缩包 / 解压后大小、状态文字；右侧唯一主操作按钮按状态为「下载」（主按钮）/「取消」（下载中，次按钮）/「重试」（失败后，主按钮）/「验证」（已安装，次按钮）；下载 / 校验 / 解压中状态行下方画 4px 进度条并显示百分比、已下 / 总量、实时速度；失败原因以红字留在行内。
  - **双重校验 + 临时文件清理**：下载到 `<组件目录>/<zip>.part` 边下边算 SHA-256，完成后先比对 zip 大小与 SHA-256，再解压唯一同名条目到 `.tmp` 并比对解压后大小与 SHA-256，全部通过才改名落盘；失败 / 取消自动删除 `.part` 与 `.tmp`。
  - **固定清单与下载源**：内置组件包 `r1` 清单（`ffmpeg.exe.zip` 38.9MB → `ffmpeg.exe` 105.4MB、`libmpv-2.dll.zip` 48.0MB → `libmpv-2.dll` 123.3MB 及各自 SHA-256）；默认从 GitHub Release 固定标签 `components-1` 下载（`manifest.json` + 两个 zip 已上传该 Release），兜底不联网取清单；可用 `native.json` 的 `component_mirror` 或环境变量 `RUSTBOX_COMPONENT_MIRROR` 换成镜像；组件目录优先 `rustbox.exe` 同目录，不可写回落 `%LOCALAPPDATA%\RustBox\components`，`find_ffmpeg` / `Mpv::find_dll` 会在此查找。
  - **验证与手动版本**：已安装行点「验证」后台重算已安装文件 SHA-256——与内置 r1 一致提示「校验通过」并显示「已就绪 · r1」；不一致（手动放置的其他版本）显示琥珀色「已就绪（手动放置的版本）」并提示仍可使用，不删除用户文件。
  - **卡片底部**：脚注显示当前下载源（及可在 `component_mirror` 换镜像的说明）；右下从右往左「打开组件目录」「复制下载地址」（复制两条 zip 的完整 URL，便于手动 / 离线下载兜底）。
- **投屏面板缺 `ffmpeg.exe` 时内联下载**：开启「老设备兼容」且缺转码组件时，底部状态行琥珀色警示「缺少转码组件 ffmpeg.exe（约 105 MB）」，右侧出现 84×28「下载」按钮（失败后变「重试」）；点击后原地显示「正在下载 ffmpeg.exe xx% · x MB/s」+「取消」按钮 + 状态行下方 3px 细进度条；下完自动开启（若下载途中被关掉）/ 保持「老设备兼容」并 toast「转码组件 ffmpeg.exe 已就绪，老设备兼容投屏可以用了」；关闭面板会取消仍在进行的下载并清理临时文件；面板高度不变（仍为 `166 + 行数 × 44`）。

### 变更

- **播放引擎卡片精简**：去掉「下载（预留）」按钮与「自动下载为预留功能，暂未实现」的旧提示，缺 `libmpv-2.dll` 时指向下方「可选组件」；切换 MPV 引擎但缺 DLL、`castrelay` / `webview` 的缺组件错误文案同步改为指引到设置页「可选组件」下载或手动放置。
- 新增纯函数 `components::row_status_text` / `cast_missing_hint`（文案与状态由单测覆盖）与 `player::cast_hint_row` / `views::{comp_card_h, comp_row_rect, comp_row_btn, comp_foot_btns}`（几何由单测覆盖）；`CompStore` / `CompEvent` 由 `App` 每帧 `poll()` 收尾并提示。
- 新增依赖：`sha2 = "0.11.3"`、`zip = "2.2.2"`（仅 `deflate`；不引入需要 `dlltool` 的 `windows-sys 0.101` / `getrandom 0.4`）。

### 新增文件

- `src/components.rs`（可选组件清单、下载 / 解压 / 校验线程、取消与清理、`CompStore` 状态机与文案）。

### 测试

- `cargo test --release` → **142 passed / 0 failed / 1 ignored**（新增 `components::tests` 7 项、`cast_hint_row_keeps_text_clear_of_inline_download_button`、`comp_card_geometry_lists_two_rows_and_footer_buttons`；下载相关单测不使用进程级环境变量，避免并行竞态）。
- 真窗口回归 `.tools/drive_v341.py` **56 项全 PASS**（沙箱 `.tools/run341/` 运行 exe，`.tools/comp_mock.py` 提供 404 / 慢速 1.5MB/s / 中速 8MB/s / 正常真实 zip）：设置页两行初始态、404 失败红字 + 重试、慢速进度文字 / 进度条递增 / 取消清理、正常下载后 `ffmpeg.exe` 落盘且 SHA-256 与 r1 一致 / 绿字「已就绪 · r1」/ 按钮变「验证」、验证一致 toast、假 `libmpv-2.dll` 验证不一致变琥珀色「已就绪（手动放置的版本）」、复制下载地址写入剪贴板（镜像前缀两条 URL）；投屏面板缺 ffmpeg 琥珀警示 + 内联「下载」、慢速进度条推进 / 取消、面板高度 298 不变、med 下载途中关掉兼容 → 下完自动重新勾选并持久化 `cast_compat=true`、状态行恢复 `dim` 中继说明且内联按钮 / 进度条消失、`ffmpeg.exe` SHA-256 一致。
- 截图：`.tools/v341_set_initial.png`、`v341_set_404.png`、`v341_set_progress.png`、`v341_set_ready.png`、`v341_set_verified_mpv.png`、`v341_cast_missing.png`、`v341_cast_progress.png`、`v341_cast_off_during_dl.png`、`v341_cast_ready.png`。
- 组件资产发布在 GitHub Release `components-1`：`manifest.json`、`ffmpeg.exe.zip`、`libmpv-2.dll.zip`。

## [v0.3.40] - 2026-12-27

### 变更

- **投屏面板动作栏微调（承接 v0.3.39 方案 A）**：
  - **「老设备兼容」勾选后不再整体标黄**：芯片底色仍为 `card`（悬停 `card_hi`），改为「描边略偏强调色（`mix(line, accent, 0.45)`）+ 左侧 16×16 勾选框填 `accent` 带勾 + 文字 `accent_soft`」表示已开启；未开启 / 置灰外观不变。
  - **右侧按钮组从右往左排**：左侧只留「老设备兼容」开关芯片；「重新搜索」「断开投屏」都放到右侧，按实际显示的按钮从右往左依次贴边摆放——未投屏时只有「重新搜索」占最右位（`right − 20 − 104`）；投屏中「断开投屏」占最右位、「重新搜索」紧挨其左（间隔 10）。
  - 新增纯函数 `cast_action_row(card, btn_y, active)` 统一给出动作栏三块矩形，绘制与单测共用；面板高度、状态行、悬停提示均不变。

### 测试

- `cargo test --release` → **133 passed / 0 failed / 1 ignored**（新增 `cast_action_row_packs_buttons_from_right_edge`）。
- 真窗口回归 `.tools/drive_v340.py` 31 项全 PASS：空闲时最右位为「重新搜索」、其左邻位为空、芯片与右侧按钮组之间大片留白；点芯片开启后芯片底色仍 `card`（非黄色块）、勾选框 `accent`、文字变 `accent_soft`（关态无 `accent_soft` 文字），状态行切 `dim`；连接 mock 设备后右侧从右往左为「断开投屏」「重新搜索」（间隔 10、同一行），选中行 `accent_deep` + 勾；悬停提示首句「旧设备投屏失败才打开这个选项」仍正常弹出。
- 截图：`.tools/v340_cast_rest.png`、`v340_cast_on.png`、`v340_cast_connected.png`、`v340_tip_crop.png`。

## [v0.3.39] - 2026-12-27

### 变更

- **投屏面板底部整理（方案 A · 单行动作栏）**：把原来「列表下方一整行老设备兼容复选框 + 单独一行按钮 + 多行提示」收成两行：
  - **单行动作栏**（高 36）：左侧「老设备兼容」开关芯片（122×36；开 = `accent_deep` 底 + `accent` 描边 + 16×16 勾选小方框，关 = 次级按钮外观，未开启且缺 ffmpeg 时置灰但可点、按既有逻辑 toast 提示缺组件）+ 紧跟其右的「重新搜索」；已投屏时右侧仍是「断开投屏」——三者同一行。
  - **兼容开关悬停提示**：首句加一句不技术化的白话「旧设备投屏失败才打开这个选项」，空一行保留技术说明（开启后由本机把片流转成电视能播的格式再发送：不支持 HLS（m3u8）或片源有防盗链时用、可拖进度、首次使用防火墙点「允许访问」），缺 ffmpeg 时追加组件说明。
  - **动作栏下方只留一行 12px 短状态**：默认 `faint`「同一局域网 · 电视需能直接访问片源」；开兼容 `dim`「本机转码中继 · 首次使用请在 Windows 防火墙弹窗点「允许访问」」；开兼容但缺 ffmpeg 琥珀色 `warn`「缺少转码组件 ffmpeg.exe · 请放到 rustbox.exe 同目录（自动下载暂未实现）」；原两行警告与长提示全部收进芯片悬停提示。
  - 面板高度改为 `166 + 行数 × 44`（原 `201 + 行数 × 44`，缺 ffmpeg 再 +18）：4 台设备时由 377px 降到 342px，开兼容 / 缺组件都不再加高。
  - 新增纯函数 `cast_panel_metrics`、`cast_hint`（含 `CastHintTone`）、`cast_compat_tip`；投屏逻辑本身未改。
- 同步更新 `docs/DESIGN.md`（§2.5 / §3.6 / §5）与 `README.md` 的投屏面板说明（「勾选老设备兼容」改为「投屏失败再打开开关」）。

### 测试

- `cargo test --release` → **132 passed / 0 failed / 1 ignored**（新增 `cast_panel_metrics_single_action_row_and_one_status_line`、`cast_hint_is_one_short_line_with_three_states`、`cast_compat_tip_leads_with_plain_language_and_keeps_tech_detail`）。
- 真窗口回归 `.tools/drive_v339.py` 27 项全 PASS：面板高 342px（= 166 + 4×44）且上下边界正确；兼容芯片在动作栏左侧（关态 `card` 底 + 未勾选方框；悬停 `card_hi` 并弹出提示，提示首句为「旧设备投屏失败才打开这个选项」）；「重新搜索」在芯片右侧间隔 10、空闲时右侧无「断开投屏」；底部仅一行短状态（默认 `faint` / 开兼容 `dim` 中继说明）；点芯片开 → `accent_deep` 底 + `accent` 勾 + 状态行切 `dim`、面板高度不变，再点关 → 恢复 `card` 底与默认提示；点 mock 设备连接（`SetAVTransportURI`）后重开面板：选中行 `accent_deep` + 右侧勾，「断开投屏」出现在同一动作栏右侧，底部状态行仍在。
- 截图：`.tools/v339_cast_rest.png`、`v339_cast_on.png`、`v339_cast_connected.png`、`v339_tip_crop.png`。

## [v0.3.38] - 2026-12-27

### 变更

- **搜索记录支持删除**：
  - **搜索历史浮窗条目右侧 ×**：每条记录右侧加删除按钮（命中区 28×28、中心 `right − 24`；图标 11px 常态 `dim`、悬停 `bad`，tooltip「删除这条搜索记录」；悬停 × 时整行不高亮）；点击 × 从 `native.json` 的 `search_hist` 删除该条并写回，浮窗保持展开并随条数收缩（重新聚焦输入框，可连续删），删到最后一条后浮窗自动收起；文字区为 × 留出空间（宽截断 `w − 90`）。点击记录本体仍直接用该词搜索。
  - **搜索页最近搜索**：标题行右侧加「清空」小按钮（清空全部搜索记录）；每枚最近搜索芯片左键搜索、右键删除该条（悬停提示「点击搜索 · 右键删除这条搜索记录」）；记录清空后该区自动消失。
  - 新增 `Act::RemoveSearchHistory` / `Act::ClearSearchHistory` 与纯函数 `remove_search_history`，删除即时持久化到 `data/native.json`。
- 投屏面板本版未改（兼容开关与底部提示的整理方案另附，待确认后再实施）。

### 测试

- `cargo test --release` → **129 passed / 0 failed / 1 ignored**（`search_history_dedupes_moves_to_front_trims_and_caps` 补充单条删除断言）。
- 真窗口回归 `.tools/drive_v338.py` 16 项全 PASS：浮窗 × 悬停变红且整行保持常态底色；点击 × 删除对应记录、浮窗保持展开并从 3 行收缩到 2 行 / 1 行、删最后一条后自动收起；搜索页无结果显示最近搜索芯片，右键芯片删除单条，点「清空」清空全部且该区消失。
- 文档按约定直接改写正文（`docs/DESIGN.md` §2.2 / §2.3 / §3.1 / §3.4 / §5 / §7、`README.md`）；版本号 `0.3.38`。

## [v0.3.37] - 2026-12-27

### 变更

- **最近搜索记录**：每次发起搜索（顶栏回车、点「搜索」、点击搜索页最近搜索芯片）都把关键词去首尾空白后记入 `native.json` 的 `search_hist`（去重置顶，最多 `SEARCH_HIST_MAX = 8` 条，纯函数 `push_search_history`）。
- **搜索历史浮窗**：光标焦点在顶栏搜索框时，在其正下方 `6px` 弹出「最近搜索」浮窗（`draw_search_history_popup`），复用统一选项列表视觉：
  - 宽度与搜索条同宽（下限 `264`，水平夹在窗口左右各 `8px`、垂直不越过窗口底部 `8px`），圆角 `R_LIST = 12`、`card` 底 + 1px `line` 描边 + `float_shadow` 浮窗投影；
  - 顶部 `30px` 标题行左「最近搜索」（12.5px `dim`）、右「点击即可搜索」（11.5px `faint`），下方 1px `line` 分隔线；每条记录行高 `38px`：左侧 12.5px 放大镜（常态 `dim`、悬停 `accent`）+ 14px 关键词（截断），行间 1px `line` 细分隔线（左右内缩 14px），悬停整行填 `card_hi`；条数随记录在 1～8 行间伸缩，无记录时不弹；
  - 点击任一记录后用该关键词立即聚合搜索并收起浮窗（`Act::UseSearchHistory`），该词同时移到最近搜索最前；`Esc`、回车、点浮窗外或输入框失焦即收起浮窗；
  - 点击条目导致输入框失焦时，凭上一帧浮窗矩形在按住 / 松开期间保持浮窗可见，点击不丢；浮窗层覆盖整块区域，不穿透点击到下方页面；播放界面不显示浮窗。
- 搜索页正文原有的「最近搜索」芯片继续保留（与浮窗共用同一份 ≤8 条记录）。

### 测试

- `cargo test --release` → **129 passed / 0 failed / 1 ignored**（新增 `search_history_dedupes_moves_to_front_trims_and_caps`、`search_popup_sits_below_anchor_and_stays_inside_screen`）。
- 真窗口回归 `.tools/drive_v337.py` 25 项全 PASS：深 / 浅主题下搜索框聚焦弹出浮窗（容器底 / 描边、标题行与记录文字、标题分隔线、行间分隔线），悬停记录行变 `card_hi` 且放大镜变 `accent`；点击「庆余年」发起搜索请求（`wd=庆余年`）、记录置顶去重为 `["庆余年","三体"]`、浮窗收起并展示搜索结果；追加输入并按回车后新词 `庆余年beta` 记入 `search_hist` 最前，再次聚焦浮窗扩展为 3 行；`Esc` 收起浮窗；浅色主题下点击「三体」搜索并保持顺序。
- 文档按约定直接改写正文（`docs/DESIGN.md` §2.2 / §3.1 / §5 / §7、`README.md`）；版本号 `0.3.37`。

## [v0.3.36] - 2026-12-27

### 变更

- **统一「选项列表」样式（圆角矩形容器 + 条目间细分隔线）**：设置页订阅源列表与投屏设备列表共用同一套视觉规范，去掉原先每项独立圆角卡片、行间距与多层描边装饰：
  - 外层是一个圆角矩形容器（`R_LIST = 12`、`card` 底 + 1px `line` 描边，`theme::draw_list_frame`），条目高 44、横向铺满容器，**条目之间用 1px `line` 细分隔线**隔开（左右内缩 14px，首条上方 / 末条下方不画）；首末行高亮按外层圆角裁圆（`theme::list_row_rounding`）；
  - 交互：条目悬停 / 键盘聚焦变为 `card_hi`；选中 / 当前项变为另一种颜色 `accent_deep`；**选中标识改为在条目右侧直接打勾**（`theme::icon_check`，20px `accent`，中心 `right − 24`），不再使用左侧竖条 / 勾选圆 / 胶囊徽标；
- **设置页订阅源列表**：当前启用行 = `accent_deep` 底 + 文字 `accent_soft` + 右侧勾（不可点、不进焦点链、无删除）；非启用行 = 常态容器 `card` 底、悬停 `card_hi`、右侧 × 删除（命中区 28×28、常态 `dim`、悬停 `bad`、tooltip「删除这个订阅源」）；删除行与输入条之间的额外分隔线；行焦点改为内缩 2px `accent` 描边；列表行高 42→44、无行间距（`cfg_card_metrics` 同步）。
- **投屏设备列表**：同样改为圆角容器 + 行间细分隔线；悬停 `card_hi`；选中 / 已投屏行填 `accent_deep`、文字与左侧投屏图标 `accent_soft`、右侧 `accent` 勾；勾左侧 11.5px `accent_soft` 显示「已投屏」或 `busy && selected` 时的「连接中…」；行高 44、无间距（列表高 `rows × 44`），面板随列表高度收紧。
- 其余行为与数据格式不变（订阅源加载 / 切换 / 删除、投屏扫描 / 选择 / 连接 / 断开）。

### 测试

- `cargo test --release` → **127 passed / 0 failed / 1 ignored**（新增 `list_row_rounding_only_rounds_container_edges`；更新 `cfg_card_metrics_computes_height_for_rows_and_warning`：列表 44 行高无间距）。
- 真窗口回归 `.tools/drive_v336.py` 46 项全 PASS：深 / 浅主题下订阅源列表的容器边线、分隔线、当前启用行 `accent_deep` + 右侧勾、非启用行常态底下 ×、悬停 `card_hi`、输入框聚焦仅输入条描边；加载第二条订阅源置顶 → 点击切回置顶互换 → 删除后收缩；投屏面板 4 台设备列表的容器 / 分隔线 / 悬停变色 / `↓` 选中 `accent_deep` + 右侧勾 / `Enter` 连接 mock 设备并显示「已投屏」+ 勾。
- 文档按约定直接改写正文（`docs/DESIGN.md` §1 / §2.3 / §2.9 / §3.3 / §3.4 / §3.6 / §5 / §7、`README.md`）；版本号 `0.3.36`。

## [v0.3.35] - 2026-12-27

### 变更

- **设置页顶部卡片更名为「订阅源」，界面文案统一**：设置页标题、空态、摘要、提示、toast、tooltip 与各页引导一律称「订阅源 / 订阅地址 / 加载订阅源」（内部代码、CLI、日志仍可称「配置」）；播放解析提示、无频道 / 无站点 / 无直播源等空态文案同步统一。
- **订阅源卡片视觉层级重做**：
  - 当前启用行是卡片内最强视觉落点：`accent_deep` 底 + 左侧 3×24 `accent` 竖条 + 1.5px `accent` 描边 + 实心 `accent` 勾选圆（白勾）+ 右侧 64×22 实心 `accent`「当前启用」胶囊；不可点击、不进入焦点链、无删除按钮；
  - 其余已保存订阅源收敛为安静常态行：`card` 底 + 1px `line` 细边 + 空心圈，悬停 / 聚焦才抬到 `card_hi` 与 `mix(line, accent, 0.30)` 描边；右侧 22×22 圆形 × 删除按钮（悬停变红）；
  - 列表与加载输入条之间有 1px `line` 细分隔线；两行提示文字由 `faint` 改为 `dim`（浅色主题也清晰）；
  - 焦点：进入设置页焦点落在「加载」主按钮（`ring_strong`）；输入框聚焦时只保留输入条整条 2px `accent` 描边，列表行与「加载」按钮不画焦点环，避免同屏多个强调描边。
- **文案落点**：加载成功 toast「订阅源已加载」、失败「订阅源加载失败：…」、删除「已删除订阅源」、拒绝删除当前项「当前启用的订阅源不能删除，请先切换到其他订阅源」、删除按钮 tooltip「删除这个订阅源」、空输入 toast「请输入订阅地址或本地路径」、占位「粘贴订阅地址，回车或点右侧『加载』」。
- 交互行为不变：启动时当前启用订阅源置顶显示；加载新订阅源成功自动保存并置顶；点击非当前行后台切换、置顶互换；删除仅影响已保存列表。

### 测试

- `cargo test --release` → **126 passed / 0 failed / 1 ignored**。
- 真窗口回归 `.tools/drive_v335.py` 31 项全 PASS：深 / 浅主题下当前启用行强调底、竖条、实心徽标与非启用行常态卡片底 / 细边 / 空心圈配色；进入设置页焦点落在「加载」主按钮；列表与输入条之间分隔线；输入框聚焦时 2px 强调描边且行 / 加载按钮不出现焦点环；加载本地 JSON 路径为第二条订阅源后置顶启用并写入 `sources.json`；点击非当前行切回原订阅源后置顶互换；删除非当前订阅源后列表收缩、当前订阅源不变。
- 文档按约定直接改写正文（`docs/DESIGN.md` §1 / §2.2 / §2.3 / §2.9 / §5 / §6 / §7、`README.md`）；版本号 `0.3.35`。

## [v0.3.34] - 2026-12-27

### 变更

- **控制条按钮顺序**：「小窗」按钮移到「全屏」按钮左侧；「更多」永远是控制条最右按钮，收纳片头 / 片尾 / 换线路 / 换解析等不常用功能。点播自左向右：播放/暂停 · 小窗 · 全屏 · 投屏 · 更多；直播：上一频道 · 播放/暂停 · 下一频道 · 小窗 · 全屏 · 投屏（直播无「更多」菜单）。「更多」菜单仍悬停展开 / 点击固定、右缘对齐最右按钮；`M` 键切小窗不变。
- **设置页「配置」卡片（当前配置 + 加载新配置合一，置于页面最顶部）**：
  - 保存多个配置源（`data/sources.json`，最多 12 条、去重、最新在前；启动时把上次启用的 `source.json` 自动补入）：当前启用的配置源永远置顶（`accent_deep` 底 + 左侧 3×22 `accent` 竖条 + 右侧「当前启用」，无删除按钮），其余配置源依次列在下面；
  - 点击非当前配置行即在后台加载切换（加载中防重入；失败保持当前配置并 toast「配置加载失败：…」），成功后该源置顶保存并 toast「配置已加载」；非当前行右侧 22×22 圆形 × 删除按钮（悬停变红），点击移出列表并 toast「已删除配置源」（当前启用不可删除）；
  - 列表下方保留融合输入条（`rb_settings_input` + 92×36「加载」按钮，支持 TVBox 订阅地址 / 本地 JSON 路径 / 内联 JSON / 苹果 CMS 接口，成功清空输入）；摘要（频道 / 直播源 / 解析器数量与测速进度）、两行来源与用法提示、配置警告同卡展示；卡片高度按配置源行数与是否有警告自适应（`cfg_card_metrics`）；
  - 其余卡片顺延为：外观 → 播放引擎 → 播放控制 → 投屏预缓存 → 频道列表 → 脚注。

### 测试

- `cargo test --release` → **126 passed / 0 failed / 1 ignored**（新增 `remember_source_dedupes_caps_and_display_keeps_active_on_top`、`cfg_card_metrics_computes_height_for_rows_and_warning`；更新 `bottom_bar_buttons_follow_new_order` 断言点播 `播放/暂停 · 小窗 · 全屏 · 投屏 · 更多`、直播 `上一频道 · 播放/暂停 · 下一频道 · 小窗 · 全屏 · 投屏`，并校验小窗紧挨全屏左侧、更多永远在最右）。
- 真窗口回归 `.tools/drive_v334.py` 28 项全 PASS（启动把当前启用配置写入 `sources.json`；输入本地 JSON 路径加载第二条配置后新配置置顶且列表显示「当前启用」；点击非当前行切回原配置并置顶互换；删除非当前配置后列表收缩、当前配置不变；播放界面最右「更多」悬停展开菜单且不进入小窗、`Esc` 收起；点「小窗」进入右下角 400×225 小窗、点画面回全屏、`M` 再次进入、小窗「关闭」停播并停留原页面）。
- 文档按约定直接改写正文（`docs/DESIGN.md` §1 / §2.2 / §2.3 / §2.4 / §2.7 / §2.9 / §3.4 / §3.5 / §4 / §5 / §6 / §7、`README.md`）。

## [v0.3.33] - 2026-12-27

### 新增

- **小窗播放（画中画）**：播放中点控制条最右的「小窗」或按 `M`，视频缩到主窗口右下角 400×225（16:9）小窗继续播，主界面（顶栏 + 当前页面）恢复可见可操作——可照常搜索、翻详情、切线路、改设置、换片，本机播放与投屏都不中断。
- 小窗样式：圆角 12 深色卡片（底 `rgb(18,22,33)` + 1px `rgb(54,64,86)` 描边 + 轻阴影），距主窗口右 / 下各 16px；底部 34px 信息条：左侧 13px 标题（多集显示「片名 · 第 N 集 / 共 M 集」），右侧「暂停/播放」「全屏」「关闭」三个 46×26 按钮；视频区按状态显示投屏中 / 解析连接中 / 播放失败提示。
- 交互：点小窗画面或「全屏」回到整屏播放器（播放位置 / 暂停状态不变）；「暂停」切换本机播放；「关闭」结束播放并留在当前页面；从全屏进入小窗会先退出全屏；进入时收起已打开的菜单 / 选集浮窗 / 信息卡片；小窗模式下键盘归主界面、窗口标题回到页面标题、点窗口 × 直接退出程序；提示 toast 改按页面样式显示在顶栏下方（不弹 `RustBoxToast`）；小窗中在主界面点另一部影片播放会结束当前播放（保存进度、断开投屏）并在整屏播放器打开新片。

### 测试

- `cargo test --release` → **124 passed / 0 failed / 1 ignored**（新增 `mini_card_geom_sits_bottom_right_with_16x9_video`、`mini_footer_buttons_sit_inside_and_leave_room_for_title`；更新 `bottom_bar_buttons_follow_new_order` 含「小窗」按钮）。
- 真窗口回归 `.tools/drive_v333.py` 15 项全 PASS（控制条点「小窗」→ 视频子窗口缩为右下角 400×225 逻辑矩形、标题回页面标题、顶栏可见、底部信息条深色；点「设置 / 点播」标签可切页且播放不中断；点小窗画面回整屏播放器；整屏按 `M` 再次进入小窗；小窗「关闭」结束播放并留在当前页）。
- 文档按约定直接改写正文（`docs/DESIGN.md` §1 / §2.4 / §2.9 / §3.5 / §4 / §5 / §6 / §7、`README.md`）。

## [v0.3.32] - 2026-12-27

### 变更

- **操作提示（toast）统一改到窗口上部居中并重做样式**：提示不再出现在底部（原先播放界面压在控制条上、页面贴在窗口底部），改为水平居中的圆角 12 简洁卡片——左侧 7px 状态圆点 + 14px 主文字（左右内边距 16、上下 9、行高 20、圆点与文字间距 9），1px 柔和细描边 + 两层轻阴影，去掉原先的亮黄整圈粗描边。**播放界面（窗口 / 全屏）**用独立分层浮窗 `RustBoxToast`（`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT` + `WM_NCHITTEST → HTTRANSPARENT` 鼠标穿透，圆角 12）浮在视频子窗口之上：固定深色底 `rgb(18,22,33)`、`rgb(69,78,95)` 描边、`rgb(234,238,246)` 文字、`accent` 圆点；窗口模式位于画面（客户区）顶部下方 16px、全屏 18px；**非播放页面**由 egui 画在顶栏（58px）下方 12px 处、跟随主题（深色卡片底 + 柔化描边 / 浅色白底 + `line` 描边）；最大宽播放界面 `min(560, 屏宽 − 64)`、页面 `min(520, 屏宽 − 48)`。
- **自动换行与自适应时长**：超过最大宽度按字符宽度估算自动折行（最多 3 行，末行超出以 `…` 结尾），卡片高度随行数变化（单行 38）；停留时长按字数 `2.2 秒 + 60ms/字` 自适应、夹在 2.2～5 秒；入场 120ms 淡入 + 从上方 6px 轻微下滑（ease-out），消失前 120ms 淡出（浮窗用 `SetLayeredWindowAttributes` 整窗透明度，页面用 egui 颜色 alpha）。
- **提示不再迫使底部控制条弹出**：`show_ctrl` 去掉 `app.toast_visible()`（`toast_visible` 一并删除），提示显示期间控制条照常按静止时长自动隐藏；播放器关闭 / 离开播放界面时收起 `RustBoxToast`（`close_player` 与主界面 `player.is_none()` 块加 `hide_toast()`）。
- 代码：`player.rs` 新增 `toast_duration_ms / toast_lines / toast_layout / toast_max_w / toast_rect / toast_anim / toast_ops` 与 `TOAST_*` 常量，`draw_player` 每帧同步浮窗（按 elapsed 计算透明度与下滑偏移，超出总时长收起）；`win.rs` 新增 `TOAST_SLOT`、`toast_proc`、`sync_toast(..., alpha)`、`hide_toast`，import 增加 `SetLayeredWindowAttributes` / `LWA_ALPHA`；`mod.rs` 重写 `draw_toast`（页面绘制 + 过渡期间 16ms 重绘）。

### 测试

- `cargo test --release` → **122 passed / 0 failed / 1 ignored**（新增 `toast_duration_scales_with_text_length_and_clamps`、`toast_wraps_long_text_and_caps_at_three_lines`、`toast_sits_top_centered_in_player_and_below_topbar_on_pages`、`toast_anim_fades_slides_in_and_fades_out`、`toast_ops_uses_soft_card_with_status_dot_and_lines`）。
- 真窗口回归 `.tools/drive_v332.py` 17 项全 PASS（播放窗口模式 `RustBoxToast` 顶部 16px 居中、单行 38px 高 / 188px 宽、不压控制条；控制条自动隐藏时提示仍显示；短句提示约 2.75 秒自动收起；页面空搜索提示在顶栏下方居中显示、旧底部位置不再出现、自动收起；全屏 `RustBoxToast` 顶部 18px 居中、在全屏控制条上方，复制图标写入剪贴板仍正常）。
- 文档按约定直接改写正文（`docs/DESIGN.md` §2.4 / §3.3 / §4 / §5 / §7、`README.md`），不新增版本文档副本。

## [v0.3.31] - 2026-12-27

### 变更

- **视频信息卡片：地址旁复制图标**：每个可复制的地址块（播放地址 / 转码地址 / 原始地址）第一行右侧新增 20×20 复制按钮（两张叠放的圆角小方框图标，常态灰、悬停强调色高亮 + 手型光标），点击把完整地址写入系统剪贴板并 toast「已复制播放地址到剪贴板」（转码地址 / 原始地址同）；地址文字宽度为图标留出 26px。信息卡片改为 `WM_NCHITTEST` 白名单命中——只有复制图标返回 `HTCLIENT` 接收点击，卡片其余区域仍返回 `HTTRANSPARENT` 鼠标穿透（悬停开合、视频点击都不受影响）。`win.rs` 新增 `InfoCopyBtn`、`info_copy_hit`、`copy_to_clipboard`、`take_info_copy_toast`（剪贴板使用 `OpenClipboard / EmptyClipboard / GlobalAlloc / SetClipboardData`，启用 `windows-sys` 的 `Win32_System_DataExchange` 与 `Win32_System_Memory`）。
- **「更多」菜单行悬停说明浮窗**：鼠标悬停（或键盘选中）菜单某行时，在菜单左侧 8px 弹出鼠标穿透的 `RustBoxMenuTip` 说明浮窗（圆角 8、深色卡片、12.5px 文字，宽按最长行自适应 150–360px，纵向对齐悬停行中心）：片头 / 片尾 4 行说明左键记录后自动跳过片头 / 播到片尾前切下一集、右键清除、滚轮微调（每格 ±1 秒）；换线路 2 行说明当前线路打不开 / 卡顿 / 缺少剧集时换线重载；换解析 2 行说明片源需要解析或解析失败 / 播放出错时换个解析器重试。菜单收起或指针离开该行即隐藏。
- **移除全屏顶部自动显隐顶栏**：全屏退出按钮早已回到底部控制条，原先「鼠标移到屏幕顶部 48px 内出现 48px 黑色顶栏」整块去掉（`FS_TOP_H`、`fs_top_bar_visible`、`App.fs_top_bar`、egui 顶栏绘制与对应单测一并删除）；全屏视频画面直接铺到屏幕顶部，退出全屏用底栏「退出全屏」/ `F` / `Esc`。

### 测试

- `cargo test --release` → **117 passed / 0 failed / 1 ignored**（删除 `fs_top_bar_shows_only_in_fullscreen_when_cursor_near_top`；新增 `info_card_copy_buttons_align_with_address_blocks`、`more_row_help_explains_menu_rows_and_tip_sits_left_of_menu`、`win::tests::info_copy_hit_matches_scaled_button_rect`）。
- 真窗口回归 `.tools/drive_v331.py` 12 项全 PASS（信息卡片悬停打开 / 复制图标点按后剪贴板得到 `http://127.0.0.1:18642/ep/51.mp4` + toast「已复制播放地址到剪贴板」/ 离开关闭；更多菜单悬停片头 4 行说明、换线路 2 行、换解析 2 行、离开一起隐藏；全屏光标移到屏幕顶部时视频子窗口 `top = 0`、`Esc` 退回窗口）。
- 文档按约定直接改写正文（`docs/DESIGN.md` §2.4 / §3.3 / §4 / §5 / §7、`README.md`），不新增版本文档副本。

## [v0.3.30] - 2026-12-27

### 变更

- **播放界面调整**：
  - **进度条拉满整行宽度，时间显示移到进度条左下方**：轨道从屏幕左内边距（窗口 22 / 全屏 24）一直到右内边距，不再为时间标签预留右侧 132px；`当前时间 / 总时长` 左对齐轨道左缘画在轨道下方，字号窗口 12.5 / 全屏 13；控制条高度相应调整为窗口 104 / 全屏 84（按钮行中线窗口 68 / 全屏 58），进度条命中区 `bar.top()+2 .. bar.top()+27`。
  - **选集胶囊放大**：剧名旁「选集 X/N」从与剧名等高（18 / 15.5）改为高 30（窗口）/ 26（全屏）、13.5px 强调色文字、`accent_deep` 底 + `accent` 描边，悬停 / 展开时整颗变 `accent` 底 + `ring_strong` 描边，明显更醒目。
  - **进度条悬停时间气泡改为独立分层浮窗**：新增 `RustBoxTimeBubble`（`WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT` 鼠标穿透，圆角 6、`toast_bg` 底 + `accent` 描边 + 12.5px 文字），悬停 / 拖动时浮在视频子窗口之上，播放视频时不再被画面挡住；全屏也显示气泡，离开进度条 / 松手隐藏。
  - **投屏中按钮改为绿色**：投屏期间「投屏中」按钮使用 1.5px `ok` 绿色描边 + `ok` 绿色文字（悬停 / 焦点底色 `mix(card_hi, ok, 0.14)`，焦点再套 `ok` 外环），一眼可辨当前正在投屏。
  - **「更多」改为鼠标悬停展开，片头 / 片尾移入菜单**：指针移入「更多」按钮或菜单即展开（离开按钮与菜单 280ms 宽限，含按钮到面板的桥接区），点击按钮 / `Enter` 仍可固定展开 / 收起；菜单固定前两项「片头」「片尾」（右侧显示已记录偏移或灰色「未设置」），左键记录、右键清除、悬停行滚轮 ±1 秒微调，其后仍是「换线路」「换解析」。底栏不再有片头 / 片尾按钮与下方偏移小字；选行 / 收起后指针离开「更多」按钮即恢复悬停展开。
  - **右侧按钮行整体右对齐**：`layout_player_buttons` 改为以 `screen.right() − 16`（全屏 22）为右缘从右向左排开（点播自左向右：播放/暂停 · 全屏 · 投屏 · 更多），超宽时等比缩小；不再整体居中。
- **浮窗基础设施**：`OverlaySlot` 新增 `ex` 扩展样式字段（时间气泡鼠标穿透），`win.rs` 新增 `TIME_SLOT`、`sync_time_bubble / hide_time_bubble`，`slot_proc` 增加 `WM_RBUTTONDOWN → EpEvent::RClick(x, y)` 供菜单行右键清除；播放器关闭 / 退出播放时隐藏时间气泡。

### 测试

- `cargo test --release` → **115 passed / 0 failed / 1 ignored**（新增 / 改写 `bottom_bar_buttons_follow_new_order`、`ep_chip_sits_next_to_title_and_stays_in_left_block`、`intro_and_outro_marks_from_playback_position`、`progress_bar_sits_above_control_buttons_and_spans_full_width`、`control_buttons_align_to_right_edge`、`time_bubble_uses_overlay_window_with_accent_border`、`more_menu_sits_above_more_button_hits_rows_and_lists_items`）。
- 真窗口回归 `.tools/drive_v330.py` 13 项全 PASS（选集胶囊展开、时间气泡独立浮窗出现 / 跟随 / 隐藏、更多悬停展开 4 行 / 离开收起 / 选行收起、记录片头偏移 5.4s、右键清除）。
- 文档按约定直接改写正文（`docs/DESIGN.md` §2.4 / §2.9 / §3.3 / §4 / §5 / §6 / §7、`README.md`），不新增版本文档副本。

## [v0.3.29] - 2026-12-27

### 变更

- **老设备兼容投屏：调整进度 / 换集 / 换台平滑切换，电视端不中断**：
  - 调整进度（进度条点击 / 拖动、`←/→`、自动跳片头）、换集 / 换线路 / 换台时，**旧中继继续运行、继续给电视供流**（旧链接不失效，电视继续播放此前内容）；后台并行启动新中继并预热，**就绪前不向电视下发新链接**，避免电视端提示找不到链接或网络不通。
  - 预热就绪（256KB 或 2 秒媒体，最多 25 秒）后才向电视下发（`Stop → SetAVTransportURI → Play`，失败重试一次）；**下发成功才停旧中继**，并以新中继实际起点作为界面 / 续播 / 缓冲基准；电视切过去时新中继已有数据，迅速开播。
  - 连续多次调整只追最新目标：准备阶段直接替换（取消并停掉旧准备）；正在下发阶段新目标排队，本次下发完成立刻接着准备（电视在新中继上继续播）。
  - 失败兜底：新中继启动 / 预热失败或超时不碰电视（继续播旧内容，手动操作 toast「切换失败，电视继续播放原内容：…」，界面位置自动回到旧中继的电视位置）；下发失败丢弃待命中继并尝试重新下发旧链接恢复播放。
  - 切换期间：界面时间停在目标位置（缓冲条显示待命中继已预转到的位置），覆盖层提示「正在准备新位置 mm:ss…电视继续播放当前内容」/「新位置 mm:ss 已就绪，正在切换电视…」；不触发自动续播、不按旧位置重复自动跳片头片尾、暂停下一集预转（腾出转码 CPU / 磁盘，切换完成后恢复）；提交后 12 秒电视未连上新中继按看门狗重试。
  - 下一集预转码接管同样走平滑切换（旧中继保留到电视切过去为止）。
- **HLS 列表 / 帧率探测缓存**（配合平滑切换提速）：同一片源（同地址 + UA + Referer）的点播 HLS 分片表内存缓存 5 分钟（最多 8 条，直播不缓存），再次拖动 / 重投跳过取 m3u8 的 1～3 秒网络请求，直接按新目标裁剪列表起抓；分片帧率探测结果（含失败）缓存最多 16 条，拖回前半段不必再等探测。
- 中继状态新增 `relay_serve_t0`：无连接 10 秒防火墙提示从新中继开始服务电视的时刻起算（不含新中继预热耗时）。排障日志新增 `hls_cache hit`、`switch_prepare spawn/ready`、`switch_push`、`switch_ready / switch_commit / switch_failed / switch_push_failed / switch_queue / switch_queued_start`。

### 测试

- `cargo test --release` → **113 passed / 0 failed / 1 ignored**（新增 `castrelay::tests::relay_hls_playlist_cache_reused_on_second_seek_with_real_ffmpeg`、`gui::mod::tests::cast_switch_prefers_latest_goal_and_queues_while_pushing`）。
- 文档按文档约定直接更新正文（`docs/DESIGN.md` §2.6 / §3.3 / §4 / §5 / §6 / §7、`README.md`），不新增版本文档副本。

## [v0.3.28] - 2026-12-26

### 修复

- **恢复进度条悬停 / 拖动时间气泡**：窗口模式下鼠标悬停进度条（或按住拖动）时，在预览位置上方显示 64×24 小浮层（该位置对应的片源时间点），水平夹在轨道两端内缩 32px 内、垂直位于进度条上方 25px（落在控制条区域内，不被视频子窗口遮住）；全屏模式仍由右上方时间标签预览。
- 该气泡在 v0.3.23 重写底栏布局（进度条上移到按钮行上方）时被误删，本次按原规格恢复并抽出纯函数 `progress_bubble_rect` 便于测试。

### 文档

- **文档收敛为一份 README + 一份设计文档**：`README.md` 与 `docs/DESIGN.md` 的正文只记录最新完整口径（设计文档含需求总览、界面布局规范、架构、测试与验证、已知限制、术语；末节「改动记录」链接本文件），不再写版本号标注与历史流水；变更过程只写进本文件（`CHANGELOG.md`）。
- 删除全部按版本号保留的历史文档副本（`README_V2.md`、`README_V3.md` … `README_V3_27.md`、`docs/DESIGN_V2.md`、`docs/DESIGN_V3.md` … `docs/DESIGN_V3_27.md`），历史内容可在 git 提交记录中查回；CI 打包改为直接复制 `README.md` 与 `docs/DESIGN.md`，不再按版本号查找 `README_V3_x.md` / `DESIGN_V3_x.md`。
- 此后处理需求冲突 / 反复：直接改写 `docs/DESIGN.md`（及 `README.md`）正文为最新口径，同时在 `CHANGELOG.md` 顶部追加新版本小节。

### 变更

- 新增单元测试 `time_bubble_follows_hover_and_drag_position_inside_window`；`cargo test --release` → **111 passed / 0 failed / 1 ignored**。

## [v0.3.27] - 2026-12-26

### 修复

- **老设备兼容投屏「从中间播起却从头开始」**：HLS 点播片源不再用 `ffmpeg -i` 整表探测（实测 6～8 秒，超过 6 秒上限后被误判为直播、起点被置 0）；改为程序自己取 m3u8（master → 首个变体）并从目标播放位置所在分片开始裁剪播放列表，交给本机 ffmpeg 直接从该分片抓取转码。
- **投屏起点准确**：HLS 路径起点 = 目标分片起点（4 秒 / 片，请求 30:00 实际 29:58.5，偏差 0～1 个分片）；界面时间、断开续播、进度条缓冲条、自动跳片头片尾统一使用中继实际起点。
- **非 HLS 片源探测超时不再当成直播**：探测超时后保留用户请求的起点（`live=false`），仍以 `-ss` 定位。
- **帧率归一按需保留**：只有起点之后还存在 `#EXT-X-DISCONTINUITY` 时才探测起始分片帧率并加 `-vf fps=`，跨插播广告不断流的能力不变。

### 变更

- **减少起播等待**：HLS 取列表约 1～3 秒（原先探测 6～8 秒），拿到起始分片即可出流（不再先抓开头分片再跳转）；投屏预热门槛由 1.2MB / 3.5 秒降到 256KB / 2 秒媒体。
- 中继新增本机播放列表端点 `/cast/<token>.m3u8`（仅本机 ffmpeg 读取），`/cast/<token>.ts` 仍为下发给电视的 MPEG-TS 顺序流。
- `reqwest` 启用 `blocking` feature（用于独立线程同步取 m3u8）。
- 实测（真实片源 `https://svip.dyttai.com/20261225/18950_7d5e9e8f/index.m3u8` 第 30 分钟）：中继启动 3.1 秒，起点 29:58.492，ffmpeg 直接抓分片 449，电视取流首字节 12ms；`cargo test --release` → 110 passed / 0 failed / 1 ignored（新增 7 项）。

### 文档

- 新增 `docs/DESIGN_V3_27.md`、`README_V3_27.md`；`README.md` 顶部指向更新为 v0.3.27；旧版本文档保留不动。

## [v0.3.26] - 2026-12-26

### 变更

- **标题栏的投屏 / 全屏图标改为控制栏文字按钮**：窗口标题栏与全屏顶栏不再有投屏 / 全屏图标（全屏顶栏只保留剧名）；控制栏恢复「投屏」（投屏中显示「投屏中」）、「全屏」（全屏时显示「退出全屏」）文字按钮。
- **控制栏按钮重排**：点播从右到左依次为 **更多 · 投屏 · 全屏 · 片尾 · 片头 · 播放/暂停**；去掉快退 10 秒 / 快进 10 秒按钮（键盘 `←/→` 仍为 ±10 秒）；直播为 投屏 · 全屏 · 下一频道 · 播放/暂停 · 上一频道。
- **新增「更多」菜单**（点播控制栏最右）：点击后在控制栏上方弹出独立浮窗菜单——「换线路」（线路数 > 1）、「换解析」（有解析器时）；支持鼠标点选、`↑/↓` + `Enter`、`Esc` / 点菜单外收起。
- **片头 / 片尾恢复按钮内小字**：记录偏移后在「片头」「片尾」按钮文字下方显示偏移量（`mm:ss`，≥1 小时 `h:mm:ss`）；悬停浮层已移除，悬停按钮滚轮微调（每格 ±1 秒）与右键清除保留。
- **「选集 X/N」胶囊样式**：与左侧剧名同等高度（窗口 18 / 全屏 15.5）、中线对齐、全圆角胶囊。

### 文档

- 新增 `docs/DESIGN_V3_26.md`、`README_V3_26.md`；`README.md` 顶部指向更新为 v0.3.26；旧版本文档保留不动。

## [v0.3.25] - 2026-12-26

### 新增

- 播放进度条的**缓冲进度**：已播进度之后用浅一档的颜色显示已缓冲 / 已提前缓存到的位置（未缓冲仍为深色底）；MPV 引擎（`demuxer-cache-time`）、WebView2 引擎（`<video>.buffered`，暂停时缓冲推进也更新）、老设备兼容投屏（中继已转出 / 已预缓存到的位置）三种来源都已接通，暂停时缓冲条保留。
- **动态窗口标题**：随页面 / 播放内容更新——首页 / 列表 `点播 - RustBox`、详情 `片名 - RustBox`、播放中 `片名 第N集 - RustBox`（单集 `片名 - RustBox`、直播 `频道名 - RustBox`）、直播页 `直播 - RustBox`、搜索 `搜索 - RustBox`、收藏 `收藏 - RustBox`、设置 `设置 - RustBox`；关闭播放器回详情时标题随之恢复。

### 说明

- 转码投屏（老设备兼容）不会从头转码：中继一直把 `-ss <起点>` 放在 `-i` 之前做输入跳转，从当前进度 / 拖动目标 / 片头之后起转（40 分钟视频在 30 分钟处投屏只从约 30:00 附近的关键帧起转）；`probe_source` 只读文件头探测（最多 6 秒）。本次未改这部分代码。

### 文档

- 新增 `docs/DESIGN_V3_25.md`、`README_V3_25.md`；`README.md` 顶部指向更新为 v0.3.25；旧版本文档保留不动。

## [v0.3.24] - 2026-12-26

### 新增

- 老设备兼容投屏的**提前缓存与下一集预转码**：投屏中继改为磁盘缓存 + 时间背压，ffmpeg 持续把后续内容转进 `%TEMP%/rustbox-cast-cache/<pid>-<token>.ts`（电视没连上、暂停播放时也照缓），已转出领先电视已播达到提前缓存时长（默认 **30 分钟**）或缓存达 2GB 才暂停转码。
- 设置页新增「投屏预缓存」卡片：5 分钟 / 15 分钟 / 30 分钟 / 60 分钟 / 关闭（`native.json` 的 `cast_precache_secs`，默认 `1800`，`0` = 关闭）。
- 当前集转完或缓到上限后，后台自动预解析并预转**下一集**；切到下一集若集序号 / 片源 / 起转偏移一致就直接接管预转好的中继，电视几乎立刻开播；接管后继续预转下下集。
- 投屏覆盖层显示「已预缓 MM:SS / MM:SS」与「已预缓到上限」提示。

### 变更

- 播放界面信息「i」图标缩小到与剧名文字等高并垂直居中对齐：圆圈直径 = 文字字号（窗口 18px / 全屏 15.5px，原固定半径 14 即直径 28），信息卡片左缘锚点与悬停命中区同步。
- 老设备兼容投屏的界面进度改按「电视已播位置估算」（按已发送字节折算）显示，提前缓存时进度条不会被转码前沿带着跑。

### 文档

- 新增 `docs/DESIGN_V3_24.md`、`README_V3_24.md`；`README.md` 顶部指向更新为 v0.3.24；旧版本文档保留不动。

## [v0.3.23] - 2026-12-26

### 新增

- 设置页新增「播放控制」卡片：鼠标静止多少秒后自动隐藏底部控制栏，可选 5 秒 / 10 秒 / 30 秒 / 60 秒 / 永不隐藏（默认 10 秒；`native.json` 的 `ctrl_hide_secs`，填 `0` 即永不隐藏）。
- 播放等待期的 loading 提示：解析 / 连接时画面中央显示旋转 loading 与「正在解析播放地址…」「正在连接视频流…」；WebView2 播放页增加加载层（正在加载视频… / 正在缓冲… / 播放失败：…），任何等待都不再白屏或黑屏。
- 片头 / 片尾偏移的悬停浮层：鼠标停在「片头」「片尾」按钮上显示当前偏移与操作提示（`RustBoxPlayerTip`），并支持在按钮上滚动滚轮微调（每格 ±1 秒）。
- 独立浮窗 `RustBoxEpPanel`：选集浮窗改为可交互的独立弹窗（点击剧集 / 上下集、滚轮滚动、悬停检测走浮窗自身消息），打开时视频照常显示。

### 变更

- 播放底栏去掉「退出」按钮：关闭播放器统一用窗口右上角 ×（回播放前的页面）或 `Esc`。
- 进度条从控制条最底部移到按钮行上方，窗口右侧时间标签与进度条同行。
- 视频信息「i」圆圈移到控制条最左侧（剧名左边），信息卡片左缘对齐圆圈。
- 「选集 X/N」入口高度与右侧按钮一致（窗口 42 / 全屏 34）。
- 片头 / 片尾偏移不再显示在按钮文字下方，改为悬停小浮层显示，并可用滚轮加减。
- 控制条自动隐藏默认时间由 5 秒改为 10 秒（可配置，0 = 永不隐藏）。
- 投屏面板：打开时默认不选中任何一项，点设备行即开始连接；底部去掉「连接所选」「关闭」，只保留左下「重新搜索」，已投屏时右下（原关闭位置）显示「断开投屏」；键盘 `↑/↓` 选中、`Enter` 连接选中项。

### 修复

- 选集浮窗打开时播放画面变黑：浮窗改为独立弹窗直接盖在视频之上，视频子窗口不再隐藏。
- 最大化时标题栏「投屏」「全屏」图标压住系统最小化 / 最大化 / 关闭三键：最大化时按显示器工作区定位，图标右缘留在系统三键左侧。
- WebView2 引擎在等待期被隐藏导致媒体请求被挂起（视频一直加载不出来）：`Resolving / Starting / Playing` 期间保持 WebView2 子窗口可见，loading 由播放页加载层显示。

### 文档

- 新增 `docs/DESIGN_V3_23.md`、`README_V3_23.md`；`README.md` 顶部指向更新为 v0.3.23；旧版本文档保留不动。
- 单元测试 100 项（新增控制条自动隐藏秒数配置、信息圆圈在最左、进度条在按钮上方、最大化标题栏图标避让系统三键等）。

## [v0.3.22] - 2026-12-26

### 新增

- **播放引擎可选（分发最小化）**：新增 WebView2 播放引擎（`src/webview.rs` + 内嵌播放页 `web/wv.html` / `web/wv.js`，`<video>` + hls.js），默认「自动」检测到系统自带的 WebView2 Runtime 就用它播放，不再必须分发约 123MB 的 `libmpv-2.dll`；WebView2 路线只需 exe 同目录的 `WebView2Loader.dll`（约 160KB）。
- 设置页新增「播放引擎」卡片：`自动 / WebView2 / MPV` 三档切换（写入 `native.json` 的 `engine`），并实时显示「WebView2 Runtime 是否检测到及版本」「是否找到 `libmpv-2.dll`」；缺 `libmpv-2.dll` 时提供「下载（预留）」按钮。
- 切换 MPV 引擎但找不到 `libmpv-2.dll` 时给出明确提示与错误卡片；自动下载 `libmpv-2.dll` 为预留功能（当前只提示，暂未实现）。
- 新增 `CHANGELOG.md`（本文件）；新增 GitHub Actions 自动构建 / 自动打标签发布流程。

### 变更

- 转码组件 `ffmpeg.exe` 仅在启用「老设备兼容」投屏时才需要：启用后若找不到 `ffmpeg.exe`，启动时提示、投屏面板底部显示两行警告；自动下载 `ffmpeg.exe` 同样为预留功能。
- WebView2 引擎下视频信息卡片只显示来源行 + 分辨率 + 播放地址（编码 / 帧率 / 音频 / 硬解 / 码率由浏览器内部处理，不再误标「软件解码」）。
- WebView2 引擎下沿用现有播放交互：鼠标点画面暂停 / 恢复（大暂停浮标）、空格 / 方向键、进度记忆与续播、快进自动下一集、投屏中隐藏视频、悬停「i」信息卡片。

### 修复

- 修复 WebView2 子窗口创建挂起：wry 的 IPC handler 在 GNU 工具链 + WebView2 Runtime 159 下会让 `build_as_child` 永不返回，改为播放页 `POST /api/wv/event` 回传事件。

## [v0.3.21] - 2026-12-26

### 修复

- 悬停「i」显示视频信息时画面不再变黑：信息卡片改为独立 owner 浮窗 `RustBoxInfoCard`（独立窗口、圆角、鼠标穿透、盖在视频之上），视频子窗口保持可见继续播放；暂停浮标与信息卡片可同时显示。

## [v0.3.20] - 2026-12-26

### 变更

- 标题栏投屏 / 全屏图标放大（字形占条高 68%，窗口图标格加宽到 1.5 倍标题栏高、全屏图标宽 56，配色提亮），更醒目。
- 播放界面点窗口右上角关闭按钮 × / Alt+F4 不再退出整个程序：保存播放进度、停播、断开投屏、退出全屏后回到播放前的页面；非播放界面关闭才退出应用。

## [v0.3.19] - 2026-12-26

### 新增

- 标题栏图标悬停提示：「投屏 (C)」「全屏 (F)」「退出全屏 (Esc)」。
- 全屏自绘顶栏：鼠标移到屏幕顶部 48px 内显示黑底顶栏（剧名 + 右上角投屏 / 退出全屏图标），离开自动隐藏。
- 暂停大浮标：暂停时画面正中显示圆形播放浮标（真 alpha 透明、鼠标穿透），点击即恢复播放。
- 选集浮窗「上一集 / 下一集」挪到浮窗底部（离选集入口更近），支持 `PgUp` / `PgDn` 切换。

## [v0.3.18] - 2026-12-26

### 变更

- 播放界面优化：选集入口移到剧名旁（悬停展开剧集浮窗）；原剧名下方的信息行并入视频信息卡片；鼠标左键点画面切换暂停 / 播放；标题栏右侧新增投屏、全屏两个图标按钮（原底栏对应按钮移除）。

## [v0.3.17] - 2026-12-26

### 新增

- 老设备兼容投屏中也自动跳过片头片尾：片头 = 本机中继从片头之后重建并让电视重新加载；片尾 = 自动切下一集，且下一集中继直接从片头之后起转（按电视播放位置估算）。普通投屏由电视直连片源，不参与。

## [v0.3.16] - 2026-12-26

### 新增

- 老设备兼容投屏时，视频信息卡片新增「转码地址」行（列出下发给电视的本机中继地址）。

## [v0.3.15] - 2026-12-26

### 新增

- 窗口大小与位置记忆：关闭窗口时保存，重开原样还原；记住最大化状态（取消最大化回到上次正常尺寸）；保存位置不在任何显示器上时自动挪回主屏中央；关窗口时同时记录播放进度。

## [v0.3.14] - 2026-12-26

### 新增

- 老设备兼容投屏从本机当前播放进度起转（中继以当前进度为起点；投屏期间按「中继起点 + 电视连上后经过时间」估算电视位置，断开投屏后本机回到该位置续播）。
- 播放进度记忆：退出播放 / 断开投屏 / 换集前 / 每 5 秒自动记录当前集位置，下次播放同一集自动跳回并提示「已回到上次播放位置 mm:ss」；首页「继续观看」显示看到的位置。
- 控制条自动隐藏：播放中鼠标静止 5 秒自动隐藏底部控制条，移动鼠标 / 任意按键 / 暂停 / 打开面板等立即恢复。
- 视频信息「i」卡片：鼠标悬停控制条最右侧的「i」，显示剧集、集名、站点、线路、视频编码、画面、音频编码、解码方式、码率与播放地址。

## [v0.3.13] - 2026-12-26

### 变更

- 片头 / 片尾偏移改为：左键点击按钮把当前进度记为本片偏移，右键清除，按钮内小字显示偏移量（mm:ss）。

## [v0.3.12] - 2026-12-26

### 变更

- 片头 / 片尾偏移改为播放界面按片标记：每部片单独记录 `skip_marks`，底栏新增「片头」「片尾」按钮；移除设置页的全局秒数。

## [v0.3.11] - 2026-12-26

### 新增

- 自动跳过片头片尾：设置页填写片头 / 片尾秒数，每集开播自动跳到片头之后、播到片尾前自动切下一集。

## [v0.3.10] - 2026-12-26

### 新增

- 播放界面选集入口：原「上一集 / 下一集」合并为「选集」，悬停展开剧集浮窗，头部提供上一集 / 下一集快捷按钮；支持 `PgUp` / `PgDn` 切换上下集。

## [v0.3.9] - 2026-12-26

### 变更

- 原生标题栏跟随主题与界面：浅色 / 深色与顶栏同色，进入固定暗色的播放界面时标题栏也变暗色（DWM 配色）。
- 顶栏搜索框与设置页加载配置表单融合为统一的圆角输入条。

## [v0.3.8] - 2026-12-26

### 新增

- 投屏设备列表把最近投屏过的设备排在最前（`cast_recent` 持久化排序）。

### 变更

- 「老设备兼容」默认不勾选，并记住上一次勾选状态。

## [v0.3.7] - 2026-12-26

### 新增

- 窗口标题栏、任务栏 / Alt-Tab 图标与 exe 内嵌图标同源（黄色播放图标）。

### 文档

- README 重构为「最新现状说明」，不再罗列历史变更流水。

## [v0.3.6] - 2026-12-26

### 修复

- 投屏列表点击设备行立即选中并显示「连接中…」；设备探测、中继预热全部改为后台异步，界面不再卡顿（兼容投屏拖进度、换集、断线自动续播同理）。

## [v0.3.5] - 2026-12-26

### 新增

- 进度条鼠标悬停显示对应位置的时间点（与拖动共用时间气泡，全屏时右侧显示预览时间）。
- exe 嵌入黄色圆角方块 + 白色播放三角图标。

### 变更

- release 版改为 Windows GUI 子系统，双击不再弹出黑色命令行窗口（从终端启动仍可看到输出）。
- 投屏列表点击即选中，并在连接准备期间显示「连接中…」。

## [v0.3.4] - 2026-12-26

### 新增

- 老设备兼容投屏：本机用 ffmpeg 分块转码成 MPEG-TS 边转边播中继给电视（单文件 H.264 + AAC/MP3 直拷，其余 / HLS 转码 libx264 + AAC）。
- 兼容投屏支持拖动进度条 / `←` `→` 跳转，电视断线自动续播。

### 修复

- 修复 HLS 片源含插播广告（参数 / 时间戳突变）时兼容投屏播到约 5 分钟断流的问题。
- 修复电视缓冲满后连接被误判断线、旧连接写超时导致频繁重连的问题。
- 修复投屏 701 Transition not available（Stop → SetAVTransportURI → 等脱离 TRANSITIONING → Play 重试）。

## [v0.3.3] - 2026-12-26

### 修复

- 修复多网卡机器投屏找不到电视：按每个 IPv4 网卡逐一发 SSDP 搜索（`IP_MULTICAST_IF`），并行探测设备描述，读取到 Content-Length / chunked 结束即停止。

## [v0.3.2] - 2026-12-25

### 新增

- 播放器全屏播放（`F` 切换、`Esc` 退出；全屏 70px 控制条，活动时自动显示）。
- DLNA / UPnP 投屏（`src/dlna.rs`）：发现局域网电视、SOAP 投屏 / 停止、投屏面板支持键盘操作。
- 顶栏右上角深浅色切换按钮（左键切换，右键跟随系统）。
- 「继续观看」卡片支持单条删除（× / `Delete`）与清空。

### 变更

- 界面精致化：圆角卡片、柔和阴影、矢量图标、细滚动条、统一配色。
- 设计文档正文只记最新设计要求，变更统一记录在文末「变更记录」。

## [v0.3.1] - 2026-12-25

### 修复

- 修复滚动回弹：焦点行滚出视区后不再被反复拉回。
- 修复进度条无法点击 / 拖动跳转：支持暂停时拖动并实时显示时间气泡。

### 变更

- 空筛选提供「清空筛选条件」按钮；收藏页点频道回点播；丢弃搜索旧回包；历史卡「点击继续」等交互细节修正。

## [v0.3.0] - 2026-12-25

### 新增

- 更名 **RustBox**（包名 / 可执行文件 `rustbox.exe`）；顶栏收敛为「点播 / 直播 / 设置 + 常驻搜索框」。
- 点播页双栏：左侧频道列表 + 筛选 + 标签 + 响应时间排序 + 测速 + 收藏夹；聚合搜索改为逐站流式返回。
- 浅色 / 深色 / 跟随系统主题（默认跟随系统）。

## [v0.2.0] - 2026-12-25

### 新增

- 默认改为原生桌面窗口（egui 自绘界面 + libmpv 嵌入播放，`src/mpv.rs` / `src/win.rs` / `src/gui/`），不再依赖浏览器；`--web` 模式保留给电视 / 手机 / 局域网浏览器访问。
- 空间焦点导航（方向键 / 遥控器）、首页站点条横向滚动、收藏 / 历史 / 设置落盘 `data/native.json`。
- `libmpv-2.dll` 运行时动态加载（约 123MB，需与 exe 同目录）。

## [v0.1.0] - 2026-12-25

### 新增

- 首个可用版本（TVBox·RS）：TVBox 订阅 JSON / 苹果 CMS 地址 / 内联 JSON 配置加载；MacCMS v10 分类、搜索、详情；聚合搜索（失败隔离）；解析器链（type 0 网页 / type 1 JSON）；播放代理（m3u8 重写、Range 透传、图片代理）；TXT / M3U 直播；内嵌 Web 播放器（hls.js）；配置与缓存持久化。
- 明确不支持 `csp_*` / JAR / drpy 站点（不执行 JVM / JS）。
