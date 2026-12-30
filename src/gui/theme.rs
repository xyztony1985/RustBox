//! 原生界面的视觉主题（浅色 / 深色双调色板）、字体初始化、空间焦点导航与基础绘制辅助。

use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{
    self, Align2, Color32, FontId, Pos2, Rect, Response, Rounding, Sense, Stroke, Ui, Vec2,
};

use super::Route;

pub const TOP_H: f32 = 58.0;

/// 统一的圆角半径：面板 / 卡片 / 列表 / 按钮 / 芯片
pub const R_PANEL: f32 = 14.0;
pub const R_CARD: f32 = 12.0;
/// 选项列表容器（订阅源 / 投屏设备等）：同一圆角矩形容器 + 行间细分隔线
pub const R_LIST: f32 = 12.0;
pub const R_BTN: f32 = 10.0;
pub const R_CHIP: f32 = 8.0;

/// 语义化调色板：自绘代码一律通过 `theme::palette()` 取色，随浅色 / 深色切换。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// 页面背景
    pub bg: Color32,
    /// 顶栏、侧栏、面板容器
    pub panel: Color32,
    /// 卡片 / 芯片默认底色
    pub card: Color32,
    /// 卡片 / 芯片高亮（焦点）底色
    pub card_hi: Color32,
    pub line: Color32,
    pub input_bg: Color32,
    pub text: Color32,
    /// 卡片标题（非焦点）
    pub card_title: Color32,
    /// 长文本（简介）
    pub content: Color32,
    pub dim: Color32,
    pub faint: Color32,
    pub chip_text: Color32,
    pub btn_text: Color32,
    /// 品牌色：焦点环 / 主按钮底 / 进度条 / 强调标题
    pub accent: Color32,
    /// 选中项底色（激活标签、激活芯片）
    pub accent_deep: Color32,
    /// 选中项文字
    pub accent_soft: Color32,
    /// 主按钮上的文字
    pub accent_text: Color32,
    /// 主按钮焦点亮环
    pub ring_strong: Color32,
    pub ok: Color32,
    pub warn: Color32,
    pub bad: Color32,
    pub poster_bg: Color32,
    pub poster_fg: Color32,
    pub toast_bg: Color32,
    /// 叠加在内容上的半透明遮罩（如直播无地址）
    pub overlay: Color32,
    /// 文本选区底色与选区文字色
    pub sel_bg: Color32,
    pub sel_fg: Color32,
    /// 海报 / 封面上的角标（两种主题一致）
    pub tag_bg: Color32,
    pub tag_fg: Color32,
}

/// 深色（电视暗色，v0.3.2 微调：层次更分明、边框更柔和）。
pub const DARK_PAL: Palette = Palette {
    bg: Color32::from_rgb(8, 10, 16),
    panel: Color32::from_rgb(14, 18, 28),
    card: Color32::from_rgb(20, 26, 40),
    card_hi: Color32::from_rgb(31, 40, 60),
    line: Color32::from_rgb(38, 47, 66),
    input_bg: Color32::from_rgb(11, 15, 24),
    text: Color32::from_rgb(234, 238, 246),
    card_title: Color32::from_rgb(224, 230, 241),
    content: Color32::from_rgb(198, 206, 221),
    dim: Color32::from_rgb(142, 154, 175),
    faint: Color32::from_rgb(94, 106, 128),
    chip_text: Color32::from_rgb(198, 207, 222),
    btn_text: Color32::from_rgb(210, 218, 231),
    accent: Color32::from_rgb(255, 198, 64),
    accent_deep: Color32::from_rgb(92, 68, 18),
    accent_soft: Color32::from_rgb(255, 226, 156),
    accent_text: Color32::from_rgb(26, 19, 6),
    ring_strong: Color32::from_rgb(255, 242, 206),
    ok: Color32::from_rgb(94, 214, 148),
    warn: Color32::from_rgb(255, 198, 64),
    bad: Color32::from_rgb(243, 106, 106),
    poster_bg: Color32::from_rgb(26, 33, 50),
    poster_fg: Color32::from_rgb(76, 92, 122),
    toast_bg: Color32::from_rgb(34, 42, 60),
    overlay: Color32::from_rgba_premultiplied(4, 5, 8, 140),
    sel_bg: Color32::from_rgb(92, 68, 18),
    sel_fg: Color32::from_rgb(255, 226, 156),
    tag_bg: Color32::from_rgba_premultiplied(0, 0, 0, 175),
    tag_fg: Color32::from_rgb(242, 244, 249),
};

/// 浅色（白底 + 深琥珀强调）。
pub const LIGHT_PAL: Palette = Palette {
    bg: Color32::from_rgb(241, 243, 248),
    panel: Color32::from_rgb(253, 254, 255),
    card: Color32::from_rgb(255, 255, 255),
    card_hi: Color32::from_rgb(232, 238, 251),
    line: Color32::from_rgb(223, 228, 238),
    input_bg: Color32::from_rgb(242, 245, 250),
    text: Color32::from_rgb(25, 31, 45),
    card_title: Color32::from_rgb(38, 46, 62),
    content: Color32::from_rgb(64, 74, 92),
    dim: Color32::from_rgb(96, 108, 129),
    faint: Color32::from_rgb(138, 149, 167),
    chip_text: Color32::from_rgb(46, 56, 74),
    btn_text: Color32::from_rgb(38, 46, 62),
    accent: Color32::from_rgb(222, 130, 6),
    accent_deep: Color32::from_rgb(255, 236, 196),
    accent_soft: Color32::from_rgb(124, 72, 0),
    accent_text: Color32::from_rgb(36, 24, 4),
    ring_strong: Color32::from_rgb(255, 226, 168),
    ok: Color32::from_rgb(20, 148, 90),
    warn: Color32::from_rgb(188, 112, 0),
    bad: Color32::from_rgb(206, 50, 50),
    poster_bg: Color32::from_rgb(229, 234, 244),
    poster_fg: Color32::from_rgb(158, 171, 190),
    toast_bg: Color32::from_rgb(255, 255, 255),
    overlay: Color32::from_rgba_premultiplied(228, 231, 238, 195),
    sel_bg: Color32::from_rgb(255, 226, 160),
    sel_fg: Color32::from_rgb(72, 46, 0),
    tag_bg: Color32::from_rgba_premultiplied(12, 16, 24, 175),
    tag_fg: Color32::from_rgb(242, 244, 249),
};

/// 全屏播放层固定使用暗色（不随浅色主题变亮）。
pub const PLAYER_PAL: Palette = DARK_PAL;

static IS_DARK: AtomicBool = AtomicBool::new(true);

pub fn set_dark(dark: bool) {
    IS_DARK.store(dark, Ordering::Relaxed);
}

pub fn is_dark() -> bool {
    IS_DARK.load(Ordering::Relaxed)
}

/// 当前生效的调色板（每帧由 `App::update` 依据 `ctx.theme()` 同步明暗）。
pub fn palette() -> Palette {
    if is_dark() {
        DARK_PAL
    } else {
        LIGHT_PAL
    }
}

/// 外观偏好（持久化到 native.json：`"system" | "light" | "dark"`）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemePref {
    pub const ALL: [ThemePref; 3] = [ThemePref::System, ThemePref::Light, ThemePref::Dark];

    pub fn label(self) -> &'static str {
        match self {
            ThemePref::System => "跟随系统",
            ThemePref::Light => "浅色",
            ThemePref::Dark => "深色",
        }
    }

    pub fn to_egui(self) -> egui::ThemePreference {
        match self {
            ThemePref::System => egui::ThemePreference::System,
            ThemePref::Light => egui::ThemePreference::Light,
            ThemePref::Dark => egui::ThemePreference::Dark,
        }
    }
}

