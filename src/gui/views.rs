//! 各页面绘制：点播（左侧频道栏 + 首页 / 收藏）/ 分类列表 / 详情 / 搜索结果 / 直播 / 设置。

use eframe::egui::{self, Align2, Color32, Pos2, Rect, Rounding, Sense, Stroke, Ui, Vec2};

use super::sites::{self, ProbeState, SiteLabel, SortMode};
use super::theme::{self, Act, Palette, ThemePref};
use super::{
    batch_card_rect, batch_ep_kind, batch_grid_cols, batch_summary_line1, batch_summary_line2,
    sources_displayed, App, BatchEpKind, DetailState, ListState, LocalGroup, Load, Route,
    SearchHit, ID_LOCAL_SEARCH, ID_SETTINGS_INPUT, ID_SITE_FILTER, SEARCH_HIST_MAX, SOURCES_CAP,
};
use crate::cms::VideoItem;

const GAP: f32 = 12.0;
/// 点播页左侧频道栏宽度
const SIDE_W: f32 = 272.0;
/// 窄窗口下的频道栏宽度
const SIDE_W_MIN: f32 = 230.0;

// ── 设置页「订阅源」卡片（当前启用订阅 + 已保存订阅源列表 + 输入条合一）──
/// 每个已保存订阅源行高（与投屏设备列表一致；统一圆角列表内无行间距）
pub(crate) const CFG_ROW_H: f32 = 44.0;
/// 订阅源列表顶（相对卡片顶：标题 14 + 摘要行）
pub(crate) const CFG_LIST_TOP: f32 = 68.0;
/// 加载订阅输入条高度
pub(crate) const CFG_INPUT_H: f32 = 44.0;
/// 列表最多展示的行数（与已保存上限一致）
pub(crate) const CFG_MAX_ROWS: usize = SOURCES_CAP;

/// 设置页「订阅源」卡片纵向布局：返回 (卡片高, 列表高, 输入条顶 y, 提示首行 y, 警告行 y)（相对卡片顶）。
/// 结构：标题 + 摘要（到 68）→ 订阅源列表（圆角容器，行高 44、行间细分隔线；空则 0）→ 12 + 输入条 44
/// → 10 + 两行提示（各 18）→ 20 + 可选警告 → 底部留白 16。
pub(crate) fn cfg_card_metrics(rows: usize, warn: bool) -> (f32, f32, f32, f32, Option<f32>) {
    let list_h = rows as f32 * CFG_ROW_H;
    let input_y = CFG_LIST_TOP + list_h + if rows > 0 { 12.0 } else { 0.0 };
    let hint_y = input_y + CFG_INPUT_H + 10.0;
    let hint2_y = hint_y + 18.0;
    let warn_y = hint2_y + 20.0;
    let card_h = hint2_y + 32.0 + if warn { 22.0 } else { 0.0 };
    (card_h, list_h, input_y, hint_y, if warn { Some(warn_y) } else { None })
}

/// 设置页「可选组件」行高（每行：文件名 + 用途 + 状态 / 进度条，右侧一个主操作按钮）
pub(crate) const COMP_ROW_H: f32 = 78.0;
/// 行区顶部（相对卡片顶：标题 14 + 说明行 42）
pub(crate) const COMP_ROWS_TOP: f32 = 66.0;
/// 底部脚注 + 按钮区高
pub(crate) const COMP_FOOT_H: f32 = 44.0;
/// 组件行右侧主操作按钮（下载 / 取消 / 重试 / 验证）
pub(crate) const COMP_BTN_W: f32 = 96.0;
pub(crate) const COMP_BTN_H: f32 = 32.0;

/// 「可选组件」卡片总高：标题/说明 66 + 两行（始终都列，未安装也显示）× 78 + 脚注 44 + 底边距 4
pub(crate) fn comp_card_h() -> f32 {
    COMP_ROWS_TOP + 2.0 * COMP_ROW_H + COMP_FOOT_H + 4.0
}

/// 第 `idx` 行（0 = ffmpeg.exe，1 = libmpv-2.dll）整行矩形（相对卡片左右各内缩 18）
pub(crate) fn comp_row_rect(card: Rect, idx: usize) -> Rect {
    Rect::from_min_size(
        Pos2::new(card.left() + 18.0, card.top() + COMP_ROWS_TOP + idx as f32 * COMP_ROW_H),
        Vec2::new(card.width() - 36.0, COMP_ROW_H),
    )
}

/// 行右侧主操作按钮（靠右缘，垂直居中于文件名 / 用途两行文字区）
pub(crate) fn comp_row_btn(row: Rect) -> Rect {
    Rect::from_min_size(
        Pos2::new(row.right() - COMP_BTN_W, row.top() + 12.0),
        Vec2::new(COMP_BTN_W, COMP_BTN_H),
    )
}

/// 底部右侧按钮组，从右往左排：最右「打开组件目录」，左边「复制下载地址」（间隔 10），均为 108×30
pub(crate) fn comp_foot_btns(card: Rect) -> (Rect, Rect) {
    let y = card.bottom() - 4.0 - 30.0;
    let open = Rect::from_min_size(Pos2::new(card.right() - 18.0 - 108.0, y), Vec2::new(108.0, 30.0));
    let copy = Rect::from_min_size(Pos2::new(open.left() - 10.0 - 108.0, y), Vec2::new(108.0, 30.0));
    (copy, open)
}

// ───────────────────────────── 小工具 ─────────────────────────────

fn text_w(s: &str, size: f32) -> f32 {
    s.chars().map(|c| if c.is_ascii() { size * 0.56 } else { size }).sum()
}

fn chip_w(label: &str, size: f32, pad: f32, min: f32, max: f32) -> f32 {
    (text_w(label, size) + pad).clamp(min, max)
}

/// 小型操作按钮（v0.3.63：详情页「批量下载」入口 28 高、批量下载弹窗工具行按钮）：
/// 高由 `rect` 决定，字号 12.5；`accent=true` 用强调色系（解析中状态）。
fn small_action_btn(
    p: &egui::Painter,
    pal: &Palette,
    rect: Rect,
    focused: bool,
    hovered: bool,
    label: &str,
    accent: bool,
) {
    let r = 8.0;
    let (fill, tc) = if accent {
        let f = if hovered || focused {
            theme::mix(pal.accent_deep, pal.accent, 0.16)
        } else {
            pal.accent_deep
        };
        (f, pal.accent_soft)
    } else if hovered || focused {
        (pal.card_hi, pal.text)
    } else {
        (pal.card, pal.btn_text)
    };
    p.rect_filled(rect, Rounding::same(r), fill);
    if !accent {
        let border = if hovered || focused {
            theme::mix(pal.line, pal.accent, 0.5)
        } else {
            pal.line
        };
        p.rect_stroke(rect, Rounding::same(r), Stroke::new(1.0, border));
    }
    if focused {
        theme::focus_ring(p, rect, r, pal.accent);
    }
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        theme::truncate(label, rect.width() - 12.0, 12.5),
        egui::FontId::proportional(12.5),
        tc,
    );
}

fn measure_wrapped(ui: &Ui, text: &str, size: f32, width: f32, max_lines: usize) -> f32 {
    if text.trim().is_empty() || width < 8.0 {
        return 0.0;
    }
    let mut job = egui::text::LayoutJob::simple(
        text.trim().to_string(),
        egui::FontId::proportional(size),
        theme::palette().text,
        width,
    );
    job.wrap.max_rows = max_lines;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    ui.painter().layout_job(job).size().y
}

const DL_INFO_POP_W: f32 = 500.0;
const DL_INFO_POP_PAD: f32 = 16.0;

/// 频道信息悬停浮窗（v0.3.60）：宽 400、内边距 14、标签列宽 40、与信息图标间距 8
const SITE_INFO_POP_W: f32 = 400.0;
const SITE_INFO_POP_PAD: f32 = 14.0;
const SITE_INFO_LABEL_W: f32 = 40.0;
const SITE_INFO_GAP: f32 = 8.0;
/// 频道行右侧「i」信息图标边长（圆形半径 11）
const CH_INFO_ICON: f32 = 24.0;

/// 下载信息悬停浮窗（v0.3.56）的内容度量：宽固定 500，高按内容（地址折行最多 3 行、保存位置最多 2 行）。
struct DlInfoPopupLayout {
    w: f32,
    h: f32,
    url_h: f32,
    raw_h: f32,
    path_h: f32,
    has_raw: bool,
}

fn dl_info_popup_layout(ui: &Ui, t: &crate::download::Task, save_path: &str) -> DlInfoPopupLayout {
    let inner = DL_INFO_POP_W - DL_INFO_POP_PAD * 2.0;
    let url = t.url.trim();
    let raw = t.raw_url.trim();
    let has_raw = !raw.is_empty() && raw != url;
    let url_h = if url.is_empty() {
        18.0
    } else {
        measure_wrapped(ui, url, 12.5, inner, 3).max(18.0)
    };
    let raw_h = if has_raw {
        measure_wrapped(ui, raw, 12.5, inner, 3).max(18.0)
    } else {
        0.0
    };
    let path_h = measure_wrapped(ui, save_path, 12.0, inner, 2).max(16.0);
    let mut h = DL_INFO_POP_PAD;
    h += 24.0 + 6.0 + url_h; // 下载地址标签行 + 地址文本
    if has_raw {
        h += 10.0 + 24.0 + 6.0 + raw_h;
    }
    h += 10.0 + 1.0 + 10.0 + 24.0 + 6.0 + path_h; // 分隔线 + 保存位置块
    h += DL_INFO_POP_PAD;
    DlInfoPopupLayout {
        w: DL_INFO_POP_W,
        h,
        url_h,
        raw_h,
        path_h,
        has_raw,
    }
}

/// 浮窗卡片矩形：紧贴信息图标左侧（右缘 = 图标左缘 − 2px）、纵向以图标居中，并夹在 `bounds` 内。
fn dl_info_popup_rect(anchor: Rect, lay: &DlInfoPopupLayout, bounds: Rect) -> Rect {
    let x1 = (anchor.left() - 2.0).max(bounds.left() + 8.0 + lay.w);
    let x0 = x1 - lay.w;
    let max_y = (bounds.bottom() - 8.0 - lay.h).max(bounds.top() + 8.0);
    let y0 = (anchor.center().y - lay.h * 0.5).clamp(bounds.top() + 8.0, max_y);
    Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(lay.w, lay.h))
}

/// 频道信息悬停浮窗矩形：紧贴信息图标右侧 `SITE_INFO_GAP`、纵向以图标居中，并夹在 `bounds` 内
/// （纯函数便于测试）。
fn site_info_popup_rect(anchor: Rect, w: f32, h: f32, bounds: Rect) -> Rect {
    let x0 = (anchor.right() + SITE_INFO_GAP)
        .min(bounds.right() - 8.0 - w)
        .max(bounds.left() + 8.0);
    let max_y = (bounds.bottom() - 8.0 - h).max(bounds.top() + 8.0);
    let y0 = (anchor.center().y - h * 0.5).clamp(bounds.top() + 8.0, max_y);
    Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(w, h))
}

/// 频道响应时间徽标：文字 + 颜色（≤300ms 绿 / ≤900ms 琥珀 / 更慢或失败 红 / 未测 灰）。
fn probe_badge(pal: &Palette, st: ProbeState) -> (String, Color32) {
    match st {
        ProbeState::Pending => ("测速中".to_string(), pal.faint),
        ProbeState::Fail => ("不可用".to_string(), pal.bad),
        ProbeState::Ok(ms) => {
            let c = if ms <= 300 {
                pal.ok
            } else if ms <= 900 {
                pal.warn
            } else {
                pal.bad
            };
            (format!("{}ms", ms), c)
        }
    }
}

/// 频道头里的响应时间描述。
fn probe_line(st: ProbeState) -> String {
    match st {
        ProbeState::Pending => "测速中…".to_string(),
        ProbeState::Fail => "响应超时".to_string(),
        ProbeState::Ok(ms) => format!("响应 {}ms", ms),
    }
}

struct Flow {
    x: f32,
    y: f32,
    row_h: f32,
    x0: f32,
    max_x: f32,
    gap: f32,
}

impl Flow {
    fn new(x0: f32, y0: f32, max_x: f32, gap: f32) -> Self {
        Self {
            x: x0,
            y: y0,
            row_h: 0.0,
            x0,
            max_x,
            gap,
        }
    }
    fn place(&mut self, w: f32, h: f32) -> Rect {
        if self.x > self.x0 && self.x + w > self.max_x {
            self.x = self.x0;
            self.y += self.row_h + self.gap;
            self.row_h = 0.0;
        }
        let r = Rect::from_min_size(Pos2::new(self.x, self.y), Vec2::new(w, h));
        self.x += w + self.gap;
        self.row_h = self.row_h.max(h);
        r
    }
    fn bottom(&self) -> f32 {
        self.y + self.row_h
    }
}

/// 在 `ui` 里切出一个以 rect 为范围的子 Ui。
fn scope(ui: &mut Ui, rect: Rect, f: impl FnOnce(&mut Ui)) {
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), f);
}

/// 点播页双栏划分：返回 (左侧频道栏, 右侧内容区)。
fn side_layout(area: Rect) -> (Rect, Rect) {
    let sw = if area.width() < 900.0 {
        SIDE_W_MIN
    } else {
        SIDE_W
    };
    let side = Rect::from_min_size(area.min, Vec2::new(sw, area.height()));
    let main = Rect::from_min_max(Pos2::new(side.right() + 12.0, area.top()), area.max);
    (side, main)
}

/// 禁用态按钮（灰底灰字，例如没有上一页 / 下一页）。
fn draw_disabled_btn(p: &egui::Painter, rect: Rect, label: &str) {
    let pal = theme::palette();
    p.rect_filled(rect, Rounding::same(theme::R_BTN), theme::mix(pal.card, pal.bg, 0.4));
    p.rect_stroke(rect, Rounding::same(theme::R_BTN), Stroke::new(1.0, theme::mix(pal.line, pal.bg, 0.4)));
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(15.0),
        pal.faint,
    );
}

impl App {
    fn section_title(&self, ui: &mut Ui, label: &str) {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
        theme::section_head(ui.painter(), Pos2::new(r.left(), r.top() + 6.0), label, 15.5);
    }