/// 焦点项触发的动作。
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Go(Route),
    Back,
    /// 选择点播频道（`sites` 下标）
    PickSite(usize),
    /// 按标签筛选频道（空串 = 全部）
    PickSiteTag(String),
    /// 切换频道排序（响应时间 / 默认顺序）
    ToggleSiteSort,
    /// 清空侧栏的文本筛选与标签筛选
    ClearSiteFilter,
    /// 把输入焦点交给侧栏频道筛选框
    FocusSiteFilter,
    /// 把输入焦点交给顶栏搜索框
    FocusTopSearch,
    /// 绕过缓存重新加载当前频道的首页
    ReloadHome,
    PickCategory { tid: String, name: String },
    OpenDetail { site: String, id: String },
    ListPage(i64),
    DoSearch,
    /// 用历史搜索词立即重搜
    UseSearchHistory(String),
    /// 删除一条搜索记录
    RemoveSearchHistory(String),
    /// 清空全部搜索记录
    ClearSearchHistory,
    /// 切换外观偏好
    SetTheme(ThemePref),
    /// 切换播放引擎偏好（v0.3.22：自动 / WebView2 / MPV）
    SetEngine(crate::webview::EnginePref),
    /// 可选组件（v0.3.41）：从下载源下载并校验安装（ffmpeg.exe / libmpv-2.dll）
    CompDownload(crate::components::CompId),
    /// 取消进行中的组件下载（清理临时文件）
    CompCancel(crate::components::CompId),
    /// 重新计算已安装组件文件的 SHA-256，与内置组件包（r1）比对
    CompVerify(crate::components::CompId),
    /// 在资源管理器里打开组件目录
    CompOpenDir,
    /// 把两个组件的下载地址复制到剪贴板（手动下载兜底）
    CompCopyUrls,
    /// 播放时鼠标静止多少秒后自动隐藏底部控制栏（v0.3.23）：0 = 永不隐藏
    SetCtrlHide(u64),
    /// 老设备兼容投屏的提前缓存 / 预转码时长（秒，v0.3.24）：0 = 关闭
    SetCastPrecache(u64),
    /// 右上角外观按钮：在浅色 / 深色之间切换（写死为显式偏好）
    ToggleTheme,
    /// 删除一条观看历史
    RemoveHistory { site: String, id: String },
    /// 清空全部观看历史
    ClearHistory,
    LiveSource(usize),
    LiveGroup(usize),
    PlayLive { g: usize, c: usize },
    // ── 本地页（v0.3.53）
    /// 切换本地页左侧分组（全部视频 / 某个文件夹 / 未分组）
    LocalGroup(crate::gui::LocalGroup),
    /// 点击本地列表某一行（`shown` 下标）：直接播放
    LocalPlay(usize),
    /// 打开「选择视频文件」对话框（可多选，加入未分组）
    LocalOpenFiles,
    /// 打开「选择文件夹」对话框（添加为本地文件夹并扫描）
    LocalOpenFolder,
    /// 从「未分组」移出一个文件（`shown` 条目下标；仅未分组文件可移出，不删硬盘文件）
    LocalRemove(usize),
    /// 清空本地页搜索框
    LocalClearSearch,
    /// 把输入焦点交给本地页搜索框
    FocusLocalSearch,
    // ── 下载页（v0.3.54）
    /// 暂停一个下载任务
    DlPause(u64),
    /// 继续 / 重试一个下载任务
    DlResume(u64),
    /// 删除任务：未完成 = 取消下载并删临时文件（先弹确认）；已完成 = 只移除记录（不删文件）
    DlDelete(u64),
    /// 播放已下载好的视频（走本地播放器）
    DlPlay(u64),
    /// 在资源管理器里定位已下载的文件
    DlOpenFile(u64),
    /// 打开下载目录
    DlOpenDir,
    /// 暂停全部 / 继续全部
    DlPauseAll,
    DlResumeAll,
    /// 清除已完成记录（不删文件）
    DlClearDone,
    /// 空状态「去点播」
    DlGoVod,
    /// 确认 / 取消「取消下载并删除临时文件」
    DlConfirmYes,
    DlConfirmNo,
    /// 复制任务的下载地址 / 原始地址到剪贴板（v0.3.55；v0.3.56 起在悬停信息浮窗内）
    DlCopyUrl(u64),
    DlCopyRaw(u64),
    DetailSource(usize),
    DetailEp(usize),
    Favorite,
    PlayDetail,
    // ── 详情页批量下载（v0.3.63）
    /// 详情页「批量下载」入口：未解析时打开选集弹窗；正在批量解析时停止剩余解析
    BatchDlEntry,
    /// 单集影片「下载」按钮：直接解析地址并加入下载队列（不弹窗）
    BatchDlSingle,
    /// 关闭批量下载弹窗
    BatchDlClose,
    /// 点击剧集格（`shift` = 按住 Shift 区间选择）
    BatchDlClick { idx: usize, shift: bool },
    /// 全选（所有可选：含失败可重试 / 解析失败可重新解析）
    BatchDlSelectAll,
    /// 仅未下载（只选没有任何任务的剧集）
    BatchDlSelectUndownloaded,
    /// 清空已选
    BatchDlClear,
    /// 开始下载（解析选中剧集并加入下载队列）
    BatchDlStart,
    LoadSettingsConfig,
    /// 点击已保存的配置源：切换启用它（加载该配置）
    SwitchSource(crate::config::ConfigSource),
    /// 删除一个已保存的配置源（当前启用的不可删）
    RemoveSource(crate::config::ConfigSource),
    Retry,
    NoOp,
}

#[derive(Clone, Copy, Debug)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone)]
pub struct FocusItem {
    pub rect: Rect,
    pub act: Act,
}

pub struct Focus {
    pub cur: usize,
    pub items: Vec<FocusItem>,
    /// 当前焦点所属路由（变化时焦点回 0）
    pub key: Option<String>,
    /// 本帧焦点因按键 / 进入页面 / 落地定位而变化：只有这种帧才把焦点项滚进视野
    pub moved: bool,
    /// 本帧绘制结束后才设置焦点（如 `apply_landing`）时置位，下一帧 `begin` 转成 `moved` 生效
    pub reveal_next: bool,
    /// 本帧是否刚发生路由/数据变化（用于把焦点落到该页的合适位置）
    pub entered: bool,
}

impl Focus {
    pub fn new() -> Self {
        Self {
            cur: 0,
            items: Vec::new(),
            key: None,
            moved: true,
            reveal_next: false,
            entered: true,
        }
    }

    /// 每帧开始：清空上一帧的焦点项；路由/页面变化时把焦点归零。
    /// `moved`（是否需要把焦点滚进视野）只由进入页面、上一帧尾的落地定位（`reveal_next`）或本帧按键产生，
    /// 不会因为「焦点项暂时不在可视区」（例如用户用滚轮把列表滚走）而自动为真。
    pub fn begin(&mut self, key: &str) {
        self.entered = self.key.as_deref() != Some(key);
        let carried = self.reveal_next;
        self.reveal_next = false;
        if self.entered {
            self.key = Some(key.to_string());
            self.cur = 0;
            self.moved = true;
        } else if carried {
            self.moved = true;
        }
        self.items.clear();
    }

    /// 把焦点落到第一个满足条件的项上（通常在绘制结束后调用：本帧尾登记，下一帧滚进视野）。
    pub fn focus_act(&mut self, pred: impl Fn(&Act) -> bool) -> bool {
        if let Some(i) = self.items.iter().position(|it| pred(&it.act)) {
            self.cur = i;
            self.moved = true;
            self.reveal_next = true;
            true
        } else {
            false
        }
    }