    /// 带右侧小按钮的分区标题（如「继续观看 … 清空」）。
    fn section_title_action(&mut self, ui: &mut Ui, label: &str, btn_label: &str, act: Act, id: &str) {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::hover());
        let bw = chip_w(btn_label, 12.5, 26.0, 52.0, 120.0);
        let brect = Rect::from_min_size(Pos2::new(r.right() - bw, r.top() + 3.0), Vec2::new(bw, 24.0));
        theme::section_head(ui.painter(), Pos2::new(r.left(), r.top() + 6.0), label, 15.5);
        let resp = theme::hit(ui, brect, id);
        let focused = self.focus.push(brect, act.clone());
        theme::draw_chip(ui.painter(), brect, focused, resp.hovered(), btn_label, false, 12.5);
        theme::ensure_visible(ui, brect, focused, self.focus.moved);
        if resp.clicked() {
            self.pending = Some(act);
        }
    }

    fn draw_loading_or_err(&mut self, ui: &mut Ui, load: &Load, what: &str) {
        let pal = theme::palette();
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 150.0), Sense::hover());
        let p = ui.painter().clone();
        match load {
            Load::Done => {}
            Load::Loading | Load::Idle => {
                let dots = ((self.started.elapsed().as_millis() / 420) % 4) as usize;
                let s = format!("正在加载{}{}", what, ".".repeat(dots));
                theme::text_c(&p, r.center(), &s, 16.0, pal.dim);
            }
            Load::Err(e) => {
                let msg = format!("加载{}失败：{}", what, theme::truncate(e, w - 60.0, 15.0));
                theme::text_c(&p, Pos2::new(r.center().x, r.top() + 36.0), &msg, 15.0, pal.bad);
                let btn = Rect::from_center_size(Pos2::new(r.center().x, r.top() + 96.0), Vec2::new(140.0, 42.0));
                let resp = theme::hit(ui, btn, ("retry", what));
                let focused = self.focus.push(btn, Act::Retry);
                theme::draw_button(&p, btn, focused, resp.hovered(), "重试", true);
                if resp.clicked() {
                    self.pending = Some(Act::Retry);
                }
            }
        }
    }

    // ───────────── 卡片 ─────────────

    fn draw_item_card(
        &mut self,
        ui: &Ui,
        rect: Rect,
        focused: bool,
        hovered: bool,
        it: &VideoItem,
        site_badge: &str,
        referer: &str,
    ) {
        let pal = theme::palette();
        let p = ui.painter().clone();
        if !focused {
            theme::soft_shadow(&p, rect, theme::R_CARD);
        }
        let hi = focused || hovered;
        theme::panel_box(&p, rect, if hi { pal.card_hi } else { pal.card }, focused, theme::R_CARD);
        if !focused {
            let border = if hovered {
                theme::mix(pal.line, pal.accent, 0.5)
            } else {
                pal.line
            };
            p.rect_stroke(rect, Rounding::same(theme::R_CARD), Stroke::new(1.0, border));
        }
        let inner_w = rect.width() - 12.0;
        let poster = Rect::from_min_size(
            Pos2::new(rect.left() + 6.0, rect.top() + 6.0),
            Vec2::new(inner_w, rect.height() - 56.0),
        );
        self.ensure_image(&it.pic, referer);
        let tex = self.tex(&it.pic).cloned();
        theme::draw_poster(&p, poster, tex.as_ref(), &it.name);

        if !it.remarks.is_empty() {
            let rm = crate::util::short(&it.remarks, 10);
            theme::tag(&p, Pos2::new(poster.right() - 4.0, poster.top() + 6.0), &rm, 11.0, pal.tag_fg);
        }
        if !site_badge.is_empty() {
            theme::tag_left(&p, Pos2::new(poster.left() + 4.0, poster.top() + 6.0), site_badge, 11.0, pal.tag_fg);
        }

        let title = theme::truncate(&it.name, inner_w, 14.0);
        theme::text(
            &p,
            Pos2::new(rect.left() + 6.0, poster.bottom() + 7.0),
            &title,
            14.0,
            if hi { pal.text } else { pal.card_title },
        );
        let sub = if !it.year.is_empty() && !it.type_name.is_empty() {
            format!("{} · {}", it.type_name, it.year)
        } else if !it.type_name.is_empty() {
            it.type_name.clone()
        } else if !it.year.is_empty() {
            it.year.clone()
        } else {
            it.remarks.clone()
        };
        let sub = theme::truncate(&sub, inner_w, 11.5);
        theme::text(
            &p,
            Pos2::new(rect.left() + 6.0, poster.bottom() + 27.0),
            &sub,
            11.5,
            pal.dim,
        );
    }

    /// 通用的视频卡片网格（按可用宽度自适应列数）。
    fn item_grid(
        &mut self,
        ui: &mut Ui,
        items: &[VideoItem],
        site_key: &str,
        site_name: &str,
        referer: &str,
        badge: bool,
    ) {
        if items.is_empty() {
            return;
        }
        let avail = ui.available_width();
        let target_w = 168.0;
        let cols = (((avail + GAP) / (target_w + GAP)).floor() as usize).max(1);
        let cw = ((avail - GAP * (cols - 1) as f32) / cols as f32).floor().max(110.0);
        let poster_h = (cw * 1.36).round();
        let card_h = poster_h + 52.0;
        let badge_txt = crate::util::short(site_name, 8);
        for row in items.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                ui.spacing_mut().item_spacing.y = 8.0;
                for it in row {
                    let act = Act::OpenDetail {
                        site: site_key.to_string(),
                        id: it.id.clone(),
                    };
                    let (rect, resp, focused) =
                        theme::focus_cell(ui, &mut self.focus, Vec2::new(cw, card_h), act.clone());
                    let hovered = resp.hovered();
                    if resp.clicked() {
                        self.pending = Some(act);
                    }
                    theme::ensure_visible(ui, rect, focused, self.focus.moved);
                    let b = if badge { badge_txt.as_str() } else { "" };
                    self.draw_item_card(ui, rect, focused, hovered, it, b, referer);
                }
            });
        }
    }

    fn hit_grid(&mut self, ui: &mut Ui, hits: &[SearchHit]) {
        if hits.is_empty() {
            return;
        }
        let avail = ui.available_width();
        let target_w = 168.0;
        let cols = (((avail + GAP) / (target_w + GAP)).floor() as usize).max(1);
        let cw = ((avail - GAP * (cols - 1) as f32) / cols as f32).floor().max(110.0);
        let poster_h = (cw * 1.36).round();
        let card_h = poster_h + 52.0;
        for row in hits.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                ui.spacing_mut().item_spacing.y = 8.0;
                for h in row {
                    let act = Act::OpenDetail {
                        site: h.site_key.clone(),
                        id: h.item.id.clone(),
                    };
                    let (rect, resp, focused) =
                        theme::focus_cell(ui, &mut self.focus, Vec2::new(cw, card_h), act.clone());
                    let hovered = resp.hovered();
                    if resp.clicked() {
                        self.pending = Some(act);
                    }
                    theme::ensure_visible(ui, rect, focused, self.focus.moved);
                    let referer = self
                        .sites
                        .iter()
                        .find(|s| s.key == h.site_key)
                        .map(|s| crate::util::origin_of(&s.api))
                        .unwrap_or_default();
                    let badge = crate::util::short(&h.site_name, 8);
                    let item = h.item.clone();
                    self.draw_item_card(ui, rect, focused, hovered, &item, &badge, &referer);
                }
            });
        }
    }

    // ───────────── 点播左侧频道栏 ─────────────

    /// 左侧栏外框 + 标题 + 筛选框 + 标签筛选 + 排序 / 测速状态 + 频道列表。
    fn draw_channel_side(&mut self, ui: &mut Ui, rect: Rect) {
        let pal = theme::palette();
        let p = ui.painter().clone();
        theme::soft_shadow(&p, rect, theme::R_PANEL);
        theme::panel_box(&p, rect, pal.panel, false, theme::R_PANEL);
        p.rect_stroke(rect, Rounding::same(theme::R_PANEL), Stroke::new(1.0, pal.line));

        let inner = rect.shrink2(Vec2::new(12.0, 11.0));
        let x0 = inner.left();
        let w = inner.width();
        let mut y = inner.top();

        // 标题行（筛选生效时显示 “匹配数 / 总数”）
        let total_sites = self.sites.len();
        let matched = sites::channel_order(
            &self.sites,
            &self.site_labels,
            &self.site_probe,
            &self.site_filter,
            &self.site_tag,
            self.site_sort,
        )
        .len();
        let count_txt = if matched == total_sites {
            format!("{} 个", total_sites)
        } else {
            format!("{} / {} 个", matched, total_sites)
        };
        theme::section_head(&p, Pos2::new(x0, y + 1.0), "点播频道", 15.5);
        p.text(
            Pos2::new(x0 + w - 2.0, y + 5.0),
            Align2::RIGHT_TOP,
            count_txt,
            egui::FontId::proportional(12.5),
            pal.dim,
        );
        y += 30.0;

        // 文本筛选框（左侧带放大镜图标）
        let filter_rect = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 34.0));
        theme::icon_search(&p, Pos2::new(filter_rect.left() + 16.0, filter_rect.center().y), 13.0, pal.dim);
        let fid = egui::Id::new(ID_SITE_FILTER);
        let resp = ui.put(
            filter_rect,
            egui::TextEdit::singleline(&mut self.site_filter)
                .id(fid)
                .hint_text("筛选频道（名称 / 标签）")
                .font(egui::FontId::proportional(13.0))
                .vertical_align(egui::Align::Center)
                .margin(egui::Margin {
                    left: 31.0,
                    right: 8.0,
                    top: 7.0,
                    bottom: 7.0,
                }),
        );
        if resp.has_focus() {
            theme::focus_ring(&p, filter_rect, theme::R_CHIP, pal.accent);
        }
        let ffoc = self.focus.push(filter_rect, Act::FocusSiteFilter);
        if ffoc && !resp.has_focus() {
            theme::focus_ring(&p, filter_rect, theme::R_CHIP, pal.accent);
        }
        y += 34.0 + 8.0;

        // 标签筛选（单行横向滚动）
        let tags = sites::tags_of(&self.site_labels);
        let tag_row = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w, 26.0));
        let cur_tag = self.site_tag.clone();
        let moved = self.focus.moved;
        scope(ui, tag_row, |ui| {
            egui::ScrollArea::horizontal()
                .id_salt("rb_site_tags")
                .auto_shrink([false, false])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);
                        let mut items: Vec<(String, String)> = vec![("全部".to_string(), String::new())];
                        for t in tags.iter() {
                            items.push((t.clone(), t.clone()));
                        }
                        for (label, tag) in items {
                            let w = chip_w(&label, 12.5, 24.0, 42.0, 132.0);
                            let act = Act::PickSiteTag(tag.clone());
                            let (r, resp, focused) =
                                theme::focus_cell(ui, &mut self.focus, Vec2::new(w, 26.0), act.clone());
                            if resp.clicked() {
                                self.pending = Some(act);
                            }
                            theme::draw_chip(ui.painter(), r, focused, resp.hovered(), &label, tag == cur_tag, 12.5);
                            theme::ensure_visible(ui, r, focused, moved);
                        }
                    });
                });
        });
        y += 26.0 + 8.0;

        // 排序切换 + 测速进度
        let sort_label = match self.site_sort {
            SortMode::Latency => "排序：响应时间 ↑",
            SortMode::Default => "排序：默认顺序",
        };
        let srect = Rect::from_min_size(Pos2::new(x0, y), Vec2::new(138.0, 28.0));
        let sresp = theme::hit(ui, srect, "rb_site_sort");
        let sfoc = self.focus.push(srect, Act::ToggleSiteSort);
        theme::draw_chip(&p, srect, sfoc, sresp.hovered(), sort_label, self.site_sort == SortMode::Latency, 12.5);
        if sresp.clicked() {
            self.pending = Some(Act::ToggleSiteSort);
        }
        let (done, ok, _fail) = self.probe_counts();
        let total = self.sites.len();
        let ptxt = if total > 0 && done >= total {
            format!("测速完成 {} 可用", ok)
        } else {
            format!("测速中 {}/{}", done, total)
        };
        p.text(
            Pos2::new(x0 + w - 2.0, srect.center().y),
            Align2::RIGHT_CENTER,
            &ptxt,
            egui::FontId::proportional(11.5),
            pal.faint,
        );
        y += 28.0 + 8.0;

        // 频道列表
        let list_rect = Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x0 + w, inner.bottom()));
        if list_rect.height() > 20.0 {
            self.draw_channel_list(ui, list_rect);
        }
    }

    fn draw_channel_list(&mut self, ui: &mut Ui, rect: Rect) {
        let pal = theme::palette();
        let order = sites::channel_order(
            &self.sites,
            &self.site_labels,
            &self.site_probe,
            &self.site_filter,
            &self.site_tag,
            self.site_sort,
        );
        let show_fav = self.site_filter.trim().is_empty() && self.site_tag.is_empty();
        let moved = self.focus.moved;
        let entered = self.focus.entered;
        scope(ui, rect, |ui| {
            egui::ScrollArea::vertical()
                // 筛选词 / 标签 / 排序变化时换一个滚动状态：列表回到顶部，不会停在旧偏移处
                .id_salt((
                    "rb_site_list",
                    self.site_filter.trim().to_lowercase(),
                    self.site_tag.clone(),
                    self.site_sort == SortMode::Latency,
                ))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(0.0, 5.0);
                    if show_fav {
                        let act = Act::Go(Route::Fav);
                        let (r, resp, focused) = theme::focus_cell(
                            ui,
                            &mut self.focus,
                            Vec2::new(ui.available_width(), 40.0),
                            act.clone(),
                        );
                        let hovered = resp.hovered();
                        if resp.clicked() {
                            self.pending = Some(act);
                        }
                        let active = self.route == Route::Fav;
                        theme::ensure_visible(ui, r, focused || (active && entered), moved || entered);
                        self.draw_fav_row(ui, r, focused, hovered, active);
                    }
                    if order.is_empty() {
                        let w = ui.available_width();
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 108.0), Sense::hover());
                        ui.painter().text(
                            Pos2::new(r.center().x, r.top() + 10.0),
                            Align2::CENTER_TOP,
                            "没有匹配的频道",
                            egui::FontId::proportional(13.5),
                            pal.dim,
                        );
                        let btn = Rect::from_center_size(
                            Pos2::new(r.center().x, r.top() + 64.0),
                            Vec2::new(144.0f32.min(w), 36.0),
                        );
                        let resp = theme::hit(ui, btn, "rb_clear_filter");
                        let f = self.focus.push(btn, Act::ClearSiteFilter);
                        theme::draw_button(ui.painter(), btn, f, resp.hovered(), "清空筛选条件", false);
                        theme::ensure_visible(ui, btn, f, moved || entered);
                        if resp.clicked() {
                            self.pending = Some(Act::ClearSiteFilter);
                        }
                    }
                    for i in order {
                        let key = self.sites[i].key.clone();
                        let probe = self.site_probe_of(&key);
                        let label = self.site_labels.get(i).cloned().unwrap_or_default();
                        let act = Act::PickSite(i);
                        let (r, resp, focused) = theme::focus_cell(
                            ui,
                            &mut self.focus,
                            Vec2::new(ui.available_width(), 48.0),
                            act.clone(),
                        );
                        let hovered = resp.hovered();
                        let clicked = resp.clicked();
                        let active = i == self.site_idx && self.route == Route::Home;
                        theme::ensure_visible(ui, r, focused || (active && entered), moved || entered);
                        // 悬停在「i」信息图标上时只弹出信息浮窗，不算点选该频道
                        if let Some(anchor) =
                            self.draw_channel_row(ui, r, focused, hovered, active, &label, probe, i)
                        {
                            self.draw_site_info_popup(ui, anchor, i, probe);
                        } else if clicked {
                            self.pending = Some(act);
                        }
                    }
                });
        });
    }

    fn draw_fav_row(&self, ui: &Ui, r: Rect, focused: bool, hovered: bool, active: bool) {
        let pal = theme::palette();
        let p = ui.painter();
        let radius = theme::R_CHIP;
        if active {
            p.rect_filled(r, Rounding::same(radius), pal.accent_deep);
            p.rect_filled(
                Rect::from_min_size(Pos2::new(r.left() + 1.0, r.center().y - 10.0), Vec2::new(3.0, 20.0)),
                Rounding::same(1.5),
                pal.accent,
            );
        } else if focused || hovered {
            p.rect_filled(r, Rounding::same(radius), pal.card_hi);
        }
        if focused {
            theme::focus_ring(&p, r, radius, pal.accent);
        }
        p.text(
            Pos2::new(r.left() + 28.0, r.center().y),
            Align2::CENTER_CENTER,
            "★",
            egui::FontId::proportional(17.0),
            pal.accent,
        );
        let tc = if active {
            pal.accent_soft
        } else if focused || hovered {
            pal.text
        } else {
            pal.chip_text
        };
        p.text(
            Pos2::new(r.left() + 64.0, r.center().y),
            Align2::LEFT_CENTER,
            "收藏夹",
            egui::FontId::proportional(14.0),
            tc,
        );
        p.text(
            Pos2::new(r.right() - 10.0, r.center().y),
            Align2::RIGHT_CENTER,
            format!("{} 部", self.native.favs.len()),
            egui::FontId::proportional(11.5),
            pal.dim,
        );
    }

    /// 频道行；若鼠标悬停在行右侧的「i」信息图标上，返回图标矩形（调用方据此画频道信息浮窗）。
    #[allow(clippy::too_many_arguments)]
    fn draw_channel_row(
        &self,
        ui: &mut Ui,
        r: Rect,
        focused: bool,
        hovered: bool,
        active: bool,
        label: &SiteLabel,
        probe: ProbeState,
        idx: usize,
    ) -> Option<Rect> {
        let pal = theme::palette();
        let p = ui.painter().clone();
        let radius = theme::R_CHIP;
        // 右侧「i」信息图标（悬停显示频道信息浮层）
        let info_r = Rect::from_min_size(
            Pos2::new(
                r.right() - 8.0 - CH_INFO_ICON,
                r.center().y - CH_INFO_ICON * 0.5,
            ),
            Vec2::new(CH_INFO_ICON, CH_INFO_ICON),
        );
        let info_resp = ui.interact(info_r, ui.id().with(("site_info", idx)), Sense::hover());
        // 用 contains_pointer 而不是 hovered：整行是点击控件，点按当帧 egui 的 `hovered` 只保留被点击的那个控件
        // （图标会短暂变 false → 点「i」会被当成点选频道切台）；contains_pointer 只看指针是否在图标上，点按时也为真
        let info_hot = info_resp.contains_pointer();
        // 鼠标停在信息图标上时整行仍保持悬停高亮
        let hi = focused || hovered || info_hot;
        if active {
            p.rect_filled(r, Rounding::same(radius), pal.accent_deep);
            // 当前频道：左侧强调竖条，一眼可辨
            p.rect_filled(
                Rect::from_min_size(Pos2::new(r.left() + 1.0, r.center().y - 11.0), Vec2::new(3.0, 22.0)),
                Rounding::same(1.5),
                pal.accent,
            );
        } else if hi {
            p.rect_filled(r, Rounding::same(radius), pal.card_hi);
        }
        if focused {
            theme::focus_ring(&p, r, radius, pal.accent);
        }
        // 左：状态圆点 + 响应时间
        let (badge, bcol) = probe_badge(&pal, probe);
        p.circle_filled(Pos2::new(r.left() + 20.0, r.center().y), 3.0, bcol);
        p.text(
            Pos2::new(r.left() + 28.0, r.center().y),
            Align2::LEFT_CENTER,
            &badge,
            egui::FontId::proportional(11.5),
            bcol,
        );
        // 右：名称（+ 标签），右侧给「i」信息图标留位
        let tx = r.left() + 78.0;
        let tw = (r.width() - 78.0 - 10.0 - CH_INFO_ICON - 8.0).max(40.0);
        let tc = if active {
            pal.accent_soft
        } else if hi {
            pal.text
        } else {
            pal.chip_text
        };
        let name = theme::truncate(&label.name, tw, 14.0);
        if label.tag.is_empty() {
            p.text(
                Pos2::new(tx, r.center().y),
                Align2::LEFT_CENTER,
                &name,
                egui::FontId::proportional(14.0),
                tc,
            );
        } else {
            p.text(
                Pos2::new(tx, r.top() + 7.0),
                Align2::LEFT_TOP,
                &name,
                egui::FontId::proportional(14.0),
                tc,
            );
            let tag = theme::truncate(&format!("#{}", sites::clean_tag(&label.tag)), tw, 11.0);
            p.text(
                Pos2::new(tx, r.top() + 27.0),
                Align2::LEFT_TOP,
                &tag,
                egui::FontId::proportional(11.0),
                if active { pal.accent_soft } else { pal.dim },
            );
        }
        // 右侧「i」信息图标：常态细描边，悬停时强调色描边 + 强调字色
        let ic_line = if info_hot {
            pal.accent
        } else if active {
            theme::mix(pal.accent_deep, pal.accent, 0.55)
        } else if hi {
            theme::mix(pal.line, pal.accent, 0.35)
        } else {
            pal.line
        };
        let ic_glyph = if info_hot || active { pal.accent_soft } else { pal.dim };
        theme::icon_info(
            &p,
            info_r.center(),
            CH_INFO_ICON * 0.5 - 1.0,
            Color32::TRANSPARENT,
            ic_line,
            ic_glyph,
        );
        if info_hot {
            Some(info_r)
        } else {
            None
        }
    }

    /// 频道信息悬停浮窗：鼠标悬停在频道行右侧「i」图标上时显示，整合原设置页频道列表的信息——
    /// 名称 / 标签、是否支持及原因、实测响应、接口地址、分组、搜索能力（只读，不拦截点击）。
    fn draw_site_info_popup(&self, ui: &Ui, anchor: Rect, idx: usize, probe: ProbeState) {
        let Some(s) = self.sites.get(idx) else { return };
        let pal = theme::palette();
        let disp = sites::split_site_name(&s.name);
        let tag = sites::clean_tag(&disp.tag);
        let has_tag = !tag.is_empty();
        let inner = SITE_INFO_POP_W - SITE_INFO_POP_PAD * 2.0;
        let val_w = (inner - SITE_INFO_LABEL_W).max(80.0);
        let api_h = measure_wrapped(ui, &s.api, 12.0, val_w, 2).max(18.0);
        let title_h = 20.0;
        let tag_h = if has_tag { 18.0 } else { 0.0 };
        let row_h = 18.0;
        let row_gap = 4.0;
        // pad + 标题 + 标签 + 6 + 状态 + 响应 + 接口（折行）+ 分组 + 搜索 + pad
        let h = SITE_INFO_POP_PAD
            + title_h
            + tag_h
            + 6.0
            + (row_h + row_gap) * 2.0
            + api_h
            + row_gap
            + (row_h + row_gap)
            + row_h
            + SITE_INFO_POP_PAD;
        let ctx = ui.ctx().clone();
        let screen = ctx.screen_rect();
        let bounds = Rect::from_min_max(
            Pos2::new(screen.left(), screen.top() + theme::TOP_H),
            Pos2::new(screen.right(), screen.bottom()),
        );
        let card = site_info_popup_rect(anchor, SITE_INFO_POP_W, h, bounds);
        let ox = card.left() + SITE_INFO_POP_PAD;
        egui::Area::new(egui::Id::new("rb_site_info_popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(card.min)
            .movable(false)
            .show(&ctx, |ui| {
                ui.set_clip_rect(ctx.screen_rect());
                let p = ui.painter().clone();
                let _ = ui.allocate_exact_size(card.size(), Sense::hover());
                theme::float_shadow(&p, card, theme::R_CARD);
                theme::panel_box(&p, card, pal.panel, false, theme::R_CARD);
                p.rect_stroke(card, Rounding::same(theme::R_CARD), Stroke::new(1.0, pal.line));
                let mut y = card.top() + SITE_INFO_POP_PAD;
                // 标题：频道显示名 + 标签
                p.text(
                    Pos2::new(ox, y),
                    Align2::LEFT_TOP,
                    &theme::truncate(&disp.name, inner, 14.5),
                    egui::FontId::proportional(14.5),
                    pal.text,
                );
                y += title_h;
                if has_tag {
                    p.text(
                        Pos2::new(ox, y),
                        Align2::LEFT_TOP,
                        &format!("#{}", tag),
                        egui::FontId::proportional(11.5),
                        pal.accent_soft,
                    );
                    y += tag_h;
                }
                y += 6.0;
                let label_font = egui::FontId::proportional(12.0);
                let val_font = egui::FontId::proportional(12.5);
                let vx = ox + SITE_INFO_LABEL_W;
                // 状态
                let (st_txt, st_col) = if s.supported {
                    ("可用".to_string(), pal.ok)
                } else if !s.reason.trim().is_empty() {
                    (format!("暂不支持：{}", s.reason.trim()), pal.bad)
                } else {
                    (format!("暂不支持（类型 {}）", s.api), pal.bad)
                };
                p.text(Pos2::new(ox, y + 1.0), Align2::LEFT_TOP, "状态", label_font.clone(), pal.dim);
                p.text(
                    Pos2::new(vx, y),
                    Align2::LEFT_TOP,
                    &theme::truncate(&st_txt, val_w, 12.5),
                    val_font.clone(),
                    st_col,
                );
                y += row_h + row_gap;
                // 实测响应
                let (lat_txt, lat_col) = if s.supported {
                    probe_badge(&pal, probe)
                } else {
                    ("—".to_string(), pal.faint)
                };
                p.text(Pos2::new(ox, y + 1.0), Align2::LEFT_TOP, "响应", label_font.clone(), pal.dim);
                p.text(Pos2::new(vx, y), Align2::LEFT_TOP, &lat_txt, val_font.clone(), lat_col);
                y += row_h + row_gap;
                // 接口地址（长地址折行最多 2 行）
                p.text(Pos2::new(ox, y + 1.0), Align2::LEFT_TOP, "接口", label_font.clone(), pal.dim);
                theme::wrapped(
                    &p,
                    Rect::from_min_size(Pos2::new(vx, y), Vec2::new(val_w, api_h)),
                    &s.api,
                    12.0,
                    if s.supported { pal.text } else { pal.dim },
                    2,
                );
                y += api_h + row_gap;
                // 分组
                let group = if s.group.trim().is_empty() { "—" } else { s.group.trim() };
                p.text(Pos2::new(ox, y + 1.0), Align2::LEFT_TOP, "分组", label_font.clone(), pal.dim);
                p.text(
                    Pos2::new(vx, y),
                    Align2::LEFT_TOP,
                    &theme::truncate(group, val_w, 12.5),
                    val_font.clone(),
                    pal.text,
                );
                y += row_h + row_gap;
                // 搜索能力
                let search_txt = if s.searchable {
                    if s.quick_search {
                        "支持（可直接输入搜索）"
                    } else {
                        "支持"
                    }
                } else {
                    "不支持"
                };
                p.text(Pos2::new(ox, y + 1.0), Align2::LEFT_TOP, "搜索", label_font, pal.dim);
                p.text(
                    Pos2::new(vx, y),
                    Align2::LEFT_TOP,
                    search_txt,
                    val_font,
                    if s.searchable { pal.text } else { pal.dim },
                );
            });
    }

    // ───────────── 点播首页 ─────────────

    pub fn view_home(&mut self, ui: &mut Ui, rect: Rect) {
        let pal = theme::palette();
        let area = rect.shrink2(Vec2::new(16.0, 10.0));
        // 每帧重新统计鼠标悬停的历史卡片（供 Delete 键删除）
        self.hover_hist = None;
        if self.sites.is_empty() {
            // 没有任何可用频道：整页引导去设置
            let card = Rect::from_center_size(area.center(), Vec2::new(600.0, 236.0));
            let p = ui.painter().clone();
            theme::soft_shadow(&p, card, theme::R_PANEL);
            theme::panel_box(&p, card, pal.panel, false, theme::R_PANEL);
            p.rect_stroke(card, Rounding::same(theme::R_PANEL), Stroke::new(1.0, pal.line));
            theme::text_c(
                &p,
                Pos2::new(card.center().x, card.top() + 58.0),
                "当前订阅源里没有可用的点播频道",
                20.0,
                pal.text,
            );
            theme::text_c(
                &p,
                Pos2::new(card.center().x, card.top() + 96.0),
                "在「设置」里粘贴 TVBox 订阅地址或苹果 CMS 接口地址即可开始使用",
                14.0,
                pal.dim,
            );
            let btn = Rect::from_center_size(Pos2::new(card.center().x, card.bottom() - 54.0), Vec2::new(210.0, 46.0));
            let resp = theme::hit(ui, btn, "go_settings");
            let focused = self.focus.push(btn, Act::Go(Route::Settings));
            theme::draw_button(&p, btn, focused, resp.hovered(), "去设置添加订阅", true);
            if resp.clicked() {
                self.pending = Some(Act::Go(Route::Settings));
            }
            return;
        }

        let (side, main) = side_layout(area);
        self.draw_channel_side(ui, side);

        scope(ui, main, |ui| {
            let pal = theme::palette();
            let p = ui.painter().clone();

            // 频道头：名称 + 标签 / 响应时间 + 刷新
            let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::hover());
            let btn = Rect::from_min_size(Pos2::new(head.right() - 78.0, head.top() + 4.0), Vec2::new(78.0, 34.0));
            let bresp = theme::hit(ui, btn, "rb_home_refresh");
            let bfoc = self.focus.push(btn, Act::ReloadHome);
            theme::draw_button(&p, btn, bfoc, bresp.hovered(), "刷新", false);
            if bresp.clicked() {
                self.pending = Some(Act::ReloadHome);
            }

            let label = self.site_labels.get(self.site_idx).cloned().unwrap_or_default();
            let key = self.current_site().map(|s| s.key).unwrap_or_default();
            let probe = self.site_probe_of(&key);
            let mut parts: Vec<String> = Vec::new();
            if !label.tag.is_empty() {
                parts.push(format!("#{}", sites::clean_tag(&label.tag)));
            }
            parts.push(probe_line(probe));
            let info = parts.join(" · ");
            p.text(
                Pos2::new(head.right() - 78.0 - 14.0, head.center().y),
                Align2::RIGHT_CENTER,
                &theme::truncate(&info, 230.0, 12.5),
                egui::FontId::proportional(12.5),
                pal.dim,
            );
            let title_w = (head.width() - 78.0 - 14.0 - 230.0 - 8.0).max(120.0);
            p.text(
                Pos2::new(head.left(), head.top() + 6.0),
                Align2::LEFT_TOP,
                &theme::truncate(&label.name, title_w, 20.0),
                egui::FontId::proportional(20.0),
                pal.text,
            );

            let referer = self
                .sites
                .get(self.site_idx)
                .map(|s| crate::util::origin_of(&s.api))
                .unwrap_or_default();
            let site_key = key.clone();
            let site_name = label.name.clone();
            let max_h = ui.available_height();

            egui::ScrollArea::vertical()
                .id_salt(("home_scroll", self.site_idx))
                .max_height(max_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    match self.home_load.clone() {
                        Load::Idle | Load::Loading => {
                            self.draw_loading_or_err(ui, &Load::Loading, "首页");
                            return;
                        }
                        Load::Err(e) => {
                            self.draw_loading_or_err(ui, &Load::Err(e), "首页");
                            return;
                        }
                        Load::Done => {}
                    }
                    let Some(home) = self.home.clone() else { return };

                    // 继续观看（支持逐条删除 + 清空）
                    let hist: Vec<_> = self.native.history.iter().take(10).cloned().collect();
                    if !hist.is_empty() {
                        self.section_title_action(ui, "继续观看", "清空", Act::ClearHistory, "hist_clear");
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(12.0, 10.0);
                            for h in hist.iter() {
                                let act = Act::OpenDetail {
                                    site: h.site.clone(),
                                    id: h.id.clone(),
                                };
                                let (rect, resp, focused) = theme::focus_cell(
                                    ui,
                                    &mut self.focus,
                                    Vec2::new(246.0, 106.0),
                                    act.clone(),
                                );
                                let hovered = resp.hovered();
                                if hovered {
                                    self.hover_hist = Some((h.site.clone(), h.id.clone()));
                                }
                                // 卡片右上角的删除按钮（悬停变红）
                                let del_r = Rect::from_min_size(
                                    Pos2::new(rect.right() - 28.0, rect.top() + 7.0),
                                    Vec2::new(22.0, 22.0),
                                );
                                let dresp = theme::hit(ui, del_r, ("hist_del", h.site.as_str(), h.id.as_str()))
                                    .on_hover_text("删除这条观看记录（选中卡片按 Delete 也可删除）");
                                if dresp.clicked() {
                                    self.pending = Some(Act::RemoveHistory {
                                        site: h.site.clone(),
                                        id: h.id.clone(),
                                    });
                                } else if resp.clicked() {
                                    self.pending = Some(act);
                                }
                                theme::ensure_visible(ui, rect, focused, self.focus.moved);
                                let p = ui.painter().clone();
                                if !focused {
                                    theme::soft_shadow(&p, rect, theme::R_CARD);
                                }
                                let hi = focused || hovered;
                                theme::panel_box(
                                    &p,
                                    rect,
                                    if hi { pal.card_hi } else { pal.card },
                                    focused,
                                    theme::R_CARD,
                                );
                                if !focused {
                                    let border = if hovered {
                                        theme::mix(pal.line, pal.accent, 0.5)
                                    } else {
                                        pal.line
                                    };
                                    p.rect_stroke(rect, Rounding::same(theme::R_CARD), Stroke::new(1.0, border));
                                }
                                let poster = Rect::from_min_size(
                                    Pos2::new(rect.left() + 8.0, rect.top() + 10.0),
                                    Vec2::new(58.0, 86.0),
                                );
                                let h_referer = self
                                    .sites
                                    .iter()
                                    .find(|s| s.key == h.site)
                                    .map(|s| crate::util::origin_of(&s.api))
                                    .unwrap_or_default();
                                self.ensure_image(&h.pic, &h_referer);
                                let tex = self.tex(&h.pic).cloned();
                                theme::draw_poster(&p, poster, tex.as_ref(), &h.name);
                                let tx = poster.right() + 10.0;
                                let tw = (rect.right() - 10.0 - tx).max(40.0);
                                let name = theme::truncate(&h.name, tw, 14.5);
                                theme::text(&p, Pos2::new(tx, rect.top() + 16.0), &name, 14.5, pal.text);
                                // 有播放进度记录时顺带显示上次看到的位置（v0.3.14）
                                let resumed = super::resume_key_for(&h.site, &h.id, h.ep_idx)
                                    .and_then(|k| self.native.resume.get(&k).map(|r| r.pos))
                                    .filter(|p| *p >= 1.0);
                                let sub = match resumed {
                                    Some(p) => format!(
                                        "看到第 {} 集 {} · 点击继续",
                                        h.ep_idx + 1,
                                        super::player::fmt_time(p)
                                    ),
                                    None => format!("看到第 {} 集 · 点击继续", h.ep_idx + 1),
                                };
                                theme::text(
                                    &p,
                                    Pos2::new(tx, rect.top() + 42.0),
                                    &theme::truncate(&sub, tw, 12.0),
                                    12.0,
                                    pal.dim,
                                );
                                // 删除按钮图标
                                let dc = del_r.center();
                                let dhov = dresp.hovered();
                                p.circle_filled(
                                    dc,
                                    11.0,
                                    if dhov {
                                        pal.bad
                                    } else {
                                        theme::mix(pal.card, pal.text, 0.10)
                                    },
                                );
                                theme::icon_close(
                                    &p,
                                    dc,
                                    10.0,
                                    if dhov { Color32::WHITE } else { pal.dim },
                                );
                            }
                        });
                        ui.add_space(2.0);
                    }

                    // 分类
                    if !home.categories.is_empty() {
                        self.section_title(ui, "分类");
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                            for c in home.categories.iter() {
                                let w = chip_w(&c.name, 14.5, 34.0, 92.0, 200.0);
                                let act = Act::PickCategory {
                                    tid: c.id.clone(),
                                    name: c.name.clone(),
                                };
                                let (rect, resp, focused) = theme::focus_cell(
                                    ui,
                                    &mut self.focus,
                                    Vec2::new(w, 40.0),
                                    act.clone(),
                                );
                                theme::draw_chip(ui.painter(), rect, focused, resp.hovered(), &c.name, false, 14.5);
                                theme::ensure_visible(ui, rect, focused, self.focus.moved);
                                if resp.clicked() {
                                    self.pending = Some(act);
                                }
                            }
                        });
                    }

                    // 推荐（部分站点首页直接返回影片）
                    if !home.items.is_empty() {
                        self.section_title(ui, "推荐");
                        self.item_grid(ui, &home.items, &site_key, &site_name, &referer, false);
                    }

                    if home.categories.is_empty() && home.items.is_empty() {
                        let w = ui.available_width();
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 120.0), Sense::hover());
                        theme::text_c(
                            ui.painter(),
                            r.center(),
                            "这个站点没有返回任何内容，试试左侧其他频道",
                            15.0,
                            pal.dim,
                        );
                    }
                    ui.add_space(14.0);
                });
        });
    }

    // ───────────── 收藏（点播子视图，保留左侧频道栏） ─────────────

    pub fn view_fav(&mut self, ui: &mut Ui, rect: Rect) {
        let area = rect.shrink2(Vec2::new(16.0, 10.0));
        let main = if self.sites.is_empty() {
            area
        } else {
            let (side, main) = side_layout(area);
            self.draw_channel_side(ui, side);
            main
        };
        scope(ui, main, |ui| {
            let pal = theme::palette();
            let p = ui.painter().clone();
            let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::hover());
            let title = format!("我的收藏（{}）", self.native.favs.len());
            p.text(
                Pos2::new(head.left(), head.top() + 6.0),
                Align2::LEFT_TOP,
                &title,
                egui::FontId::proportional(20.0),
                pal.text,
            );
            if !self.native.favs.is_empty() {
                p.text(
                    Pos2::new(head.right(), head.center().y),
                    Align2::RIGHT_CENTER,
                    "选中后按 Delete 可移除",
                    egui::FontId::proportional(12.5),
                    pal.dim,
                );
            }
            if self.native.favs.is_empty() {
                let avail = ui.available_rect_before_wrap();
                let card = Rect::from_center_size(avail.center(), Vec2::new(580.0f32.min(avail.width()), 156.0));
                theme::soft_shadow(&p, card, theme::R_PANEL);
                theme::panel_box(&p, card, pal.panel, false, theme::R_PANEL);
                p.rect_stroke(card, Rounding::same(theme::R_PANEL), Stroke::new(1.0, pal.line));
                theme::text_c(
                    &p,
                    Pos2::new(card.center().x, card.center().y - 20.0),
                    "还没有收藏",
                    18.0,
                    pal.text,
                );
                theme::text_c(
                    &p,
                    Pos2::new(card.center().x, card.center().y + 18.0),
                    "在影片详情页点「☆ 收藏」即可加入；选中后按 Delete 可移除",
                    13.5,
                    pal.dim,
                );
                return;
            }
            let hits: Vec<SearchHit> = self
                .native
                .favs
                .iter()
                .map(|f| SearchHit {
                    site_key: f.site.clone(),
                    site_name: self
                        .sites
                        .iter()
                        .find(|s| s.key == f.site)
                        .map(|s| self.site_labels.get(self.sites.iter().position(|x| x.key == s.key).unwrap_or(0)).map(|l| l.name.clone()).unwrap_or_else(|| s.name.clone()))
                        .unwrap_or_else(|| f.site.clone()),
                    item: VideoItem {
                        id: f.id.clone(),
                        name: f.name.clone(),
                        pic: f.pic.clone(),
                        remarks: f.remarks.clone(),
                        year: String::new(),
                        type_name: String::new(),
                        score: String::new(),
                    },
                })
                .collect();
            let max_h = ui.available_height();
            egui::ScrollArea::vertical()
                .id_salt("fav_scroll")
                .max_height(max_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    self.hit_grid(ui, &hits);
                    ui.add_space(12.0);
                });
        });
    }

    // ───────────── 分类列表 ─────────────

    pub fn view_list(&mut self, ui: &mut Ui, rect: Rect) {
        let pal = theme::palette();
        let area = rect.shrink2(Vec2::new(16.0, 10.0));
        scope(ui, area, |ui| {
            let Some(st): Option<ListState> = self.list.clone() else {
                return;
            };
            let referer = self
                .sites
                .iter()
                .find(|s| s.key == st.site_key)
                .map(|s| crate::util::origin_of(&s.api))
                .unwrap_or_default();

            // 头部：返回 + 标题
            let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::hover());
            let p = ui.painter().clone();
            let back = Rect::from_min_size(head.min, Vec2::new(82.0, 36.0));
            let resp = theme::hit(ui, back, "list_back");
            let focused = self.focus.push(back, Act::Back);
            theme::draw_button(&p, back, focused, resp.hovered(), "‹ 返回", false);
            if resp.clicked() {
                self.pending = Some(Act::Back);
            }
            let title = format!("{}  ·  {}", st.name, st.site_name);
            theme::text(
                &p,
                Pos2::new(back.right() + 14.0, head.top() + 5.0),
                &theme::truncate(&title, head.width() - 120.0, 19.0),
                19.0,
                pal.text,
            );

            let footer_h = 54.0;
            let scroll_h = (ui.available_height() - footer_h).max(120.0);
            egui::ScrollArea::vertical()
                .id_salt(("list_scroll", st.site_key.clone(), st.tid.clone(), st.pg))
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    match st.load.clone() {
                        Load::Idle | Load::Loading => {
                            self.draw_loading_or_err(ui, &Load::Loading, "列表");
                            return;
                        }
                        Load::Err(e) => {
                            self.draw_loading_or_err(ui, &Load::Err(e), "列表");
                            return;
                        }
                        Load::Done => {}
                    }
                    let Some(data) = st.data.as_ref() else { return };
                    if data.items.is_empty() {
                        let w = ui.available_width();
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 120.0), Sense::hover());
                        theme::text_c(ui.painter(), r.center(), "这一页没有内容", 15.0, pal.dim);
                    } else {
                        self.item_grid(ui, &data.items, &st.site_key, &st.site_name, &referer, false);
                    }
                    ui.add_space(12.0);
                });

            // 分页
            let (foot, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), footer_h), Sense::hover());
            let pc = st.data.as_ref().map(|d| d.pagecount).unwrap_or(0);
            let pg = st.pg;
            let total_w = 420.0_f32.min(foot.width() - 20.0);
            let x0 = foot.center().x - total_w / 2.0;
            let prev_r = Rect::from_min_size(Pos2::new(x0, foot.top() + 6.0), Vec2::new(120.0, 40.0));
            let next_r = Rect::from_min_size(Pos2::new(x0 + total_w - 120.0, foot.top() + 6.0), Vec2::new(120.0, 40.0));
            let p = ui.painter().clone();
            if pg > 1 {
                let r = theme::hit(ui, prev_r, "pg_prev");
                let f = self.focus.push(prev_r, Act::ListPage(pg - 1));
                theme::draw_button(&p, prev_r, f, r.hovered(), "‹ 上一页", false);
                if r.clicked() {
                    self.pending = Some(Act::ListPage(pg - 1));
                }
            } else {
                draw_disabled_btn(&p, prev_r, "‹ 上一页");
            }
            let has_next = if pc > 0 { pg < pc } else { st.data.as_ref().map(|d| !d.items.is_empty()).unwrap_or(false) };
            if has_next {
                let r = theme::hit(ui, next_r, "pg_next");
                let f = self.focus.push(next_r, Act::ListPage(pg + 1));
                theme::draw_button(&p, next_r, f, r.hovered(), "下一页 ›", false);
                if r.clicked() {
                    self.pending = Some(Act::ListPage(pg + 1));
                }
            } else {
                draw_disabled_btn(&p, next_r, "下一页 ›");
            }
            let label = if pc > 0 {
                format!("第 {} / {} 页", pg, pc)
            } else {
                format!("第 {} 页", pg)
            };
            theme::text_c(&p, foot.center(), &label, 14.0, pal.dim);
        });
    }

    // ───────────── 详情 ─────────────

    pub fn view_detail(&mut self, ui: &mut Ui, rect: Rect) {
        let pal = theme::palette();
        let area = rect.shrink2(Vec2::new(16.0, 10.0));
        scope(ui, area, |ui| {
            let Some(st): Option<DetailState> = self.detail.clone() else {
                return;
            };
            // v0.3.63：批量下载弹窗打开时，底层详情页不登记焦点项（键盘焦点不穿透）
            let popup_open = st.batch_popup.is_some();
            // 头部：返回
            let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::hover());
            let p = ui.painter().clone();
            let back = Rect::from_min_size(head.min, Vec2::new(82.0, 36.0));
            let resp = theme::hit(ui, back, "detail_back");
            let focused = if popup_open { false } else { self.focus.push(back, Act::Back) };
            theme::draw_button(&p, back, focused, resp.hovered(), "‹ 返回", false);
            if resp.clicked() {
                self.pending = Some(Act::Back);
            }
            match st.load.clone() {
                Load::Idle | Load::Loading => {
                    let l = Load::Loading;
                    self.draw_loading_or_err(ui, &l, "详情");
                    return;
                }
                Load::Err(e) => {
                    self.draw_loading_or_err(ui, &Load::Err(e), "详情");
                    return;
                }
                Load::Done => {}
            }
            let Some(data) = st.data.clone() else { return };
            let batch_progress = self.batch_active_for_current();

            let referer = self
                .sites
                .iter()
                .find(|s| s.key == st.site_key)
                .map(|s| crate::util::origin_of(&s.api))
                .unwrap_or_default();

            egui::ScrollArea::vertical()
                .id_salt(("detail_scroll", st.site_key.clone(), st.id.clone()))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let w = ui.available_width();
                    let origin = ui.cursor().min;
                    let poster = Rect::from_min_size(origin + Vec2::new(0.0, 2.0), Vec2::new(196.0, 286.0));
                    let rx0 = poster.right() + 26.0;
                    let rw = (w - rx0 + origin.x - 12.0).max(220.0);
                    let mut y = origin.y;
                    let mut chips: Vec<(Rect, Act, String, bool)> = Vec::new();
                    let mut buttons: Vec<(Rect, Act, String, bool)> = Vec::new();
                    let mut line_label: Option<Rect> = None;
                    let mut ep_label: Option<Rect> = None;
                    let mut ep_badges: Vec<(Rect, Color32)> = Vec::new();

                    let title_rect = Rect::from_min_size(Pos2::new(rx0, y), Vec2::new(rw, 38.0));
                    y += 44.0;
                    let meta = {
                        let mut parts: Vec<String> = Vec::new();
                        if !data.type_name.is_empty() {
                            parts.push(data.type_name.clone());
                        }
                        if !data.year.is_empty() {
                            parts.push(data.year.clone());
                        }
                        if !data.area.is_empty() {
                            parts.push(data.area.clone());
                        }
                        if !data.lang.is_empty() {
                            parts.push(data.lang.clone());
                        }
                        if !data.remarks.is_empty() {
                            parts.push(data.remarks.clone());
                        }
                        if !data.score.is_empty() && data.score != "0.0" && data.score != "0" {
                            parts.push(format!("评分 {}", data.score));
                        }
                        parts.join(" · ")
                    };
                    let meta_rect = Rect::from_min_size(Pos2::new(rx0, y), Vec2::new(rw, 20.0));
                    y += 26.0;
                    let content_h = measure_wrapped(ui, &data.content, 14.0, rw, 5);
                    let content_rect = Rect::from_min_size(Pos2::new(rx0, y), Vec2::new(rw, content_h.max(18.0)));
                    y += content_h + 14.0;

                    // 线路
                    if data.sources.len() > 1 {
                        line_label = Some(Rect::from_min_size(Pos2::new(rx0, y), Vec2::new(rw, 20.0)));
                        y += 26.0;
                        let mut f = Flow::new(rx0, y, rx0 + rw, 8.0);
                        for (i, s) in data.sources.iter().enumerate() {
                            let label = format!("{} · {}", s.name, s.episodes.len());
                            let cw = chip_w(&label, 14.0, 30.0, 72.0, 220.0);
                            let r = f.place(cw, 38.0);
                            chips.push((r, Act::DetailSource(i), label, i == st.src_idx));
                        }
                        y = f.bottom() + 12.0;
                    }
                    // 剧集
                    let eps = data
                        .sources
                        .get(st.src_idx)
                        .map(|s| s.episodes.clone())
                        .unwrap_or_default();
                    let ep_label_rect = Rect::from_min_size(Pos2::new(rx0, y), Vec2::new(rw, 20.0));
                    ep_label = Some(ep_label_rect);
                    y += 26.0;
                    {
                        let mut f = Flow::new(rx0, y, rx0 + rw, 8.0);
                        for (i, e) in eps.iter().enumerate().take(600) {
                            let label = format!("{}{}", if i == st.ep_idx { "▶ " } else { "" }, e.name);
                            let r = f.place(94.0, 38.0);
                            chips.push((r, Act::DetailEp(i), label, i == st.ep_idx));
                            // 下载状态角标（v0.3.63）：绿=已完成 / 黄=下载中·合并中·排队 / 红=失败或解析失败
                            let badge = match self.dl.hint(&e.url, i, "") {
                                Some(h) => match h.state {
                                    crate::download::DlState::Done => Some(pal.ok),
                                    crate::download::DlState::Failed => Some(pal.bad),
                                    crate::download::DlState::Running
                                    | crate::download::DlState::Merging
                                    | crate::download::DlState::Queued => Some(pal.warn),
                                    crate::download::DlState::Paused => Some(pal.dim),
                                },
                                None if st.batch_failed.contains(&(st.src_idx, i)) => Some(pal.bad),
                                None => None,
                            };
                            if let Some(c) = badge {
                                ep_badges.push((r, c));
                            }
                        }
                        y = f.bottom() + 16.0;
                    }
                    // 批量下载入口（多集：剧集标题行右侧；解析中变「⟳ 解析中 3/12」，点击停止）
                    let ep_entry: Option<(Rect, String, bool)> = if eps.len() >= 2 {
                        let (label, parsing) = match batch_progress {
                            Some((p, t)) => (format!("⟳ 解析中 {}/{}", p, t), true),
                            None => ("批量下载".to_string(), false),
                        };
                        let bw = if parsing {
                            (text_w(&label, 12.5) + 26.0).max(104.0)
                        } else {
                            104.0
                        };
                        Some((
                            Rect::from_min_size(
                                Pos2::new(rx0 + rw - bw, ep_label_rect.top() - 4.0),
                                Vec2::new(bw, 28.0),
                            ),
                            label,
                            parsing,
                        ))
                    } else {
                        None
                    };
                    // 按钮
                    let play_r = Rect::from_min_size(Pos2::new(rx0, y), Vec2::new(180.0, 48.0));
                    let faved = self.is_fav(&st.site_key, &st.id);
                    let fav_r = Rect::from_min_size(Pos2::new(rx0 + 194.0, y), Vec2::new(152.0, 48.0));
                    y += 48.0 + 14.0;
                    buttons.push((play_r, Act::PlayDetail, "▶ 立即播放".to_string(), true));
                    buttons.push((
                        fav_r,
                        Act::Favorite,
                        if faved { "★ 已收藏".to_string() } else { "☆ 收藏".to_string() },
                        false,
                    ));
                    // 单集影片：「收藏」右侧加「下载」按钮（直接解析并加入队列，不弹窗）
                    if eps.len() == 1 {
                        buttons.push((
                            Rect::from_min_size(Pos2::new(fav_r.right() + 14.0, play_r.top()), Vec2::new(112.0, 48.0)),
                            Act::BatchDlSingle,
                            "下载".to_string(),
                            false,
                        ));
                    }

                    let total_h = y.max(poster.bottom() + 16.0) - origin.y;
                    let _ = ui.allocate_exact_size(Vec2::new(w, total_h), Sense::hover());
                    let p = ui.painter().clone();

                    // 封面
                    self.ensure_image(&data.pic, &referer);
                    let tex = self.tex(&data.pic).cloned();
                    theme::soft_shadow(&p, poster, 10.0);
                    theme::draw_poster(&p, poster, tex.as_ref(), &data.name);

                    // 标题 / 元信息 / 简介
                    let t = theme::truncate(&data.name, rw, 26.0);
                    p.text(
                        title_rect.min,
                        egui::Align2::LEFT_TOP,
                        t,
                        egui::FontId::proportional(26.0),
                        pal.text,
                    );
                    p.text(
                        meta_rect.min,
                        egui::Align2::LEFT_TOP,
                        theme::truncate(&meta, rw, 13.5),
                        egui::FontId::proportional(13.5),
                        pal.dim,
                    );
                    theme::wrapped(&p, content_rect, &data.content, 14.0, pal.content, 5);

                    // 小标题：强调竖条 + 文字
                    let draw_label = |r: Rect, s: &str| {
                        p.rect_filled(
                            Rect::from_min_size(Pos2::new(r.left(), r.top() + 2.0), Vec2::new(3.0, 14.0)),
                            Rounding::same(1.5),
                            pal.accent,
                        );
                        p.text(
                            Pos2::new(r.left() + 10.0, r.top()),
                            egui::Align2::LEFT_TOP,
                            s,
                            egui::FontId::proportional(13.5),
                            pal.text,
                        );
                    };
                    if let Some(r) = line_label {
                        draw_label(r, "线路");
                    }
                    if let Some(r) = ep_label {
                        draw_label(r, "剧集");
                    }

                    // 线路 / 剧集 chips
                    for (i, (r, act, label, active)) in chips.iter().enumerate() {
                        let resp = theme::hit(ui, *r, ("chip", i));
                        let f = if popup_open { false } else { self.focus.push(*r, act.clone()) };
                        theme::draw_chip(&p, *r, f, resp.hovered(), label, *active, 14.0);
                        theme::ensure_visible(ui, *r, f, self.focus.moved);
                        if resp.clicked() {
                            self.pending = Some(act.clone());
                        }
                    }
                    // 剧集下载状态角标
                    for (r, c) in &ep_badges {
                        p.circle_filled(Pos2::new(r.right() - 7.0, r.top() + 7.0), 3.0, *c);
                    }
                    // 批量下载入口（右上角）
                    if let Some((r, label, parsing)) = &ep_entry {
                        let resp = theme::hit(ui, *r, "detail_batch_entry");
                        let f = if popup_open {
                            false
                        } else {
                            self.focus.push(*r, Act::BatchDlEntry)
                        };
                        small_action_btn(&p, &pal, *r, f, resp.hovered(), label, *parsing);
                        theme::ensure_visible(ui, *r, f, self.focus.moved);
                        if resp.clicked() {
                            self.pending = Some(Act::BatchDlEntry);
                        }
                    }
                    // 按钮
                    for (i, (r, act, label, primary)) in buttons.iter().enumerate() {
                        let resp = theme::hit(ui, *r, ("dbtn", i));
                        let f = if popup_open { false } else { self.focus.push(*r, act.clone()) };
                        let hov = resp.hovered();
                        // 已收藏状态用激活色
                        if !*primary && label.starts_with('★') {
                            let fill = if hov {
                                theme::mix(pal.accent_deep, pal.accent, 0.14)
                            } else {
                                pal.accent_deep
                            };
                            p.rect_filled(*r, Rounding::same(theme::R_BTN), fill);
                            p.text(
                                r.center(),
                                egui::Align2::CENTER_CENTER,
                                label,
                                egui::FontId::proportional(15.0),
                                pal.accent_soft,
                            );
                            if f {
                                theme::focus_ring(&p, *r, theme::R_BTN, pal.accent);
                            }
                        } else {
                            theme::draw_button(&p, *r, f, hov, label, *primary);
                        }
                        theme::ensure_visible(ui, *r, f, self.focus.moved);
                        if resp.clicked() {
                            self.pending = Some(act.clone());
                        }
                    }
                    ui.add_space(16.0);
                });
        });
        // v0.3.63：批量下载选集弹窗（覆盖整页 + 遮罩；点击遮罩不关闭）
        if self
            .detail
            .as_ref()
            .map(|d| d.batch_popup.is_some())
            .unwrap_or(false)
        {
            self.draw_batch_dl_popup(ui, rect);
        }
    }

    /// 批量下载选集弹窗（v0.3.63）：遮罩 + 居中卡片（头部 / 工具行 / 剧集网格 / 底栏）
    fn draw_batch_dl_popup(&mut self, ui: &mut Ui, full: Rect) {
        let pal = theme::palette();
        let Some(st) = self.detail.clone() else { return };
        let Some(popup) = st.batch_popup.clone() else { return };
        let Some(data) = st.data.clone() else { return };
        let Some(src) = data.sources.get(st.src_idx).cloned() else { return };
        let eps = src.episodes;
        let p = ui.painter().clone();

        // 遮罩：吃掉全部点击（点遮罩不关闭）
        let _mask = theme::hit(ui, full, "batch_dl_mask");
        p.rect_filled(full, Rounding::ZERO, pal.overlay);
        let card = batch_card_rect(full);
        let _card_hit = theme::hit(ui, card, "batch_dl_card");
        theme::float_shadow(&p, card, theme::R_PANEL);
        theme::panel_box(&p, card, pal.panel, false, theme::R_PANEL);
        p.rect_stroke(card, Rounding::same(theme::R_PANEL), Stroke::new(1.0, pal.line));

        // ── 头部：标题 + 副标题 + 关闭 ×
        p.text(
            Pos2::new(card.left() + 22.0, card.top() + 18.0),
            Align2::LEFT_TOP,
            "批量下载",
            egui::FontId::proportional(17.0),
            pal.text,
        );
        let sub = format!(
            "{} · {} · {} 集",
            data.name,
            if src.name.trim().is_empty() { "默认线路" } else { src.name.trim() },
            eps.len()
        );
        p.text(
            Pos2::new(card.left() + 22.0, card.top() + 44.0),
            Align2::LEFT_TOP,
            theme::truncate(&sub, card.width() - 88.0, 12.5),
            egui::FontId::proportional(12.5),
            pal.dim,
        );
        let close_r = Rect::from_min_size(
            Pos2::new(card.right() - 18.0 - 30.0, card.top() + 14.0),
            Vec2::new(30.0, 30.0),
        );
        let resp_close = theme::hit(ui, close_r, "batch_dl_close");
        let f_close = self.focus.push(close_r, Act::BatchDlClose);
        if resp_close.hovered() || f_close {
            p.rect_filled(close_r, Rounding::same(8.0), pal.card_hi);
        }
        theme::icon_close(
            &p,
            close_r.center(),
            13.0,
            if resp_close.hovered() || f_close { pal.text } else { pal.dim },
        );
        if f_close {
            theme::focus_ring(&p, close_r, 8.0, pal.accent);
        }
        if resp_close.clicked() {
            self.pending = Some(Act::BatchDlClose);
        }

        // ── 各剧集格状态（实时来自下载管理器 + 本会话解析失败标记）
        let mut kinds: Vec<BatchEpKind> = Vec::with_capacity(eps.len());
        for (i, e) in eps.iter().enumerate() {
            let h = self.dl.hint(&e.url, i, "");
            let failed = st.batch_failed.contains(&(st.src_idx, i));
            kinds.push(batch_ep_kind(h.as_ref(), failed));
        }
        let sel_count = popup
            .sel
            .iter()
            .filter(|i| kinds.get(**i).map(|k| k.selectable()).unwrap_or(false))
            .count();
        let mut retry_n = 0usize;
        let mut reparse_n = 0usize;
        for i in &popup.sel {
            match kinds.get(*i) {
                Some(BatchEpKind::Retry) => retry_n += 1,
                Some(BatchEpKind::ParseFailed) => reparse_n += 1,
                _ => {}
            }
        }

        // ── 工具行：全选 / 仅未下载 / 清空 + 右侧「已选 N / M 集」
        let ty = card.top() + 76.0;
        let th = 30.0;
        let mut tx = card.left() + 22.0;
        for (label, act) in [
            ("全选", Act::BatchDlSelectAll),
            ("仅未下载", Act::BatchDlSelectUndownloaded),
            ("清空", Act::BatchDlClear),
        ] {
            let w = (text_w(label, 12.5) + 24.0).max(56.0);
            let r = Rect::from_min_size(Pos2::new(tx, ty), Vec2::new(w, th));
            tx += w + 8.0;
            let resp = theme::hit(ui, r, ("batch_tool", label));
            let f = self.focus.push(r, act.clone());
            small_action_btn(&p, &pal, r, f, resp.hovered(), label, false);
            if resp.clicked() {
                self.pending = Some(act);
            }
        }
        let count_txt = format!("已选 {} / {} 集", sel_count, eps.len());
        p.text(
            Pos2::new(card.right() - 22.0, ty + th * 0.5),
            Align2::RIGHT_CENTER,
            count_txt,
            egui::FontId::proportional(12.5),
            if sel_count > 0 { pal.text } else { pal.dim },
        );

        // ── 底栏：左侧两行摘要 + 右侧 取消 / 开始下载
        let footer_h = 78.0;
        let footer_top = card.bottom() - footer_h;
        let bh = 34.0;
        let start_w = 136.0;
        let cancel_w = 92.0;
        let btn_y = footer_top + (footer_h - bh) * 0.5;
        let start_r = Rect::from_min_size(
            Pos2::new(card.right() - 22.0 - start_w, btn_y),
            Vec2::new(start_w, bh),
        );
        let cancel_r = Rect::from_min_size(
            Pos2::new(start_r.left() - 10.0 - cancel_w, btn_y),
            Vec2::new(cancel_w, bh),
        );
        let max_txt_w = (cancel_r.left() - 12.0 - (card.left() + 22.0)).max(80.0);
        let line1 = batch_summary_line1(sel_count);
        p.text(
            Pos2::new(card.left() + 22.0, footer_top + 15.0),
            Align2::LEFT_TOP,
            theme::truncate(&line1, max_txt_w, 13.0),
            egui::FontId::proportional(13.0),
            pal.dim,
        );
        if let Some(line2) = batch_summary_line2(retry_n, reparse_n) {
            p.text(
                Pos2::new(card.left() + 22.0, footer_top + 37.0),
                Align2::LEFT_TOP,
                theme::truncate(&line2, max_txt_w, 11.5),
                egui::FontId::proportional(11.5),
                pal.faint,
            );
        }
        let resp_cancel = theme::hit(ui, cancel_r, "batch_dl_cancel");
        let f_cancel = self.focus.push(cancel_r, Act::BatchDlClose);
        theme::draw_button(&p, cancel_r, f_cancel, resp_cancel.hovered(), "取消", false);
        if resp_cancel.clicked() {
            self.pending = Some(Act::BatchDlClose);
        }
        let start_label = format!("开始下载（{}）", sel_count);
        if sel_count > 0 {
            let resp_start = theme::hit(ui, start_r, "batch_dl_start");
            let f_start = self.focus.push(start_r, Act::BatchDlStart);
            theme::draw_button(&p, start_r, f_start, resp_start.hovered(), &start_label, true);
            if resp_start.clicked() {
                self.pending = Some(Act::BatchDlStart);
            }
        } else {
            // N = 0：置灰、不可点、移出焦点链
            p.rect_filled(
                start_r,
                Rounding::same(theme::R_BTN),
                theme::mix(pal.panel, pal.card_hi, 0.45),
            );
            p.text(
                start_r.center(),
                Align2::CENTER_CENTER,
                &start_label,
                egui::FontId::proportional(15.0),
                pal.faint,
            );
        }

        // ── 剧集网格（独立滚动；窄卡片自动减列）
        let grid_rect = Rect::from_min_max(
            Pos2::new(card.left() + 22.0, ty + th + 12.0),
            Pos2::new(card.right() - 22.0, footer_top - 8.0),
        );
        if eps.is_empty() {
            p.text(
                grid_rect.center(),
                Align2::CENTER_CENTER,
                "该线路没有剧集",
                egui::FontId::proportional(13.0),
                pal.dim,
            );
            return;
        }
        let cols = batch_grid_cols(card.width());
        let gap = 8.0;
        let cell_h = 44.0;
        let rows = (eps.len() + cols - 1) / cols;
        scope(ui, grid_rect, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("batch_dl_grid", st.site_key.clone(), st.id.clone(), st.src_idx))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let cw = ((ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32).max(40.0);
                    let total_h = rows as f32 * cell_h + (rows.saturating_sub(1)) as f32 * gap;
                    let (area, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), total_h), Sense::hover());
                    let origin = area.min;
                    let p2 = ui.painter().clone();
                    for i in 0..eps.len() {
                        let col = i % cols;
                        let row = i / cols;
                        let r = Rect::from_min_size(
                            Pos2::new(
                                origin.x + col as f32 * (cw + gap),
                                origin.y + row as f32 * (cell_h + gap),
                            ),
                            Vec2::new(cw, cell_h),
                        );
                        let kind = kinds[i];
                        let rad = Rounding::same(10.0);
                        let (sub, sub_col, bar_col): (Option<String>, Color32, Color32) = match kind {
                            BatchEpKind::Free => (None, pal.dim, pal.dim),
                            BatchEpKind::Retry => (Some("失败·可重试".to_string()), pal.bad, pal.bad),
                            BatchEpKind::ParseFailed => {
                                (Some("上次解析失败".to_string()), pal.bad, pal.bad)
                            }
                            BatchEpKind::Done => (Some("已完成".to_string()), pal.ok, pal.ok),
                            BatchEpKind::Busy(state, pct) => match state {
                                crate::download::DlState::Running
                                | crate::download::DlState::Merging => {
                                    let s = match pct {
                                        Some(x) => format!("下载中 {}%", x),
                                        None => "下载中".to_string(),
                                    };
                                    (Some(s), pal.warn, pal.warn)
                                }
                                crate::download::DlState::Queued => {
                                    (Some("排队中".to_string()), pal.dim, pal.dim)
                                }
                                crate::download::DlState::Paused => {
                                    (Some("已暂停".to_string()), pal.dim, pal.dim)
                                }
                                _ => (None, pal.dim, pal.dim),
                            },
                        };
                        let name = &eps[i].name;
                        if kind.selectable() {
                            let sel = popup.sel.contains(&i);
                            let resp = theme::hit(ui, r, ("bcell", i));
                            let focused = self.focus.push(r, Act::BatchDlClick { idx: i, shift: false });
                            let hov = resp.hovered();
                            let fill = if sel {
                                if hov || focused {
                                    theme::mix(pal.accent_deep, pal.accent, 0.16)
                                } else {
                                    pal.accent_deep
                                }
                            } else if hov || focused {
                                pal.card_hi
                            } else {
                                pal.card
                            };
                            p2.rect_filled(r, rad, fill);
                            if !sel {
                                let border = if hov || focused {
                                    theme::mix(pal.line, pal.accent, 0.55)
                                } else {
                                    pal.line
                                };
                                p2.rect_stroke(r, rad, Stroke::new(1.0, border));
                            }
                            if focused {
                                theme::focus_ring(&p2, r, 10.0, pal.accent);
                            }
                            // 复选框
                            let cb = Rect::from_center_size(
                                Pos2::new(r.left() + 18.0, r.center().y),
                                Vec2::new(16.0, 16.0),
                            );
                            if sel {
                                p2.rect_filled(cb, Rounding::same(4.0), pal.accent);
                                theme::icon_check(&p2, cb.center(), 11.0, pal.accent_text);
                            } else {
                                let edge = if hov || focused { pal.accent } else { pal.dim };
                                p2.rect_stroke(cb, Rounding::same(4.0), Stroke::new(1.4, edge));
                            }
                            let nx = cb.right() + 8.0;
                            let max_w = (r.right() - 8.0 - nx).max(10.0);
                            let name_col = if sel { pal.accent_soft } else { pal.text };
                            if let Some(s) = &sub {
                                p2.text(
                                    Pos2::new(nx, r.top() + 6.0),
                                    Align2::LEFT_TOP,
                                    theme::truncate(name, max_w, 13.0),
                                    egui::FontId::proportional(13.0),
                                    name_col,
                                );
                                p2.text(
                                    Pos2::new(nx, r.bottom() - 6.0),
                                    Align2::LEFT_BOTTOM,
                                    theme::truncate(s, max_w, 10.0),
                                    egui::FontId::proportional(10.0),
                                    sub_col,
                                );
                            } else {
                                p2.text(
                                    Pos2::new(nx, r.center().y),
                                    Align2::LEFT_CENTER,
                                    theme::truncate(name, max_w, 13.0),
                                    egui::FontId::proportional(13.0),
                                    name_col,
                                );
                            }
                            if resp.clicked() {
                                let shift = ui.input(|inp| inp.modifiers.shift);
                                self.pending = Some(Act::BatchDlClick { idx: i, shift });
                            }
                            theme::ensure_visible(ui, r, focused, self.focus.moved);
                        } else {
                            // 置灰不可选：左侧状态竖条 + 集名 + 副标签
                            p2.rect_filled(r, rad, theme::mix(pal.panel, pal.card, 0.55));
                            p2.rect_stroke(r, rad, Stroke::new(1.0, pal.line));
                            let bar = Rect::from_center_size(
                                Pos2::new(r.left() + 12.0, r.center().y),
                                Vec2::new(4.0, 22.0),
                            );
                            p2.rect_filled(bar, Rounding::same(2.0), bar_col);
                            let nx = bar.right() + 10.0;
                            let max_w = (r.right() - 8.0 - nx).max(10.0);
                            if let Some(s) = &sub {
                                p2.text(
                                    Pos2::new(nx, r.top() + 6.0),
                                    Align2::LEFT_TOP,
                                    theme::truncate(name, max_w, 13.0),
                                    egui::FontId::proportional(13.0),
                                    pal.dim,
                                );
                                p2.text(
                                    Pos2::new(nx, r.bottom() - 6.0),
                                    Align2::LEFT_BOTTOM,
                                    theme::truncate(s, max_w, 10.0),
                                    egui::FontId::proportional(10.0),
                                    sub_col,
                                );
                            } else {
                                p2.text(
                                    Pos2::new(nx, r.center().y),
                                    Align2::LEFT_CENTER,
                                    theme::truncate(name, max_w, 13.0),
                                    egui::FontId::proportional(13.0),
                                    pal.dim,
                                );
                            }
                        }
                    }
                });
        });
    }

    // ───────────── 搜索结果（由顶部搜索框触发） ─────────────

    pub fn view_search(&mut self, ui: &mut Ui, rect: Rect) {
        let pal = theme::palette();
        let area = rect.shrink2(Vec2::new(16.0, 10.0));
        scope(ui, area, |ui| {
            // 头部：返回 + 标题 + 状态
            let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::hover());
            let p = ui.painter().clone();
            let back = Rect::from_min_size(head.min, Vec2::new(82.0, 36.0));
            let resp = theme::hit(ui, back, "search_back");
            let f = self.focus.push(back, Act::Back);
            theme::draw_button(&p, back, f, resp.hovered(), "‹ 返回", false);
            if resp.clicked() {
                self.pending = Some(Act::Back);
            }

            let wd = self.search.wd.trim().to_string();
            let title = if self.search.loading || self.search.done {
                format!("搜索「{}」", theme::truncate(&wd, 300.0, 20.0))
            } else {
                "搜索".to_string()
            };
            p.text(
                Pos2::new(back.right() + 14.0, head.top() + 5.0),
                Align2::LEFT_TOP,
                &title,
                egui::FontId::proportional(20.0),
                pal.text,
            );

            let stat = if self.sites.is_empty() {
                "当前订阅源没有可用站点，请先到「设置」加载订阅源".to_string()
            } else if self.search.loading {
                format!(
                    "正在搜索 {}/{} 个站点 · 已找到 {} 条",
                    self.search.finished,
                    self.search.total,
                    self.search.hits.len()
                )
            } else if self.search.done && !self.search.error.is_empty() && self.search.hits.is_empty() {
                self.search.error.clone()
            } else if self.search.done {
                let sites_n = self
                    .search
                    .hits
                    .iter()
                    .map(|h| h.site_key.as_str())
                    .collect::<std::collections::BTreeSet<_>>()
                    .len();
                format!("共找到 {} 条结果（来自 {} 个站点）", self.search.hits.len(), sites_n)
            } else {
                "在顶部搜索框输入片名，按回车开始聚合搜索".to_string()
            };
            let err = self.search.done && self.search.hits.is_empty() && !self.search.error.is_empty();
            p.text(
                Pos2::new(head.right(), head.center().y),
                Align2::RIGHT_CENTER,
                &theme::truncate(&stat, head.width() - 360.0, 13.0),
                egui::FontId::proportional(13.0),
                if err { pal.bad } else { pal.dim },
            );

            if self.sites.is_empty() {
                return;
            }

            let hits = self.search.hits.clone();
            let hist: Vec<String> = self.native.search_hist.iter().take(SEARCH_HIST_MAX).cloned().collect();
            let loading = self.search.loading;
            let done = self.search.done;
            let finished = self.search.finished;
            let total = self.search.total;
            let max_h = ui.available_height();
            egui::ScrollArea::vertical()
                .id_salt("search_scroll")
                .max_height(max_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if loading {
                        if hits.is_empty() {
                            let w = ui.available_width();
                            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 120.0), Sense::hover());
                            let dots = ((self.started.elapsed().as_millis() / 420) % 4) as usize;
                            theme::text_c(
                                ui.painter(),
                                r.center(),
                                &format!(
                                    "正在搜索全部站点{}（{}/{}）",
                                    ".".repeat(dots),
                                    finished,
                                    total
                                ),
                                15.0,
                                pal.dim,
                            );
                        } else {
                            // 已到先显示：边搜边看结果
                            self.hit_grid(ui, &hits);
                            ui.add_space(10.0);
                            let w = ui.available_width();
                            let (r, _) = ui.allocate_exact_size(Vec2::new(w, 28.0), Sense::hover());
                            theme::text_c(
                                ui.painter(),
                                r.center(),
                                &format!("仍在搜索剩余站点… 已完成 {}/{}", finished, total),
                                12.5,
                                pal.faint,
                            );
                            ui.add_space(10.0);
                        }
                        return;
                    }
                    if !hits.is_empty() {
                        self.hit_grid(ui, &hits);
                        ui.add_space(12.0);
                        return;
                    }
                    // 尚未搜索（或没有结果）：显示最近搜索 + 引导
                    if !hist.is_empty() {
                        self.section_title_action(ui, "最近搜索", "清空", Act::ClearSearchHistory, "search_hist_clear");
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                            for s in hist.iter() {
                                let w = chip_w(s, 13.5, 30.0, 64.0, 180.0);
                                let act = Act::UseSearchHistory(s.clone());
                                let (r, resp, focused) =
                                    theme::focus_cell(ui, &mut self.focus, Vec2::new(w, 34.0), act.clone());
                                theme::draw_chip(ui.painter(), r, focused, resp.hovered(), s, false, 13.5);
                                theme::ensure_visible(ui, r, focused, self.focus.moved);
                                let resp = resp.on_hover_text("点击搜索 · 右键删除这条搜索记录");
                                if resp.secondary_clicked() {
                                    self.pending = Some(Act::RemoveSearchHistory(s.clone()));
                                } else if resp.clicked() {
                                    self.pending = Some(act);
                                }
                            }
                        });
                    }
                    if !done {
                        let w = ui.available_width();
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 110.0), Sense::hover());
                        theme::text_c(
                            ui.painter(),
                            r.center(),
                            "直接输入片名即可，例如：庆余年、三体、流浪地球",
                            14.0,
                            pal.faint,
                        );
                    }
                    ui.add_space(12.0);
                });
        });
    }

    // ───────────── 直播 ─────────────

    pub fn view_live(&mut self, ui: &mut Ui, rect: Rect) {
        let pal = theme::palette();
        let area = rect.shrink2(Vec2::new(16.0, 10.0));
        let lives = self.state.config().lives.clone();
        scope(ui, area, |ui| {
            if lives.is_empty() {
                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 120.0), Sense::hover());
                theme::text_c(
                    ui.painter(),
                    r.center(),
                    "订阅源里没有直播源（在订阅 JSON 的 lives 中添加直播源地址）",
                    15.0,
                    pal.dim,
                );
                return;
            }
            // 页头
            let (head, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
            let p0 = ui.painter().clone();
            theme::section_head(&p0, Pos2::new(head.left(), head.top() + 6.0), "直播", 16.0);
            let groups_n = self.live.groups.len();
            let ch_n: usize = self.live.groups.iter().map(|g| g.channels.len()).sum();
            let meta = if matches!(self.live.load, Load::Done) {
                format!("共 {} 个分组 · {} 个频道", groups_n, ch_n)
            } else {
                String::new()
            };
            if !meta.is_empty() {
                p0.text(
                    Pos2::new(head.right(), head.center().y),
                    Align2::RIGHT_CENTER,
                    &meta,
                    egui::FontId::proportional(12.5),
                    pal.dim,
                );
            }

            if lives.len() > 1 {
                let cur = self.live.source_idx;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    for (i, l) in lives.iter().enumerate() {
                        let w = chip_w(&l.name, 14.5, 34.0, 84.0, 240.0);
                        let act = Act::LiveSource(i);
                        let (r, resp, focused) =
                            theme::focus_cell(ui, &mut self.focus, Vec2::new(w, 36.0), act.clone());
                        theme::draw_chip(ui.painter(), r, focused, resp.hovered(), &l.name, i == cur, 14.5);
                        theme::ensure_visible(ui, r, focused, self.focus.moved);
                        if resp.clicked() {
                            self.pending = Some(act);
                        }
                    }
                });
                ui.add_space(6.0);
            }

            let groups = self.live.groups.clone();
            let gidx = self.live.group_idx;
            match self.live.load.clone() {
                Load::Idle | Load::Loading => {
                    let l = Load::Loading;
                    self.draw_loading_or_err(ui, &l, "直播源");
                    return;
                }
                Load::Err(e) => {
                    self.draw_loading_or_err(ui, &Load::Err(e), "直播源");
                    return;
                }
                Load::Done => {}
            }
            if groups.is_empty() {
                let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 120.0), Sense::hover());
                theme::text_c(ui.painter(), r.center(), "这个直播源里没有频道", 15.0, pal.dim);
                return;
            }
            let gidx = gidx.min(groups.len() - 1);
            let avail = ui.available_rect_before_wrap();
            let left = Rect::from_min_size(avail.min, Vec2::new(212.0, avail.height()));
            let right = Rect::from_min_max(Pos2::new(avail.left() + 226.0, avail.top()), avail.max);

            // 左侧：分组（面板容器，与点播页侧栏风格统一）
            let p0 = ui.painter().clone();
            theme::soft_shadow(&p0, left, theme::R_PANEL);
            theme::panel_box(&p0, left, pal.panel, false, theme::R_PANEL);
            p0.rect_stroke(left, Rounding::same(theme::R_PANEL), Stroke::new(1.0, pal.line));
            let left_inner = left.shrink2(Vec2::new(8.0, 8.0));
            ui.allocate_ui_at_rect(left_inner, |ui| {
                let gs = groups.clone();
                egui::ScrollArea::vertical()
                    .id_salt(("live_groups", self.live.source_idx))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let w = ui.available_width();
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 4.0);
                        for (i, g) in gs.iter().enumerate() {
                            let act = Act::LiveGroup(i);
                            let (rect, resp, focused) =
                                theme::focus_cell(ui, &mut self.focus, Vec2::new(w, 40.0), act.clone());
                            let hovered = resp.hovered();
                            let p = ui.painter().clone();
                            let active = i == gidx;
                            let radius = theme::R_CHIP;
                            let fill = if active {
                                pal.accent_deep
                            } else if focused || hovered {
                                pal.card_hi
                            } else {
                                Color32::TRANSPARENT
                            };
                            if fill != Color32::TRANSPARENT {
                                p.rect_filled(rect, Rounding::same(radius), fill);
                            }
                            if active {
                                p.rect_filled(
                                    Rect::from_min_size(
                                        Pos2::new(rect.left() + 1.0, rect.center().y - 9.0),
                                        Vec2::new(3.0, 18.0),
                                    ),
                                    Rounding::same(1.5),
                                    pal.accent,
                                );
                            }
                            if focused {
                                theme::focus_ring(&p, rect, radius, pal.accent);
                            }
                            let tc = if active {
                                pal.accent_soft
                            } else if focused || hovered {
                                pal.text
                            } else {
                                pal.chip_text
                            };
                            let t = theme::truncate(&g.name, w - 28.0, 14.5);
                            p.text(
                                Pos2::new(rect.left() + 14.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                t,
                                egui::FontId::proportional(14.5),
                                tc,
                            );
                            p.text(
                                Pos2::new(rect.right() - 10.0, rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                format!("{}", g.channels.len()),
                                egui::FontId::proportional(11.0),
                                if active { pal.accent_soft } else { pal.faint },
                            );
                            theme::ensure_visible(ui, rect, focused, self.focus.moved);
                            if resp.clicked() {
                                self.pending = Some(act);
                            }
                        }
                    });
            });

            // 右侧：频道
            ui.allocate_ui_at_rect(right, |ui| {
                let g = groups[gidx].clone();
                egui::ScrollArea::vertical()
                    .id_salt(("live_ch", self.live.source_idx, gidx))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                        ui.horizontal_wrapped(|ui| {
                            for (c, ch) in g.channels.iter().enumerate() {
                                let act = Act::PlayLive { g: gidx, c };
                                let no_url = ch.url.trim().is_empty();
                                let label = if no_url {
                                    format!("{}（无地址）", ch.name)
                                } else {
                                    ch.name.clone()
                                };
                                let (rect, resp, focused) =
                                    theme::focus_cell(ui, &mut self.focus, Vec2::new(178.0, 40.0), act.clone());
                                let p = ui.painter().clone();
                                theme::draw_chip(&p, rect, focused, resp.hovered(), &label, false, 14.0);
                                if no_url {
                                    p.rect_filled(rect, Rounding::same(theme::R_CHIP), pal.overlay);
                                }
                                theme::ensure_visible(ui, rect, focused, self.focus.moved);
                                if resp.clicked() {
                                    self.pending = Some(act);
                                }
                            }
                        });
                    });
            });
        });
    }

    // ───────────── 本地（v0.3.53） ─────────────

    /// 本地页空状态卡片：播放图标 + 标题 + 说明 + 至多两个按钮（主 / 次）。
    fn local_empty_card(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        title: &str,
        desc: &str,
        primary: Option<(&str, Act)>,
        secondary: Option<(&str, Act)>,
    ) {
        let pal = theme::palette();
        let p = ui.painter().clone();
        let w = 460.0f32.min((area.width() - 16.0).max(260.0));
        let h = 250.0f32.min((area.height() - 8.0).max(190.0));
        let card = Rect::from_center_size(area.center(), Vec2::new(w, h));
        theme::soft_shadow(&p, card, theme::R_PANEL);
        theme::panel_box(&p, card, pal.panel, false, theme::R_PANEL);
        p.rect_stroke(card, Rounding::same(theme::R_PANEL), Stroke::new(1.0, pal.line));
        let cx = card.center().x;
        let ic = Pos2::new(cx, card.top() + h * 0.27);
        p.circle_filled(ic, 30.0, pal.accent_deep);
        theme::icon_play(&p, ic + Vec2::new(2.0, 0.0), 24.0, pal.accent);
        p.text(
            Pos2::new(cx, ic.y + 56.0),
            Align2::CENTER_CENTER,
            title,
            egui::FontId::proportional(18.0),
            pal.text,
        );
        p.text(
            Pos2::new(cx, ic.y + 84.0),
            Align2::CENTER_CENTER,
            theme::truncate(desc, w - 40.0, 13.0),
            egui::FontId::proportional(13.0),
            pal.dim,
        );
        let btn_h = 38.0;
        let bw = 132.0;
        let gap = 12.0;
        let n = primary.is_some() as usize + secondary.is_some() as usize;
        let total = n as f32 * bw + (n.saturating_sub(1)) as f32 * gap;
        let mut x = cx - total / 2.0;
        let by = card.bottom() - 30.0 - btn_h;
        let mut idx = 0usize;
        for (opt, is_primary) in [(primary, true), (secondary, false)] {
            if let Some((label, act)) = opt {
                let r = Rect::from_min_size(Pos2::new(x, by), Vec2::new(bw, btn_h));
                let resp = theme::hit(ui, r, ("local_empty_btn", idx));
                let focused = self.focus.push(r, act.clone());
                theme::draw_button(&p, r, focused, resp.hovered(), label, is_primary);
                theme::ensure_visible(ui, r, focused, self.focus.moved);
                if resp.clicked() {
                    self.pending = Some(act);
                }
                x += bw + gap;
                idx += 1;
            }
        }
    }

    pub fn view_local(&mut self, ui: &mut Ui, rect: Rect) {
        let pal = theme::palette();
        let area = rect.shrink2(Vec2::new(16.0, 10.0));
        let has_any = !self.native.local_files.is_empty() || !self.native.local_folders.is_empty();
        scope(ui, area, |ui| {
            if !has_any {
                // 没有任何本地内容：整页空状态（左栏隐藏）
                self.local_empty_card(
                    ui,
                    area,
                    "还没有本地视频",
                    "支持 MP4 / MKV / AVI / MOV / TS 等常见视频格式",
                    Some(("打开视频…", Act::LocalOpenFiles)),
                    Some(("打开文件夹…", Act::LocalOpenFolder)),
                );
                return;
            }
            let avail = ui.available_rect_before_wrap();
            let left = Rect::from_min_size(avail.min, Vec2::new(212.0, avail.height()));
            let right = Rect::from_min_max(Pos2::new(avail.left() + 226.0, avail.top()), avail.max);

            // ── 左栏：本地文件夹（全部视频 / 各文件夹 / 未分组）+ 底部「+ 打开文件夹…」
            let p0 = ui.painter().clone();
            theme::soft_shadow(&p0, left, theme::R_PANEL);
            theme::panel_box(&p0, left, pal.panel, false, theme::R_PANEL);
            p0.rect_stroke(left, Rounding::same(theme::R_PANEL), Stroke::new(1.0, pal.line));
            let left_inner = left.shrink2(Vec2::new(8.0, 8.0));
            let add_btn_h = 36.0;
            let add_rect = Rect::from_min_size(
                Pos2::new(left_inner.left(), left_inner.bottom() - add_btn_h),
                Vec2::new(left_inner.width(), add_btn_h),
            );
            let rows_rect = Rect::from_min_max(
                left_inner.min,
                Pos2::new(left_inner.right(), add_rect.top() - 8.0),
            );

            let all_n = super::local_all_entries(&self.local.scans, &self.native.local_files).len();
            let mut groups: Vec<(LocalGroup, String, usize)> = Vec::new();
            groups.push((LocalGroup::All, "全部视频".to_string(), all_n));
            for (i, f) in self.native.local_folders.iter().enumerate() {
                let name = if f.name.trim().is_empty() {
                    crate::local::folder_name_of(std::path::Path::new(&f.path))
                } else {
                    f.name.clone()
                };
                let n = self.local.scans.get(i).map(|s| s.len()).unwrap_or(0);
                groups.push((LocalGroup::Folder(i), name, n));
            }
            groups.push((
                LocalGroup::Ungrouped,
                "未分组".to_string(),
                self.native.local_files.len(),
            ));
            let cur_group = self.local.group.clone();
            let moved = self.focus.moved;
            ui.allocate_ui_at_rect(rows_rect, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("local_groups")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let w = ui.available_width();
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 4.0);
                        for (g, label, count) in groups {
                            let active = g == cur_group;
                            let act = Act::LocalGroup(g);
                            let (rect, resp, focused) =
                                theme::focus_cell(ui, &mut self.focus, Vec2::new(w, 40.0), act.clone());
                            let hovered = resp.hovered();
                            let p = ui.painter().clone();
                            let radius = theme::R_CHIP;
                            let fill = if active {
                                pal.accent_deep
                            } else if focused || hovered {
                                pal.card_hi
                            } else {
                                Color32::TRANSPARENT
                            };
                            if fill != Color32::TRANSPARENT {
                                p.rect_filled(rect, Rounding::same(radius), fill);
                            }
                            if active {
                                p.rect_filled(
                                    Rect::from_min_size(
                                        Pos2::new(rect.left() + 1.0, rect.center().y - 9.0),
                                        Vec2::new(3.0, 18.0),
                                    ),
                                    Rounding::same(1.5),
                                    pal.accent,
                                );
                            }
                            if focused {
                                theme::focus_ring(&p, rect, radius, pal.accent);
                            }
                            let tc = if active {
                                pal.accent_soft
                            } else if focused || hovered {
                                pal.text
                            } else {
                                pal.chip_text
                            };
                            let t = theme::truncate(&label, w - 48.0, 14.5);
                            p.text(
                                Pos2::new(rect.left() + 14.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                t,
                                egui::FontId::proportional(14.5),
                                tc,
                            );
                            p.text(
                                Pos2::new(rect.right() - 10.0, rect.center().y),
                                Align2::RIGHT_CENTER,
                                format!("{}", count),
                                egui::FontId::proportional(11.0),
                                if active { pal.accent_soft } else { pal.faint },
                            );
                            theme::ensure_visible(ui, rect, focused, moved);
                            if resp.clicked() {
                                self.pending = Some(act);
                            }
                        }
                    });
            });
            let add_resp = theme::hit(ui, add_rect, "local_add_folder");
            let add_focused = self.focus.push(add_rect, Act::LocalOpenFolder);
            theme::draw_button(&p0, add_rect, add_focused, add_resp.hovered(), "+ 打开文件夹…", false);
            if add_resp.clicked() {
                self.pending = Some(Act::LocalOpenFolder);
            }

            // ── 右侧：页头（标题 + 统计 + 搜索框 + 打开视频…）
            let rp = ui.painter().clone();
            let head = Rect::from_min_size(right.min, Vec2::new(right.width(), 44.0));
            theme::section_head(&rp, Pos2::new(head.left(), head.top() + 8.0), "本地", 16.0);
            let query_on = !self.local.query.trim().is_empty();
            let total_n = self.local.base.len();
            let total_sz: u64 = self.local.base.iter().map(|e| e.size).sum();
            let meta = if query_on {
                format!("找到 {} 个视频", self.local.shown.len())
            } else if total_sz > 0 {
                format!("共 {} 个视频 · {}", total_n, crate::local::fmt_size(total_sz))
            } else {
                format!("共 {} 个视频", total_n)
            };
            rp.text(
                Pos2::new(head.left() + 72.0, head.center().y),
                Align2::LEFT_CENTER,
                &meta,
                egui::FontId::proportional(12.5),
                pal.dim,
            );

            let btn_w = 96.0;
            let btn_h = 34.0;
            let open_rect = Rect::from_min_size(
                Pos2::new(head.right() - btn_w, head.top() + (44.0 - btn_h) / 2.0),
                Vec2::new(btn_w, btn_h),
            );
            let sb_w = (head.width() * 0.34).clamp(190.0, 300.0);
            let search_rect = Rect::from_min_size(
                Pos2::new(open_rect.left() - 10.0 - sb_w, open_rect.top()),
                Vec2::new(sb_w, btn_h),
            );
            theme::draw_field_group(&rp, search_rect, false);
            theme::icon_search(
                &rp,
                Pos2::new(search_rect.left() + 16.0, search_rect.center().y),
                13.0,
                pal.dim,
            );
            let sid = egui::Id::new(ID_LOCAL_SEARCH);
            let sresp = ui.put(
                search_rect,
                egui::TextEdit::singleline(&mut self.local.query)
                    .id(sid)
                    .frame(false)
                    .hint_text("搜索本地视频（文件名 / 文件夹）")
                    .font(egui::FontId::proportional(13.0))
                    .vertical_align(egui::Align::Center)
                    .margin(egui::Margin {
                        left: 32.0,
                        right: 26.0,
                        top: 7.0,
                        bottom: 7.0,
                    }),
            );
            let sfoc = self.focus.push(search_rect, Act::FocusLocalSearch);
            if sresp.has_focus() || sfoc {
                theme::focus_ring(&rp, search_rect, theme::R_BTN, pal.accent);
            }
            if sresp.changed() {
                self.local.shown = crate::local::filter_entries(&self.local.base, &self.local.query);
            }
            if !self.local.query.is_empty() {
                let xr = Rect::from_center_size(
                    Pos2::new(search_rect.right() - 18.0, search_rect.center().y),
                    Vec2::new(24.0, 24.0),
                );
                let xresp = theme::hit(ui, xr, "local_q_clear");
                theme::icon_close(
                    &rp,
                    xr.center(),
                    8.0,
                    if xresp.hovered() { pal.text } else { pal.dim },
                );
                if xresp.clicked() {
                    self.pending = Some(Act::LocalClearSearch);
                }
            }
            let oresp = theme::hit(ui, open_rect, "local_open_files");
            let ofoc = self.focus.push(open_rect, Act::LocalOpenFiles);
            theme::draw_button(&rp, open_rect, ofoc, oresp.hovered(), "打开视频…", true);
            if oresp.clicked() {
                self.pending = Some(Act::LocalOpenFiles);
            }

            // ── 列表区：卡片行（点击即播放）或空状态
            let list_rect = Rect::from_min_max(
                Pos2::new(right.left(), head.bottom() + 6.0),
                right.max,
            );
            let entries = self.local.shown.clone();
            if entries.is_empty() {
                let (title, desc, primary, secondary): (
                    &str,
                    &str,
                    Option<(&str, Act)>,
                    Option<(&str, Act)>,
                ) = if query_on {
                    (
                        "没有找到匹配的视频",
                        "换个关键词试试（文件名与所在文件夹都能搜）",
                        Some(("清空搜索", Act::LocalClearSearch)),
                        None,
                    )
                } else {
                    match &self.local.group {
                        LocalGroup::All => (
                            "还没有本地视频",
                            "点击右上角「打开视频…」或左侧「+ 打开文件夹…」添加",
                            Some(("打开视频…", Act::LocalOpenFiles)),
                            Some(("打开文件夹…", Act::LocalOpenFolder)),
                        ),
                        LocalGroup::Folder(_) => (
                            "这个文件夹里没有视频",
                            "支持 MP4 / MKV / AVI / MOV / TS 等常见视频格式",
                            None,
                            Some(("打开文件夹…", Act::LocalOpenFolder)),
                        ),
                        LocalGroup::Ungrouped => (
                            "还没有单独打开的视频",
                            "点击「打开视频…」选择一个或多个视频文件",
                            Some(("打开视频…", Act::LocalOpenFiles)),
                            None,
                        ),
                    }
                };
                self.local_empty_card(ui, list_rect, title, desc, primary, secondary);
                return;
            }

            let terms = crate::local::query_terms(&self.local.query);
            let gkey = match &self.local.group {
                LocalGroup::All => "all".to_string(),
                LocalGroup::Folder(i) => format!("f{}", i),
                LocalGroup::Ungrouped => "un".to_string(),
            };
            ui.allocate_ui_at_rect(list_rect, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("local_list", gkey))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 8.0);
                        let w = ui.available_width();
                        for (i, e) in entries.iter().enumerate() {
                            let act = Act::LocalPlay(i);
                            let (rect, resp, focused) =
                                theme::focus_cell(ui, &mut self.focus, Vec2::new(w, 76.0), act.clone());
                            let hovered = resp.hovered();
                            let p = ui.painter().clone();
                            let fill = if focused || hovered { pal.card_hi } else { pal.card };
                            p.rect_filled(rect, Rounding::same(14.0), fill);
                            p.rect_stroke(
                                rect,
                                Rounding::same(14.0),
                                Stroke::new(
                                    1.0,
                                    if hovered || focused {
                                        theme::mix(pal.line, pal.accent, 0.45)
                                    } else {
                                        pal.line
                                    },
                                ),
                            );
                            if focused {
                                theme::focus_ring(&p, rect, 14.0, pal.accent);
                            }
                            // 左侧播放图标块
                            let ib = Rect::from_min_size(
                                Pos2::new(rect.left() + 16.0, rect.center().y - 22.0),
                                Vec2::new(44.0, 44.0),
                            );
                            p.rect_filled(ib, Rounding::same(12.0), pal.accent_deep);
                            theme::icon_play(&p, ib.center() + Vec2::new(1.5, 0.0), 18.0, pal.accent);
                            // 文本区
                            let tx = ib.right() + 14.0;
                            let show_x = e.ungrouped;
                            let max_x = rect.right() - if show_x { 48.0 } else { 18.0 };
                            let text_w_max = (max_x - tx).max(40.0);
                            // 第一行：文件名（搜索命中片段高亮 accent）
                            let mut job = egui::text::LayoutJob::default();
                            job.wrap.max_width = text_w_max;
                            job.wrap.max_rows = 1;
                            job.wrap.break_anywhere = true;
                            job.wrap.overflow_character = Some('…');
                            for (seg, hit) in crate::local::hl_spans(&e.name, &terms) {
                                job.append(
                                    &seg,
                                    0.0,
                                    egui::TextFormat {
                                        font_id: egui::FontId::proportional(15.0),
                                        color: if hit { pal.accent } else { pal.text },
                                        ..Default::default()
                                    },
                                );
                            }
                            let g1 = p.layout_job(job);
                            p.galley(Pos2::new(tx, rect.top() + 15.0), g1, pal.text);
                            // 第二行：路径 · 大小 · 上次看到 mm:ss（路径命中高亮 accent_soft）
                            let mut job = egui::text::LayoutJob::default();
                            job.wrap.max_width = text_w_max;
                            job.wrap.max_rows = 1;
                            job.wrap.break_anywhere = true;
                            job.wrap.overflow_character = Some('…');
                            let f13 = |c: Color32| egui::TextFormat {
                                font_id: egui::FontId::proportional(12.5),
                                color: c,
                                ..Default::default()
                            };
                            for (seg, hit) in crate::local::hl_spans(&e.path, &terms) {
                                job.append(
                                    &seg,
                                    0.0,
                                    f13(if hit { pal.accent_soft } else { pal.dim }),
                                );
                            }
                            let mut tail = String::new();
                            let sz = crate::local::fmt_size(e.size);
                            if !sz.is_empty() {
                                tail.push_str(" · ");
                                tail.push_str(&sz);
                            }
                            if let Some(r) = self.native.resume.get(&crate::local::resume_key(&e.path)) {
                                if r.pos >= 1.0 {
                                    tail.push_str(" · 上次看到 ");
                                    tail.push_str(&super::player::fmt_mark_time(r.pos));
                                }
                            }
                            if !tail.is_empty() {
                                job.append(&tail, 0.0, f13(pal.faint));
                            }
                            let g2 = p.layout_job(job);
                            p.galley(Pos2::new(tx, rect.top() + 43.0), g2, pal.dim);
                            // 右侧「×」：仅未分组条目可移出（不删硬盘文件）
                            let mut x_clicked = false;
                            if show_x {
                                let xr = Rect::from_center_size(
                                    Pos2::new(rect.right() - 26.0, rect.center().y),
                                    Vec2::new(28.0, 28.0),
                                );
                                let xresp = theme::hit(ui, xr, ("local_x", i));
                                if xresp.hovered() {
                                    p.rect_filled(xr, Rounding::same(8.0), pal.card);
                                }
                                theme::icon_close(
                                    &p,
                                    xr.center(),
                                    8.0,
                                    if xresp.hovered() { pal.text } else { pal.dim },
                                );
                                if xresp.clicked() {
                                    x_clicked = true;
                                    self.pending = Some(Act::LocalRemove(i));
                                }
                            }
                            theme::ensure_visible(ui, rect, focused, self.focus.moved);
                            if resp.clicked() && !x_clicked {
                                self.pending = Some(act);
                            }
                        }
                    });
            });
        });
    }

    // ───────────── 下载（v0.3.54） ─────────────

    /// 下载页页头小按钮：登记焦点 / 绘制 / 点击写 pending。
    fn dl_head_btn(&mut self, ui: &mut Ui, rect: Rect, label: &str, act: Act, primary: bool) {
        let resp = theme::hit(ui, rect, ("dl_head_btn", label));
        let focused = self.focus.push(rect, act.clone());
        theme::draw_button(ui.painter(), rect, focused, resp.hovered(), label, primary);
        theme::ensure_visible(ui, rect, focused, self.focus.moved);
        if resp.clicked() {
            self.pending = Some(act);
        }
    }

    /// 下载页：页头汇总 + 任务列表（按状态给出操作按钮）+ 空状态 + 取消确认弹窗。
    pub fn view_download(&mut self, ui: &mut Ui, rect: Rect) {
        use crate::download::{fmt_eta, fmt_speed, DlState, TaskView};
        let pal = theme::palette();
        let area = rect.shrink2(Vec2::new(16.0, 10.0));
        let tasks: Vec<TaskView> = self.dl_snap.clone();
        let confirm: Option<(u64, String)> = self.dl_confirm.map(|id| {
            let name = tasks
                .iter()
                .find(|v| v.task.id == id)
                .map(|v| v.task.display_name())
                .unwrap_or_else(|| "该任务".to_string());
            (id, name)
        });
        // 行内信息图标几何（v0.3.56：悬停 / 聚焦时弹出「下载信息」浮窗，见下）
        let mut icon_rects: Vec<(u64, Rect)> = Vec::new();
        let mut popup_anchor: Option<(u64, Rect)> = None;
        scope(ui, area, |ui| {
            let avail = ui.available_rect_before_wrap();
            let head = Rect::from_min_size(avail.min, Vec2::new(avail.width(), 44.0));
            let rp = ui.painter().clone();
            theme::section_head(&rp, Pos2::new(head.left(), head.top() + 8.0), "下载", 16.0);

            // ── 页头汇总文字
            let n_active = tasks.iter().filter(|v| v.task.is_active()).count();
            let n_running = tasks.iter().filter(|v| v.task.state == DlState::Running).count();
            let n_wait = tasks
                .iter()
                .filter(|v| matches!(v.task.state, DlState::Paused | DlState::Failed))
                .count();
            let n_paused = tasks.iter().filter(|v| v.task.state == DlState::Paused).count();
            let n_failed = tasks.iter().filter(|v| v.task.state == DlState::Failed).count();
            let n_done = tasks.iter().filter(|v| v.task.state == DlState::Done).count();
            let speed_sum: u64 = tasks
                .iter()
                .filter(|v| v.task.state == DlState::Running)
                .map(|v| v.speed_bps)
                .sum();
            let mut parts: Vec<String> = Vec::new();
            if n_active > 0 {
                let mut s = format!("{} 个下载中", n_active);
                if n_running > 0 && speed_sum > 0 {
                    s.push_str(&format!(" · 合计 {}", fmt_speed(speed_sum)));
                }
                parts.push(s);
            }
            if n_paused > 0 {
                parts.push(format!("已暂停 {}", n_paused));
            }
            if n_failed > 0 {
                parts.push(format!("失败 {}", n_failed));
            }
            if n_done > 0 {
                parts.push(format!("已完成 {}", n_done));
            }
            let meta = if tasks.is_empty() {
                "还没有下载任务".to_string()
            } else {
                parts.join(" · ")
            };
            rp.text(
                Pos2::new(head.left() + 72.0, head.center().y),
                Align2::LEFT_CENTER,
                &meta,
                egui::FontId::proportional(12.5),
                pal.dim,
            );

            // ── 页头右侧按钮（从右往左排）：打开文件夹 / 清除已完成 / 全部暂停|全部继续
            let hb = 34.0;
            let hby = head.top() + (44.0 - hb) / 2.0;
            let mut bx = head.right();
            let mut place = |w: f32| -> Rect {
                bx -= w;
                let r = Rect::from_min_size(Pos2::new(bx, hby), Vec2::new(w, hb));
                bx -= 8.0;
                r
            };
            let r_open = place(104.0);
            let has_done = n_done > 0;
            let r_clear = if has_done { Some(place(100.0)) } else { None };
            let all_btn: Option<(Rect, &'static str, Act, bool)> = if n_active > 0 {
                Some((place(96.0), "全部暂停", Act::DlPauseAll, false))
            } else if n_wait > 0 {
                Some((place(96.0), "全部继续", Act::DlResumeAll, true))
            } else {
                None
            };
            if let Some((r, label, act, primary)) = all_btn {
                self.dl_head_btn(ui, r, label, act, primary);
            }
            if let Some(r) = r_clear {
                self.dl_head_btn(ui, r, "清除已完成", Act::DlClearDone, false);
            }
            self.dl_head_btn(ui, r_open, "打开文件夹", Act::DlOpenDir, false);

            // ── 列表区
            let list_rect = Rect::from_min_max(
                Pos2::new(avail.left(), head.bottom() + 6.0),
                avail.max,
            );
            if tasks.is_empty() {
                self.local_empty_card(
                    ui,
                    list_rect,
                    "还没有下载任务",
                    "在详情页点「批量下载」，或在点播播放器的「更多」菜单里点「下载本集」即可离线下载",
                    Some(("去点播", Act::DlGoVod)),
                    Some(("打开文件夹", Act::DlOpenDir)),
                );
                return;
            }
            ui.allocate_ui_at_rect(list_rect, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("dl_list")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 8.0);
                        let w = ui.available_width();
                        for (i, v) in tasks.iter().enumerate() {
                            let t = &v.task;
                            let (rect, _resp) =
                                ui.allocate_exact_size(Vec2::new(w, 92.0), Sense::hover());
                            let p = ui.painter().clone();
                            p.rect_filled(rect, Rounding::same(14.0), pal.card);
                            p.rect_stroke(
                                rect,
                                Rounding::same(14.0),
                                Stroke::new(1.0, pal.line),
                            );

                            // 左侧状态图标块
                            let ib = Rect::from_min_size(
                                Pos2::new(rect.left() + 16.0, rect.center().y - 24.0),
                                Vec2::new(48.0, 48.0),
                            );
                            let (ibg, ic) = match t.state {
                                DlState::Running | DlState::Queued | DlState::Merging => {
                                    (pal.accent_deep, pal.accent)
                                }
                                DlState::Paused => (pal.card_hi, pal.dim),
                                DlState::Done => (theme::mix(pal.panel, pal.ok, 0.20), pal.ok),
                                DlState::Failed => (theme::mix(pal.panel, pal.bad, 0.16), pal.bad),
                            };
                            p.rect_filled(ib, Rounding::same(12.0), ibg);
                            let c = ib.center();
                            match t.state {
                                DlState::Paused => {
                                    p.rect_filled(
                                        Rect::from_center_size(
                                            c + Vec2::new(-4.5, 0.0),
                                            Vec2::new(3.5, 13.0),
                                        ),
                                        Rounding::same(1.5),
                                        ic,
                                    );
                                    p.rect_filled(
                                        Rect::from_center_size(
                                            c + Vec2::new(4.5, 0.0),
                                            Vec2::new(3.5, 13.0),
                                        ),
                                        Rounding::same(1.5),
                                        ic,
                                    );
                                }
                                DlState::Done => {
                                    theme::icon_check(&p, c, 10.0, ic);
                                }
                                DlState::Failed => {
                                    theme::icon_close(&p, c, 8.0, ic);
                                }
                                _ => {
                                    // 下载箭头 + 底座
                                    p.line_segment(
                                        [Pos2::new(c.x, c.y - 9.0), Pos2::new(c.x, c.y + 4.0)],
                                        Stroke::new(2.4, ic),
                                    );
                                    p.line_segment(
                                        [
                                            Pos2::new(c.x - 5.0, c.y - 0.5),
                                            Pos2::new(c.x, c.y + 4.5),
                                        ],
                                        Stroke::new(2.4, ic),
                                    );
                                    p.line_segment(
                                        [
                                            Pos2::new(c.x + 5.0, c.y - 0.5),
                                            Pos2::new(c.x, c.y + 4.5),
                                        ],
                                        Stroke::new(2.4, ic),
                                    );
                                    p.line_segment(
                                        [
                                            Pos2::new(c.x - 7.5, c.y + 9.0),
                                            Pos2::new(c.x + 7.5, c.y + 9.0),
                                        ],
                                        Stroke::new(2.4, ic),
                                    );
                                }
                            }

                            // 右侧操作按钮
                            let mut btns: Vec<(&str, Act, bool)> = Vec::new();
                            match t.state {
                                DlState::Running | DlState::Queued => {
                                    btns.push(("取消", Act::DlDelete(t.id), false));
                                    btns.push(("暂停", Act::DlPause(t.id), true));
                                }
                                DlState::Merging => {
                                    btns.push(("取消", Act::DlDelete(t.id), false));
                                }
                                DlState::Paused => {
                                    btns.push(("删除", Act::DlDelete(t.id), false));
                                    btns.push(("继续", Act::DlResume(t.id), true));
                                }
                                DlState::Failed => {
                                    btns.push(("删除", Act::DlDelete(t.id), false));
                                    btns.push(("重试", Act::DlResume(t.id), true));
                                }
                                DlState::Done => {
                                    // v0.3.56：已完成行只留「播放」；查看保存位置改到信息图标的悬停浮窗里
                                    btns.push(("播放", Act::DlPlay(t.id), true));
                                }
                            }
                            let bw = 72.0;
                            let bh = 32.0;
                            let bgap = 8.0;
                            let btns_w = btns.len() as f32 * bw
                                + (btns.len().saturating_sub(1)) as f32 * bgap;
                            let mut bxx = rect.right() - 16.0 - btns_w;
                            let byy = rect.center().y - bh * 0.5;
                            for (label, act, primary) in btns {
                                let br = Rect::from_min_size(
                                    Pos2::new(bxx, byy),
                                    Vec2::new(bw, bh),
                                );
                                let resp = theme::hit(ui, br, ("dl_row_btn", i, label));
                                let focused = self.focus.push(br, act.clone());
                                theme::draw_button(
                                    &p,
                                    br,
                                    focused,
                                    resp.hovered(),
                                    label,
                                    primary,
                                );
                                theme::ensure_visible(ui, rect, focused, self.focus.moved);
                                if resp.clicked() {
                                    self.pending = Some(act);
                                }
                                bxx += bw + bgap;
                            }

                            // 查看信息小图标（v0.3.55）：行内按钮组左侧；v0.3.56 改为悬停 / 聚焦弹出信息浮窗
                            // （键盘聚焦时 Enter 等同「复制地址」）
                            let info_r = Rect::from_min_size(
                                Pos2::new(
                                    rect.right() - 16.0 - btns_w - 10.0 - 26.0,
                                    rect.center().y - 13.0,
                                ),
                                Vec2::new(26.0, 26.0),
                            );
                            icon_rects.push((t.id, info_r));
                            let info_resp = theme::hit(ui, info_r, ("dl_row_info", i));
                            let info_focused = self.focus.push(info_r, Act::DlCopyUrl(t.id));
                            let info_hot = info_resp.hovered() || info_focused;
                            if info_resp.hovered() || info_focused {
                                popup_anchor = Some((t.id, info_r));
                            }
                            let ic_fill = if info_hot { pal.accent_deep } else { pal.card_hi };
                            let ic_line = if info_hot { pal.accent } else { pal.line };
                            let ic_glyph = if info_hot { pal.accent_soft } else { pal.dim };
                            theme::icon_info(&p, info_r.center(), 13.0, ic_fill, ic_line, ic_glyph);
                            theme::ensure_visible(ui, rect, info_focused, self.focus.moved);

                            // 文本区（右侧给信息图标 + 按钮组留位）
                            let tx = ib.right() + 14.0;
                            let tx_right = info_r.left() - 10.0;
                            let text_w_max = (tx_right - tx).max(80.0);

                            // 第一行：片名 + 集标签胶囊
                            let ep = t.ep_label.trim();
                            let ep_w = if ep.is_empty() {
                                0.0
                            } else {
                                theme::text_w(ep, 11.5) + 16.0 + 8.0
                            };
                            let title_txt =
                                theme::truncate(&t.title, (text_w_max - ep_w).max(40.0), 15.0);
                            p.text(
                                Pos2::new(tx, rect.top() + 3.0 + 12.0),
                                Align2::LEFT_TOP,
                                &title_txt,
                                egui::FontId::proportional(15.0),
                                pal.text,
                            );
                            if !ep.is_empty() {
                                let cx0 = tx + theme::text_w(&title_txt, 15.0) + 8.0;
                                let chip = Rect::from_min_size(
                                    Pos2::new(cx0, rect.top() + 3.0 + 12.0),
                                    Vec2::new(ep_w - 8.0, 20.0),
                                );
                                p.rect_filled(chip, Rounding::same(6.0), pal.accent_deep);
                                p.text(
                                    chip.center(),
                                    Align2::CENTER_CENTER,
                                    ep,
                                    egui::FontId::proportional(11.5),
                                    pal.accent_soft,
                                );
                            }

                            // 第二行：状态 + 进度详情（单行省略）
                            let mut job = egui::text::LayoutJob::default();
                            job.wrap.max_width = text_w_max;
                            job.wrap.max_rows = 1;
                            job.wrap.break_anywhere = true;
                            job.wrap.overflow_character = Some('…');
                            let f12 = |c: Color32| egui::TextFormat {
                                font_id: egui::FontId::proportional(12.5),
                                color: c,
                                ..Default::default()
                            };
                            let pct = t.percent();
                            let (status, st_col): (String, Color32) = match t.state {
                                DlState::Running => (
                                    match pct {
                                        Some(x) => format!("下载中 {}%", x),
                                        None => "下载中".to_string(),
                                    },
                                    pal.accent,
                                ),
                                DlState::Queued => ("排队中".to_string(), pal.dim),
                                DlState::Merging => ("正在合并为 MP4…".to_string(), pal.accent_soft),
                                DlState::Paused => (
                                    if t.auto_resume {
                                        "已暂停 · 重启后空闲时自动继续".to_string()
                                    } else {
                                        "已暂停".to_string()
                                    },
                                    pal.dim,
                                ),
                                DlState::Done => ("已完成".to_string(), pal.ok),
                                DlState::Failed => (
                                    if t.error.trim().is_empty() {
                                        "下载失败".to_string()
                                    } else {
                                        format!("下载失败：{}", t.error.trim())
                                    },
                                    pal.bad,
                                ),
                            };
                            job.append(&status, 0.0, f12(st_col));
                            let mut more: Vec<String> = Vec::new();
                            match t.state {
                                DlState::Running => {
                                    let sp = fmt_speed(v.speed_bps);
                                    if !sp.is_empty() {
                                        more.push(sp);
                                    }
                                    if t.kind == crate::download::DlKind::Direct {
                                        if t.total_bytes > 0 {
                                            more.push(format!(
                                                "{} / {}",
                                                crate::local::fmt_size(t.done_bytes),
                                                crate::local::fmt_size(t.total_bytes)
                                            ));
                                            if v.speed_bps > 0 && t.total_bytes > t.done_bytes {
                                                let left = (t.total_bytes - t.done_bytes)
                                                    / v.speed_bps;
                                                more.push(format!("剩余 {}", fmt_eta(left)));
                                            }
                                        } else if t.done_bytes > 0 {
                                            more.push(format!(
                                                "已下载 {}",
                                                crate::local::fmt_size(t.done_bytes)
                                            ));
                                        }
                                    } else if t.done_bytes > 0 {
                                        more.push(format!(
                                            "已下载 {}",
                                            crate::local::fmt_size(t.done_bytes)
                                        ));
                                    }
                                }
                                DlState::Paused | DlState::Queued => {
                                    if let Some(x) = pct {
                                        if x > 0 {
                                            more.push(format!("已完成 {}%", x));
                                        }
                                    }
                                    if t.done_bytes > 0 {
                                        more.push(crate::local::fmt_size(t.done_bytes));
                                    }
                                }
                                DlState::Done => {
                                    let sz = crate::local::fmt_size(
                                        t.done_bytes.max(t.total_bytes),
                                    );
                                    if !sz.is_empty() {
                                        more.push(sz);
                                    }
                                    if !t.file_rel.trim().is_empty() {
                                        more.push(t.file_rel.clone());
                                    }
                                }
                                _ => {}
                            }
                            if !more.is_empty() {
                                job.append(
                                    &format!(" · {}", more.join(" · ")),
                                    0.0,
                                    f12(pal.dim),
                                );
                            }
                            let g = p.layout_job(job);
                            p.galley(Pos2::new(tx, rect.top() + 28.0 + 12.0), g, pal.dim);

                            let bar = Rect::from_min_size(
                                Pos2::new(tx, rect.top() + 68.0),
                                Vec2::new((rect.right() - 16.0 - tx).max(20.0), 6.0),
                            );
                            // 已完成任务不画进度条（v0.3.56：去掉已完成行的整条进度条）
                            if t.state != DlState::Done {
                                p.rect_filled(bar, Rounding::same(3.0), pal.line);
                                let frac = t.fraction();
                                if frac > 0.0 {
                                    let fill_col = match t.state {
                                        DlState::Failed => pal.bad,
                                        DlState::Paused => theme::mix(pal.accent, pal.line, 0.45),
                                        _ => pal.accent,
                                    };
                                    let fw = (bar.width() * frac).clamp(6.0, bar.width());
                                    let fr = Rect::from_min_size(
                                        bar.min,
                                        Vec2::new(fw, bar.height()),
                                    );
                                    p.rect_filled(fr, Rounding::same(3.0), fill_col);
                                }
                            }
                        }
                    });
            });
        });

        // ── 下载信息悬停浮窗（v0.3.56）：悬停 / 聚焦行内「i」图标出现，含下载地址 / 原始地址 / 保存位置并支持复制
        let ctx = ui.ctx().clone();
        let ptr = ctx.pointer_hover_pos();
        let mut show: Option<(u64, Rect)> = popup_anchor;
        if show.is_none() {
            if let Some(pid) = self.dl_info {
                if let Some((t, irect)) = icon_rects
                    .iter()
                    .find(|(id, _)| *id == pid)
                    .and_then(|(_, r)| {
                        tasks
                            .iter()
                            .find(|v| v.task.id == pid)
                            .map(|v| (&v.task, *r))
                    })
                {
                    let save_path = self.dl.dir().join(&t.file_rel).to_string_lossy().to_string();
                    let lay = dl_info_popup_layout(ui, t, &save_path);
                    let card = dl_info_popup_rect(irect, &lay, rect);
                    // 卡片 + 图标（含两者间的 2px 缝）都算「仍在浮窗上」，指针可从图标滑进浮窗点复制
                    let keep = Rect::from_min_max(
                        card.min,
                        Pos2::new(irect.right() + 4.0, card.max.y),
                    );
                    if ptr.map(|q| keep.contains(q)).unwrap_or(false) {
                        show = Some((pid, irect));
                    }
                }
            }
        }
        self.dl_info = show.map(|(id, _)| id);
        if let Some((id, irect)) = show {
            if let Some(t) = tasks.iter().find(|v| v.task.id == id).map(|v| v.task.clone()) {
                let save_path = self.dl.dir().join(&t.file_rel).to_string_lossy().to_string();
                let lay = dl_info_popup_layout(ui, &t, &save_path);
                let card = dl_info_popup_rect(irect, &lay, rect);
                let ox = card.left() + DL_INFO_POP_PAD;
                let iw = lay.w - DL_INFO_POP_PAD * 2.0;
                let url = t.url.trim();
                let raw = t.raw_url.trim();
                egui::Area::new(egui::Id::new("rb_dl_info_popup"))
                    .order(egui::Order::Foreground)
                    .fixed_pos(card.min)
                    .movable(false)
                    .show(&ctx, |ui| {
                        ui.set_clip_rect(ctx.screen_rect());
                        let p = ui.painter().clone();
                        // 占位整块浮窗：拦截下方页面的悬停 / 点击
                        let _ = ui.allocate_exact_size(card.size(), egui::Sense::hover());
                        theme::float_shadow(&p, card, theme::R_CARD);
                        theme::panel_box(&p, card, pal.panel, false, theme::R_CARD);
                        p.rect_stroke(
                            card,
                            Rounding::same(theme::R_CARD),
                            Stroke::new(1.0, pal.line),
                        );
                        let mut y = card.top() + DL_INFO_POP_PAD;

                        // 下载地址
                        let r_copy = Rect::from_min_size(
                            Pos2::new(card.right() - DL_INFO_POP_PAD - 72.0, y),
                            Vec2::new(72.0, 24.0),
                        );
                        let resp_copy = theme::hit(ui, r_copy, ("dl_info_copy_url", t.id));
                        let small_font = egui::FontId::proportional(12.0);
                        theme::draw_button_small(
                            &p,
                            r_copy,
                            resp_copy.hovered(),
                            "复制地址",
                            false,
                        );
                        if resp_copy.clicked() {
                            self.pending = Some(Act::DlCopyUrl(t.id));
                        }
                        p.text(
                            Pos2::new(ox, y + 12.0),
                            Align2::LEFT_CENTER,
                            "下载地址",
                            small_font.clone(),
                            pal.dim,
                        );
                        y += 24.0 + 6.0;
                        if url.is_empty() {
                            p.text(
                                Pos2::new(ox, y),
                                Align2::LEFT_TOP,
                                "（未记录下载地址）",
                                egui::FontId::proportional(12.5),
                                pal.faint,
                            );
                        } else {
                            theme::wrapped(
                                &p,
                                Rect::from_min_size(Pos2::new(ox, y), Vec2::new(iw, lay.url_h)),
                                url,
                                12.5,
                                pal.text,
                                3,
                            );
                        }
                        y += lay.url_h + 10.0;

                        // 原始地址（与下载地址不同才显示）
                        if lay.has_raw {
                            let r_raw = Rect::from_min_size(
                                Pos2::new(card.right() - DL_INFO_POP_PAD - 88.0, y),
                                Vec2::new(88.0, 24.0),
                            );
                            let resp_raw = theme::hit(ui, r_raw, ("dl_info_copy_raw", t.id));
                            theme::draw_button_small(
                                &p,
                                r_raw,
                                resp_raw.hovered(),
                                "复制原始地址",
                                false,
                            );
                            if resp_raw.clicked() {
                                self.pending = Some(Act::DlCopyRaw(t.id));
                            }
                            p.text(
                                Pos2::new(ox, y + 12.0),
                                Align2::LEFT_CENTER,
                                "原始地址",
                                small_font.clone(),
                                pal.dim,
                            );
                            y += 24.0 + 6.0;
                            theme::wrapped(
                                &p,
                                Rect::from_min_size(Pos2::new(ox, y), Vec2::new(iw, lay.raw_h)),
                                raw,
                                12.5,
                                pal.dim,
                                3,
                            );
                            y += lay.raw_h + 10.0;
                        }

                        // 分隔线
                        p.line_segment(
                            [
                                Pos2::new(ox, y),
                                Pos2::new(card.right() - DL_INFO_POP_PAD, y),
                            ],
                            Stroke::new(1.0, pal.line),
                        );
                        y += 10.0;

                        // 保存位置（完整路径折行最多 2 行）+ 打开位置
                        let r_open = Rect::from_min_size(
                            Pos2::new(card.right() - DL_INFO_POP_PAD - 80.0, y),
                            Vec2::new(80.0, 24.0),
                        );
                        let resp_open = theme::hit(ui, r_open, ("dl_info_open_file", t.id));
                        theme::draw_button_small(
                            &p,
                            r_open,
                            resp_open.hovered(),
                            "打开位置",
                            false,
                        );
                        if resp_open.clicked() {
                            self.pending = Some(Act::DlOpenFile(t.id));
                        }
                        p.text(
                            Pos2::new(ox, y + 12.0),
                            Align2::LEFT_CENTER,
                            "保存位置",
                            small_font.clone(),
                            pal.dim,
                        );
                        y += 24.0 + 6.0;
                        theme::wrapped(
                            &p,
                            Rect::from_min_size(Pos2::new(ox, y), Vec2::new(iw, lay.path_h)),
                            &save_path,
                            12.0,
                            pal.dim,
                            2,
                        );
                    });
            }
        }

        // ── 取消确认弹窗（遮罩 + 卡片）：点击遮罩不关闭，Esc = 继续下载
        if let Some((id, name)) = confirm {
            let full = rect;
            let p = ui.painter().clone();
            let _bg = theme::hit(ui, full, ("dl_modal_bg", id));
            p.rect_filled(full, Rounding::ZERO, pal.overlay);
            let w = 420.0f32.min((full.width() - 24.0).max(280.0));
            let h = 190.0;
            let card = Rect::from_center_size(full.center(), Vec2::new(w, h));
            theme::float_shadow(&p, card, theme::R_PANEL);
            theme::panel_box(&p, card, pal.panel, false, theme::R_PANEL);
            p.rect_stroke(
                card,
                Rounding::same(theme::R_PANEL),
                Stroke::new(1.0, pal.line),
            );
            p.text(
                Pos2::new(card.left() + 22.0, card.top() + 20.0),
                Align2::LEFT_TOP,
                "取消下载并删除临时文件？",
                egui::FontId::proportional(16.5),
                pal.text,
            );
            let desc = format!("「{}」已下载的临时分片会被删除，且无法恢复。", name);
            theme::wrapped(
                &p,
                Rect::from_min_size(
                    Pos2::new(card.left() + 22.0, card.top() + 54.0),
                    Vec2::new(w - 44.0, 48.0),
                ),
                &desc,
                13.0,
                pal.dim,
                2,
            );
            let bw = 118.0;
            let bh = 34.0;
            let gap = 10.0;
            let by = card.bottom() - 22.0 - bh;
            let r_yes = Rect::from_min_size(
                Pos2::new(card.right() - 22.0 - bw, by),
                Vec2::new(bw, bh),
            );
            let r_no = Rect::from_min_size(
                Pos2::new(r_yes.left() - gap - bw, by),
                Vec2::new(bw, bh),
            );
            let resp_no = theme::hit(ui, r_no, ("dl_confirm_no", id));
            let foc_no = self.focus.push(r_no, Act::DlConfirmNo);
            theme::draw_button(&p, r_no, foc_no, resp_no.hovered(), "继续下载", false);
            if resp_no.clicked() {
                self.pending = Some(Act::DlConfirmNo);
            }
            let resp_yes = theme::hit(ui, r_yes, ("dl_confirm_yes", id));
            // 仍登记进焦点链（键盘可达），但红色实心危险按钮和主按钮一样不画焦点边框（v0.3.59）
            self.focus.push(r_yes, Act::DlConfirmYes);
            let fill = if resp_yes.hovered() {
                theme::mix(pal.bad, Color32::WHITE, 0.12)
            } else {
                pal.bad
            };
            p.rect_filled(r_yes, Rounding::same(theme::R_BTN), fill);
            p.text(
                r_yes.center(),
                Align2::CENTER_CENTER,
                "确认删除",
                egui::FontId::proportional(15.0),
                Color32::WHITE,
            );
            if resp_yes.clicked() {
                self.pending = Some(Act::DlConfirmYes);
            }
        }
    }

    // ───────────── 设置 ─────────────

    pub fn view_settings(&mut self, ui: &mut Ui, rect: Rect) {
        let pal = theme::palette();
        let area = rect.shrink2(Vec2::new(16.0, 10.0));
        let cfg = self.state.config();
        let lives = cfg.lives.len();
        let parses = cfg.parses.len();
        let sites_all = cfg.sites.clone();
        scope(ui, area, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("settings_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let w = ui.available_width().min(1040.0);
                    let origin = ui.cursor().min;
                    let p = ui.painter().clone();
                    let mut y = origin.y;
                    let r = theme::R_PANEL;

                    // 1. 订阅源（当前配置 + 加载新配置合并）：当前启用置顶强调 + 其余可切换 / 删除 + 输入条 + 摘要 / 提示
                    let active_src = self.active_source();
                    // 输入框聚焦时收起列表行的自定义焦点环，避免同时出现两个强调描边（焦点只留在输入框）
                    let input_focused = ui.ctx().memory(|m| {
                        m.focused() == Some(egui::Id::new(ID_SETTINGS_INPUT))
                    });
                    let sources = sources_displayed(active_src.as_ref(), &self.saved_sources);
                    let rows = sources.len().min(CFG_MAX_ROWS);
                    let warn = !self.cfg_warning.is_empty();
                    let (card_h, _list_h, input_y, hint_y, warn_y) = cfg_card_metrics(rows, warn);
                    let c1 = Rect::from_min_size(Pos2::new(origin.x, y), Vec2::new(w, card_h));
                    theme::soft_shadow(&p, c1, r);
                    theme::panel_box(&p, c1, pal.panel, false, r);
                    p.rect_stroke(c1, Rounding::same(r), Stroke::new(1.0, pal.line));
                    theme::section_head(&p, c1.min + Vec2::new(18.0, 14.0), "订阅源", 15.0);
                    let (p_done, p_ok, _p_fail) = self.probe_counts();
                    let probe_txt = if self.sites.is_empty() {
                        String::new()
                    } else if p_done >= self.sites.len() {
                        format!("，实测可用 {} 个", p_ok)
                    } else {
                        format!("，测速中 {}/{}", p_done, self.sites.len())
                    };
                    let summary = if active_src.is_none()
                        && sites_all.is_empty()
                        && lives == 0
                        && parses == 0
                    {
                        "尚未加载订阅源：在下方填入订阅地址或本地 JSON 路径即可开始".to_string()
                    } else {
                        format!(
                            "频道 {} 个（受支持 {}{}） · 直播源 {} 个 · 解析器 {} 个{}",
                            sites_all.len(),
                            self.sites.len(),
                            probe_txt,
                            lives,
                            parses,
                            if self.state.config().single_cms { " · 直接填写的苹果 CMS 接口" } else { "" }
                        )
                    };
                    theme::text(
                        &p,
                        c1.min + Vec2::new(18.0, 42.0),
                        &theme::truncate(&summary, w - 36.0, 13.0),
                        13.0,
                        pal.dim,
                    );
                    // 已保存订阅源列表：统一「选项列表」样式——一个圆角矩形容器 + 行间细分隔线；
                    // 点选某行立即高亮为选中态并在右侧显示「加载中…」；加载完成后当前启用行用胶囊「当前配置」
                    // 标出（不再画勾）；非当前 / 非加载中的行右侧可点 × 删除
                    let rx = c1.min.x + 18.0;
                    let rw = w - 36.0;
                    let list_top = c1.min.y + CFG_LIST_TOP;
                    if rows > 0 {
                        let list_rect = Rect::from_min_size(
                            Pos2::new(rx, list_top),
                            Vec2::new(rw, rows as f32 * CFG_ROW_H),
                        );
                        theme::draw_list_frame(&p, list_rect, &pal);
                        for (i, s) in sources.iter().take(rows).enumerate() {
                            let rr = Rect::from_min_size(
                                Pos2::new(rx, list_top + i as f32 * CFG_ROW_H),
                                Vec2::new(rw, CFG_ROW_H),
                            );
                            let is_active = active_src.as_ref() == Some(s);
                            let is_loading = self.cfg_loading && self.cfg_pending.as_ref() == Some(s);
                            // 选中态：当前启用行，以及正在加载的目标行（点选后立即高亮）
                            let selected = is_active || is_loading;
                            let locked = selected;
                            let del_r = Rect::from_min_size(
                                Pos2::new(rr.right() - 38.0, rr.center().y - 14.0),
                                Vec2::new(28.0, 28.0),
                            );
                            let resp = if locked {
                                None
                            } else {
                                Some(theme::hit(ui, rr, ("cfg_src", i)))
                            };
                            // 当前启用 / 正在加载的行本身不可点也不可聚焦：键盘焦点落在其它订阅源或加载按钮上
                            let focused = if locked {
                                false
                            } else {
                                self.focus.push(rr, Act::SwitchSource(s.clone())) && !input_focused
                            };
                            let del_resp = if locked {
                                None
                            } else {
                                Some(theme::hit(ui, del_r, ("cfg_src_del", i)).on_hover_text("删除这个订阅源"))
                            };
                            let del_hover = del_resp.as_ref().map(|r| r.hovered()).unwrap_or(false);
                            let hot = resp.as_ref().map(|r| r.hovered()).unwrap_or(false) && !del_hover;
                            let hi = focused || hot;
                            let rnd = theme::list_row_rounding(i, rows, theme::R_LIST);
                            if selected {
                                p.rect_filled(rr, rnd, pal.accent_deep);
                            } else if hi {
                                p.rect_filled(rr, rnd, pal.card_hi);
                            }
                            if focused {
                                // 列表容器内用内缩焦点描边，避免外扩环压住容器边线
                                p.rect_stroke(
                                    rr.shrink(1.5),
                                    theme::list_row_rounding(i, rows, 8.0),
                                    Stroke::new(2.0, pal.accent),
                                );
                            }
                            theme::ensure_visible(ui, rr, focused, self.focus.moved);
                            let tc = if selected {
                                pal.accent_soft
                            } else if hi {
                                pal.text
                            } else {
                                pal.chip_text
                            };
                            // 右侧按状态给胶囊 / 文字 / 删除按钮留位
                            let right_reserve = if is_loading {
                                theme::STATUS_PILL_RIGHT + theme::text_w("加载中…", 11.5) + 10.0
                            } else if is_active {
                                theme::STATUS_PILL_RIGHT + theme::status_pill_w("当前配置") + 10.0
                            } else {
                                48.0
                            };
                            p.text(
                                Pos2::new(rr.left() + 16.0, rr.center().y),
                                Align2::LEFT_CENTER,
                                theme::truncate(&s.label(), (rw - 16.0 - right_reserve).max(60.0), 14.0),
                                egui::FontId::proportional(14.0),
                                tc,
                            );
                            if is_loading {
                                p.text(
                                    Pos2::new(rr.right() - theme::STATUS_PILL_RIGHT, rr.center().y),
                                    Align2::RIGHT_CENTER,
                                    "加载中…",
                                    egui::FontId::proportional(11.5),
                                    pal.accent_soft,
                                );
                            } else if is_active {
                                theme::draw_status_pill(&p, &pal, rr, "当前配置");
                            } else {
                                let cc = Pos2::new(rr.right() - 24.0, rr.center().y);
                                theme::icon_close(&p, cc, 11.0, if del_hover { pal.bad } else { pal.dim });
                            }
                            let del_clicked = del_resp.as_ref().map(|r| r.clicked()).unwrap_or(false);
                            if del_clicked {
                                self.pending = Some(Act::RemoveSource(s.clone()));
                            } else if resp.as_ref().map(|r| r.clicked()).unwrap_or(false) && !locked {
                                self.pending = Some(Act::SwitchSource(s.clone()));
                            }
                        }
                        // 行间细分隔线（最后一行下方不画）
                        for j in 1..rows {
                            let y = list_top + j as f32 * CFG_ROW_H;
                            p.line_segment(
                                [Pos2::new(rx + 14.0, y), Pos2::new(rx + rw - 14.0, y)],
                                Stroke::new(1.0, pal.line),
                            );
                        }
                        // 容器描边最后重描一遍，保证行填充不压住边线
                        p.rect_stroke(list_rect, Rounding::same(theme::R_LIST), Stroke::new(1.0, pal.line));
                    }
                    // 加载订阅：融合圆角输入条（透明输入框 + 内嵌「加载」按钮）
                    let group = Rect::from_min_size(
                        Pos2::new(c1.min.x + 18.0, c1.min.y + input_y),
                        Vec2::new(w - 36.0, CFG_INPUT_H),
                    );
                    let btn = Rect::from_min_size(
                        Pos2::new(group.right() - 3.0 - 92.0, group.top() + 4.0),
                        Vec2::new(92.0, 36.0),
                    );
                    let input_rect = Rect::from_min_size(
                        Pos2::new(group.left() + 1.0, group.top() + 1.0),
                        Vec2::new(group.width() - 92.0 - 10.0, group.height() - 2.0),
                    );
                    theme::draw_field_group(&p, group, false);
                    let resp = ui.put(
                        input_rect,
                        egui::TextEdit::singleline(&mut self.settings_input)
                            .id(egui::Id::new(ID_SETTINGS_INPUT))
                            .frame(false)
                            .hint_text("粘贴订阅地址，回车或点右侧「加载」")
                            .font(egui::FontId::proportional(15.0))
                            .vertical_align(egui::Align::Center)
                            .margin(egui::Margin::symmetric(12.0, 10.0)),
                    );
                    if resp.has_focus() {
                        p.rect_stroke(
                            group.expand(0.5),
                            Rounding::same(theme::R_BTN + 0.5),
                            Stroke::new(2.0, pal.accent),
                        );
                    }
                    if resp.lost_focus() {
                        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if enter {
                            self.pending = Some(Act::LoadSettingsConfig);
                        }
                    }
                    let bresp = theme::hit(ui, btn, "cfg_load_btn");
                    // v0.3.59：实心主按钮不画任何焦点边框（与顶栏「搜索」一致）；focused 仅用于键盘聚焦时滚入视野，
                    // 输入框聚焦时不抢滚动。
                    let focused = self.focus.push(btn, Act::LoadSettingsConfig) && !input_focused;
                    theme::draw_button(
                        &p,
                        btn,
                        focused,
                        bresp.hovered(),
                        if self.cfg_loading { "加载中…" } else { "加载" },
                        true,
                    );
                    theme::ensure_visible(ui, btn, focused, self.focus.moved);
                    if bresp.clicked() {
                        self.pending = Some(Act::LoadSettingsConfig);
                    }
                    // 输入提示（两行）+ 配置警告（提示用 dim 而不是 faint：浅色主题下也清晰可读）
                    theme::text(
                        &p,
                        Pos2::new(c1.min.x + 18.0, c1.min.y + hint_y),
                        &theme::truncate(
                            "支持：TVBox 订阅地址（http/https）· 本地 JSON 文件路径 · 内联 JSON · 苹果 CMS 接口地址（api.php/provide/vod/）",
                            w - 36.0,
                            12.5,
                        ),
                        12.5,
                        pal.dim,
                    );
                    theme::text(
                        &p,
                        Pos2::new(c1.min.x + 18.0, c1.min.y + hint_y + 18.0),
                        &theme::truncate(
                            "加载成功后自动保存并沿用，远程地址失败时回退上次成功缓存；点击订阅源切换启用，再次进入本页时当前启用的排到最前，非当前订阅源可删除",
                            w - 36.0,
                            12.5,
                        ),
                        12.5,
                        pal.dim,
                    );
                    if let Some(wy) = warn_y {
                        let wmsg = format!("注意：{}", self.cfg_warning);
                        theme::text(
                            &p,
                            Pos2::new(c1.min.x + 18.0, c1.min.y + wy),
                            &theme::truncate(&wmsg, w - 36.0, 13.0),
                            13.0,
                            pal.accent,
                        );
                    }
                    y = c1.bottom() + 12.0;

                    // 2. 外观（跟随系统 / 浅色 / 深色）
                    let c_app = Rect::from_min_size(Pos2::new(origin.x, y), Vec2::new(w, 112.0));
                    theme::soft_shadow(&p, c_app, r);
                    theme::panel_box(&p, c_app, pal.panel, false, r);
                    p.rect_stroke(c_app, Rounding::same(r), Stroke::new(1.0, pal.line));
                    theme::section_head(&p, c_app.min + Vec2::new(18.0, 14.0), "外观", 15.0);
                    theme::text(
                        &p,
                        c_app.min + Vec2::new(18.0, 43.0),
                        "界面主题。默认「跟随系统」；右上角的图标按钮也能一键切换浅色 / 深色（右键恢复跟随系统）。播放画面始终保持暗色。",
                        12.5,
                        pal.dim,
                    );
                    let mut ox = c_app.min.x + 18.0;
                    for pref in ThemePref::ALL {
                        let rr = Rect::from_min_size(Pos2::new(ox, c_app.min.y + 68.0), Vec2::new(112.0, 34.0));
                        let resp = theme::hit(ui, rr, ("rb_theme", pref.label()));
                        let focused = self.focus.push(rr, Act::SetTheme(pref));
                        theme::draw_chip(&p, rr, focused, resp.hovered(), pref.label(), self.native.theme == pref, 13.5);
                        theme::ensure_visible(ui, rr, focused, self.focus.moved);
                        if resp.clicked() {
                            self.pending = Some(Act::SetTheme(pref));
                        }
                        ox += 122.0;
                    }
                    y = c_app.bottom() + 12.0;

                    // 3. 播放引擎：自动检测 WebView2 / 可切换 MPV
                    let wv_ver = crate::webview::webview2_version();
                    let mpv_ok = crate::mpv::Mpv::find_dll().is_some();
                    let eng_pref = crate::webview::EnginePref::parse(&self.native.engine);
                    let c_eng = Rect::from_min_size(Pos2::new(origin.x, y), Vec2::new(w, 172.0));
                    theme::soft_shadow(&p, c_eng, r);
                    theme::panel_box(&p, c_eng, pal.panel, false, r);
                    p.rect_stroke(c_eng, Rounding::same(r), Stroke::new(1.0, pal.line));
                    theme::section_head(&p, c_eng.min + Vec2::new(18.0, 14.0), "播放引擎", 15.0);
                    theme::text(
                        &p,
                        c_eng.min + Vec2::new(18.0, 43.0),
                        &theme::truncate(
                            "默认「自动」：检测到系统自带的 WebView2 就用它播放，否则用 MPV。MPV 引擎和「老设备兼容」投屏用到的组件可在下方「可选组件」下载。",
                            w - 36.0,
                            12.5,
                        ),
                        12.5,
                        pal.dim,
                    );
                    let mut ox = c_eng.min.x + 18.0;
                    for pref in crate::webview::EnginePref::ALL {
                        let rr = Rect::from_min_size(Pos2::new(ox, c_eng.min.y + 68.0), Vec2::new(112.0, 34.0));
                        let resp = theme::hit(ui, rr, ("rb_engine", pref.label()));
                        let focused = self.focus.push(rr, Act::SetEngine(pref));
                        theme::draw_chip(&p, rr, focused, resp.hovered(), pref.label(), eng_pref == pref, 13.5);
                        theme::ensure_visible(ui, rr, focused, self.focus.moved);
                        if resp.clicked() {
                            self.pending = Some(Act::SetEngine(pref));
                        }
                        ox += 122.0;
                    }
                    let wv_txt = match &wv_ver {
                        Some(v) => format!("WebView2：已检测到 WebView2 Runtime {}", v),
                        None => "WebView2：未检测到 WebView2 Runtime（安装后即可使用）".to_string(),
                    };
                    p.text(
                        Pos2::new(c_eng.min.x + 18.0, c_eng.min.y + 112.0),
                        egui::Align2::LEFT_TOP,
                        &theme::truncate(&wv_txt, w - 240.0, 12.5),
                        egui::FontId::proportional(12.5),
                        if wv_ver.is_some() { pal.ok } else { pal.dim },
                    );
                    let mpv_txt = if mpv_ok {
                        "MPV：已找到 libmpv-2.dll".to_string()
                    } else {
                        "MPV：未找到 libmpv-2.dll（切到 MPV 引擎时需要，可在下方「可选组件」下载）".to_string()
                    };
                    p.text(
                        Pos2::new(c_eng.min.x + 18.0, c_eng.min.y + 134.0),
                        egui::Align2::LEFT_TOP,
                        &theme::truncate(&mpv_txt, w - 36.0, 12.5),
                        egui::FontId::proportional(12.5),
                        if mpv_ok { pal.ok } else { pal.dim },
                    );
                    y = c_eng.bottom() + 12.0;

                    // 3.5 可选组件（v0.3.41）：ffmpeg.exe / libmpv-2.dll 始终列两行——下载 / 取消 / 重试 / 验证、
                    // 进度与状态文字、失败原因；底部脚注（下载源）+ 复制下载地址 + 打开组件目录。
                    let c_comp = Rect::from_min_size(Pos2::new(origin.x, y), Vec2::new(w, comp_card_h()));
                    theme::soft_shadow(&p, c_comp, r);
                    theme::panel_box(&p, c_comp, pal.panel, false, r);
                    p.rect_stroke(c_comp, Rounding::same(r), Stroke::new(1.0, pal.line));
                    theme::section_head(&p, c_comp.min + Vec2::new(18.0, 14.0), "可选组件", 15.0);
                    theme::text(
                        &p,
                        c_comp.min + Vec2::new(18.0, 42.0),
                        &theme::truncate(
                            "按需下载，不随安装包分发；下载后自动校验 SHA-256 并直接生效（放在 rustbox.exe 同目录，只读时放 %LOCALAPPDATA%\\RustBox\\components）。",
                            w - 36.0,
                            12.5,
                        ),
                        12.5,
                        pal.dim,
                    );
                    let mirror = self.native.component_mirror.clone();
                    for (i, id) in crate::components::CompId::ALL.iter().copied().enumerate() {
                        let row = comp_row_rect(c_comp, i);
                        if i > 0 {
                            p.line_segment(
                                [Pos2::new(row.left(), row.top()), Pos2::new(row.right(), row.top())],
                                Stroke::new(1.0, pal.line),
                            );
                        }
                        let ru = self.comp.row(id);
                        let downloading = ru.progress.as_ref().map(|pr| pr.active()).unwrap_or(false);
                        let installed = ru.installed;
                        let has_err = !installed && !downloading && ru.last_err.is_some();
                        let btn = comp_row_btn(row);
                        let tw = btn.left() - 16.0 - row.left();
                        // 第 1 行：文件名 + 约大小
                        p.text(
                            Pos2::new(row.left(), row.top() + 17.0),
                            egui::Align2::LEFT_CENTER,
                            id.file_name(),
                            egui::FontId::proportional(14.5),
                            pal.text,
                        );
                        let nw = text_w(id.file_name(), 14.5) + 10.0;
                        p.text(
                            Pos2::new(row.left() + nw, row.top() + 17.5),
                            egui::Align2::LEFT_CENTER,
                            &format!("约 {}", crate::components::approx_mb(id.file_size())),
                            egui::FontId::proportional(12.0),
                            pal.dim,
                        );
                        // 第 2 行：用途 + 压缩包大小
                        let sub = format!(
                            "{} · 压缩包 {} → 解压后约 {}",
                            id.purpose(),
                            crate::components::fmt_mb(id.archive_size()),
                            crate::components::approx_mb(id.file_size()),
                        );
                        p.text(
                            Pos2::new(row.left(), row.top() + 29.0),
                            egui::Align2::LEFT_TOP,
                            &theme::truncate(&sub, tw, 12.0),
                            egui::FontId::proportional(12.0),
                            pal.dim,
                        );
                        // 第 3 行：状态文字（未安装 / 进度 / 校验解压 / 已就绪 / 失败原因）
                        let status = crate::components::row_status_text(id, &ru);
                        let scolor = if downloading {
                            pal.accent_soft
                        } else if installed {
                            if ru.verified == Some(false) { pal.warn } else { pal.ok }
                        } else if has_err {
                            pal.bad
                        } else {
                            pal.dim
                        };
                        p.text(
                            Pos2::new(row.left(), row.top() + 54.0),
                            egui::Align2::LEFT_CENTER,
                            &theme::truncate(&status, tw, 12.0),
                            egui::FontId::proportional(12.0),
                            scolor,
                        );
                        // 进度条（下载 / 校验 / 解压中）：状态行下方 4px 细条
                        if let Some(pr) = ru.progress.as_ref().filter(|pr| pr.active()) {
                            let bar = Rect::from_min_size(
                                Pos2::new(row.left(), row.top() + 68.0),
                                Vec2::new(tw, 4.0),
                            );
                            p.rect_filled(bar, Rounding::same(2.0), pal.line);
                            let frac = pr.frac();
                            if frac > 0.0 {
                                p.rect_filled(
                                    Rect::from_min_size(
                                        bar.min,
                                        Vec2::new((tw * frac).max(4.0), 4.0),
                                    ),
                                    Rounding::same(2.0),
                                    pal.accent,
                                );
                            }
                        }
                        // 右侧唯一主操作按钮（按当前状态：下载 / 取消 / 重试 / 验证）
                        let (label, act, primary, tip): (&str, Act, bool, String) = if downloading {
                            ("取消", Act::CompCancel(id), false, "取消下载并删除临时文件".to_string())
                        } else if installed {
                            (
                                "验证",
                                Act::CompVerify(id),
                                false,
                                format!(
                                    "重新计算 {} 的 SHA-256，与内置组件包 {} 比对",
                                    id.file_name(),
                                    id.version()
                                ),
                            )
                        } else if has_err {
                            (
                                "重试",
                                Act::CompDownload(id),
                                true,
                                format!(
                                    "重新从 {} 下载 {}（约 {}）",
                                    crate::components::mirror_label(Some(&mirror)),
                                    id.file_name(),
                                    crate::components::approx_mb(id.file_size())
                                ),
                            )
                        } else {
                            (
                                "下载",
                                Act::CompDownload(id),
                                true,
                                format!(
                                    "从 {} 下载 {}（约 {}），解压并校验后放到组件目录",
                                    crate::components::mirror_label(Some(&mirror)),
                                    id.file_name(),
                                    crate::components::approx_mb(id.file_size())
                                ),
                            )
                        };
                        let resp = theme::hit(ui, btn, ("comp_btn", id.key())).on_hover_text(tip);
                        let focused = self.focus.push(btn, act.clone());
                        theme::draw_button_with(&p, &pal, btn, focused, resp.hovered(), label, primary);
                        theme::ensure_visible(ui, btn, focused, self.focus.moved);
                        if resp.clicked() {
                            self.pending = Some(act);
                        }
                    }
                    // 底部脚注 + 按钮（从右往左：打开组件目录最右，左边复制下载地址）
                    let (copy_r, open_r) = comp_foot_btns(c_comp);
                    let foot_y = open_r.center().y;
                    let foot = format!(
                        "下载源：{}（可在 native.json 的 component_mirror 换成镜像）· 校验不通过会自动删除临时文件",
                        crate::components::mirror_label(Some(&mirror)),
                    );
                    p.text(
                        Pos2::new(c_comp.left() + 18.0, foot_y),
                        egui::Align2::LEFT_CENTER,
                        &theme::truncate(&foot, copy_r.left() - 14.0 - (c_comp.left() + 18.0), 12.0),
                        egui::FontId::proportional(12.0),
                        pal.dim,
                    );
                    let cresp = theme::hit(ui, copy_r, "comp_copy_urls").on_hover_text(
                        "把 ffmpeg.exe.zip 与 libmpv-2.dll.zip 的下载地址复制到剪贴板（可粘贴到浏览器手动下载）",
                    );
                    let cfocused = self.focus.push(copy_r, Act::CompCopyUrls);
                    theme::draw_button(&p, copy_r, cfocused, cresp.hovered(), "复制下载地址", false);
                    theme::ensure_visible(ui, copy_r, cfocused, self.focus.moved);
                    if cresp.clicked() {
                        self.pending = Some(Act::CompCopyUrls);
                    }
                    let oresp = theme::hit(ui, open_r, "comp_open_dir").on_hover_text(format!(
                        "打开组件目录：{}",
                        crate::components::install_dir().display()
                    ));
                    let ofocused = self.focus.push(open_r, Act::CompOpenDir);
                    theme::draw_button(&p, open_r, ofocused, oresp.hovered(), "打开组件目录", false);
                    theme::ensure_visible(ui, open_r, ofocused, self.focus.moved);
                    if oresp.clicked() {
                        self.pending = Some(Act::CompOpenDir);
                    }
                    y = c_comp.bottom() + 12.0;

                    // 4. 播放控制：鼠标静止自动隐藏底部控制栏的等待秒数（默认 10 秒，0 = 永不隐藏）
                    let c_ctrl = Rect::from_min_size(Pos2::new(origin.x, y), Vec2::new(w, 112.0));
                    theme::soft_shadow(&p, c_ctrl, r);
                    theme::panel_box(&p, c_ctrl, pal.panel, false, r);
                    p.rect_stroke(c_ctrl, Rounding::same(r), Stroke::new(1.0, pal.line));
                    theme::section_head(&p, c_ctrl.min + Vec2::new(18.0, 14.0), "播放控制", 15.0);
                    theme::text(
                        &p,
                        c_ctrl.min + Vec2::new(18.0, 43.0),
                        &theme::truncate(
                            "播放时鼠标静止多少秒后自动隐藏底部控制栏（默认 10 秒；显隐时控制栏半透明浮在画面上）；「永不隐藏」即一直显示、画面底部让出控制条区域不遮挡画面。也可在 native.json 的 ctrl_hide_secs 填任意秒数（0 = 永不隐藏）。",
                            w - 36.0,
                            12.5,
                        ),
                        12.5,
                        pal.dim,
                    );
                    let mut ox = c_ctrl.min.x + 18.0;
                    for (secs, label, cw) in [
                        (5u64, "5 秒", 86.0_f32),
                        (10u64, "10 秒", 86.0),
                        (30u64, "30 秒", 86.0),
                        (60u64, "60 秒", 86.0),
                        (0u64, "永不隐藏", 112.0),
                    ] {
                        let rr = Rect::from_min_size(Pos2::new(ox, c_ctrl.min.y + 68.0), Vec2::new(cw, 34.0));
                        let resp = theme::hit(ui, rr, ("rb_ctrl_hide", secs as usize));
                        let focused = self.focus.push(rr, Act::SetCtrlHide(secs));
                        theme::draw_chip(
                            &p,
                            rr,
                            focused,
                            resp.hovered(),
                            label,
                            self.native.ctrl_hide_secs == secs,
                            13.5,
                        );
                        theme::ensure_visible(ui, rr, focused, self.focus.moved);
                        if resp.clicked() {
                            self.pending = Some(Act::SetCtrlHide(secs));
                        }
                        ox += cw + 10.0;
                    }
                    y = c_ctrl.bottom() + 12.0;

                    // 5. 投屏预缓存：老设备兼容投屏提前转码缓存后续内容（含下一集），默认 30 分钟
                    let c_cache = Rect::from_min_size(Pos2::new(origin.x, y), Vec2::new(w, 112.0));
                    theme::soft_shadow(&p, c_cache, r);
                    theme::panel_box(&p, c_cache, pal.panel, false, r);
                    p.rect_stroke(c_cache, Rounding::same(r), Stroke::new(1.0, pal.line));
                    theme::section_head(&p, c_cache.min + Vec2::new(18.0, 14.0), "投屏预缓存", 15.0);
                    theme::text(
                        &p,
                        c_cache.min + Vec2::new(18.0, 43.0),
                        &theme::truncate(
                            "老设备兼容投屏（本机转码）时提前转码并缓存后续内容，包含下一集；暂停播放时也继续缓存。默认 30 分钟，选「关闭」则仍边转边播。也可在 native.json 的 cast_precache_secs 填任意秒数（0 = 关闭）。",
                            w - 36.0,
                            12.5,
                        ),
                        12.5,
                        pal.dim,
                    );
                    let mut ox = c_cache.min.x + 18.0;
                    for (secs, label, cw) in [
                        (300u64, "5 分钟", 92.0_f32),
                        (900u64, "15 分钟", 92.0),
                        (1800u64, "30 分钟", 92.0),
                        (3600u64, "60 分钟", 92.0),
                        (0u64, "关闭", 86.0),
                    ] {
                        let rr = Rect::from_min_size(Pos2::new(ox, c_cache.min.y + 68.0), Vec2::new(cw, 34.0));
                        let resp = theme::hit(ui, rr, ("rb_cast_precache", secs as usize));
                        let focused = self.focus.push(rr, Act::SetCastPrecache(secs));
                        theme::draw_chip(
                            &p,
                            rr,
                            focused,
                            resp.hovered(),
                            label,
                            self.native.cast_precache_secs == secs,
                            13.5,
                        );
                        theme::ensure_visible(ui, rr, focused, self.focus.moved);
                        if resp.clicked() {
                            self.pending = Some(Act::SetCastPrecache(secs));
                        }
                        ox += cw + 10.0;
                    }
                    y = c_cache.bottom() + 12.0;

                    // 脚注
                    let foot = format!(
                        "RustBox v{} 原生客户端 · 数据目录 {}",
                        env!("CARGO_PKG_VERSION"),
                        self.state.data_dir.display()
                    );
                    p.text(
                        Pos2::new(origin.x + 4.0, y),
                        egui::Align2::LEFT_TOP,
                        &foot,
                        egui::FontId::proportional(12.5),
                        pal.faint,
                    );
                    p.text(
                        Pos2::new(origin.x + 4.0, y + 20.0),
                        egui::Align2::LEFT_TOP,
                        "快捷键：方向键移动 · Enter 确认 · Esc/Backspace 返回 · Tab 筛选频道 · 直接输入或按 / 搜索 · F 全屏 · 播放中按 ↑ 选中控制条按钮（进度条可点/拖、全屏、投屏）· 首页历史卡片悬停或选中后按 Delete 删除记录",
                        egui::FontId::proportional(12.5),
                        pal.faint,
                    );
                    y += 48.0;

                    let _ = ui.allocate_exact_size(Vec2::new(w, (y - origin.y).max(10.0)), Sense::hover());
                });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comp_card_geometry_lists_two_rows_and_footer_buttons() {
        // v0.3.41 方案 A：卡片固定高 270（与是否安装无关，两个组件始终都列两行）
        assert_eq!(comp_card_h(), 270.0);
        let card = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(1040.0, comp_card_h()));
        let r0 = comp_row_rect(card, 0);
        let r1 = comp_row_rect(card, 1);
        assert_eq!(r0.top(), 66.0);
        assert_eq!(r1.top(), 144.0);
        assert_eq!(r0.bottom(), r1.top());
        assert_eq!((r0.left(), r0.right()), (18.0, 1022.0));
        // 行内右侧按钮靠右缘、宽 96 高 32；文字区宽 = 按钮左侧 − 16 − 行左
        let b0 = comp_row_btn(r0);
        let b1 = comp_row_btn(r1);
        assert_eq!(b0.right(), r0.right());
        assert_eq!(b0.size(), Vec2::new(COMP_BTN_W, COMP_BTN_H));
        assert_eq!(b0.top(), r0.top() + 12.0);
        assert_eq!(b1.right(), r1.right());
        assert!(b0.left() - 16.0 - r0.left() > 700.0);
        // 进度条在状态行下方、按钮不压住文字 / 进度条
        assert!(r0.top() + 68.0 + 4.0 < r0.bottom());
        // 底部按钮：打开组件目录最右，复制下载地址在它左侧间隔 10；脚注文字不与按钮重叠
        let (copy, open) = comp_foot_btns(card);
        assert_eq!(open.right(), card.right() - 18.0);
        assert_eq!(open.size(), Vec2::new(108.0, 30.0));
        assert_eq!(copy.right(), open.left() - 10.0);
        assert_eq!(copy.top(), open.top());
        assert!(open.bottom() <= card.bottom() - 4.0);
        assert!(copy.left() - 14.0 - 18.0 > 400.0);
        // 行区与脚注区不重叠
        assert!(r1.bottom() <= copy.top());
    }

    #[test]
    fn cfg_card_metrics_computes_height_for_rows_and_warning() {
        // 无订阅源：信息 68 + 输入条 44 + 10 + 两行提示 18 + 16+16
        let (h, list_h, input_y, hint_y, warn_y) = cfg_card_metrics(0, false);
        assert_eq!(list_h, 0.0);
        assert_eq!(input_y, 68.0);
        assert_eq!(hint_y, 122.0);
        assert_eq!(warn_y, None);
        assert_eq!(h, 172.0);
        assert!((h - (hint_y + 50.0)).abs() < 0.01);
        // 1 个订阅源：列表 44（无行间距），输入条下移到 68+44+12
        let (h1, l1, i1, t1, w1) = cfg_card_metrics(1, false);
        assert_eq!(l1, 44.0);
        assert_eq!(i1, 124.0);
        assert_eq!(t1, 178.0);
        assert_eq!(w1, None);
        assert_eq!(h1, 228.0);
        // 3 个：3*44 = 132（圆角列表内无行间距）；带警告时卡片加高 22、警告行在第二行提示下方 20
        let (h3, l3, i3, t3, w3) = cfg_card_metrics(3, true);
        assert_eq!(l3, 132.0);
        assert_eq!(i3, 68.0 + 132.0 + 12.0);
        assert_eq!(t3, i3 + 44.0 + 10.0);
        assert_eq!(w3, Some(t3 + 18.0 + 20.0));
        assert_eq!(h3, t3 + 18.0 + 32.0 + 22.0);
        assert_eq!(h3 - h1, (l3 - l1) + 22.0);
    }

    #[test]
    fn site_info_popup_rect_sits_right_of_anchor_and_clamps_inside_bounds() {
        // v0.3.60：频道信息浮窗紧贴信息图标右侧 8px、纵向以图标居中、整体夹在内容区（顶栏下方）内
        let bounds = Rect::from_min_max(Pos2::new(0.0, 58.0), Pos2::new(1280.0, 720.0));
        let anchor = Rect::from_min_size(Pos2::new(222.0, 300.0), Vec2::new(24.0, 24.0));
        let (w, h) = (SITE_INFO_POP_W, 170.0);
        let card = site_info_popup_rect(anchor, w, h, bounds);
        assert_eq!(card.left(), anchor.right() + SITE_INFO_GAP);
        assert_eq!(card.width(), SITE_INFO_POP_W);
        assert_eq!(card.height(), 170.0);
        assert_eq!(card.center().y, anchor.center().y);
        assert!(bounds.contains_rect(card));
        // 贴右缘时左移回内容区内
        let right_anchor = Rect::from_min_size(Pos2::new(1240.0, 300.0), Vec2::new(24.0, 24.0));
        let c2 = site_info_popup_rect(right_anchor, w, h, bounds);
        assert!(c2.right() <= bounds.right() - 8.0 + 0.01);
        // 贴上下缘时纵向夹在顶栏下方 / 窗口底部内
        let top_anchor = Rect::from_min_size(Pos2::new(222.0, bounds.top()), Vec2::new(24.0, 24.0));
        let c3 = site_info_popup_rect(top_anchor, w, h, bounds);
        assert!(c3.top() >= bounds.top() + 8.0 - 0.01);
        let bot_anchor = Rect::from_min_size(
            Pos2::new(222.0, bounds.bottom() - 24.0),
            Vec2::new(24.0, 24.0),
        );
        let c4 = site_info_popup_rect(bot_anchor, w, h, bounds);
        assert!(c4.bottom() <= bounds.bottom() - 8.0 + 0.01);
    }

    #[test]
    fn dl_info_popup_rect_sits_left_of_anchor_and_clamps_inside_bounds() {
        // v0.3.56：下载信息悬停浮窗紧贴信息图标左侧 2px、纵向以图标居中、整体夹在内容区内
        let lay = DlInfoPopupLayout {
            w: DL_INFO_POP_W,
            h: 160.0,
            url_h: 19.0,
            raw_h: 0.0,
            path_h: 32.0,
            has_raw: false,
        };
        let bounds = Rect::from_min_max(Pos2::new(0.0, 58.0), Pos2::new(1280.0, 720.0));
        // 已完成行只有一个「播放」按钮：图标圆心 x = 1264 − 16 − 72 − 10 − 13 = 1153，行中心 y = 164
        let anchor = Rect::from_min_size(Pos2::new(1140.0, 151.0), Vec2::new(26.0, 26.0));
        let card = dl_info_popup_rect(anchor, &lay, bounds);
        assert_eq!(card.right(), anchor.left() - 2.0);
        assert_eq!(card.width(), DL_INFO_POP_W);
        assert_eq!(card.center().y, anchor.center().y);
        assert!(bounds.contains_rect(card));
        // 图标靠左 / 靠上下边缘时仍不越出内容区
        let left_anchor = Rect::from_min_size(Pos2::new(40.0, 151.0), Vec2::new(26.0, 26.0));
        let c2 = dl_info_popup_rect(left_anchor, &lay, bounds);
        assert!(c2.left() >= bounds.left() + 8.0 - 0.01);
        let top_anchor = Rect::from_min_size(Pos2::new(1140.0, bounds.top()), Vec2::new(26.0, 26.0));
        let c3 = dl_info_popup_rect(top_anchor, &lay, bounds);
        assert!(c3.top() >= bounds.top() + 8.0 - 0.01);
        let bot_anchor = Rect::from_min_size(
            Pos2::new(1140.0, bounds.bottom() - 26.0),
            Vec2::new(26.0, 26.0),
        );
        let c4 = dl_info_popup_rect(bot_anchor, &lay, bounds);
        assert!(c4.bottom() <= bounds.bottom() - 8.0 + 0.01);
    }
}