    /// 把焦点重新定位到指定动作上（列表重排时跟随「同一个频道」而不是「同一个行号」）。
    /// 只改索引、不触发滚动：测速结果陆续到达时不会把正在滚轮浏览的用户「拉回」焦点行。
    pub fn reanchor(&mut self, act: &Act) -> bool {
        if let Some(i) = self.items.iter().position(|it| &it.act == act) {
            if i != self.cur {
                self.cur = i;
            }
            true
        } else {
            false
        }
    }

    /// 跳过顶部标签栏，落到内容区的第一项。
    pub fn skip_tabs(&mut self) -> bool {
        if let Some(i) = self.items.iter().position(|it| it.rect.top() >= TOP_H - 2.0) {
            self.cur = i;
            self.moved = true;
            self.reveal_next = true;
            true
        } else {
            false
        }
    }

    /// 登记一个焦点项；返回它是否是当前焦点。
    pub fn push(&mut self, rect: Rect, act: Act) -> bool {
        self.items.push(FocusItem { rect, act });
        self.items.len() - 1 == self.cur
    }

    /// Tab 轮转：在满足 `pred` 的焦点项之间循环前进（dir > 0）或后退（dir < 0）。
    /// 返回是否改变了焦点（只有一个命中项且已在它上面时返回 false）。
    pub fn cycle(&mut self, dir: i32, pred: impl Fn(&Act) -> bool) -> bool {
        let n = self.items.len();
        if n == 0 {
            return false;
        }
        let cur = self.cur.min(n - 1);
        let mut idx = cur as i32;
        let step = if dir < 0 { -1 } else { 1 };
        for _ in 0..n {
            idx = (idx + step + n as i32) % n as i32;
            if pred(&self.items[idx as usize].act) {
                if idx as usize != self.cur {
                    self.cur = idx as usize;
                    self.moved = true;
                    return true;
                }
                return false;
            }
        }
        false
    }

    pub fn clamp(&mut self) {
        if self.cur >= self.items.len() {
            self.cur = self.items.len().saturating_sub(1);
        }
    }

    pub fn current(&self) -> Option<FocusItem> {
        self.items.get(self.cur).cloned()
    }

    /// 按几何位置在给定方向上寻找下一个焦点项。
    /// 优先级：① 与当前项「同排/同列」有投影重叠的项（不受锥形角度限制，例如从最左侧的标签芯片向上必先到整行的筛选框）；
    /// ② 否则取锥形范围内（正前方）最近的项；③ 仍找不到时放开角度限制回退到全局最近。
    pub fn move_dir(&mut self, dir: Dir) -> bool {
        self.move_dir_where(dir, &|_| true)
    }

    /// 与 `move_dir` 相同，但焦点移动只在满足 `allow` 的焦点项之间进行（v0.3.63）：
    /// 批量下载弹窗打开时用它把方向键限制在弹窗内，避免穿透到底层顶栏。
    pub fn move_dir_where(&mut self, dir: Dir, allow: &dyn Fn(&Act) -> bool) -> bool {
        let Some(cur) = self.items.get(self.cur).cloned() else {
            return false;
        };
        if !allow(&cur.act) {
            return false;
        }
        let pick = self
            .find_in_dir(&cur, dir, true, allow)
            .or_else(|| self.find_in_dir(&cur, dir, false, allow));
        if let Some(i) = pick {
            self.cur = i;
            self.moved = true;
            true
        } else {
            false
        }
    }

    fn find_in_dir(
        &self,
        cur: &FocusItem,
        dir: Dir,
        cone: bool,
        allow: &dyn Fn(&Act) -> bool,
    ) -> Option<usize> {
        let c = cur.rect.center();
        // 焦点在顶栏上时，左右键只在顶栏内移动，不跳到下面的内容区
        let in_bar = cur.rect.top() < TOP_H - 2.0;
        let bar_lr = in_bar && matches!(dir, Dir::Left | Dir::Right);
        let mut best: Option<(usize, f32)> = None;
        let mut best_flat: Option<(usize, f32)> = None;
        for (i, it) in self.items.iter().enumerate() {
            if i == self.cur {
                continue;
            }
            if !allow(&it.act) {
                continue;
            }
            if bar_lr && it.rect.top() >= TOP_H - 2.0 {
                continue;
            }
            let p = it.rect.center();
            let (dx, dy) = (p.x - c.x, p.y - c.y);
            let (main, cross) = match dir {
                Dir::Left => (-dx, dy.abs()),
                Dir::Right => (dx, dy.abs()),
                Dir::Up => (-dy, dx.abs()),
                Dir::Down => (dy, dx.abs()),
            };
            if main <= 2.0 {
                continue;
            }
            // 同排/同列（在当前项的垂直/水平投影内有重叠）优先：不受锥形限制，
            // 避免“斜上方更远的标签”抢在正上方的控件之前。
            let overlap = match dir {
                Dir::Left | Dir::Right => {
                    it.rect.top() <= cur.rect.bottom() - 4.0 && it.rect.bottom() >= cur.rect.top() + 4.0
                }
                Dir::Up | Dir::Down => {
                    it.rect.left() <= cur.rect.right() - 4.0 && it.rect.right() >= cur.rect.left() + 4.0
                }
            };
            if overlap {
                let s = main + 0.3 * cross;
                if best_flat.map(|(_, s0)| s < s0).unwrap_or(true) {
                    best_flat = Some((i, s));
                }
            }
            if cone && cross > main * 1.2 + 30.0 {
                continue;
            }
            let score = main + 1.6 * cross;
            if best.map(|(_, s)| score < s).unwrap_or(true) {
                best = Some((i, score));
            }
        }
        best_flat.or(best).map(|(i, _)| i)
    }
}

/// 分别为浅色 / 深色写入 egui 控件视觉样式（输入框底色 / 边框 / 选区 / 光标等）。
pub fn apply_visuals(ctx: &egui::Context) {
    for (theme, pal) in [(egui::Theme::Dark, DARK_PAL), (egui::Theme::Light, LIGHT_PAL)] {
        let dark = theme == egui::Theme::Dark;
        let mut v = if dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        v.override_text_color = Some(pal.text);
        v.panel_fill = pal.bg;
        v.window_fill = pal.panel;
        v.extreme_bg_color = pal.input_bg;
        v.faint_bg_color = pal.card;
        v.selection.bg_fill = pal.sel_bg;
        v.selection.stroke = Stroke::new(1.0, pal.sel_fg);
        v.text_cursor.stroke = Stroke::new(2.0, if dark { Color32::from_rgb(192, 222, 255) } else { Color32::from_rgb(40, 44, 52) });
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.line);
        v.widgets.noninteractive.rounding = Rounding::same(R_CHIP);
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.line);
        v.widgets.inactive.bg_fill = pal.card;
        v.widgets.inactive.rounding = Rounding::same(R_CHIP);
        v.widgets.hovered.bg_fill = pal.card_hi;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, mix(pal.line, pal.accent, 0.5));
        v.widgets.hovered.rounding = Rounding::same(R_CHIP);
        v.widgets.active.bg_fill = pal.accent_deep;
        v.widgets.active.rounding = Rounding::same(R_CHIP);
        v.widgets.open.bg_fill = pal.card_hi;
        v.widgets.open.rounding = Rounding::same(R_CHIP);
        ctx.set_visuals_of(theme, v);
    }
}

/// 初始化字体（优先使用系统自带中文字体）与浅色 / 深色两套控件样式。
pub fn setup(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
    let cands = [
        format!("{}\\Fonts\\Deng.ttf", windir),
        format!("{}\\Fonts\\simhei.ttf", windir),
        format!("{}\\Fonts\\msyh.ttc", windir),
        format!("{}\\Fonts\\simsun.ttc", windir),
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc".to_string(),
    ];
    for p in cands {
        if let Ok(bytes) = std::fs::read(&p) {
            let mut fd = egui::FontData::from_owned(bytes);
            fd.index = 0;
            fonts.font_data.insert("cjk".to_owned(), fd);
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "cjk".to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("cjk".to_owned());
            break;
        }
    }
    ctx.set_fonts(fonts);

    apply_visuals(ctx);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(10.0, 10.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    ctx.set_style(style);
    // 两套主题的间距保持一致；滚动条用细的悬浮样式（不占内容宽度，更清爽）
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = Vec2::new(10.0, 10.0);
        s.spacing.button_padding = Vec2::new(12.0, 6.0);
        s.spacing.scroll.floating = true;
        s.spacing.scroll.floating_width = 7.0;
        s.spacing.scroll.bar_width = 9.0;
        s.spacing.scroll.bar_inner_margin = 4.0;
        s.spacing.scroll.bar_outer_margin = 2.0;
    });
}

fn char_w(ch: char, size: f32) -> f32 {
    if ch.is_ascii() {
        size * 0.56
    } else {
        size
    }
}

/// 估算单行文本宽度（与 `truncate` 同一套字宽估算）。
pub fn text_w(s: &str, size: f32) -> f32 {
    s.chars().map(|c| char_w(c, size)).sum()
}

/// 单行截断：超出宽度时以省略号结尾。
pub fn truncate(s: &str, max_w: f32, size: f32) -> String {
    let total: f32 = s.chars().map(|c| char_w(c, size)).sum();
    if total <= max_w {
        return s.to_string();
    }
    let budget = (max_w - size).max(0.0);
    let mut w = 0.0;
    let mut out = String::new();
    for ch in s.chars() {
        let cw = char_w(ch, size);
        if w + cw > budget {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

/// 单行文字（左上对齐）。
pub fn text(p: &egui::Painter, pos: Pos2, s: &str, size: f32, color: Color32) {
    p.text(pos, Align2::LEFT_TOP, s, FontId::proportional(size), color);
}

/// 单行文字（居中）。
pub fn text_c(p: &egui::Painter, center: Pos2, s: &str, size: f32, color: Color32) {
    p.text(center, Align2::CENTER_CENTER, s, FontId::proportional(size), color);
}

/// 多行自动换行 + 最大行数（超出以省略号截断），返回占用高度。
pub fn wrapped(
    p: &egui::Painter,
    rect: Rect,
    s: &str,
    size: f32,
    color: Color32,
    max_lines: usize,
) -> f32 {
    if s.trim().is_empty() || rect.width() < 8.0 {
        return 0.0;
    }
    let mut job = egui::text::LayoutJob::simple(
        s.trim().to_string(),
        FontId::proportional(size),
        color,
        rect.width(),
    );
    job.wrap.max_rows = max_lines;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let g = p.layout_job(job);
    let h = g.size().y;
    p.galley(rect.min, g, color);
    h
}

/// 两个颜色之间线性插值（用于悬停 / 选中态的细微过渡，只用于不透明颜色）。
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_unmultiplied(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()), f(a.a(), b.a()))
}

/// 很轻的卡片投影（向下偏移的三层半透明圆角矩形；深色主题下几乎不可见，浅色主题增加一点层次）。
pub fn soft_shadow(p: &egui::Painter, rect: Rect, radius: f32) {
    let dark = is_dark();
    for i in 1..=3 {
        let a: u8 = if dark { 7 - i * 2 } else { 8 - i * 2 };
        let g = i as f32;
        let r = rect.translate(Vec2::new(0.0, g * 0.8)).expand(g * 0.5);
        p.rect_filled(r, Rounding::same(radius + g * 0.5), Color32::from_black_alpha(a));
    }
}

/// 浮窗投影（下拉 / 弹出卡片用）：比 `soft_shadow` 略强，三层向下半透明圆角，让浮窗与页面内容分开层次。
pub fn float_shadow(p: &egui::Painter, rect: Rect, radius: f32) {
    let dark = is_dark();
    for i in 1..=3 {
        let a: u8 = if dark { 26 - i * 6 } else { 22 - i * 5 };
        let g = i as f32;
        let r = rect.translate(Vec2::new(0.0, g * 1.5)).expand(g * 0.5);
        p.rect_filled(r, Rounding::same(radius + g * 0.5), Color32::from_black_alpha(a));
    }
}

/// 焦点环（v0.3.56 统一收细）：2px 描边、贴边外扩 1px。取代原先 2.5px 外扩 1.5px 的粗环
/// （浅色主题下粗环尤其突兀），按钮、芯片、标签、卡片与输入框的键盘焦点统一走这里。
/// v0.3.59 起：实心主按钮（深橙 accent / 危险红 bad）不画任何焦点边框，见 `button_focus_draws_ring`。
pub fn focus_ring(p: &egui::Painter, rect: Rect, radius: f32, color: Color32) {
    p.rect_stroke(
        rect.expand(1.0),
        Rounding::same(radius + 1.0),
        Stroke::new(2.0, color),
    );
}

/// 按钮获得键盘焦点时是否画外圈焦点环（v0.3.59）：只有次按钮画 `focus_ring`；
/// 实心主按钮（深橙「搜索 / 加载」与红色「确认删除」等）不再画内嵌亮环或任何额外边框，
/// 与顶栏搜索条一致——焦点停在主按钮上时按钮外观保持纯色实心（仅悬停时底色提亮）。
pub fn button_focus_draws_ring(primary: bool) -> bool {
    !primary
}

/// 卡片 / 面板底色 + 焦点描边。
pub fn panel_box(p: &egui::Painter, rect: Rect, fill: Color32, focused: bool, radius: f32) {
    let pal = palette();
    p.rect_filled(rect, Rounding::same(radius), fill);
    if focused {
        focus_ring(p, rect, radius, pal.accent);
    }
}

/// 合并式输入条底框（输入框 + 内嵌按钮，如顶栏搜索 / 设置页「加载新配置」）：
/// 圆角 R_BTN 的输入底色 + 细描边；聚焦时由调用方在整体外再画强调色环。
pub fn draw_field_group(p: &egui::Painter, rect: Rect, focused: bool) {
    let pal = palette();
    p.rect_filled(rect, Rounding::same(R_BTN), pal.input_bg);
    let stroke = if focused {
        Stroke::new(2.0, pal.accent)
    } else {
        Stroke::new(1.0, pal.line)
    };
    p.rect_stroke(rect, Rounding::same(R_BTN), stroke);
}

/// 选项列表统一容器：圆角 `R_LIST`、`card` 底 + 1px `line` 描边；内部行之间另画 `line` 细分隔线。
/// 悬停行填 `card_hi`，选中行填 `accent_deep`，选中行右侧打勾（`icon_check`）。
pub fn draw_list_frame(p: &egui::Painter, rect: Rect, pal: &Palette) {
    p.rect_filled(rect, Rounding::same(R_LIST), pal.card);
    p.rect_stroke(rect, Rounding::same(R_LIST), Stroke::new(1.0, pal.line));
}

/// 列表行圆角：首行带上圆角、末行带下圆角、中间行为直角（贴合外层圆角容器）。
pub fn list_row_rounding(index: usize, total: usize, radius: f32) -> Rounding {
    let top = index == 0;
    let bottom = index + 1 >= total.max(1);
    let mut r = Rounding::same(0.0);
    if top {
        r.nw = radius;
        r.ne = radius;
    }
    if bottom {
        r.sw = radius;
        r.se = radius;
    }
    r
}

/// 标题（左侧一条强调色竖条 + 正文色标题）：首页分区标题 / 设置卡片标题用。
pub fn section_head(p: &egui::Painter, left_top: Pos2, label: &str, size: f32) {
    let pal = palette();
    let h = (size + 1.0).min(17.0);
    p.rect_filled(
        Rect::from_min_size(Pos2::new(left_top.x, left_top.y + 2.0), Vec2::new(3.0, h)),
        Rounding::same(1.5),
        pal.accent,
    );
    p.text(
        Pos2::new(left_top.x + 11.0, left_top.y),
        Align2::LEFT_TOP,
        label,
        FontId::proportional(size),
        pal.text,
    );
}

/// 芯片（分类 / 标签 / 线路 / 剧集）。`active` 为选中态（如当前标签、当前线路），`hovered` 为鼠标悬停态。
pub fn draw_chip(p: &egui::Painter, rect: Rect, focused: bool, hovered: bool, label: &str, active: bool, size: f32) {
    draw_chip_with(p, &palette(), rect, focused, hovered, label, active, size);
}

pub fn draw_chip_with(
    p: &egui::Painter,
    pal: &Palette,
    rect: Rect,
    focused: bool,
    hovered: bool,
    label: &str,
    active: bool,
    size: f32,
) {
    let (fill, tc) = if active {
        let f = if hovered || focused {
            mix(pal.accent_deep, pal.accent, 0.16)
        } else {
            pal.accent_deep
        };
        (f, pal.accent_soft)
    } else if focused {
        (pal.card_hi, pal.text)
    } else if hovered {
        (pal.card_hi, pal.text)
    } else {
        (pal.card, pal.chip_text)
    };
    p.rect_filled(rect, Rounding::same(R_CHIP), fill);
    if !active {
        let border = if hovered || focused {
            mix(pal.line, pal.accent, 0.55)
        } else {
            pal.line
        };
        p.rect_stroke(rect, Rounding::same(R_CHIP), Stroke::new(1.0, border));
    }
    if focused {
        focus_ring(p, rect, R_CHIP, pal.accent);
    }
    let s = truncate(label, rect.width() - 16.0, size);
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        s,
        FontId::proportional(size),
        tc,
    );
}

/// 选项列表右侧的状态胶囊（如订阅源「当前配置」、投屏设备「投屏中」）：
/// 高 20、全圆角、字号 11、左右内边距 8；右缘距列表行右缘 `STATUS_PILL_RIGHT`。
pub const STATUS_PILL_H: f32 = 20.0;
pub const STATUS_PILL_FONT: f32 = 11.0;
pub const STATUS_PILL_PAD: f32 = 8.0;
pub const STATUS_PILL_RIGHT: f32 = 12.0;

/// 状态胶囊配色（纯函数便于测试）：`(底色, 描边, 文字)`。
/// 选中行本身是 `accent_deep`，胶囊用略提亮的同色系 + 强调色细描边 + `accent_soft` 文字，
/// 在浅色 / 深色主题下都能从选中行底色中分辨出来，又不抢整页强调色。
pub fn status_pill_colors(pal: &Palette) -> (Color32, Color32, Color32) {
    (
        mix(pal.accent_deep, pal.accent, 0.16),
        mix(pal.accent_deep, pal.accent, 0.55),
        pal.accent_soft,
    )
}

/// 状态胶囊宽度（按文字宽 + 左右内边距，与 `draw_status_pill` 一致）。
pub fn status_pill_w(label: &str) -> f32 {
    text_w(label, STATUS_PILL_FONT) + STATUS_PILL_PAD * 2.0
}

/// 在选项行右侧画状态胶囊（右缘 = `row.right() - STATUS_PILL_RIGHT`，纵向居中），返回胶囊矩形。
pub fn draw_status_pill(p: &egui::Painter, pal: &Palette, row: Rect, label: &str) -> Rect {
    let w = status_pill_w(label);
    let r = Rect::from_min_size(
        Pos2::new(
            row.right() - STATUS_PILL_RIGHT - w,
            row.center().y - STATUS_PILL_H * 0.5,
        ),
        Vec2::new(w, STATUS_PILL_H),
    );
    let (fill, edge, tc) = status_pill_colors(pal);
    let rad = Rounding::same(STATUS_PILL_H * 0.5);
    p.rect_filled(r, rad, fill);
    p.rect_stroke(r, rad, Stroke::new(1.0, edge));
    p.text(
        r.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(STATUS_PILL_FONT),
        tc,
    );
    r
}

/// 按钮。
pub fn draw_button(p: &egui::Painter, rect: Rect, focused: bool, hovered: bool, label: &str, primary: bool) {
    draw_button_with(p, &palette(), rect, focused, hovered, label, primary);
}

pub fn draw_button_with(
    p: &egui::Painter,
    pal: &Palette,
    rect: Rect,
    focused: bool,
    hovered: bool,
    label: &str,
    primary: bool,
) {
    draw_button_with_sub(p, pal, rect, focused, hovered, label, None, primary);
}

/// 按钮底色与文字色（纯函数，便于单测）：
/// - 主按钮（v0.3.59）：常态 `accent`、悬停提亮 10%；**焦点不改变底色、不画任何边框**（与「搜索」按钮一致）；
/// - 次按钮：常态 `card`，悬停 / 焦点 `card_hi` + 外圈 `focus_ring`。
pub(crate) fn button_fill_colors(pal: &Palette, primary: bool, focused: bool, hovered: bool) -> (Color32, Color32) {
    if primary {
        let f = if hovered {
            mix(pal.accent, Color32::WHITE, 0.10)
        } else {
            pal.accent
        };
        (f, pal.accent_text)
    } else if focused || hovered {
        (pal.card_hi, pal.text)
    } else {
        (pal.card, pal.btn_text)
    }
}

/// 按钮（可带一行小字副标签，如「片头」下方的偏移量 `mm:ss`）。
/// 有副标签时主文字略上移、字号略缩，副标签用半透明文字色画在下方一窄条里，不额外占宽。
pub fn draw_button_with_sub(
    p: &egui::Painter,
    pal: &Palette,
    rect: Rect,
    focused: bool,
    hovered: bool,
    label: &str,
    sub: Option<&str>,
    primary: bool,
) {
    let (fill, tc) = button_fill_colors(pal, primary, focused, hovered);
    p.rect_filled(rect, Rounding::same(R_BTN), fill);
    if !primary {
        let border = if focused || hovered {
            mix(pal.line, pal.accent, 0.5)
        } else {
            pal.line
        };
        p.rect_stroke(rect, Rounding::same(R_BTN), Stroke::new(1.0, border));
    }
    if focused && button_focus_draws_ring(primary) {
        focus_ring(p, rect, R_BTN, pal.accent);
    }
    match sub {
        None => {
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(15.0),
                tc,
            );
        }
        Some(s) => {
            // 矮按钮（全屏控制条 34px）/ 窗口控制条 42px：主文字上移 + 小字贴下
            let compact = rect.height() < 38.0;
            let (main_size, main_dy, sub_size, sub_dy) = if compact {
                (13.5, -5.5, 9.0, 8.5)
            } else {
                (14.5, -7.0, 10.0, 10.0)
            };
            p.text(
                rect.center() + Vec2::new(0.0, main_dy),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(main_size),
                tc,
            );
            p.text(
                rect.center() + Vec2::new(0.0, sub_dy),
                Align2::CENTER_CENTER,
                s,
                FontId::proportional(sub_size),
                mix(tc, fill, 0.45),
            );
        }
    }
}

/// 紧凑小按钮（v0.3.56：悬停浮窗里的「复制地址 / 复制原始地址 / 打开位置」等，高约 24、字号 12）。
/// 仅鼠标悬停态（不参与键盘焦点列表）。
pub fn draw_button_small(p: &egui::Painter, rect: Rect, hovered: bool, label: &str, primary: bool) {
    let pal = palette();
    let r = 7.0;
    let (fill, tc) = if primary {
        (
            if hovered { mix(pal.accent, Color32::WHITE, 0.10) } else { pal.accent },
            pal.accent_text,
        )
    } else if hovered {
        (pal.card_hi, pal.text)
    } else {
        (pal.card, pal.btn_text)
    };
    p.rect_filled(rect, Rounding::same(r), fill);
    if !primary {
        let border = if hovered { mix(pal.line, pal.accent, 0.5) } else { pal.line };
        p.rect_stroke(rect, Rounding::same(r), Stroke::new(1.0, border));
    }
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.0),
        tc,
    );
}

// ───────────────────────────── 矢量小图标 ─────────────────────────────

/// 放大镜。
pub fn icon_search(p: &egui::Painter, c: Pos2, s: f32, color: Color32) {
    let cc = c + Vec2::new(-s * 0.07, -s * 0.07);
    let r = s * 0.33;
    p.circle_stroke(cc, r, Stroke::new((s * 0.12).max(1.2), color));
    let a = cc + Vec2::new(r * 0.72, r * 0.72);
    let b = c + Vec2::new(s * 0.40, s * 0.40);
    p.line_segment([a, b], Stroke::new((s * 0.14).max(1.4), color));
}

/// 太阳（浅色主题图标）。
pub fn icon_sun(p: &egui::Painter, c: Pos2, r: f32, color: Color32) {
    p.circle_filled(c, r * 0.40, color);
    let w = (r * 0.19).max(1.4);
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::FRAC_PI_4;
        let (s, co) = a.sin_cos();
        p.line_segment(
            [
                c + Vec2::new(co * r * 0.62, s * r * 0.62),
                c + Vec2::new(co * r * 0.96, s * r * 0.96),
            ],
            Stroke::new(w, color),
        );
    }
}

/// 月牙（深色主题图标）。`bg` 是与图标背景一致的颜色，用来“挖”出月牙。
pub fn icon_moon(p: &egui::Painter, c: Pos2, r: f32, color: Color32, bg: Color32) {
    p.circle_filled(c + Vec2::new(-r * 0.06, 0.0), r * 0.86, color);
    p.circle_filled(c + Vec2::new(r * 0.36, -r * 0.20), r * 0.70, bg);
}

/// 关闭（×）。
pub fn icon_close(p: &egui::Painter, c: Pos2, s: f32, color: Color32) {
    let d = s * 0.32;
    let st = Stroke::new((s * 0.15).max(1.4), color);
    p.line_segment([c + Vec2::new(-d, -d), c + Vec2::new(d, d)], st);
    p.line_segment([c + Vec2::new(d, -d), c + Vec2::new(-d, d)], st);
}

/// 勾选（✓），用于选项列表右侧的选中标识。
pub fn icon_check(p: &egui::Painter, c: Pos2, s: f32, color: Color32) {
    let st = Stroke::new((s * 0.11).max(1.6), color);
    p.line_segment(
        [
            c + Vec2::new(-s * 0.36, s * 0.02),
            c + Vec2::new(-s * 0.09, s * 0.28),
        ],
        st,
    );
    p.line_segment(
        [
            c + Vec2::new(-s * 0.09, s * 0.28),
            c + Vec2::new(s * 0.42, -s * 0.28),
        ],
        st,
    );
}

/// 圆形「i」信息图标：圆底 `fill` + 1.2px 描边 `line`，内部小写 i（圆点 + 竖条）用 `glyph`。
pub fn icon_info(p: &egui::Painter, c: Pos2, r: f32, fill: Color32, line: Color32, glyph: Color32) {
    p.circle_filled(c, r, fill);
    p.circle_stroke(c, r, Stroke::new(1.2, line));
    let k = r / 13.0;
    p.circle_filled(Pos2::new(c.x, c.y - 4.6 * k), 1.5 * k, glyph);
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(c.x - 1.35 * k, c.y - 1.6 * k),
            Vec2::new(2.7 * k, 7.2 * k),
        ),
        Rounding::same(1.3 * k),
        glyph,
    );
}

/// 播放（实心三角，朝右）。
pub fn icon_play(p: &egui::Painter, c: Pos2, s: f32, color: Color32) {
    let w = s * 0.52;
    let h = s * 0.58;
    let pts = vec![
        c + Vec2::new(-w * 0.36, -h),
        c + Vec2::new(w * 0.64, 0.0),
        c + Vec2::new(-w * 0.36, h),
    ];
    p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// 投屏（屏幕 + 左下角信号弧）。
pub fn icon_cast(p: &egui::Painter, c: Pos2, s: f32, color: Color32) {
    let st = Stroke::new((s * 0.09).max(1.3), color);
    let scr = Rect::from_min_size(c + Vec2::new(-s * 0.5, -s * 0.42), Vec2::new(s, s * 0.72));
    p.rect_stroke(scr, Rounding::same(s * 0.10), st);
    let dot = c + Vec2::new(-s * 0.26, s * 0.36);
    p.circle_filled(dot, s * 0.09, color);
    for (i, rr) in [s * 0.34, s * 0.60].iter().enumerate() {
        let mut pts: Vec<Pos2> = Vec::new();
        let steps = 10;
        // 以左下角为圆心的 1/4 圆弧（从竖直方向扫到水平方向）
        for k in 0..=steps {
            let a = std::f32::consts::FRAC_PI_2 * (1.0 - (k as f32 / steps as f32));
            pts.push(dot + Vec2::new(a.cos() * rr, -a.sin() * rr));
        }
        let _ = i;
        p.add(egui::Shape::line(pts, Stroke::new((s * 0.075).max(1.2), color)));
    }
}

/// 封面：有纹理则铺满（外加一圈极细描边让边缘更利落），否则画占位（首字）。
pub fn draw_poster(
    p: &egui::Painter,
    rect: Rect,
    tex: Option<&egui::TextureHandle>,
    title: &str,
) {
    let pal = palette();
    match tex {
        Some(t) => {
            p.image(
                t.id(),
                rect,
                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            p.rect_stroke(
                rect,
                Rounding::ZERO,
                Stroke::new(1.0, Color32::from_black_alpha(if is_dark() { 70 } else { 26 })),
            );
        }
        None => {
            p.rect_filled(rect, Rounding::same(8.0), pal.poster_bg);
            p.rect_stroke(rect, Rounding::same(8.0), Stroke::new(1.0, mix(pal.poster_bg, pal.line, 0.6)));
            if let Some(ch) = title.chars().find(|c| !c.is_whitespace()) {
                let mut s = String::new();
                s.push(ch);
                p.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    s,
                    FontId::proportional((rect.height() * 0.28).clamp(18.0, 48.0)),
                    pal.poster_fg,
                );
            }
        }
    }
}

/// 左侧标签（从 left_top 向右画）。
pub fn tag_left(p: &egui::Painter, left_top: Pos2, s: &str, size: f32, color: Color32) {
    let w = s.chars().map(|c| if c.is_ascii() { size * 0.56 } else { size }).sum::<f32>() + 12.0;
    let h = size + 8.0;
    let rect = Rect::from_min_size(left_top, Vec2::new(w, h));
    p.rect_filled(rect, Rounding::same(6.0), palette().tag_bg);
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        s,
        FontId::proportional(size),
        color,
    );
}

/// 画一个横向胶囊标签（用于卡片右上角备注）。
pub fn tag(p: &egui::Painter, right_top: Pos2, s: &str, size: f32, color: Color32) {
    let w = s.chars().map(|c| char_w(c, size)).sum::<f32>() + 12.0;
    let h = size + 8.0;
    let rect = Rect::from_min_size(
        Pos2::new(right_top.x - w, right_top.y),
        Vec2::new(w, h),
    );
    p.rect_filled(rect, Rounding::same(6.0), palette().tag_bg);
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        s,
        FontId::proportional(size),
        color,
    );
}

/// 滚动区域内，把焦点项滚进视野。
/// 只在「焦点刚被移动/刚落到本页」的帧（`reveal`）且焦点项没有完整可见时才滚动：
/// 用户用鼠标滚轮/滚动条把列表滚走后，不会因为焦点项暂时离开视野而被下一帧拉回来；
/// 焦点本来就在可见范围内时也不滚动，键盘逐行移动不会让整页来回跳。
pub fn ensure_visible(ui: &Ui, rect: Rect, focused: bool, reveal: bool) {
    if focused && reveal && !ui.clip_rect().contains_rect(rect) {
        ui.scroll_to_rect(rect, Some(egui::Align::Center));
    }
}

/// 可点击热区：带手型光标（鼠标悬停在按钮 / 芯片 / 卡片 / 频道行上时有反馈）。
pub fn hit(ui: &mut Ui, rect: Rect, id: impl std::hash::Hash) -> Response {
    ui.interact(rect, ui.id().with(id), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// 绘制一个可点击区域并登记焦点，返回 (rect, response, 是否当前焦点)。
pub fn focus_cell(ui: &mut Ui, f: &mut Focus, size: Vec2, act: Act) -> (Rect, Response, bool) {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let focused = f.push(rect, act);
    (rect, resp, focused)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
    }

    /// v3 点播页场景：顶栏（3 标签 + 搜索框 + 搜索按钮）、侧栏（筛选框、标签芯片、排序芯片、频道行×2）、
    /// 内容区（分类芯片、卡片）。返回 (Focus, 各索引)。
    fn scene() -> (Focus, Scene) {
        let mut f = Focus::new();
        f.begin("test");
        let mut sc = Scene::default();
        let tabs = [
            ("点播", Route::Home),
            ("直播", Route::Live),
            ("设置", Route::Settings),
        ];
        for (i, (_, rt)) in tabs.iter().enumerate() {
            f.push(r(150.0 + i as f32 * 84.0, 12.0, 76.0, 34.0), Act::Go(rt.clone()));
        }
        sc.tab_home = 0;
        sc.tab_live = 1;
        sc.tab_settings = 2;
        sc.search_input = f.items.len();
        f.push(r(700.0, 11.0, 270.0, 36.0), Act::FocusTopSearch);
        sc.search_btn = f.items.len();
        f.push(r(976.0, 11.0, 64.0, 36.0), Act::DoSearch);
        sc.filter = f.items.len();
        f.push(r(30.0, 100.0, 236.0, 34.0), Act::FocusSiteFilter);
        sc.tag_all = f.items.len();
        f.push(r(30.0, 140.0, 64.0, 28.0), Act::PickSiteTag(String::new()));
        sc.sort = f.items.len();
        f.push(r(30.0, 174.0, 138.0, 28.0), Act::ToggleSiteSort);
        sc.fav_row = f.items.len();
        f.push(r(30.0, 208.0, 236.0, 40.0), Act::Go(Route::Fav));
        sc.ch0 = f.items.len();
        f.push(r(30.0, 254.0, 236.0, 44.0), Act::PickSite(0));
        sc.ch1 = f.items.len();
        f.push(r(30.0, 302.0, 236.0, 44.0), Act::PickSite(1));
        sc.category = f.items.len();
        f.push(r(308.0, 250.0, 110.0, 44.0), Act::PickCategory { tid: "1".into(), name: "电影".into() });
        sc.card = f.items.len();
        f.push(r(308.0, 300.0, 168.0, 220.0), Act::OpenDetail { site: "s".into(), id: "1".into() });
        sc.play_detail = f.items.len();
        f.push(r(400.0, 560.0, 168.0, 46.0), Act::PlayDetail);
        (f, sc)
    }

    #[derive(Default)]
    struct Scene {
        tab_home: usize,
        tab_live: usize,
        tab_settings: usize,
        search_input: usize,
        search_btn: usize,
        filter: usize,
        tag_all: usize,
        sort: usize,
        fav_row: usize,
        ch0: usize,
        ch1: usize,
        category: usize,
        card: usize,
        play_detail: usize,
    }

    #[test]
    fn topbar_left_right_stays_in_topbar() {
        let (mut f, sc) = scene();
        f.cur = sc.tab_home;
        assert!(!f.move_dir(Dir::Left), "最左标签向左不应跳到下方内容");
        assert_eq!(f.cur, sc.tab_home);
        assert!(f.move_dir(Dir::Right));
        assert_eq!(f.cur, sc.tab_live);
        assert!(f.move_dir(Dir::Right));
        assert_eq!(f.cur, sc.tab_settings);
        assert!(f.move_dir(Dir::Right), "从「设置」向右应进入顶栏搜索框");
        assert_eq!(f.cur, sc.search_input);
        assert!(f.move_dir(Dir::Right));
        assert_eq!(f.cur, sc.search_btn);
        assert!(!f.move_dir(Dir::Right), "顶栏最右端向右不再移动");
        assert!(f.move_dir(Dir::Left));
        assert_eq!(f.cur, sc.search_input);
        assert!(f.move_dir(Dir::Left));
        assert_eq!(f.cur, sc.tab_settings);
    }

    #[test]
    fn down_from_tab_picks_overlapping_content() {
        let (mut f, sc) = scene();
        f.cur = sc.tab_live; // 直播标签 x 234..310，竖直下方与侧栏筛选框 x 30..266 重叠
        assert!(f.move_dir(Dir::Down));
        assert_eq!(f.cur, sc.filter);
    }

    #[test]
    fn right_from_channel_row_prefers_same_row_card() {
        let (mut f, sc) = scene();
        f.cur = sc.ch1; // 频道行 1（y 302..346）：正右方是卡片（y 300..520，同排）
        assert!(f.move_dir(Dir::Right));
        assert_eq!(f.cur, sc.card, "同排的卡片应优先于斜上方更近的分类芯片");
    }

    #[test]
    fn up_from_filter_reaches_home_tab() {
        let (mut f, sc) = scene();
        f.cur = sc.filter; // 筛选框正上方没有完全对正的标签，应回退到最近的上方标签
        assert!(f.move_dir(Dir::Up));
        assert_eq!(f.cur, sc.tab_home);
    }

    #[test]
    fn up_from_tag_chip_reaches_filter_before_far_tab() {
        let (mut f, sc) = scene();
        f.cur = sc.tag_all; // 「全部」标签在最左侧：正上方是整行的筛选框，而不是斜上方的「点播」标签
        assert!(f.move_dir(Dir::Up));
        assert_eq!(f.cur, sc.filter);
    }

    #[test]
    fn sidebar_stack_walks_cleanly_up_and_down() {
        let (mut f, sc) = scene();
        // 从第一条频道行一路向上：收藏夹 → 排序 → 标签 → 筛选框
        f.cur = sc.ch0;
        assert!(f.move_dir(Dir::Up));
        assert_eq!(f.cur, sc.fav_row);
        assert!(f.move_dir(Dir::Up));
        assert_eq!(f.cur, sc.sort);
        assert!(f.move_dir(Dir::Up));
        assert_eq!(f.cur, sc.tag_all);
        assert!(f.move_dir(Dir::Up));
        assert_eq!(f.cur, sc.filter);
        // 再一路向下回到频道行
        assert!(f.move_dir(Dir::Down));
        assert_eq!(f.cur, sc.tag_all);
        assert!(f.move_dir(Dir::Down));
        assert_eq!(f.cur, sc.sort);
        assert!(f.move_dir(Dir::Down));
        assert_eq!(f.cur, sc.fav_row);
        assert!(f.move_dir(Dir::Down));
        assert_eq!(f.cur, sc.ch0);
    }

    #[test]
    fn up_from_card_goes_to_category_then_topbar() {
        let (mut f, sc) = scene();
        f.cur = sc.card;
        assert!(f.move_dir(Dir::Up));
        assert_eq!(f.cur, sc.category, "卡片正上方是分类芯片");
        assert!(f.move_dir(Dir::Up));
        assert!(f.cur <= sc.search_btn, "再向上应回到顶栏，而不是停在侧栏");
    }

    #[test]
    fn landing_helpers_skip_tabs_and_focus_primary_action() {
        let (mut f, sc) = scene();
        assert!(f.skip_tabs());
        assert_eq!(f.cur, sc.filter, "skip_tabs 落到顶栏以下的第一项（筛选框）");
        assert!(f.focus_act(|a| matches!(a, Act::PlayDetail)));
        assert_eq!(f.cur, sc.play_detail);
        assert!(!f.focus_act(|a| matches!(a, Act::Favorite)));
    }

    #[test]
    fn reanchor_follows_act_after_reorder() {
        let (mut f, sc) = scene();
        f.cur = sc.ch0;
        // 模拟测速完成后频道 1 被排到前面：把频道行的 Act 顺序对调
        let a0 = f.items[sc.ch0].act.clone();
        let a1 = f.items[sc.ch1].act.clone();
        f.items[sc.ch0].act = a1.clone();
        f.items[sc.ch1].act = a0.clone();
        assert!(f.reanchor(&a0));
        assert_eq!(f.cur, sc.ch1, "焦点应跟随原来的频道（Act），而不是原来的行号");
        assert!(!f.reanchor(&Act::NoOp));
    }

    #[test]
    fn entered_flag_marks_key_changes() {
        let mut f = Focus::new();
        f.begin("a");
        assert!(f.entered);
        f.entered = false;
        f.begin("a");
        assert!(!f.entered);
        f.begin("b");
        assert!(f.entered);
        assert_eq!(f.cur, 0);
    }

    #[test]
    fn reveal_only_on_explicit_focus_changes() {
        let (mut f, sc) = scene();
        // ① 重排锚定：只换索引，不触发滚动（否则测速重排会把滚轮浏览中的列表拉回焦点行）
        f.cur = sc.ch0;
        f.moved = false;
        f.reveal_next = false;
        let fav = f.items[sc.fav_row].act.clone();
        assert!(f.reanchor(&fav));
        assert_eq!(f.cur, sc.fav_row);
        assert!(!f.moved && !f.reveal_next, "reanchor 不应请求下一帧滚动");
        // ② 键盘移动：本帧需要把焦点滚进视野
        f.cur = sc.ch0;
        f.moved = false;
        assert!(f.move_dir(Dir::Up));
        assert!(f.moved, "按键移动当帧需要把焦点滚进视野");
        // ③ 绘制结束后落地聚焦（focus_act，如 apply_landing）：本帧只登记 reveal_next，下一帧 begin 转成 moved
        f.moved = false;
        assert!(f.focus_act(|a| matches!(a, Act::PlayDetail)));
        assert!(f.reveal_next);
        f.begin("test"); // 同一个 key：非进入页面帧，靠 reveal_next 携带
        assert!(!f.entered);
        assert!(f.moved, "落地后的下一帧应把焦点项滚进视野");
        assert!(!f.reveal_next, "reveal 只携带一帧");
        // ④ 普通帧（没有按键、没有落地）：不请求滚动，用户滚轮浏览不会被拉回
        f.moved = false;
        f.begin("test");
        assert!(!f.moved, "没有按键/落地时 moved 应为 false");
    }

    #[test]
    fn list_row_rounding_only_rounds_container_edges() {
        let f = list_row_rounding(0, 3, 12.0);
        assert_eq!((f.nw, f.ne, f.sw, f.se), (12.0, 12.0, 0.0, 0.0));
        let m = list_row_rounding(1, 3, 12.0);
        assert_eq!((m.nw, m.ne, m.sw, m.se), (0.0, 0.0, 0.0, 0.0));
        let l = list_row_rounding(2, 3, 12.0);
        assert_eq!((l.nw, l.ne, l.sw, l.se), (0.0, 0.0, 12.0, 12.0));
        let only = list_row_rounding(0, 1, 12.0);
        assert_eq!((only.nw, only.ne, only.sw, only.se), (12.0, 12.0, 12.0, 12.0));
    }

    #[test]
    fn theme_pref_roundtrip() {
        assert_eq!(ThemePref::default(), ThemePref::System);
        assert_eq!(serde_json::to_string(&ThemePref::Light).unwrap(), "\"light\"");
        let p: ThemePref = serde_json::from_str("\"dark\"").unwrap();
        assert_eq!(p, ThemePref::Dark);
        let s: ThemePref = serde_json::from_str("\"system\"").unwrap();
        assert_eq!(s, ThemePref::System);
    }

    #[test]
    fn mix_blends_between_colors() {
        let a = Color32::from_rgb(0, 100, 200);
        let b = Color32::from_rgb(100, 200, 0);
        let m = mix(a, b, 0.5);
        assert_eq!((m.r(), m.g(), m.b(), m.a()), (50, 150, 100, 255));
        assert_eq!(mix(a, b, 0.0), a);
        assert_eq!(mix(a, b, 1.0), b);
        // 超出 [0,1] 的 t 会被夹住，不会溢出
        assert_eq!(mix(a, b, 2.0), b);
        assert_eq!(mix(a, b, -1.0), a);
    }

    #[test]
    fn status_pill_stands_out_on_selected_row_in_both_themes() {
        assert_eq!(status_pill_w("当前配置"), 4.0 * 11.0 + 16.0);
        assert_eq!(status_pill_w("投屏中"), 3.0 * 11.0 + 16.0);
        assert!(status_pill_w("当前配置") > status_pill_w("投屏中"));
        for pal in [&DARK_PAL, &LIGHT_PAL] {
            let (fill, edge, tc) = status_pill_colors(pal);
            // 胶囊底色 / 描边都与选中行底色 accent_deep 有区分，描边强于底色
            assert_ne!(fill, pal.accent_deep);
            assert_ne!(edge, pal.accent_deep);
            assert_ne!(tc, fill);
            let f = |c: Color32| c.r() as i32 + c.g() as i32 + c.b() as i32;
            assert_ne!(f(fill), f(pal.accent_deep));
            assert_ne!(edge, fill);
        }
    }

    #[test]
    fn solid_primary_button_never_draws_focus_border() {
        // v0.3.59：实心主按钮（深橙 / 危险红）不画焦点环、不加边框；次按钮仍用外圈 focus_ring
        assert!(!button_focus_draws_ring(true), "实心主按钮不画焦点边框");
        assert!(button_focus_draws_ring(false), "次按钮保留统一焦点环");
        for pal in [&DARK_PAL, &LIGHT_PAL] {
            // 主按钮：焦点态底色与常态完全一致（不会出现“亮环 / 高亮块”），悬停才提亮 10%
            let normal = button_fill_colors(pal, true, false, false);
            let focused = button_fill_colors(pal, true, true, false);
            assert_eq!(focused, normal, "主按钮焦点不改变底色与文字色");
            assert_eq!(normal.0, pal.accent);
            let hovered = button_fill_colors(pal, true, false, true);
            assert_eq!(hovered.0, mix(pal.accent, Color32::WHITE, 0.10));
            assert_eq!(hovered, button_fill_colors(pal, true, true, true), "悬停 + 焦点与悬停一致");
            // 次按钮：焦点 / 悬停仍切到 card_hi
            assert_eq!(button_fill_colors(pal, false, true, false).0, pal.card_hi);
            assert_eq!(button_fill_colors(pal, false, false, true).0, pal.card_hi);
            assert_eq!(button_fill_colors(pal, false, false, false).0, pal.card);
        }
    }
}
