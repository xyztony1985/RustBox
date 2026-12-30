//! 原生客户端界面（v0.3 RustBox）：egui 自绘 + libmpv 嵌入播放。
//!
//! 设计目标：像传统 TVBox 一样，双击打开就是自己的窗口（无浏览器、无地址栏），
//! 方向键/回车/返回键即可完成 选频道 → 分类 → 详情 → 播放 全流程；
//! 顶栏只要「点播 / 直播 / 设置」+ 常驻搜索框；点播页左侧是频道栏（筛选 / 标签 / 响应时间排序）；
//! 界面支持浅色 / 深色并默认跟随系统。

mod player;
mod sites;
mod theme;
mod views;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Pos2, Rect, Rounding, Stroke, Vec2};
use serde::{Deserialize, Serialize};

use crate::cms::{ListPage, VideoDetail, VideoItem};
use crate::config::{ConfigSource, Site};
use crate::dlna::CastDevice;
use crate::live::LiveGroup;
use crate::mpv::{Mpv, MpvEvent};
use crate::parse::ResolveOutcome;
use crate::server::AppState;
use sites::{ProbeState, SiteLabel, SortMode};

pub use player::PlayerState;
pub use theme::{Act, Dir, Focus, ThemePref};

/// 顶部搜索框的 egui 控件 id
pub const ID_TOP_SEARCH: &str = "rb_top_search";
/// 侧栏频道筛选框的 egui 控件 id
pub const ID_SITE_FILTER: &str = "rb_site_filter";
/// 设置页配置输入框的 egui 控件 id
pub const ID_SETTINGS_INPUT: &str = "rb_settings_input";
/// 本地页搜索框的 egui 控件 id（v0.3.53）
pub const ID_LOCAL_SEARCH: &str = "rb_local_search";
/// 最多保存 / 列表展示的配置源数量
pub const SOURCES_CAP: usize = 12;

/// 最近搜索最多保留 / 浮窗展示的条数
pub(crate) const SEARCH_HIST_MAX: usize = 8;
/// 搜索历史浮窗与搜索条之间的间距
pub(crate) const SEARCH_POP_GAP: f32 = 6.0;
/// 搜索历史浮窗标题行高度（「最近搜索」+ 右侧「点击即可搜索」）
pub(crate) const SEARCH_POP_HEAD_H: f32 = 30.0;
/// 搜索历史浮窗条目行高
pub(crate) const SEARCH_POP_ROW_H: f32 = 38.0;
/// 搜索历史浮窗最小宽度（搜索条更窄时按此宽度展示）
pub(crate) const SEARCH_POP_MIN_W: f32 = 264.0;

/// 把一次搜索词记入最近搜索：去掉首尾空白、去重、最新在前，最多 `SEARCH_HIST_MAX` 条（纯函数便于测试）。
pub(crate) fn push_search_history(hist: &mut Vec<String>, word: &str) {
    let w = word.trim();
    if w.is_empty() {
        return;
    }
    hist.retain(|x| x != w);
    hist.insert(0, w.to_string());
    hist.truncate(SEARCH_HIST_MAX);
}

/// 删除一条最近搜索词；返回是否真的删除了（纯函数便于测试）。
pub(crate) fn remove_search_history(hist: &mut Vec<String>, word: &str) -> bool {
    let n = hist.len();
    hist.retain(|x| x != word);
    hist.len() != n
}

/// 搜索历史浮窗矩形：位于顶栏搜索条正下方 `SEARCH_POP_GAP`，宽度同搜索条（下限 `SEARCH_POP_MIN_W`），
/// 高度 = 标题行 + 条目行；水平夹在窗口左右各 8px 内，垂直不越过窗口底部 8px（纯函数便于测试）。
pub(crate) fn search_popup_rect(anchor: Rect, screen: Rect, rows: usize) -> Rect {
    let w = anchor.width().max(SEARCH_POP_MIN_W);
    let h = SEARCH_POP_HEAD_H + rows as f32 * SEARCH_POP_ROW_H;
    let mut left = anchor.left();
    if left + w > screen.right() - 8.0 {
        left = screen.right() - 8.0 - w;
    }
    if left < screen.left() + 8.0 {
        left = screen.left() + 8.0;
    }
    let top = (anchor.bottom() + SEARCH_POP_GAP).min(screen.bottom() - h - 8.0).max(screen.top() + 8.0);
    Rect::from_min_size(Pos2::new(left, top), Vec2::new(w, h))
}

/// 设置页「配置」列表的展示顺序：按已保存列表的原始顺序（切换启用当时不改顺序）；
/// 当前启用的配置若不在已保存列表里则补在最前；去重。
pub(crate) fn sources_displayed(active: Option<&ConfigSource>, saved: &[ConfigSource]) -> Vec<ConfigSource> {
    let mut out: Vec<ConfigSource> = Vec::new();
    if let Some(a) = active {
        if !saved.contains(a) {
            out.push(a.clone());
        }
    }
    for s in saved {
        if !out.contains(s) {
            out.push(s.clone());
        }
    }
    out
}

/// 把一个配置源记入已保存列表：已存在则保持原位置不变（切换启用不把选中项移到最前），
/// 新配置插到最前；最多保留 `SOURCES_CAP` 条。返回列表是否变化。
pub(crate) fn remember_source(saved: &mut Vec<ConfigSource>, src: ConfigSource) -> bool {
    if saved.contains(&src) {
        return false;
    }
    saved.insert(0, src);
    saved.truncate(SOURCES_CAP);
    true
}

/// 把当前启用的配置源移到列表最前（再次进入设置页时调用，列表顺序到这时才调整）。
/// 返回列表是否变化。
pub(crate) fn promote_source(saved: &mut Vec<ConfigSource>, active: Option<&ConfigSource>) -> bool {
    let Some(a) = active else { return false };
    let Some(pos) = saved.iter().position(|s| s == a) else {
        return false;
    };
    if pos == 0 {
        return false;
    }
    let s = saved.remove(pos);
    saved.insert(0, s);
    true
}

/// 本地页（v0.3.53）：「全部视频」条目汇总——各文件夹扫描结果依次拼上，再补上未分组里未出现过的文件
/// （按路径忽略大小写去重）；已出现在文件夹里的文件在「全部视频」中按只读条目展示（`ungrouped = false`）。
pub(crate) fn local_all_entries(
    scans: &[Vec<crate::local::LocalFile>],
    ungrouped: &[crate::local::LocalFile],
) -> Vec<crate::local::Entry> {
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<crate::local::Entry> = Vec::new();
    let add = |f: &crate::local::LocalFile, ung: bool, seen: &mut Vec<String>, out: &mut Vec<crate::local::Entry>| {
        let key = f
            .path
            .trim()
            .trim_end_matches(['\\', '/'])
            .to_lowercase();
        if seen.iter().any(|s| s == &key) {
            return;
        }
        seen.push(key);
        out.push(crate::local::Entry::from_file(f, ung));
    };
    for scan in scans {
        for f in scan {
            add(f, false, &mut seen, &mut out);
        }
    }
    for f in ungrouped {
        add(f, true, &mut seen, &mut out);
    }
    out
}

/// 单个文件夹扫描结果 → 本地页条目（只读，不可单独移出）
pub(crate) fn local_folder_entries(scan: &[crate::local::LocalFile]) -> Vec<crate::local::Entry> {
    scan.iter().map(|f| crate::local::Entry::from_file(f, false)).collect()
}

/// 「未分组」文件 → 本地页条目（可单独 × 移出）
pub(crate) fn local_ungrouped_entries(list: &[crate::local::LocalFile]) -> Vec<crate::local::Entry> {
    list.iter().map(|f| crate::local::Entry::from_file(f, true)).collect()
}

/// 测速并发度与单站超时（350 站实测：并发 10 / 6s 全量约 90s，并发 28 / 5s 约 20~30s）
const PROBE_CONCURRENCY: usize = 28;
const PROBE_TIMEOUT_SECS: u64 = 5;
/// 聚合搜索：逐站流式回传（边搜边显示），并发与单站超时
const SEARCH_CONCURRENCY: usize = 24;
const SEARCH_TIMEOUT_SECS: u64 = 8;

// ───────────────────────────── 基础类型 ─────────────────────────────

#[derive(Clone, PartialEq, Debug)]
pub enum Route {
    Home,
    List,
    Detail,
    Search,
    Live,
    /// 本地视频（v0.3.53）
    Local,
    /// 下载管理（v0.3.54）
    Download,
    Fav,
    Settings,
}

/// 本地页左侧分组（v0.3.53）
#[derive(Clone, Debug, PartialEq, Default)]
pub enum LocalGroup {
    /// 全部视频（未分组 + 所有已添加文件夹，按路径去重）
    #[default]
    All,
    /// 某个已添加的文件夹（`native.local_folders` 下标）
    Folder(usize),
    /// 未分组（单独打开 / 拖入的文件）
    Ungrouped,
}

/// 本地页状态（v0.3.53）
pub struct LocalState {
    pub group: LocalGroup,
    /// 搜索框（输入即过滤）
    pub query: String,
    /// 当前分组下（未搜索）的全部条目
    pub base: Vec<crate::local::Entry>,
    /// 搜索过滤后的条目（界面展示 + 点击播放的下标）
    pub shown: Vec<crate::local::Entry>,
    /// 已添加文件夹的扫描结果缓存（与 `native.local_folders` 一一对应）
    pub scans: Vec<Vec<crate::local::LocalFile>>,
}

impl Default for LocalState {
    fn default() -> Self {
        Self {
            group: LocalGroup::All,
            query: String::new(),
            base: Vec::new(),
            shown: Vec::new(),
            scans: Vec::new(),
        }
    }
}

/// 页面加载状态
#[derive(Clone, Debug, Default)]
pub enum Load {
    #[default]
    Idle,
    Loading,
    Done,
    Err(String),
}

impl Load {
    pub fn is_loading(&self) -> bool {
        matches!(self, Load::Loading)
    }
}

pub enum Msg {
    ConfigDone(Result<(), String>),
    Home { site: String, res: Result<ListPage, String>, ms: u32 },
    List { site: String, tid: String, pg: i64, res: Result<ListPage, String> },
    Detail { site: String, id: String, res: Result<VideoDetail, String> },
    /// 聚合搜索：单个站点的结果（边搜边回传，先到先显示）；`seq` 标识本次搜索，旧任务回包直接丢弃
    SearchOne { seq: u64, wd: String, key: String, name: String, res: Result<Vec<VideoItem>, String> },
    /// 聚合搜索：全部站点已返回
    SearchDone { seq: u64, wd: String },
    Live { idx: usize, res: Result<Vec<LiveGroup>, String> },
    /// 单个频道的测速结果：`Ok((耗时 ms, 顺带取回的首页))`
    Probe { epoch: u64, key: String, out: Result<(u32, ListPage), ()> },
    Resolved { seq: u64, out: ResolveOutcome },
    /// 详情页批量下载（v0.3.63）：单集地址解析完成（成功由主线程加入下载队列）
    BatchDlResolved { seq: u64, ep_idx: usize, out: ResolveOutcome },
    Image { url: String, res: Result<egui::ColorImage, String> },
    Mpv(MpvEvent),
    /// WebView2 播放引擎（v0.3.22）：播放页通过 IPC 回传的事件（JSON 字符串）
    WebView(String),
    /// 投屏：局域网设备扫描完成
    CastScan { seq: u64, res: Result<Vec<CastDevice>, String> },
    /// 投屏：向设备下发播放 / 切集指令的结果
    CastPlayed { seq: u64, dev: CastDevice, res: Result<(), String> },
    /// 投屏（v0.3.6）：后台探测片源并启动本机转码中继完成；成功后再预热下发（不阻塞界面）
    CastRelayReady {
        seq: u64,
        dev: CastDevice,
        title: String,
        start_ms: i64,
        res: Result<Arc<crate::castrelay::Relay>, String>,
    },
    /// 投屏（v0.3.29）：平滑切换——后台新中继已启动并预热就绪（旧中继此时仍在服务电视）
    CastSwitchReady { seq: u64, res: Result<Arc<crate::castrelay::Relay>, String> },
    /// 投屏（v0.3.29）：平滑切换——向电视下发新地址的结果（成功才停旧中继）
    CastSwitchDone { seq: u64, res: Result<(), String> },
    /// 投屏（v0.3.24）：下一集提前解析 + 预转码完成；切到下一集时片源 / 起点一致即可直接接管
    CastNextReady {
        epoch: u64,
        ep_idx: usize,
        src: String,
        start_ms: i64,
        res: Result<Arc<crate::castrelay::Relay>, String>,
    },
    /// 投屏：停止指令的结果
    CastStopped { seq: u64, res: Result<(), String> },
    /// 投屏（v0.3.42）：状态轮询结果（播放状态 / 进度 / 音量）；`ctl_seq` 用于丢弃动作前发起的过期回包
    CastStatus { seq: u64, ctl_seq: u64, res: Result<crate::dlna::RemoteStatus, String> },
    /// 投屏（v0.3.42）：暂停 / 继续 / 拖动 / 音量 / 静音指令结果
    CastCtlDone { seq: u64, label: &'static str, res: Result<(), String> },
    /// 可选组件（v0.3.41）：后台 SHA-256 校验完成
    CompVerified { id: crate::components::CompId, res: Result<bool, String> },
}

/// 最近投屏设备最多记住多少台（超出只保留最近的前若干个）
pub const CAST_RECENT_CAP: usize = 8;

/// 平滑切换被取消（被更新目标 / 断开投屏取代）时后台准备的哨兵错误，不提示用户
const CAST_SWITCH_CANCELLED: &str = "__cast_switch_cancelled__";

/// 投屏设备在「最近投屏」记录里的稳定键：优先用 UDN（设备唯一标识），其次控制地址，最后名称 + 地址。
pub fn cast_dev_key(d: &CastDevice) -> String {
    let udn = d.udn.trim();
    if !udn.is_empty() {
        return format!("udn:{}", udn.to_ascii_lowercase());
    }
    let ctl = d.control_url.trim();
    if !ctl.is_empty() {
        return format!("url:{}", ctl);
    }
    format!("name:{}@{}", d.name.trim(), d.addr.trim())
}

/// 把 `key` 记为最近一次投屏的设备（去重后插到最前，最多保留 `cap` 条）。
pub fn note_cast_recent(list: &mut Vec<String>, key: &str, cap: usize) {
    if key.is_empty() || cap == 0 {
        return;
    }
    list.retain(|k| k != key);
    list.insert(0, key.to_string());
    list.truncate(cap);
}

/// 按「最近投屏」记录把设备重排：记录里有的按最近顺序排在最前，其余保持原扫描顺序（`sort_by_key` 稳定）。
/// 用下标而不是复制设备，频道 / 设备对象本身不变。
pub fn order_cast_devices(devs: &mut [CastDevice], recent: &[String]) {
    let rank = |d: &CastDevice| recent.iter().position(|k| *k == cast_dev_key(d)).unwrap_or(usize::MAX);
    devs.sort_by_key(rank);
}

/// 老设备兼容「平滑切换」目标（v0.3.29）：要切到的片源 / 起点（拖动进度、换集、换台都走这里）。
#[derive(Clone, Debug)]
pub struct CastGoal {
    pub url: String,
    pub title: String,
    pub ua: String,
    pub referer: String,
    pub start_ms: i64,
    /// 用户主动操作（拖动 / 换集）：失败时 toast 提示；自动流程静默
    pub manual: bool,
}

/// 平滑切换中的新中继（v0.3.29）：旧中继继续给电视供流，新中继在后台启动并预热；
/// 预热就绪后才向电视下发新链接，下发成功后才停旧中继——电视端不出现链接失效 / 网络不通中断。
pub struct CastSwitch {
    /// 本次切换请求代号（与 `CastState::switch_seq` 比较，丢弃过期回包）
    pub seq: u64,
    pub goal: CastGoal,
    /// 取消标记：目标被替换 / 断开投屏时置 true，后台准备线程提前停掉新中继
    pub cancel: Arc<AtomicBool>,
    /// 新中继（后台准备完成后填入；下一集预转码直接接管时一开始就有）
    pub relay: Option<Arc<crate::castrelay::Relay>>,
    /// 已进入「向电视下发新地址」阶段
    pub committing: bool,
    /// 下发期间又来的最新目标：本次下发成功后立刻接着准备（不打断电视刚切过去的新会话）
    pub queued: Option<CastGoal>,
    /// 与 `queued` 一起排队的下一集预转码中继（v0.3.47）：排队期间保留、不下发也不停，
    /// 等本次下发成功后直接用它接管（否则预转好的几十分钟缓存被白白扔掉、还得重新转码）
    pub queued_relay: Option<Arc<crate::castrelay::Relay>>,
}

impl CastSwitch {
    /// 界面 / 日志用的目标位置（下发中若有排队目标，以最新目标为准）
    pub fn target_ms(&self) -> i64 {
        self.queued
            .as_ref()
            .map(|g| g.start_ms)
            .unwrap_or(self.goal.start_ms)
            .max(0)
    }

    /// 接收一个新的切换目标：
    /// - 准备阶段（尚未下发）：取消旧准备、换成最新目标并返回 true（调用方按新 `seq` 重新准备）；
    /// - 下发阶段：只把最新目标排队并返回 false（等 `CastSwitchDone` 成功后取 `queued` 再准备）。
    pub fn accept_new_goal(&mut self, seq: u64, goal: CastGoal) -> bool {
        if self.committing {
            // 排队目标被更新的目标取代：旧排队中继不再需要，立即停掉（释放 ffmpeg 与缓存）
            if let Some(r) = self.queued_relay.take() {
                r.stop();
            }
            self.queued = Some(goal);
            return false;
        }
        self.cancel.store(true, Ordering::Relaxed);
        if let Some(r) = self.relay.take() {
            r.stop();
        }
        if let Some(r) = self.queued_relay.take() {
            r.stop();
        }
        // 新目标用新的取消标记（被替换的旧线程仍持有已置 true 的旧标记）
        self.cancel = Arc::new(AtomicBool::new(false));
        self.queued = None;
        self.seq = seq;
        self.goal = goal;
        true
    }

    /// 取走排队的最新目标（下发成功后调用）。
    pub fn take_queued(&mut self) -> Option<CastGoal> {
        self.queued.take()
    }

    /// 画面覆盖层的切换提示文案（v0.3.29）。
    pub fn overlay_text(&self) -> String {
        let ts = crate::castrelay::fmt_ms(self.target_ms());
        if self.committing || self.relay.is_some() {
            format!("新位置 {} 已就绪，正在切换电视…", ts)
        } else {
            format!("正在准备新位置 {}…电视继续播放当前内容", ts)
        }
    }
}

/// 投屏中电视回报的远程状态（v0.3.42）：投屏面板状态行 / 进度 / 播放控制用。
#[derive(Clone, Debug, Default)]
pub struct CastRemote {
    /// `PLAYING` / `PAUSED_PLAYBACK` / `STOPPED` / `TRANSITIONING` / `NO_MEDIA_PRESENT`（空 = 尚未轮询到）
    pub state: String,
    /// 最近一次轮询到的位置（毫秒，相对 TV 本次媒体时间轴）
    pub position_ms: i64,
    /// 最近一次轮询到的媒体时长（毫秒；0 = 未知 / 直播）
    pub duration_ms: i64,
    /// 最近一次轮询结果的时刻（播放中据此平滑推进界面进度）
    pub at: Option<Instant>,
    pub volume: Option<u8>,
    pub muted: Option<bool>,
    pub updated_at: Option<Instant>,
}

impl CastRemote {
    /// 播放中按经过的毫秒数向前推进（暂停 / 停止 / 未知状态不推进）。
    pub fn position_with_elapsed(&self, elapsed_ms: i64) -> i64 {
        let base = self.position_ms.max(0);
        if self.state == "PLAYING" && elapsed_ms > 0 {
            base.saturating_add(elapsed_ms)
        } else {
            base
        }
    }

    pub fn position_at(&self, now: Instant) -> i64 {
        let el = self
            .at
            .map(|t| now.saturating_duration_since(t).as_millis().min(i64::MAX as u128) as i64)
            .unwrap_or(0);
        self.position_with_elapsed(el)
    }

    pub fn is_paused(&self) -> bool {
        matches!(self.state.as_str(), "PAUSED_PLAYBACK" | "PAUSED_RECORDING")
    }
}

/// 投屏面板状态（v0.3.2）。
#[derive(Default)]
pub struct CastState {
    /// 投屏面板是否打开
    pub open: bool,
    /// 正在搜索设备
    pub scanning: bool,
    pub devices: Vec<CastDevice>,
    /// 当前键盘 / 鼠标选中的设备下标（v0.3.23：`None` = 未选中任何设备，点列表项即连接）
    pub sel: Option<usize>,
    /// 正在投屏的设备（None = 未投屏）
    pub active: Option<CastDevice>,
    /// 正在向设备下发指令
    pub busy: bool,
    /// 最近一次投屏错误（显示在面板状态行）
    pub err: String,
    pub scan_seq: u64,
    pub req_seq: u64,
    /// 老设备兼容：先由本机转码为 MPEG-TS 再发给电视（持久化到 native.json 的 cast_compat）
    pub compat: bool,
    /// 老设备兼容模式下的本机转码中继（None = 未启用）；用 Arc 便于后台线程等它预热就绪
    pub relay: Option<std::sync::Arc<crate::castrelay::Relay>>,
    /// 已经提示过的中继错误（避免每帧重复 toast）
    pub relay_err: String,
    /// 已提示过「电视还没连上本机转码服务」
    pub relay_warned: bool,
    /// 老设备兼容：当前中继会话的起点偏移（毫秒；拖动 / 快进 / 自动续播后更新）
    pub pos_base_ms: i64,
    /// 老设备兼容：电视连上当前会话的时刻（用它 + `pos_base_ms` 估算电视播放位置）
    pub pos_t0: Option<std::time::Instant>,
    /// 上一帧电视是否已连接（检测「连上后又断开」）
    pub relay_client: bool,
    /// 自动续播：已尝试次数 / 首次尝试时间 / 计划下一次尝试的时刻
    pub resume_tries: u32,
    pub resume_since: Option<std::time::Instant>,
    pub resume_at: Option<std::time::Instant>,
    /// 自动续播放弃（多次失败）：界面改为提示手动重新连接
    pub resume_failed: bool,
    /// 下一集预转码（v0.3.24）：当前集转码空闲（提前缓到上限 / 已转完）后，后台把下一集也解析并提前转好缓存
    pub next_relay: Option<std::sync::Arc<crate::castrelay::Relay>>,
    /// 下一集预转码对应的集序号 / 解析后的片源地址 / 起转偏移（切集时与请求一致才接管）
    pub next_ep: Option<usize>,
    pub next_src: String,
    pub next_start_ms: i64,
    /// 下一集预转码任务代号：换集 / 拖动 / 断开 / 重置时递增，迟到的回包直接丢弃
    pub next_epoch: u64,
    /// 已为哪一集发起过「下一集预转码」（避免每帧重复发起）
    pub next_started: Option<usize>,
    /// 平滑切换（v0.3.29）：准备新位置 / 切换电视期间保留旧中继继续服务
    pub switch: Option<CastSwitch>,
    /// 平滑切换请求代号（每次新请求 / 取消自增）
    pub switch_seq: u64,
    /// 当前中继开始向电视提供服务的时刻（v0.3.29：无连接防火墙提示从这时起算，不含新中继预热耗时）
    pub relay_serve_t0: Option<std::time::Instant>,
    /// v0.3.42：电视远程状态（仅投屏面板打开时轮询）
    pub remote: CastRemote,
    /// v0.3.42：状态轮询代号 / 在途标记 / 上次发起时刻
    pub status_seq: u64,
    pub status_inflight: bool,
    pub last_poll_at: Option<Instant>,
    /// v0.3.42：控制指令代号（动作完成后强制刷新一次；动作前发起的轮询回包作废）
    pub ctl_seq: u64,
}

#[derive(Clone)]
pub struct ListState {
    pub site_key: String,
    pub site_name: String,
    pub tid: String,
    pub name: String,
    pub pg: i64,
    pub data: Option<ListPage>,
    pub load: Load,
}

#[derive(Clone)]
pub struct DetailState {
    pub site_key: String,
    pub site_name: String,
    pub id: String,
    pub data: Option<VideoDetail>,
    pub load: Load,
    pub src_idx: usize,
    pub ep_idx: usize,
    /// 批量下载选集弹窗状态（v0.3.63；None = 未打开）
    pub batch_popup: Option<BatchDlPopup>,
    /// 本详情页会话内批量解析失败的剧集（线路下标, 集下标）：重开弹窗显示「上次解析失败」可勾选重试；
    /// 重新加载详情页 / 切线路时清空
    pub batch_failed: std::collections::BTreeSet<(usize, usize)>,
}

/// 批量下载弹窗的会话状态（v0.3.63）：已勾选的剧集下标 + Shift 连选锚点
#[derive(Clone, Default)]
pub struct BatchDlPopup {
    pub sel: std::collections::BTreeSet<usize>,
    pub anchor: Option<usize>,
}

/// 批量下载弹出网格里每个剧集格的状态（v0.3.63）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchEpKind {
    /// 无任务：可勾选，解析后入队
    Free,
    /// 已有任务但下载失败：可勾选，直接 resume 重试（不重新解析）
    Retry,
    /// 上次批量解析失败（无任务）：可勾选，重新解析
    ParseFailed,
    /// 已完成：不可选
    Done,
    /// 排队中 / 下载中 / 合并中 / 已暂停：不可选（附下载状态与百分比）
    Busy(crate::download::DlState, Option<u8>),
}

impl BatchEpKind {
    pub fn selectable(self) -> bool {
        matches!(self, BatchEpKind::Free | BatchEpKind::Retry | BatchEpKind::ParseFailed)
    }
}

/// 由下载任务摘要 + 上次解析失败标记判定剧集格状态（纯函数便于测试）
pub fn batch_ep_kind(hint: Option<&crate::download::DlHint>, parse_failed: bool) -> BatchEpKind {
    use crate::download::DlState;
    match hint {
        Some(h) => match h.state {
            DlState::Failed => BatchEpKind::Retry,
            DlState::Done => BatchEpKind::Done,
            s => {
                let pct = if matches!(s, DlState::Running | DlState::Merging) {
                    h.pct
                } else {
                    None
                };
                BatchEpKind::Busy(s, pct)
            }
        },
        None if parse_failed => BatchEpKind::ParseFailed,
        None => BatchEpKind::Free,
    }
}

/// 全选：所有可选剧集（无任务 / 失败可重试 / 上次解析失败）
pub fn batch_select_all(kinds: &[BatchEpKind]) -> std::collections::BTreeSet<usize> {
    kinds
        .iter()
        .enumerate()
        .filter(|(_, k)| k.selectable())
        .map(|(i, _)| i)
        .collect()
}

/// 仅未下载：只选没有任何任务的剧集（不选失败任务与上次解析失败）
pub fn batch_select_undownloaded(kinds: &[BatchEpKind]) -> std::collections::BTreeSet<usize> {
    kinds
        .iter()
        .enumerate()
        .filter(|(_, k)| matches!(k, BatchEpKind::Free))
        .map(|(i, _)| i)
        .collect()
}

/// Shift 连选：把 a..=b（按集序）之间所有可选剧集设为选中（置灰跳过）
pub fn batch_range_select(
    sel: &mut std::collections::BTreeSet<usize>,
    kinds: &[BatchEpKind],
    a: usize,
    b: usize,
) {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    for i in lo..=hi {
        if kinds.get(i).map(|k| k.selectable()).unwrap_or(false) {
            sel.insert(i);
        }
    }
}

/// 弹窗底部摘要第一行
pub fn batch_summary_line1(selected: usize) -> String {
    format!(
        "已选 {} 集 · 最多同时下载 {} 集，其余自动排队",
        selected,
        crate::download::MAX_ACTIVE
    )
}

/// 弹窗底部摘要第二行（含重试 / 重新解析时显示；否则返回 None）
pub fn batch_summary_line2(retry_n: usize, reparse_n: usize) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if retry_n > 0 {
        parts.push(format!("{} 集重试", retry_n));
    }
    if reparse_n > 0 {
        parts.push(format!("{} 集重新解析", reparse_n));
    }
    if parts.is_empty() {
        None
    } else {
        Some(format!("含 {}", parts.join(" / ")))
    }
}

/// 批量下载结束（或停止）时的 Toast 文案（纯函数便于测试）。
/// `failed` 是解析失败的集下标（0 起），文案里按集序转成「第 N 集」。
pub fn batch_done_text(ok: usize, skipped: usize, failed: &[usize], stopped: bool) -> String {
    if stopped {
        return format!("已停止解析（已加入 {} 集）", ok);
    }
    if ok == 0 && skipped == 0 {
        return format!("批量下载失败：{} 集地址均解析失败", failed.len());
    }
    if failed.is_empty() && skipped == 0 {
        return format!("批量下载已加入 {} 集（在顶栏「下载」页查看）", ok);
    }
    let mut s = format!("批量下载：已加入 {} 集", ok);
    if !failed.is_empty() {
        let mut fs: Vec<usize> = failed.to_vec();
        fs.sort_unstable();
        fs.dedup();
        const SHOW: usize = 6;
        let shown: Vec<String> = fs.iter().take(SHOW).map(|i| (i + 1).to_string()).collect();
        let list = if fs.len() > SHOW {
            format!("{}等", shown.join("、"))
        } else {
            shown.join("、")
        };
        s.push_str(&format!("，{} 集解析失败（第{}集）", fs.len(), list));
    }
    if skipped > 0 {
        s.push_str(&format!("，{} 集已有任务已跳过", skipped));
    }
    s
}

/// 批量下载弹窗卡片矩形：宽 min(720, 可用宽−48)，高 min(560, 可用高−32)，居中（纯函数便于测试）
pub fn batch_card_rect(full: Rect) -> Rect {
    let w = 720.0f32.min((full.width() - 48.0).max(300.0));
    let h = 560.0f32.min((full.height() - 32.0).max(300.0));
    Rect::from_center_size(full.center(), Vec2::new(w, h))
}

/// 批量下载弹窗剧集网格列数：默认 6 列，窄卡片依次 5 / 4 列（纯函数便于测试）。
/// 内容宽 = 卡片宽 − 44（左右各 22 内边距）；每列至少约 96 宽（列距 8）。
pub fn batch_grid_cols(card_w: f32) -> usize {
    let inner = (card_w - 44.0).max(80.0);
    (((inner + 8.0) / 104.0).floor() as usize).clamp(2, 8)
}

/// 一次批量解析任务（v0.3.63）：详情页提交的选集快照；后台按集序并发解析（上限 2），
/// 每集成功即加入下载队列；全部结束（或用户停止且进行中的解析返回）后汇总 Toast。
pub struct BatchJob {
    pub seq: u64,
    /// 单集影片「下载」按钮触发（不走批量汇总文案）
    pub single: bool,
    pub site_key: String,
    pub detail_id: String,
    pub src_idx: usize,
    pub title: String,
    pub ep_total: usize,
    /// 提交时该线路的完整剧集快照（切线路后仍可继续解析）
    pub episodes: Vec<crate::cms::Episode>,
    /// 需要解析的剧集下标（按集序）
    pub queue: Vec<usize>,
    /// 下一个待提交解析的 `queue` 位置
    pub next: usize,
    /// 正在解析中的请求数
    pub inflight: usize,
    /// 已返回结果的请求数（入口进度显示 `processed / total`）
    pub processed: usize,
    /// 需要解析的总数（`queue.len()`）
    pub total: usize,
    /// 已成功加入 / 继续的集数
    pub ok: usize,
    /// 解析完成时发现已有任务而跳过的集数
    pub skipped: usize,
    /// 解析失败的集下标
    pub failed: Vec<usize>,
    /// 用户点了「停止剩余解析」：不再提交新解析，等进行中的返回后收尾
    pub stopped: bool,
    pub referer: String,
    pub ad_filter: bool,
    /// 最近一次成功创建的任务显示名（单集「下载」提示用）
    pub last_name: String,
}

/// 批量解析并发上限（对站点接口温和）
pub const BATCH_RESOLVE_CONCURRENCY: usize = 2;

#[derive(Clone)]
pub struct SearchHit {
    pub site_key: String,
    pub site_name: String,
    pub item: VideoItem,
}

pub struct SearchState {
    pub wd: String,
    pub loading: bool,
    pub done: bool,
    pub hits: Vec<SearchHit>,
    pub error: String,
    /// 本次搜索的站点总数 / 已返回数 / 失败数（用于进度显示）
    pub total: usize,
    pub finished: usize,
    pub failed: usize,
    /// 本次搜索的序号（每次发起搜索自增；用于丢弃上一次搜索迟到的结果）
    pub seq: u64,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            wd: String::new(),
            loading: false,
            done: false,
            hits: Vec::new(),
            error: String::new(),
            total: 0,
            finished: 0,
            failed: 0,
            seq: 0,
        }
    }
}

pub struct LiveState {
    pub source_idx: usize,
    pub groups: Vec<LiveGroup>,
    pub group_idx: usize,
    pub load: Load,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct FavItem {
    pub site: String,
    pub id: String,
    pub name: String,
    pub pic: String,
    pub remarks: String,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
pub struct HistItem {
    pub site: String,
    pub id: String,
    pub name: String,
    pub pic: String,
    pub ep_idx: usize,
    pub src_idx: usize,
    pub ts: u64,
}

/// 从观看历史里移除一条（site + id 同时匹配）；返回是否真的移除了。
fn drop_hist(hist: &mut Vec<HistItem>, site: &str, id: &str) -> bool {
    let n0 = hist.len();
    hist.retain(|h| !(h.site == site && h.id == id));
    hist.len() != n0
}

fn default_volume() -> f64 {
    100.0
}

/// v0.3.20：播放界面点窗口右上角关闭按钮（×）或 Alt+F4 时的去向——在播放器里只关闭播放器、
/// 回到播放前的页面；不在播放器里才真正退出应用（纯函数便于测试）。
pub(crate) fn close_request_returns_to_previous(playing: bool) -> bool {
    playing
}

/// v0.3.25：播放中的窗口标题——点播多集 `片名 第N集 - RustBox`、单集 `片名 - RustBox`、
/// 直播 `频道名 - RustBox`（均为纯函数便于测试）。
pub(crate) fn player_window_title(
    kind: player::PlayerKind,
    title: &str,
    ep_idx: usize,
    ep_total: usize,
) -> String {
    let name = title.trim();
    match kind {
        player::PlayerKind::Live => {
            if name.is_empty() {
                "直播 - RustBox".to_string()
            } else {
                format!("{} - RustBox", name)
            }
        }
        player::PlayerKind::Vod => {
            if name.is_empty() {
                "播放 - RustBox".to_string()
            } else if ep_total > 1 {
                format!("{} 第{}集 - RustBox", name, ep_idx + 1)
            } else {
                format!("{} - RustBox", name)
            }
        }
        player::PlayerKind::Local => {
            if name.is_empty() {
                "本地播放 - RustBox".to_string()
            } else {
                format!("{} - RustBox", name)
            }
        }
    }
}

/// v0.3.25：非播放页面的窗口标题（点播 / 直播 / 设置 / 搜索 / 收藏；详情页带片名）。
pub(crate) fn route_window_title(route: &Route, detail_name: Option<&str>) -> String {
    match route {
        Route::Home | Route::List => "点播 - RustBox".to_string(),
        Route::Detail => match detail_name.map(str::trim).filter(|s| !s.is_empty()) {
            Some(name) => format!("{} - RustBox", name),
            None => "详情 - RustBox".to_string(),
        },
        Route::Search => "搜索 - RustBox".to_string(),
        Route::Live => "直播 - RustBox".to_string(),
        Route::Local => "本地 - RustBox".to_string(),
        Route::Download => "下载 - RustBox".to_string(),
        Route::Fav => "收藏 - RustBox".to_string(),
        Route::Settings => "设置 - RustBox".to_string(),
    }
}

fn default_true() -> bool {
    true
}

/// 播放时鼠标静止多少秒后自动隐藏底部控制栏（v0.3.23）：默认 10 秒，0 表示永不隐藏。
fn default_ctrl_hide_secs() -> u64 {
    player::CTRL_IDLE_SECS
}

/// 老设备兼容投屏的提前缓存 / 预转码时长（秒，v0.3.24）：默认 30 分钟（1800），0 = 关闭。
fn default_cast_precache_secs() -> u64 {
    crate::castrelay::PRECACHE_DEFAULT_SECS
}

/// 提前缓存时长上限（秒）：防呆（native.json 手改过大值）。
pub(crate) const CAST_PRECACHE_MAX_SECS: u64 = 6 * 3600;

/// 某部片的片头 / 片尾偏移（秒，v0.3.12）。每部片单独记录（`native.json` 的 `skip_marks`）：
/// 播放界面点「片头」把当前进度记为片头偏移；点「片尾」把当前位置距结尾的秒数记为片尾偏移。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SkipMark {
    /// 片头偏移（秒）：每集开播若还在片头内就跳到该位置之后；无 = 未设置
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intro: Option<f64>,
    /// 片尾偏移（秒，距结尾）：播到「总时长 - 该值」自动切下一集；无 = 未设置
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outro: Option<f64>,
}

/// 客户区最小尺寸（与 `ViewportBuilder::with_min_inner_size` 一致）
pub(crate) const WIN_MIN_W: f32 = 960.0;
pub(crate) const WIN_MIN_H: f32 = 600.0;
/// 默认窗口客户区尺寸（没有保存过 / 保存值无效时）
pub(crate) const WIN_DEF_W: f32 = 1280.0;
pub(crate) const WIN_DEF_H: f32 = 720.0;
/// 保存的客户区尺寸上限（防呆：显示器分辨率变化 / 数据被改成离谱值）
const WIN_MAX_W: f32 = 8000.0;
const WIN_MAX_H: f32 = 6000.0;

/// 窗口大小与位置（v0.3.15）：关闭窗口时记下，下次启动还原（`native.json` 的 `window`）。
/// 全部为 egui 逻辑点：`w / h` 客户区尺寸（不含标题栏与边框），`x / y` 外层窗口左上角（桌面坐标）；
/// `max` = 关闭时是否最大化（最大化时仍记住上一次「非最大化」的尺寸与位置，取消最大化即可回到它）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowGeom {
    #[serde(default)]
    pub w: f32,
    #[serde(default)]
    pub h: f32,
    #[serde(default)]
    pub x: f32,
    #[serde(default)]
    pub y: f32,
    #[serde(default)]
    pub max: bool,
}

impl WindowGeom {
    /// 清洗保存值：非法 / 从未记录（w 或 h < 1）→ `None`；尺寸夹到 [最小客户区, 上限]；
    /// 位置不在合理范围（最小化时 Windows 给的 -32000 之类 / 非有限值）→ `None`（交给系统默认摆放）。
    pub(crate) fn sanitized(&self) -> Option<WindowGeom> {
        if !self.w.is_finite() || !self.h.is_finite() || self.w < 1.0 || self.h < 1.0 {
            return None;
        }
        if !self.x.is_finite() || !self.y.is_finite() || self.x < -20000.0 || self.y < -20000.0 {
            return None;
        }
        Some(WindowGeom {
            w: self.w.clamp(WIN_MIN_W, WIN_MAX_W),
            h: self.h.clamp(WIN_MIN_H, WIN_MAX_H),
            x: self.x,
            y: self.y,
            max: self.max,
        })
    }
}

/// `data/sources.json`：设置页保存的配置源列表（当前启用的另存于 `data/source.json`）
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct SavedSources {
    #[serde(default)]
    pub items: Vec<ConfigSource>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NativeData {
    #[serde(default)]
    pub last_site: String,
    #[serde(default)]
    pub favs: Vec<FavItem>,
    #[serde(default)]
    pub history: Vec<HistItem>,
    #[serde(default = "default_volume")]
    pub volume: f64,
    /// 外观偏好：system / light / dark（缺省跟随系统）
    #[serde(default)]
    pub theme: ThemePref,
    /// 点播频道是否按响应时间排序（缺省是）
    #[serde(default = "default_true")]
    pub sort_latency: bool,
    /// 最近搜索词（最新在前，最多 8 条）
    #[serde(default)]
    pub search_hist: Vec<String>,
    /// 投屏「老设备兼容」开关：默认不勾选（缺省关）；用户切换后立即写入，下次启动沿用上一次的勾选状态
    #[serde(default)]
    pub cast_compat: bool,
    /// 最近投屏过的设备键（最新在前，最多 CAST_RECENT_CAP 条）：投屏面板里据此把最近投屏的设备排在最前
    #[serde(default)]
    pub cast_recent: Vec<String>,
    /// 每部片的片头 / 片尾偏移（v0.3.12）：键 = `site|id`（与观看历史同键），在播放界面点「片头」「片尾」按钮记录
    #[serde(default)]
    pub skip_marks: HashMap<String, SkipMark>,
    /// 点播播放进度（v0.3.14）：键 = `site|id|集序号`，退出播放 / 切集 / 定时自动记录；
    /// 下次播放同一集自动跳到上次位置继续（`ResumePos`）
    #[serde(default)]
    pub resume: HashMap<String, ResumePos>,
    /// 窗口大小与位置（v0.3.15）：关闭窗口时记下，下次启动按它还原（没有记录时用默认 1280×720）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowGeom>,
    /// 播放引擎偏好（v0.3.22）：auto / webview2 / mpv（缺省 auto：检测到 WebView2 就用它，否则 MPV）
    #[serde(default)]
    pub engine: String,
    /// 播放时鼠标静止多少秒后自动隐藏底部控制栏（v0.3.23）：默认 10 秒，0 = 永不隐藏
    #[serde(default = "default_ctrl_hide_secs")]
    pub ctrl_hide_secs: u64,
    /// 老设备兼容投屏的提前缓存 / 预转码时长（秒，v0.3.24）：提前把后续内容（含下一集）转好缓存，
    /// 暂停 / 电视未取流时也继续；默认 30 分钟 = 1800，0 = 关闭（退回原来的边转边播）
    #[serde(default = "default_cast_precache_secs")]
    pub cast_precache_secs: u64,
    /// 可选组件下载源前缀（v0.3.41）：留空 = 默认 GitHub Release（components-1 固定标签）；
    /// 可填镜像地址（如 https://mirror.example.com/rb/）。环境变量 RUSTBOX_COMPONENT_MIRROR 优先级更高
    #[serde(default)]
    pub component_mirror: String,
    /// 广告过滤开关（v0.3.45）：自动删除 m3u8 片源里插播的广告分片（片头 / 片中 / 片尾）；
    /// 默认开（旧 native.json 没有该字段时按开处理），在播放界面「更多」菜单里切换
    #[serde(default = "default_true")]
    pub ad_filter: bool,
    /// 本地视频未分组文件（v0.3.53）：单独打开 / 拖入的文件，最新在前（`local::push_ungrouped`）
    #[serde(default)]
    pub local_files: Vec<crate::local::LocalFile>,
    /// 本地视频已添加的文件夹（v0.3.53）
    #[serde(default)]
    pub local_folders: Vec<crate::local::LocalFolder>,
    /// 下载目录是否已自动登记到本地页（v0.3.54：只在第一次下载完成时自动加，用户移出后不再加回）
    #[serde(default)]
    pub dl_folder_added: bool,
}

/// 某一集的播放进度（v0.3.14）：退出播放时记下，下次播放同一集回到该位置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ResumePos {
    /// 上次播放到的位置（秒，0.1 秒精度）
    #[serde(default)]
    pub pos: f64,
    /// 该集总时长（秒；0 = 当时未知）
    #[serde(default)]
    pub dur: f64,
    /// 最后记录时间（Unix 秒）：记录过多时按时间淘汰最旧的
    #[serde(default)]
    pub ts: u64,
}

impl Default for NativeData {
    fn default() -> Self {
        Self {
            last_site: String::new(),
            favs: Vec::new(),
            history: Vec::new(),
            volume: 100.0,
            theme: ThemePref::System,
            sort_latency: true,
            search_hist: Vec::new(),
            cast_compat: false,
            cast_recent: Vec::new(),
            skip_marks: HashMap::new(),
            resume: HashMap::new(),
            window: None,
            engine: String::new(),
            ctrl_hide_secs: player::CTRL_IDLE_SECS,
            cast_precache_secs: crate::castrelay::PRECACHE_DEFAULT_SECS,
            component_mirror: String::new(),
            ad_filter: true,
            local_files: Vec::new(),
            local_folders: Vec::new(),
            dl_folder_added: false,
        }
    }
}

/// 播放进度的键：`site|id|集序号`（与线路无关：换线路 / 换解析后仍接着当前集的进度播）。
/// 没有影片标识时返回 None。
pub(crate) fn resume_key_for(site_key: &str, detail_id: &str, ep_idx: usize) -> Option<String> {
    if detail_id.trim().is_empty() {
        return None;
    }
    Some(format!("{}|{}|{}", site_key, detail_id, ep_idx))
}

/// 删除某部片（site + id）的全部播放进度记录（删除 / 清空观看历史时调用）。
fn purge_resume_for(resume: &mut HashMap<String, ResumePos>, site: &str, id: &str) -> bool {
    let prefix = format!("{}|{}|", site, id);
    let n0 = resume.len();
    resume.retain(|k, _| !k.starts_with(&prefix));
    resume.len() != n0
}

pub enum ImgState {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

// ───────────────────────────── 应用状态 ─────────────────────────────

pub struct App {
    pub rt: tokio::runtime::Runtime,
    pub state: AppState,
    pub tx: Sender<Msg>,
    pub rx: Receiver<Msg>,

    pub sites: Vec<Site>,
    /// 与 `sites` 一一对应的显示名 / 标签
    pub site_labels: Vec<SiteLabel>,
    pub cfg_label: String,
    pub cfg_warning: String,
    pub cfg_loading: bool,
    /// 已保存的配置源列表（≤ `SOURCES_CAP` 条；界面按列表顺序展示，再次进入设置页时当前启用项移到最前）
    pub saved_sources: Vec<ConfigSource>,
    /// 正在后台加载的配置源（成功后加入 `saved_sources`）
    pub(crate) cfg_pending: Option<ConfigSource>,
    /// 本次加载是否来自设置页输入框（成功后清空输入框，切换已保存配置时保留正在输入的内容）
    cfg_pending_input: bool,

    /// 频道测速状态（key → 状态）；菜单顺序由 `sites::channel_order` 实时计算
    pub site_probe: HashMap<String, ProbeState>,
    /// 测速顺带取回的首页缓存（key → 首页），切换频道时瞬时显示
    pub probe_home: HashMap<String, ListPage>,
    probe_epoch: u64,
    /// 侧栏文本筛选
    pub site_filter: String,
    /// 侧栏标签筛选（空串 = 全部）
    pub site_tag: String,
    /// 侧栏排序方式
    pub site_sort: SortMode,
    /// 最近一次打开的详情（用于从详情返回列表时回到原卡片）
    pub last_open: Option<(String, String)>,

    pub route: Route,
    pub back_stack: Vec<Route>,
    pub focus: Focus,
    pub pending: Option<Act>,
    pub toast: Option<(String, Instant)>,
    /// 顶栏搜索条整组矩形（最近一帧；搜索历史浮窗定位用）
    top_search_rect: Option<Rect>,
    /// 搜索历史浮窗是否展开（焦点在搜索框，或按住浮窗条目尚未松开时保持）
    search_popup_open: bool,
    /// 上一帧搜索历史浮窗矩形（判断按压 / 松开是否落在浮窗内）
    search_popup_rect: Option<Rect>,

    pub site_idx: usize,
    pub home: Option<ListPage>,
    pub home_load: Load,

    pub list: Option<ListState>,
    pub detail: Option<DetailState>,
    pub search: SearchState,
    pub live: LiveState,
    /// 本地视频页状态（v0.3.53）
    pub local: LocalState,
    /// 下载管理器（v0.3.54）：应用级后台任务，和播放器视图解耦
    pub dl: crate::download::DownloadManager,
    /// 下载任务快照（每帧刷新，绘制用）
    pub dl_snap: Vec<crate::download::TaskView>,
    /// 已提示过完成的下载任务 id（避免重复 toast）
    dl_done_seen: std::collections::HashSet<u64>,
    /// 待确认「取消下载并删临时文件」的任务 id
    dl_confirm: Option<u64>,
    /// 正在显示「下载信息」悬停浮窗的任务 id（v0.3.55 点击弹窗；v0.3.56 改为悬停图标出现，
    /// 由 `view_download` 每帧按指针位置维护）
    dl_info: Option<u64>,
    /// 空闲起点：最近一次处于播放 / 投屏的时刻（重启前未完成的任务等空闲 N 秒后自动继续）
    dl_idle_since: Instant,
    /// 详情页批量解析任务（v0.3.63）：后台按集解析地址，成功即加入下载队列
    pub batch: Option<BatchJob>,
    /// 批量解析任务序号（丢弃过期回包）
    batch_seq: u64,

    pub native: NativeData,
    pub native_path: PathBuf,

    pub settings_input: String,

    pub player: Option<PlayerState>,
    pub mpv: Option<Arc<Mpv>>,
    /// WebView2 播放引擎实例（v0.3.22；首次以 WebView2 起播时创建，之后复用）
    pub webview: Option<crate::webview::WebEngine>,
    /// 当前播放实际使用的引擎（None = 尚未起播 / 已关闭播放器）
    pub engine_active: Option<crate::webview::Engine>,
    pub main_hwnd: Option<isize>,
    pub video_hwnd: Option<isize>,
    pub video_visible: bool,
    pub video_rect_px: (i32, i32, i32, i32),
    pub last_probe: Instant,
    pub fullscreen: bool,
    /// 全屏播放时最近一次轮询到的光标位置（客户区物理像素）
    pub fs_cursor: Option<(i32, i32)>,
    /// 全屏播放时最近一次“有操作”（移动鼠标 / 按键）的时刻：控制条据此自动隐藏
    pub fs_last_activity: Instant,
    /// 投屏面板与投屏连接状态
    pub cast: CastState,
    /// 可选组件（v0.3.41）：ffmpeg.exe / libmpv-2.dll 的下载、进度与校验状态
    pub comp: crate::components::CompStore,
    /// 本次 ffmpeg 下载是否由投屏面板内联「下载」发起（完成后自动开启「老设备兼容」）
    cast_inline_dl: bool,
    /// 本帧鼠标悬停在「继续观看」的哪张卡片上（site, id）：按 Delete 时优先删它
    pub hover_hist: Option<(String, String)>,

    /// 窗口几何（v0.3.15）：最近一次「非最大化 / 非全屏 / 非最小化」时实测到的客户区尺寸与外层窗口位置
    pub win_geom: Option<WindowGeom>,
    /// 当前是否最大化（全屏 / 最小化期间保持上一次值）
    pub win_max: bool,
    /// 主窗口句柄拿到后是否已检查过「窗口是否落在可见显示器内」（跑到屏幕外就挪回主显示器中央）
    geom_checked: bool,
    /// 启动时上次是最大化关闭的：首帧向窗口发 `ViewportCommand::Maximized(true)` 后清掉（v0.3.15）
    pending_maximize: bool,
    /// 上次窗口几何落盘时刻（拖动 / 缩放时按它节流）
    geom_saved_at: Option<Instant>,

    pub images: HashMap<String, ImgState>,
    pub started: Instant,
    /// v0.3.25：当前已设置的窗口标题（变化时才向视口发 `Title` 指令，避免每帧重复设置）
    win_title: String,
}

/// 窗口 / 任务栏图标：与 exe 内嵌图标同源（`assets/rustbox.ico` 的 256px 预览图，黄底白色播放三角）。
/// eframe 创建窗口时先带上它（首帧不闪默认图标）；Windows 上随后 `win::apply_window_icon` 再从
/// exe 的图标资源里按系统尺寸（标题栏 16px / 任务栏 32px 等）取精确档位覆盖，保证清晰一致。
fn app_icon() -> egui::IconData {
    match image::load_from_memory(include_bytes!("../../assets/rustbox_preview.png")) {
        Ok(im) => {
            let rgba = im.to_rgba8();
            let (width, height) = rgba.dimensions();
            egui::IconData { rgba: rgba.into_raw(), width, height }
        }
        Err(_) => egui::IconData::default(),
    }
}

pub fn run(rt: tokio::runtime::Runtime, state: AppState, data_dir: PathBuf) -> eframe::Result<()> {
    // 窗口大小与位置（v0.3.15）：从 native.json 读上次关闭时记下的值，没记录 / 无效则用默认 1280×720
    let saved = std::fs::read_to_string(data_dir.join("native.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<NativeData>(&s).ok())
        .and_then(|n| n.window)
        .and_then(|g| g.sanitized());
    let mut vb = egui::ViewportBuilder::default()
        .with_title("RustBox")
        .with_icon(app_icon())
        .with_min_inner_size([WIN_MIN_W, WIN_MIN_H]);
    if let Some(g) = saved {
        vb = vb.with_inner_size([g.w, g.h]).with_position([g.x, g.y]);
        // 上次是最小化 / 最大化关闭的：还原正常几何后由首帧 ViewportCommand::Maximized(true) 最大化
        // （不用 with_maximized：Windows 上创建时设位置 / 尺寸会把最大化状态冲掉）
    } else {
        vb = vb.with_inner_size([WIN_DEF_W, WIN_DEF_H]);
    }
    let options = eframe::NativeOptions {
        viewport: vb,
        vsync: true,
        ..Default::default()
    };
    eframe::run_native(
        "RustBox",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, rt, state, data_dir)))),
    )
}

impl App {
    fn new(
        cc: &eframe::CreationContext<'_>,
        rt: tokio::runtime::Runtime,
        state: AppState,
        data_dir: PathBuf,
    ) -> Self {
        let (tx, rx) = channel();
        // WebView2 播放页的事件从本机 HTTP 端点回到这里（见 server::api_wv_event）
        crate::server::set_webview_sink(tx.clone());
        let native_path = data_dir.join("native.json");
        let native: NativeData = std::fs::read_to_string(&native_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        // v0.3.45：广告过滤开关按 native.json 同步到全局（代理 / 投屏中继读取）
        crate::adfilter::set_enabled(native.ad_filter);
        // 先把保存的外观偏好交给 egui（默认 System = 跟随系统），再初始化双主题样式
        cc.egui_ctx.set_theme(native.theme.to_egui());
        theme::setup(&cc.egui_ctx);

        let cfg = state.config();
        let sites = Self::supported_sites(&cfg);
        let site_labels: Vec<SiteLabel> = sites
            .iter()
            .map(|s| sites::split_site_name(&s.name))
            .collect();
        let site_idx = sites
            .iter()
            .position(|s| s.key == native.last_site)
            .unwrap_or(0);
        let site_sort = if native.sort_latency {
            SortMode::Latency
        } else {
            SortMode::Default
        };
        let label = state
            .meta
            .read()
            .unwrap()
            .source
            .as_ref()
            .map(|s| s.label())
            .unwrap_or_default();
        let warning = state.meta.read().unwrap().warning.clone();
        let cast_compat = native.cast_compat;
        let win_max0 = native.window.map(|g| g.max).unwrap_or(false);
        // 已保存的配置源列表（sources.json）：上次启用的配置（source.json / state.meta）补进列表并置顶
        let mut saved_sources: Vec<ConfigSource> = std::fs::read_to_string(native_path.with_file_name("sources.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<SavedSources>(&s).ok())
            .map(|x| x.items)
            .unwrap_or_default();
        let mut sources_dirty = false;
        if let Some(a) = state.meta.read().unwrap().source.clone() {
            sources_dirty = remember_source(&mut saved_sources, a);
        }

        // v0.3.54：下载管理器（后台任务跑在同一个 tokio runtime 上，与播放器界面无关）
        let dl = crate::download::DownloadManager::new(rt.handle().clone(), &data_dir);
        let dl_snap = dl.snapshot();
        let dl_done_seen: std::collections::HashSet<u64> = dl_snap
            .iter()
            .filter(|v| v.task.state == crate::download::DlState::Done)
            .map(|v| v.task.id)
            .collect();
        let mut app = App {
            rt,
            state,
            tx,
            rx,
            sites,
            site_labels,
            cfg_label: label,
            cfg_warning: warning,
            cfg_loading: false,
            saved_sources,
            cfg_pending: None,
            cfg_pending_input: false,
            site_probe: HashMap::new(),
            probe_home: HashMap::new(),
            probe_epoch: 0,
            site_filter: String::new(),
            site_tag: String::new(),
            site_sort,
            last_open: None,
            route: Route::Home,
            back_stack: Vec::new(),
            focus: Focus::new(),
            pending: None,
            toast: None,
            top_search_rect: None,
            search_popup_open: false,
            search_popup_rect: None,
            site_idx,
            home: None,
            home_load: Load::Idle,
            list: None,
            detail: None,
            search: SearchState::default(),
            live: LiveState {
                source_idx: 0,
                groups: Vec::new(),
                group_idx: 0,
                load: Load::Idle,
            },
            local: LocalState::default(),
            dl,
            dl_snap,
            dl_done_seen,
            dl_confirm: None,
            dl_info: None,
            dl_idle_since: Instant::now(),
            batch: None,
            batch_seq: 0,
            native,
            native_path,
            settings_input: String::new(),
            player: None,
            mpv: None,
            webview: None,
            engine_active: None,
            main_hwnd: None,
            video_hwnd: None,
            video_visible: false,
            video_rect_px: (0, 0, 64, 64),
            last_probe: Instant::now(),
            fullscreen: false,
            fs_cursor: None,
            fs_last_activity: Instant::now(),
            cast: CastState {
                compat: cast_compat,
                ..Default::default()
            },
            comp: crate::components::CompStore::new(),
            cast_inline_dl: false,
            hover_hist: None,
            win_geom: None,
            win_max: win_max0,
            geom_checked: false,
            pending_maximize: win_max0,
            geom_saved_at: None,
            images: HashMap::new(),
            started: Instant::now(),
            win_title: "RustBox".to_string(),
        };
        if sources_dirty {
            app.save_sources();
        }
        app.load_home();
        app.start_probe();
        app
    }

    pub fn supported_sites(cfg: &crate::config::AppConfig) -> Vec<Site> {
        cfg.sites
            .iter()
            .filter(|s| s.supported && !s.hide)
            .cloned()
            .collect()
    }

    // ───────────── 焦点键 / 返回栈 ─────────────

    fn focus_key(&self) -> String {
        match &self.route {
            Route::Home => format!("home:{}:{}", self.site_idx, self.home.is_some()),
            Route::List => match &self.list {
                Some(l) => format!("list:{}:{}:{}:{}", l.site_key, l.tid, l.pg, l.data.is_some()),
                None => "list".to_string(),
            },
            Route::Detail => match &self.detail {
                Some(d) => format!(
                    "detail:{}:{}:{}:bp{}",
                    d.site_key,
                    d.id,
                    d.data.is_some(),
                    d.batch_popup.is_some()
                ),
                None => "detail".to_string(),
            },
            // 搜索页：结果流式到达时不重置焦点，只在「开始搜 / 搜完」时重新落地
            Route::Search => format!("search:{}:{}:{}", self.search.loading, self.search.done, self.search.wd),
            Route::Live => format!(
                "live:{}:{}:{}",
                self.live.source_idx,
                self.live.group_idx,
                self.live.groups.len()
            ),
            Route::Fav => format!("fav:{}", self.native.favs.len()),
            Route::Settings => "settings".to_string(),
            Route::Download => "download".to_string(),
            Route::Local => match &self.local.group {
                LocalGroup::All => "local:all".to_string(),
                LocalGroup::Folder(i) => format!("local:f{}", i),
                LocalGroup::Ungrouped => "local:un".to_string(),
            },
        }
    }

    pub fn toast(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), Instant::now()));
    }

    fn go(&mut self, r: Route) {
        if r == self.route {
            return;
        }
        self.back_stack.push(self.route.clone());
        if self.back_stack.len() > 32 {
            self.back_stack.remove(0);
        }
        self.route = r;
        self.on_enter_route();
    }

    fn on_enter_route(&mut self) {
        // 离开原页面时收起下载页的弹窗（确认框 / 信息弹窗）
        self.dl_confirm = None;
        self.dl_info = None;
        // 离开详情页时收起批量下载弹窗（v0.3.63；后台批量解析继续）
        if self.route != Route::Detail {
            if let Some(d) = &mut self.detail {
                d.batch_popup = None;
            }
        }
        match self.route {
            Route::Home => {
                if self.home.is_none() && !self.home_load.is_loading() && !self.sites.is_empty() {
                    self.load_home();
                }
            }
            Route::Live => {
                let n = self.state.config().lives.len();
                if self.live.source_idx >= n {
                    self.live.source_idx = 0;
                }
                if n > 0 && self.live.groups.is_empty() && !self.live.load.is_loading() {
                    self.load_live();
                }
            }
            Route::Local => {
                // 进入本地页：按磁盘现状重新扫描已添加的文件夹，刷新计数与列表
                self.local_fix_group();
                self.local_rescan();
            }
            Route::Settings => {
                // 再次进入设置页：把当前启用的订阅源移到列表最前（切换当时不改列表顺序）
                let active = self.active_source();
                if promote_source(&mut self.saved_sources, active.as_ref()) {
                    self.save_sources();
                }
            }
            _ => {}
        }
    }

    // ───────────── 本地视频（v0.3.53） ─────────────

    /// 分组下标越界（文件夹被移除）时退回「全部视频」。
    pub(crate) fn local_fix_group(&mut self) {
        if let LocalGroup::Folder(i) = self.local.group {
            if i >= self.native.local_folders.len() {
                self.local.group = LocalGroup::All;
            }
        }
    }

    /// 重新扫描所有已添加的本地文件夹并重建当前分组列表。
    pub(crate) fn local_rescan(&mut self) {
        self.local.scans = self
            .native
            .local_folders
            .iter()
            .map(|f| crate::local::scan_folder(std::path::Path::new(&f.path)))
            .collect();
        self.local_rebuild();
    }

    /// 按当前分组与搜索词重建本地列表（不重新扫描磁盘）。
    pub(crate) fn local_rebuild(&mut self) {
        let base: Vec<crate::local::Entry> = match &self.local.group {
            LocalGroup::All => local_all_entries(&self.local.scans, &self.native.local_files),
            LocalGroup::Folder(i) => self
                .local
                .scans
                .get(*i)
                .map(|s| local_folder_entries(s))
                .unwrap_or_default(),
            LocalGroup::Ungrouped => local_ungrouped_entries(&self.native.local_files),
        };
        self.local.shown = crate::local::filter_entries(&base, &self.local.query);
        self.local.base = base;
    }

    /// 打开文件 / 文件夹对话框的默认起始目录：第一个已添加的文件夹，否则 None（系统默认）。
    fn local_pick_dir(&self) -> Option<String> {
        self.native.local_folders.first().map(|f| f.path.clone())
    }

    fn go_back(&mut self) {
        if let Some(prev) = self.back_stack.pop() {
            self.route = prev;
            self.on_enter_route();
        } else {
            self.route = Route::Home;
        }
    }

    // ───────────── 数据加载 ─────────────

    fn current_site(&self) -> Option<Site> {
        self.sites.get(self.site_idx).cloned()
    }

    fn load_home(&mut self) {
        let Some(site) = self.current_site() else {
            self.home = None;
            self.home_load = Load::Idle;
            return;
        };
        self.home = None;
        self.home_load = Load::Loading;
        let http = self.state.http.clone();
        let tx = self.tx.clone();
        let key = site.key.clone();
        self.rt.spawn(async move {
            let t0 = Instant::now();
            let res = crate::cms::home(&http, &site).await.map_err(|e| e.msg);
            let ms = t0.elapsed().as_millis().min(u32::MAX as u128) as u32;
            let _ = tx.send(Msg::Home { site: key, res, ms });
        });
    }

    /// 对全部受支持频道做一次并发测速（限流 + 单站超时），结果逐条回传。
    fn start_probe(&mut self) {
        self.probe_epoch = self.probe_epoch.wrapping_add(1);
        let epoch = self.probe_epoch;
        self.site_probe.clear();
        self.probe_home.clear();
        if self.sites.is_empty() {
            return;
        }
        // 当前频道排第一，优先出结果
        let mut order: Vec<usize> = (0..self.sites.len()).collect();
        if let Some(pos) = order.iter().position(|&i| i == self.site_idx) {
            order.remove(pos);
            order.insert(0, pos);
        }
        let queue: Vec<Site> = order.iter().map(|&i| self.sites[i].clone()).collect();
        for s in &queue {
            self.site_probe.insert(s.key.clone(), ProbeState::Pending);
        }
        let http = self.state.http.clone();
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            use futures::stream::{self, StreamExt};
            let futs = queue.into_iter().map(|site| {
                let http = http.clone();
                async move {
                    let t0 = Instant::now();
                    let res = tokio::time::timeout(
                        Duration::from_secs(PROBE_TIMEOUT_SECS),
                        crate::cms::home(&http, &site),
                    )
                    .await;
                    let ms = t0.elapsed().as_millis().min(u32::MAX as u128) as u32;
                    let out = match res {
                        Ok(Ok(page)) => Ok((ms, page)),
                        _ => Err(()),
                    };
                    (site.key, out)
                }
            });
            let mut results = Box::pin(stream::iter(futs).buffer_unordered(PROBE_CONCURRENCY));
            while let Some((key, out)) = results.next().await {
                if tx.send(Msg::Probe { epoch, key, out }).is_err() {
                    break;
                }
            }
        });
    }

    pub fn site_probe_of(&self, key: &str) -> ProbeState {
        self.site_probe
            .get(key)
            .copied()
            .unwrap_or(ProbeState::Pending)
    }

    /// 测速统计：返回 (已完成数, 可用数, 失败数)。
    pub fn probe_counts(&self) -> (usize, usize, usize) {
        let mut done = 0;
        let mut ok = 0;
        let mut fail = 0;
        for s in &self.sites {
            match self.site_probe.get(&s.key).copied().unwrap_or(ProbeState::Pending) {
                ProbeState::Ok(_) => {
                    done += 1;
                    ok += 1;
                }
                ProbeState::Fail => {
                    done += 1;
                    fail += 1;
                }
                ProbeState::Pending => {}
            }
        }
        (done, ok, fail)
    }

    fn open_list(&mut self, site_key: String, tid: String, name: String) {
        let Some(site) = self.sites.iter().find(|s| s.key == site_key).cloned() else {
            self.toast("该站点不在当前订阅源中");
            return;
        };
        self.back_stack.push(self.route.clone());
        self.route = Route::List;
        self.list = Some(ListState {
            site_key: site.key.clone(),
            site_name: site.name.clone(),
            tid,
            name,
            pg: 1,
            data: None,
            load: Load::Loading,
        });
        self.load_list();
    }

    fn load_list(&mut self) {
        let Some(ls) = &self.list else { return };
        let Some(site) = self.sites.iter().find(|s| s.key == ls.site_key).cloned() else {
            if let Some(ls) = &mut self.list {
                ls.load = Load::Err("站点不在当前订阅源中".to_string());
            }
            return;
        };
        let (tid, pg) = (ls.tid.clone(), ls.pg);
        if let Some(ls) = &mut self.list {
            ls.data = None;
            ls.load = Load::Loading;
        }
        let http = self.state.http.clone();
        let tx = self.tx.clone();
        let key = site.key.clone();
        self.rt.spawn(async move {
            let res = crate::cms::list(&http, &site, &tid, pg, "")
                .await
                .map_err(|e| e.msg);
            let _ = tx.send(Msg::List {
                site: key,
                tid,
                pg,
                res,
            });
        });
    }

    fn open_detail(&mut self, site_key: String, id: String) {
        let Some(site) = self.sites.iter().find(|s| s.key == site_key).cloned() else {
            self.toast("该站点不在当前订阅源中，无法打开详情");
            return;
        };
        // 如果是历史记录里的条目，顺带恢复上次的线路/剧集
        let hist = self
            .native
            .history
            .iter()
            .find(|h| h.site == site_key && h.id == id)
            .cloned();
        if self.route != Route::Detail {
            self.back_stack.push(self.route.clone());
        }
        self.last_open = Some((site_key.clone(), id.clone()));
        self.route = Route::Detail;
        self.detail = Some(DetailState {
            site_key: site.key.clone(),
            site_name: site.name.clone(),
            id: id.clone(),
            data: None,
            load: Load::Loading,
            src_idx: hist.as_ref().map(|h| h.src_idx).unwrap_or(0),
            ep_idx: hist.as_ref().map(|h| h.ep_idx).unwrap_or(0),
            batch_popup: None,
            batch_failed: std::collections::BTreeSet::new(),
        });
        self.load_detail();
    }

    fn load_detail(&mut self) {
        let Some(d) = &self.detail else { return };
        let Some(site) = self.sites.iter().find(|s| s.key == d.site_key).cloned() else {
            if let Some(d) = &mut self.detail {
                d.load = Load::Err("站点不在当前订阅源中".to_string());
            }
            return;
        };
        let id = d.id.clone();
        if let Some(d) = &mut self.detail {
            d.data = None;
            d.load = Load::Loading;
            // 重新加载详情：收起批量下载弹窗并清空本轮解析失败记录（v0.3.63）
            d.batch_popup = None;
            d.batch_failed.clear();
        }
        let http = self.state.http.clone();
        let tx = self.tx.clone();
        let key = site.key.clone();
        self.rt.spawn(async move {
            let res = crate::cms::detail(&http, &site, &id).await.map_err(|e| e.msg);
            let _ = tx.send(Msg::Detail { site: key, id, res });
        });
    }

    fn run_search(&mut self) {
        let wd = self.search.wd.trim().to_string();
        if wd.is_empty() {
            self.toast("请先输入要搜索的片名");
            return;
        }
        self.search.wd = wd.clone();
        // 每次搜索分配一个递增序号：重复按回车 / 重搜同一关键词时，旧任务迟到的回包一律忽略
        self.search.seq = self.search.seq.wrapping_add(1);
        let seq = self.search.seq;
        if self.route != Route::Search {
            self.back_stack.push(self.route.clone());
            if self.back_stack.len() > 32 {
                self.back_stack.remove(0);
            }
            self.route = Route::Search;
        }
        // 记住搜索词（最新在前，去重，最多 SEARCH_HIST_MAX 条）
        push_search_history(&mut self.native.search_hist, &wd);
        self.save_native();

        if self.sites.is_empty() {
            self.search.loading = false;
            self.search.done = true;
            self.search.hits.clear();
            self.search.total = 0;
            self.search.finished = 0;
            self.search.failed = 0;
            self.search.error = "当前订阅源没有可用站点".to_string();
            return;
        }
        self.search.loading = true;
        self.search.done = false;
        self.search.error.clear();
        self.search.hits.clear();
        self.search.failed = 0;
        self.search.finished = 0;
        let sites: Vec<Site> = self.sites.iter().filter(|s| s.searchable).cloned().collect();
        let sites = if sites.is_empty() { self.sites.clone() } else { sites };
        self.search.total = sites.len();
        let http = self.state.http.clone();
        let tx = self.tx.clone();
        let wd2 = wd.clone();
        self.rt.spawn(async move {
            use futures::stream::{self, StreamExt};
            // 逐站流式搜索：先返回的站点先显示，单个站点超时/失败不影响其它站点
            let wd_done = wd2.clone();
            let futs = sites.into_iter().map(|s| {
                let http = http.clone();
                let wd = wd2.clone();
                let tx = tx.clone();
                async move {
                    let res = match tokio::time::timeout(
                        Duration::from_secs(SEARCH_TIMEOUT_SECS),
                        crate::cms::search(&http, &s, &wd),
                    )
                    .await
                    {
                        Ok(Ok(p)) => Ok(p.items),
                        Ok(Err(e)) => Err(e.msg),
                        Err(_) => Err("搜索超时".to_string()),
                    };
                    let _ = tx.send(Msg::SearchOne { seq, wd: wd.clone(), key: s.key.clone(), name: s.name.clone(), res });
                }
            });
            let mut stream = Box::pin(stream::iter(futs).buffer_unordered(SEARCH_CONCURRENCY));
            while stream.next().await.is_some() {}
            let _ = tx.send(Msg::SearchDone { seq, wd: wd_done });
        });
    }

    fn load_live(&mut self) {
        let lives = self.state.config().lives.clone();
        if lives.is_empty() {
            self.live.groups.clear();
            self.live.load = Load::Idle;
            return;
        }
        if self.live.source_idx >= lives.len() {
            self.live.source_idx = 0;
        }
        let idx = self.live.source_idx;
        let src = lives[idx].clone();
        self.live.groups.clear();
        self.live.load = Load::Loading;
        let http = self.state.http.clone();
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let res = crate::live::fetch_groups(&http, &src).await.map_err(|e| e.msg);
            let _ = tx.send(Msg::Live { idx, res });
        });
    }

    /// 当前启用的配置源（来自已加载配置的元信息）。
    pub(crate) fn active_source(&self) -> Option<ConfigSource> {
        self.state.meta.read().unwrap().source.clone()
    }

    fn save_sources(&self) {
        let path = self.native_path.with_file_name("sources.json");
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let data = SavedSources {
            items: self.saved_sources.clone(),
        };
        if let Ok(s) = serde_json::to_string_pretty(&data) {
            let _ = std::fs::write(path, s);
        }
    }

    fn load_config_input(&mut self) {
        let txt = self.settings_input.trim().to_string();
        if txt.is_empty() {
            self.toast("请输入订阅地址或本地路径");
            return;
        }
        self.start_load_source(ConfigSource::auto(&txt), true);
    }

    /// 后台加载一个配置源；成功后更新当前配置并把该配置源记入已保存列表（置顶）。
    fn start_load_source(&mut self, src: ConfigSource, from_input: bool) {
        if self.cfg_loading {
            return;
        }
        self.cfg_loading = true;
        self.cfg_pending = Some(src.clone());
        self.cfg_pending_input = from_input;
        let state = self.state.clone();
        let tx = self.tx.clone();
        self.rt.spawn(async move {
            let res = crate::server::load_and_apply(&state, src)
                .await
                .map(|_| ())
                .map_err(|e| e.msg);
            let _ = tx.send(Msg::ConfigDone(res));
        });
    }

    fn refresh_cfg(&mut self) {
        let cfg = self.state.config();
        self.sites = Self::supported_sites(&cfg);
        self.site_labels = self
            .sites
            .iter()
            .map(|s| sites::split_site_name(&s.name))
            .collect();
        let meta = self.state.meta.read().unwrap().clone();
        self.cfg_label = meta
            .source
            .as_ref()
            .map(|s| s.label())
            .unwrap_or_default();
        self.cfg_warning = meta.warning;
        if self.site_idx >= self.sites.len() {
            self.site_idx = 0;
        }
        // 尽量回到上次使用的站点
        if let Some(i) = self.sites.iter().position(|s| s.key == self.native.last_site) {
            self.site_idx = i;
        }
        // 清掉失效的列表/详情状态与频道筛选
        self.list = None;
        self.detail = None;
        self.home = None;
        self.home_load = Load::Idle;
        self.live.groups.clear();
        self.live.load = Load::Idle;
        self.live.source_idx = 0;
        self.images.clear();
        self.site_filter.clear();
        self.site_tag.clear();
        self.last_open = None;
        // 频道列表变了：重新测速
        self.start_probe();
    }

    // ───────────── 本地数据 ─────────────

    fn save_native(&self) {
        if let Some(dir) = self.native_path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string_pretty(&self.native) {
            let _ = std::fs::write(&self.native_path, s);
        }
    }

    // ───────────── 窗口大小与位置（v0.3.15） ─────────────

    /// 每帧跟踪主窗口几何并写回 `native.json`：
    /// - 拿到主窗口句柄后先确认窗口至少还压在某块显示器上（上次在副屏 / 高分辨率屏，这次显示器没了 → 挪回主显示器工作区中央）；
    /// - 非最大化 / 非全屏 / 非最小化时，记下实测客户区尺寸与外层窗口位置（逻辑点）；
    /// - 与已保存的不同就落盘（拖动 / 缩放过程中按 350ms 节流，停下后补写最后一次）；真正退出时由 `on_exit` 再写最终值。
    fn track_window_geom(&mut self, ctx: &egui::Context) {
        let (max, min, full, inner, outer) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.maximized.unwrap_or(false),
                v.minimized.unwrap_or(false),
                v.fullscreen.unwrap_or(false),
                v.inner_rect,
                v.outer_rect,
            )
        });
        #[cfg(windows)]
        if !self.geom_checked {
            if let Some(h) = self.main_hwnd {
                self.geom_checked = true;
                crate::win::ensure_on_screen(h as windows_sys::Win32::Foundation::HWND);
            }
        }
        // 首帧：上次最大化关闭的，先让窗口进入最大化（此刻不要用还没生效的 viewport 状态覆盖保存值）
        if self.pending_maximize {
            if self.main_hwnd.is_some() {
                self.pending_maximize = false;
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
            return;
        }
        if !full && !min {
            self.win_max = max;
            if !max {
                if let (Some(i), Some(o)) = (inner, outer) {
                    if i.width() >= 1.0 && i.height() >= 1.0 {
                        self.win_geom = Some(WindowGeom {
                            w: i.width(),
                            h: i.height(),
                            x: o.left(),
                            y: o.top(),
                            max: false,
                        });
                    }
                }
            }
        }
        // 目标快照：上次正常几何（没有就用已保存的） + 当前是否最大化
        let base = self
            .win_geom
            .or_else(|| self.native.window.and_then(|g| g.sanitized()));
        let Some(base) = base else { return };
        let want = WindowGeom { max: self.win_max, ..base };
        if self.native.window == Some(want) {
            return;
        }
        let due = self
            .geom_saved_at
            .map(|t| t.elapsed() >= Duration::from_millis(350))
            .unwrap_or(true);
        if due {
            self.native.window = Some(want);
            self.save_native();
            self.geom_saved_at = Some(Instant::now());
            // 节流中漏写的后续变化靠下一帧继续触发（几何不再变化时本帧就先排好下一次重绘）
        } else {
            ctx.request_repaint_after(Duration::from_millis(360));
        }
    }

    /// 把最终窗口几何写回 `native.json`（退出时调用，也兜底玩家进度：关窗口即退出播放）。
    fn persist_window_geom(&mut self) {
        let base = self
            .win_geom
            .or_else(|| self.native.window.and_then(|g| g.sanitized()));
        let Some(base) = base else { return };
        let snap = WindowGeom { max: self.win_max, ..base };
        if self.native.window != Some(snap) {
            self.native.window = Some(snap);
            self.save_native();
        }
    }

    pub fn is_fav(&self, site: &str, id: &str) -> bool {
        self.native.favs.iter().any(|f| f.site == site && f.id == id)
    }

    fn toggle_fav(&mut self, site: &str, id: &str, name: &str, pic: &str, remarks: &str) {
        if self.is_fav(site, id) {
            self.native
                .favs
                .retain(|f| !(f.site == site && f.id == id));
            self.toast("已取消收藏");
        } else {
            self.native.favs.insert(
                0,
                FavItem {
                    site: site.to_string(),
                    id: id.to_string(),
                    name: name.to_string(),
                    pic: pic.to_string(),
                    remarks: remarks.to_string(),
                },
            );
            self.toast("已加入收藏");
        }
        self.save_native();
    }

    fn touch_history(
        &mut self,
        site: &str,
        id: &str,
        name: &str,
        pic: &str,
        ep_idx: usize,
        src_idx: usize,
    ) {
        self.native
            .history
            .retain(|h| !(h.site == site && h.id == id));
        self.native.history.insert(
            0,
            HistItem {
                site: site.to_string(),
                id: id.to_string(),
                name: name.to_string(),
                pic: pic.to_string(),
                ep_idx,
                src_idx,
                ts: crate::util::now_ts(),
            },
        );
        self.native.history.truncate(30);
        self.save_native();
    }

    /// 删除一条观看历史（同时清掉该片的播放进度记录）；返回是否真的删掉了。
    fn drop_history(&mut self, site: &str, id: &str) -> bool {
        let dropped = drop_hist(&mut self.native.history, site, id);
        let purged = purge_resume_for(&mut self.native.resume, site, id);
        if dropped || purged {
            self.save_native();
            true
        } else {
            false
        }
    }

    // ───────────── 投屏 ─────────────

    /// 打开投屏面板；还没有设备列表时自动开始扫描。
    pub fn cast_open(&mut self) {
        self.cast.open = true;
        self.cast.err.clear();
        // v0.3.42：投屏中打开面板：立刻刷新一次电视状态（不沿用关闭前的状态）
        if self.cast.active.is_some() {
            self.cast.last_poll_at = None;
        }
        if self.cast.devices.is_empty() && !self.cast.scanning {
            self.cast_scan();
        } else {
            // 已有设备列表（例如上次投屏成功后再次打开面板）：按最新的「最近投屏」记录重排，
            // 并保留原来选中的设备（若还在）；v0.3.23 起不再默认选中第一项，由用户点击列表项触发连接
            let sel_key = self.cast.sel.and_then(|i| self.cast.devices.get(i)).map(cast_dev_key);
            order_cast_devices(&mut self.cast.devices, &self.native.cast_recent);
            self.cast.sel = sel_key
                .and_then(|k| self.cast.devices.iter().position(|d| cast_dev_key(d) == k));
        }
    }

    pub fn cast_close(&mut self) {
        self.cast.open = false;
        self.cast.err.clear();
        // v0.3.42：面板关闭后停止状态轮询，作废在途轮询回包
        self.cast.status_seq = self.cast.status_seq.wrapping_add(1);
        self.cast.status_inflight = false;
        // 投屏面板内联下载：关闭面板即取消，别让后台继续占带宽（临时文件由下载线程清理）
        if self.cast_inline_dl {
            self.cast_inline_dl = false;
            if self.comp.is_downloading(crate::components::CompId::Ffmpeg) {
                self.comp.cancel(crate::components::CompId::Ffmpeg);
            }
        }
    }

    /// 搜索局域网里的投屏设备（后台线程，结果经 Msg::CastScan 回传）。
    pub fn cast_scan(&mut self) {
        self.cast.scan_seq = self.cast.scan_seq.wrapping_add(1);
        let seq = self.cast.scan_seq;
        self.cast.scanning = true;
        self.cast.err.clear();
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new()
            .name("cast-scan".into())
            .spawn(move || {
                let res = crate::dlna::discover(Duration::from_millis(2600));
                let _ = tx.send(Msg::CastScan { seq, res: Ok(res) });
            });
    }

    /// 停止并移除当前本机转码中继（后台预热线程可能还持有 Arc，所以必须显式 stop 才会真正结束 ffmpeg）。
    fn drop_relay(&mut self) {
        if let Some(old) = self.cast.relay.take() {
            old.stop();
        }
    }

    /// 停止并移除下一集预转码中继（v0.3.24），同时作废在途任务并清空预转码目标信息。
    fn drop_next_relay(&mut self) {
        if let Some(old) = self.cast.next_relay.take() {
            old.stop();
        }
        self.cast.next_src.clear();
        self.cast.next_ep = None;
        self.cast.next_start_ms = 0;
        self.cast.next_epoch = self.cast.next_epoch.wrapping_add(1);
    }

    /// 提前缓存秒数 → 毫秒（夹在 0..=CAST_PRECACHE_MAX_SECS；0 = 关闭提前缓存）。纯函数便于单测。
    /// v0.3.25：当前窗口标题（播放中按片名 / 集数 / 频道名，否则按页面）。
    pub(crate) fn window_title(&self) -> String {
        if let Some(p) = self.player.as_ref().filter(|p| !p.mini) {
            let ep_total = p.sources.get(p.src_idx).map(|s| s.episodes.len()).unwrap_or(0);
            player_window_title(p.kind, &p.title, p.ep_idx, ep_total)
        } else {
            let dname = self
                .detail
                .as_ref()
                .and_then(|d| d.data.as_ref())
                .map(|v| v.name.as_str());
            route_window_title(&self.route, dname)
        }
    }

    pub(crate) fn cast_precache_ms(secs: u64) -> i64 {
        (secs.min(CAST_PRECACHE_MAX_SECS) as i64) * 1000
    }

    /// 取消平滑切换：丢弃待命中继，并让后台准备线程放弃下发。
    fn cancel_cast_switch(&mut self) {
        self.cast.switch_seq = self.cast.switch_seq.wrapping_add(1);
        if let Some(mut sw) = self.cast.switch.take() {
            sw.cancel.store(true, Ordering::Relaxed);
            if let Some(r) = sw.relay.take() {
                r.stop();
            }
            if let Some(r) = sw.queued_relay.take() {
                r.stop();
            }
        }
    }

    /// v0.3.42：清空电视远程状态并作废在途的状态轮询 / 控制指令（换设备 / 断开时调用）。
    fn reset_cast_remote(&mut self) {
        self.cast.remote = CastRemote::default();
        self.cast.status_seq = self.cast.status_seq.wrapping_add(1);
        self.cast.status_inflight = false;
        self.cast.last_poll_at = None;
        self.cast.ctl_seq = self.cast.ctl_seq.wrapping_add(1);
    }

    /// 换代投屏目标前停掉旧中继，并清空本机转码会话状态（新目标从零开始）。
    fn reset_cast_session(&mut self) {
        self.cancel_cast_switch();
        self.drop_relay();
        self.drop_next_relay();
        self.cast.next_started = None;
        self.cast.relay_err.clear();
        self.cast.relay_warned = false;
        self.cast.pos_base_ms = 0;
        self.cast.pos_t0 = None;
        self.cast.relay_client = false;
        self.cast.relay_serve_t0 = None;
        self.reset_cast_remote();
    }

    /// 后台启动本机转码中继（老设备兼容）：`ffmpeg -i` 探测片源最长 6 秒、扫描大 HLS 列表也要数秒，
    /// 放到后台线程避免冻结界面（v0.3.6：之前同步探测，点设备后界面卡住数秒、选中高亮迟迟不刷新）。
    /// 界面此时保持 `busy = true`（被点的那一行显示「连接中…」），完成后经 `Msg::CastRelayReady` 继续预热并下发。
    /// 过渡期间若用户断开 / 关闭 / 再次操作，`req_seq` 变化后旧回包直接丢弃（`Relay` 的 Drop 会停掉 ffmpeg）。
    fn spawn_cast_relay(
        &mut self,
        dev: CastDevice,
        title: String,
        src: String,
        ua: String,
        referer: String,
        start_ms: i64,
    ) {
        self.reset_cast_session();
        self.cast.req_seq = self.cast.req_seq.wrapping_add(1);
        let seq = self.cast.req_seq;
        self.cast.busy = true;
        let tx = self.tx.clone();
        let dev_addr = dev.addr.clone();
        // v0.3.24：提前缓存 / 预转码时长（默认 30 分钟，可在设置页 / native.json 配置）
        let precache_ms = Self::cast_precache_ms(self.native.cast_precache_secs);
        let _ = std::thread::Builder::new()
            .name("cast-prepare".into())
            .spawn(move || {
                let res = crate::castrelay::Relay::start_prefetch(&src, &ua, &referer, &dev_addr, start_ms, precache_ms)
                    .map(Arc::new);
                let _ = tx.send(Msg::CastRelayReady { seq, dev, title, start_ms, res });
            });
    }

    /// 切换广告过滤开关（v0.3.45）并写入 native.json；返回切换后的状态。
    pub fn ad_filter_toggle(&mut self) -> bool {
        self.native.ad_filter = !self.native.ad_filter;
        crate::adfilter::set_enabled(self.native.ad_filter);
        self.save_native();
        self.native.ad_filter
    }

    /// 切换投屏「老设备兼容」（本机转码）开关并写入 native.json；返回切换后的状态。
    pub fn cast_toggle_compat(&mut self) -> bool {
        self.cast.compat = !self.cast.compat;
        self.native.cast_compat = self.cast.compat;
        self.save_native();
        // v0.3.22：转码组件 ffmpeg 只在启用「老设备兼容」时才需要；缺少时提示（v0.3.41：可在面板状态行直接点「下载」）
        if self.cast.compat && crate::castrelay::find_ffmpeg().is_none() {
            self.toast("已开启老设备兼容，但缺少转码组件 ffmpeg.exe（约 105 MB）：在面板底部点「下载」即可");
        }
        self.cast.compat
    }

    /// 每帧轮询本机转码中继：错误只提示一次；电视迟迟没连上来时提示检查防火墙；
    /// 同步界面显示位置；电视中途断开时自动续播。
    pub fn poll_cast_relay(&mut self, ctx: &egui::Context) {
        let active = self.cast.active.is_some();
        let now = Instant::now();
        let switching = self.cast.switch.is_some();
        let mut alive = false;
        if let Some(r) = self.cast.relay.clone() {
            let st = r.status();
            alive = !st.finished || st.client;
            if !st.err.is_empty() && self.cast.relay_err != st.err {
                self.cast.relay_err = st.err.clone();
                self.toast(format!("本机转码出错：{}", st.err));
            }
            if active && self.cast.compat {
                // v0.3.48：老设备兼容中继的转出字节增量 → 进度条右下方的下载速率（本机边下边转的速率）
                if let Some(p) = self.player.as_mut() {
                    p.speed.sample_total(st.produced as f64, now);
                }
                if let Some(sw) = self.cast.switch.as_ref() {
                    // v0.3.29 平滑切换准备 / 下发期间：电视仍在播旧中继；界面停在目标位置，
                    // 缓冲条显示待命中继已预转到的位置（准备阶段至少到目标位置）
                    if let Some(p) = self.player.as_mut() {
                        let target = sw.target_ms();
                        let (start_ms, buf_end) = match sw.relay.as_ref() {
                            Some(pr) => {
                                let pst = pr.status();
                                if pst.dur_ms > 0 {
                                    p.dur = pst.dur_ms as f64 / 1000.0;
                                }
                                let start = if sw.committing { pst.start_ms.max(0) } else { target };
                                (start, (pst.start_ms + pst.out_ms).max(start))
                            }
                            None => (target, target),
                        };
                        p.time = start_ms as f64 / 1000.0;
                        p.buf_end = buf_end as f64 / 1000.0;
                    }
                } else if let Some(p) = self.player.as_mut() {
                    // 老设备兼容：界面时间 = 本会话起点 + 电视已播估算位置（v0.3.24：转码前沿会提前缓存到
                    // 上限，不能再拿 `out_ms` 当播放位置——否则暂停时进度条会自己跑到预缓存前沿），时长保留片源总时长
                    if st.dur_ms > 0 {
                        p.dur = st.dur_ms as f64 / 1000.0;
                    }
                    if !st.live {
                        let pos = (st.start_ms + st.played_ms).max(0) as f64 / 1000.0;
                        p.time = if p.dur > 0.0 { pos.min(p.dur) } else { pos };
                        // v0.3.25：已提前缓存 / 转出的末尾（片源绝对位置），进度条以浅色缓冲条显示
                        p.buf_end = (st.start_ms + st.out_ms).max(0) as f64 / 1000.0;
                    } else {
                        p.buf_end = 0.0;
                    }
                }
                // v0.3.24：当前集已提前缓到上限 / 已全部转完 → 空闲档期用来预转下一集（只发起一次）；
                // v0.3.29：切换准备期间不预转下一集（CPU / 磁盘留给新位置）
                if !switching && !self.cast.busy && (st.finished || st.throttled) {
                    self.spawn_cast_next_prefetch();
                }
            } else if active {
                // 普通投屏（电视直连片源）没有本机缓冲，不画缓冲条
                if let Some(p) = self.player.as_mut() {
                    p.buf_end = 0.0;
                }
            }
            let served_ms = self
                .cast
                .relay_serve_t0
                .map(|t| t.elapsed().as_millis() as u64)
                .unwrap_or(st.elapsed_ms);
            if active
                && !st.client
                && !self.cast.relay_warned
                && served_ms >= 10_000
                && !st.had_client
                && self.cast.resume_tries == 0
            {
                // 启动后 10 秒电视还没来取流：多半是 Windows 防火墙拦了入站连接
                self.cast.relay_warned = true;
                self.toast("电视还没连上本机转码服务：若弹出 Windows 防火墙提示请选择「允许访问」");
            }
            // 电视连接状态：连上时记下时刻（用来估算电视播到的位置），断开时安排自动续播
            if st.client {
                if !self.cast.relay_client {
                    self.cast.relay_client = true;
                    // v0.3.47：连上时的实际位置作为进度估算起点——预转码接管、断线续供（从中断处接着发）都不是从 0 开始
                    self.cast.pos_base_ms = (st.start_ms + st.played_ms).max(0);
                    self.cast.pos_t0 = Some(now);
                    // 本次会话电视已连上：清零续播计数（下一条连接再断时重新计）
                    self.cast.resume_at = None;
                    self.cast.resume_tries = 0;
                    self.cast.resume_since = None;
                    self.cast.resume_failed = false;
                }
            } else if self.cast.relay_client {
                self.cast.relay_client = false;
                // v0.3.47：断开瞬间冻住电视进度估算（played_ms 不再增长），避免 pos_t0 继续走表把进度 / 自动跳片尾算过；
                // 续播也以这个位置为起点
                self.cast.pos_base_ms = (st.start_ms + st.played_ms).max(0);
                self.cast.pos_t0 = None;
                // v0.3.29：平滑切换中电视会主动从旧中继断开（马上改连新中继），这不是掉线，不安排自动续播
                // v0.3.47：提前转完整集（finished=true）但还没发完时断开（电视掉线 / 暂停超时）也要续播——
                // 只要还有没发完的数据（sent < produced）或转码还没结束就续；整集全部发完才算播完，不续
                if active
                    && !switching
                    && st.err.is_empty()
                    && st.had_client
                    && (st.sent < st.produced || !st.finished)
                {
                    // 电视播放途中主动断开（旧电视长连接超时等）：稍后用当前位置重建中继并重新投屏
                    self.cast.resume_at = Some(now + Duration::from_millis(1200));
                    if self.cast.resume_since.is_none() {
                        self.cast.resume_since = Some(now);
                    }
                }
            }
        }
        // 自动续播（正在下发 dlna::play / 等预热时 busy=true，不重复触发；中继已被清掉时也靠这里恢复）
        if active && !self.cast.resume_failed && !self.cast.busy && self.cast.switch.is_none() {
            if let Some(at) = self.cast.resume_at {
                if now >= at {
                    self.cast.resume_at = None;
                    self.try_resume_cast();
                }
            }
        }
        if alive || self.cast.resume_at.is_some() || self.cast.busy || active || self.cast.switch.is_some() {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
    }

    /// v0.3.42：投屏中定时轮询电视的播放状态 / 进度 / 音量（约 0.9 秒一轮）；同一时刻最多一个在途请求。
    /// v0.3.43：画面覆盖层右侧控制卡常驻显示进度与状态，投屏期间一直轮询（不再依赖投屏面板是否打开）；
    /// 结果经 `Msg::CastStatus` 回传。
    pub fn poll_cast_remote(&mut self, ctx: &egui::Context) {
        let Some(dev) = self.cast.active.clone() else { return };
        // 投屏期间保持定时重绘（播放中进度条平滑推进、暂停 / 状态变化及时刷新）
        ctx.request_repaint_after(Duration::from_millis(250));
        if self.cast.status_inflight {
            return;
        }
        let now = Instant::now();
        if self
            .cast
            .last_poll_at
            .map(|t| now.duration_since(t) < Duration::from_millis(900))
            .unwrap_or(false)
        {
            return;
        }
        self.cast.last_poll_at = Some(now);
        self.cast.status_seq = self.cast.status_seq.wrapping_add(1);
        let seq = self.cast.status_seq;
        let ctl_seq = self.cast.ctl_seq;
        self.cast.status_inflight = true;
        let want_vol = dev.has_rendering_control();
        let tx = self.tx.clone();
        let spawned = std::thread::Builder::new()
            .name("cast-status".into())
            .spawn(move || {
                let res = crate::dlna::query_status(&dev, want_vol);
                let _ = tx.send(Msg::CastStatus { seq, ctl_seq, res });
            });
        if spawned.is_err() {
            self.cast.status_inflight = false;
        }
    }

    /// v0.3.42：投屏控制指令（暂停 / 继续 / 拖动 / 音量 / 静音）放后台线程发送，不阻塞界面；
    /// 每次指令递增 `ctl_seq`，动作发出前已在途的状态轮询回包会被丢弃，避免旧状态覆盖界面。
    fn spawn_cast_ctl<F>(&mut self, label: &'static str, dev: CastDevice, f: F)
    where
        F: FnOnce(&CastDevice) -> Result<(), String> + Send + 'static,
    {
        self.cast.ctl_seq = self.cast.ctl_seq.wrapping_add(1);
        let seq = self.cast.ctl_seq;
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new()
            .name("cast-ctl".into())
            .spawn(move || {
                let res = f(&dev);
                let _ = tx.send(Msg::CastCtlDone { seq, label, res });
            });
    }

    /// 投屏中可拖动 / 控制的媒体总时长（毫秒；0 = 直播或未知）。
    pub(crate) fn cast_control_duration_ms(&self) -> i64 {
        if self.cast.compat {
            if let Some(r) = self.cast.relay.as_ref() {
                let d = r.status().dur_ms;
                if d > 0 {
                    return d;
                }
            }
            if let Some(p) = self.player.as_ref() {
                if p.dur.is_finite() && p.dur > 0.0 {
                    return (p.dur * 1000.0).round() as i64;
                }
            }
            return self.cast.remote.duration_ms.max(0);
        }
        self.cast.remote.duration_ms.max(0)
    }

    /// 投屏中切换「暂停 / 继续」（v0.3.42）：暂停时冻结界面位置与本地续播估算，恢复时重新计时。
    pub fn cast_toggle_pause(&mut self) {
        let Some(dev) = self.cast.active.clone() else { return };
        if self.cast.busy {
            return;
        }
        let now = Instant::now();
        let paused = self.cast.remote.is_paused();
        let stopped = matches!(self.cast.remote.state.as_str(), "STOPPED" | "NO_MEDIA_PRESENT");
        let to_pause = !paused && !stopped;
        let label = if to_pause {
            "暂停"
        } else if stopped {
            "播放"
        } else {
            "继续"
        };
        let source_ms = if self.cast.compat {
            (self.cast_watch_pos() * 1000.0).round().max(0.0) as i64
        } else {
            self.cast.remote.position_at(now).max(0)
        };
        if !self.cast.compat {
            self.cast.remote.position_ms = source_ms;
            self.cast.remote.at = Some(now);
        }
        self.cast.remote.state = if to_pause { "PAUSED_PLAYBACK" } else { "PLAYING" }.to_string();
        if self.cast.compat && self.cast.relay.is_some() {
            self.cast.pos_base_ms = source_ms;
            self.cast.pos_t0 = if to_pause { None } else { Some(now) };
        }
        if to_pause {
            self.spawn_cast_ctl(label, dev, |d| crate::dlna::pause(d));
        } else {
            self.spawn_cast_ctl(label, dev, |d| crate::dlna::resume(d));
        }
    }

    /// 投屏中让电视按相对时间跳转（毫秒）：老设备兼容重建 / 平滑切换中继；普通投屏发 DLNA Seek。
    pub fn cast_seek_ms(&mut self, target_ms: i64) {
        let Some(dev) = self.cast.active.clone() else { return };
        let dur = self.cast_control_duration_ms();
        let target = if dur > 0 {
            target_ms.clamp(0, (dur - 1000).max(0))
        } else {
            target_ms.max(0)
        };
        if self.cast.compat && self.cast.relay.is_some() {
            if let Some(p) = self.player.as_mut() {
                p.time = target as f64 / 1000.0;
            }
            if self.cast_seek(target as f64 / 1000.0) {
                // 重建 / 切换中继后会重新 SetAVTransportURI + Play，电视从新位置开始播放
                self.cast.remote.state = "PLAYING".to_string();
                self.cast.remote.at = Some(Instant::now());
                return;
            }
        }
        if self.cast.busy {
            return;
        }
        self.cast.remote.position_ms = target;
        self.cast.remote.at = Some(Instant::now());
        self.spawn_cast_ctl("跳转进度", dev, move |d| crate::dlna::seek(d, target));
    }

    /// 投屏中快进 / 后退 `delta_ms` 毫秒（面板 ±10 秒按钮）。
    pub fn cast_skip_ms(&mut self, delta_ms: i64) {
        if self.cast.active.is_none() || self.cast.busy {
            return;
        }
        let dur = self.cast_control_duration_ms();
        if dur <= 0 {
            return;
        }
        let cur = if self.cast.compat {
            (self.cast_watch_pos() * 1000.0).round().max(0.0) as i64
        } else {
            self.cast.remote.position_at(Instant::now()).max(0)
        };
        let target = (cur.saturating_add(delta_ms)).clamp(0, (dur - 1000).max(0));
        self.cast_seek_ms(target);
    }

    /// 投屏中调整音量（0–100，v0.3.42）：乐观更新界面，后台发 RenderingControl SetVolume。
    pub fn cast_set_volume(&mut self, vol: u8) {
        let Some(dev) = self.cast.active.clone() else { return };
        if !dev.has_rendering_control() {
            return;
        }
        let v = vol.min(100);
        self.cast.remote.volume = Some(v);
        self.spawn_cast_ctl("调整音量", dev, move |d| crate::dlna::set_volume(d, v));
    }

    /// 投屏中切换静音（v0.3.42）。
    pub fn cast_toggle_mute(&mut self) {
        let Some(dev) = self.cast.active.clone() else { return };
        if !dev.has_rendering_control() {
            self.toast("该设备不支持音量控制");
            return;
        }
        let muted = !self.cast.remote.muted.unwrap_or(false);
        self.cast.remote.muted = Some(muted);
        let label = if muted { "静音" } else { "取消静音" };
        self.spawn_cast_ctl(label, dev, move |d| crate::dlna::set_mute(d, muted));
    }

    /// 老设备兼容「平滑切换」（v0.3.29）：保留当前旧中继继续给电视供流，后台启动新中继并预热；
    /// 新中继就绪后才向电视下发新链接，下发成功后旧中继才停（电视端不出现中断 / 网络不通）。
    /// 已有切换在准备 → 换成最新目标重新准备；正在下发 → 排队，下发完成立刻接上。
    /// 返回 false 表示当前没有可保留的旧中继（调用方走重建兜底）。
    fn cast_switch_to(&mut self, goal: CastGoal, prebuilt: Option<Arc<crate::castrelay::Relay>>) -> bool {
        if self.cast.active.is_none() || !self.cast.compat || self.cast.relay.is_none() {
            return false;
        }
        // 界面先跳到目标位置（电视仍播旧内容，等新中继就绪后切换）
        if let Some(p) = self.player.as_mut() {
            p.time = goal.start_ms.max(0) as f64 / 1000.0;
        }
        if self.cast.switch.is_some() {
            self.cast.switch_seq = self.cast.switch_seq.wrapping_add(1);
            let seq = self.cast.switch_seq;
            let accepted = self
                .cast
                .switch
                .as_mut()
                .map(|sw| sw.accept_new_goal(seq, goal.clone()))
                .unwrap_or(false);
            let has_prebuilt = prebuilt.is_some();
            if !accepted {
                // 下发阶段：排队。若带来下一集预转码好的中继，一并排队保留（v0.3.47：不再丢弃）
                if let Some(r) = prebuilt {
                    if let Some(sw) = self.cast.switch.as_mut() {
                        if let Some(old) = sw.queued_relay.replace(r) {
                            old.stop();
                        }
                    }
                }
                crate::castrelay::dbg_log(&format!(
                    "switch_queue seq={} target_ms={} prebuilt={} (正在下发旧切换，排队)",
                    seq, goal.start_ms, has_prebuilt
                ));
                return true;
            }
            // 准备阶段被新目标取代：释放 CPU 给新目标，按新 seq 重新准备
            self.drop_next_relay();
            self.cast.next_started = None;
            if let Some(r) = prebuilt {
                if let Some(sw) = self.cast.switch.as_mut() {
                    sw.relay = Some(r);
                }
                self.begin_cast_switch_push(seq);
            } else {
                self.launch_switch_prepare(seq);
            }
            return true;
        }
        self.cast.switch_seq = self.cast.switch_seq.wrapping_add(1);
        let seq = self.cast.switch_seq;
        let cancel = Arc::new(AtomicBool::new(false));
        // 新目标优先：丢掉下一集预转，腾出转码 CPU / 磁盘（切换完成后再由 poll 重新发起）
        self.drop_next_relay();
        self.cast.next_started = None;
        self.cast.switch = Some(CastSwitch {
            seq,
            goal,
            cancel,
            relay: prebuilt,
            committing: false,
            queued: None,
            queued_relay: None,
        });
        if self.cast.switch.as_ref().and_then(|s| s.relay.as_ref()).is_some() {
            self.begin_cast_switch_push(seq);
        } else {
            self.launch_switch_prepare(seq);
        }
        true
    }

    /// 后台准备新中继（不阻塞界面、不打断电视）：探测 / 裁剪播放列表 / 起转并预热到门槛。
    /// 就绪后经 `Msg::CastSwitchReady` 回到 UI 线程，再由 `begin_cast_switch_push` 下发给电视。
    fn launch_switch_prepare(&mut self, seq: u64) {
        let Some(sw) = self.cast.switch.as_ref() else { return };
        if sw.seq != seq || sw.committing {
            return;
        }
        let goal = sw.goal.clone();
        let cancel = sw.cancel.clone();
        let Some(dev) = self.cast.active.clone() else { return };
        let dev_addr = dev.addr.clone();
        let precache_ms = Self::cast_precache_ms(self.native.cast_precache_secs);
        let tx = self.tx.clone();
        crate::castrelay::dbg_log(&format!(
            "switch_prepare spawn seq={} req_start_ms={} keep_old=true",
            seq, goal.start_ms
        ));
        let _ = std::thread::Builder::new()
            .name("cast-switch-prep".into())
            .spawn(move || {
                let t0 = Instant::now();
                // 极短防抖：快速连点 / 拖动松手时合并成最新目标，避免并发起多个探测 / ffmpeg
                std::thread::sleep(Duration::from_millis(120));
                let res = (|| -> Result<Arc<crate::castrelay::Relay>, String> {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(CAST_SWITCH_CANCELLED.to_string());
                    }
                    let r = Arc::new(crate::castrelay::Relay::start_prefetch(
                        &goal.url, &goal.ua, &goal.referer, &dev_addr, goal.start_ms, precache_ms,
                    )?);
                    let deadline = Instant::now() + Duration::from_secs(25);
                    let mut ready = false;
                    loop {
                        if cancel.load(Ordering::Relaxed) || r.is_stopped() {
                            r.stop();
                            return Err(CAST_SWITCH_CANCELLED.to_string());
                        }
                        // 预热门槛与首次投屏一致（256KB 或 2 秒媒体）：就绪前不推给电视，避免电视空连报错
                        if r.wait_ready(256_000, 2_000, Duration::from_millis(200)) {
                            ready = true;
                            break;
                        }
                        if Instant::now() >= deadline {
                            break;
                        }
                    }
                    let st = r.status();
                    crate::castrelay::dbg_log(&format!(
                        "switch_prepare ready={} seq={} req_start_ms={} actual_start_ms={} produced={} out_ms={} took={}ms err={:?}",
                        ready,
                        seq,
                        goal.start_ms,
                        st.start_ms,
                        st.produced,
                        st.out_ms,
                        t0.elapsed().as_millis(),
                        st.err
                    ));
                    if cancel.load(Ordering::Relaxed) || r.is_stopped() {
                        r.stop();
                        return Err(CAST_SWITCH_CANCELLED.to_string());
                    }
                    if !st.err.is_empty() {
                        r.stop();
                        return Err(st.err);
                    }
                    if st.produced == 0 && st.finished {
                        r.stop();
                        return Err("新位置没有可播放的数据".to_string());
                    }
                    if !ready && st.produced == 0 {
                        r.stop();
                        return Err("准备新位置超时（本地转码未就绪，已保留原播放）".to_string());
                    }
                    Ok(r)
                })();
                let _ = tx.send(Msg::CastSwitchReady { seq, res });
            });
    }

    /// 新中继已就绪：向电视下发新地址（Stop → SetAVTransportURI → Play，失败再试一次）。
    /// 此时旧中继仍在服务，电视切过去立刻有数据；成功后由 `Msg::CastSwitchDone` 提交并停旧中继。
    fn begin_cast_switch_push(&mut self, seq: u64) {
        let Some(dev) = self.cast.active.clone() else { return };
        let Some(sw) = self.cast.switch.as_mut() else { return };
        if sw.seq != seq || sw.committing {
            return;
        }
        let Some(relay) = sw.relay.clone() else { return };
        sw.committing = true;
        let target = relay.url().to_string();
        let title = sw.goal.title.clone();
        let st = relay.status();
        crate::castrelay::dbg_log(&format!(
            "switch_push seq={} req_start_ms={} actual_start_ms={} produced={} out_ms={}",
            seq, sw.goal.start_ms, st.start_ms, st.produced, st.out_ms
        ));
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new()
            .name("cast-switch-push".into())
            .spawn(move || {
                let t0 = Instant::now();
                let mut res = crate::dlna::play(&dev, &target, &title);
                if res.is_err() {
                    std::thread::sleep(Duration::from_millis(400));
                    res = crate::dlna::play(&dev, &target, &title);
                }
                crate::castrelay::dbg_log(&format!(
                    "switch_push done seq={} ok={} took={}ms err={:?}",
                    seq,
                    res.is_ok(),
                    t0.elapsed().as_millis(),
                    res.as_ref().err()
                ));
                let _ = tx.send(Msg::CastSwitchDone { seq, res });
            });
    }

    /// 后台线程：本机中继预热到一段数据（或结束 / 出错 / 超时）后，向电视下发播放。
    /// 拖动 / 快进 / 续播时 ffmpeg 要重新定位起转，预热好再让电视来取流可避免电视干等而断开。
    fn spawn_cast_play(&mut self, dev: CastDevice, target: String, title: String, name: &'static str) {
        let relay = self.cast.relay.clone();
        self.cast.req_seq = self.cast.req_seq.wrapping_add(1);
        let seq = self.cast.req_seq;
        self.cast.busy = true;
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let res = match relay {
                    Some(r) => {
                        let t0 = Instant::now();
                        // v0.3.27：预热门槛从 1.2MB / 3.5s 降到 256KB / 2s。HLS 快路径直接从目标分片起抓、首帧约 0.5 秒，
                        // 且转码比实时快，电视开播后缓冲会继续拉大；低门槛可让电视早 1~4 秒开始取流（慢网络更明显），
                        // 又不至于让电视连上空等而断开（v0.3.24 旧探针路径实测 5–9 秒才有首字节，才需要 3.5 秒门槛）
                        let ok = r.wait_ready(256_000, 2_000, Duration::from_secs(25));
                        let st = r.status();
                        crate::castrelay::dbg_log(&format!(
                            "wait_ready ok={} stop={} ms={} produced={} out_ms={} err={:?}",
                            ok,
                            r.is_stopped(),
                            t0.elapsed().as_millis(),
                            st.produced,
                            st.out_ms,
                            st.err
                        ));
                        if r.is_stopped() {
                            // 已被新的中继替换 / 断开投屏：放弃本次下发
                            return;
                        }
                        if !st.err.is_empty() {
                            Err(st.err)
                        } else {
                            crate::dlna::play(&dev, &target, &title)
                        }
                    }
                    None => crate::dlna::play(&dev, &target, &title),
                };
                let _ = tx.send(Msg::CastPlayed { seq, dev, res });
            });
    }

    /// 发起下一集提前预转码（v0.3.24）：解析下一集地址后由本机 ffmpeg 提前转好并缓存到磁盘。
    /// 只在当前集中继空闲（已提前缓到上限 / 已转完）时由 `poll_cast_relay` 触发，每集只发起一次；
    /// 完成后经 `Msg::CastNextReady` 存入 `cast.next_relay`，切到下一集时由 `try_adopt_next_relay` 接管。
    fn spawn_cast_next_prefetch(&mut self) {
        let precache_ms = Self::cast_precache_ms(self.native.cast_precache_secs);
        if !self.cast.compat || precache_ms <= 0 || self.cast.active.is_none() {
            return;
        }
        if let Some(p) = self.player.as_ref() {
            if self.cast.next_started == Some(p.ep_idx) || self.cast.next_relay.is_some() {
                return;
            }
        } else {
            return;
        }
        let Some(dev) = self.cast.active.clone() else { return };
        let Some((ep_idx, next_idx, raw_url, ua, referer, force)) = self.player.as_ref().and_then(|p| {
            if p.kind != player::PlayerKind::Vod {
                return None;
            }
            let ep = p.sources.get(p.src_idx)?.episodes.get(p.ep_idx + 1)?;
            Some((
                p.ep_idx,
                p.ep_idx + 1,
                ep.url.clone(),
                p.ua.clone(),
                p.referer.clone(),
                p.parse_force,
            ))
        }) else {
            if let Some(p) = self.player.as_ref() {
                self.cast.next_started = Some(p.ep_idx); // 没有下一集：标记已检查，避免每帧重复进入
            }
            return;
        };
        // 先标记已发起（下一集地址为空也视为已检查，不反复重试）
        self.cast.next_started = Some(ep_idx);
        if raw_url.trim().is_empty() {
            return;
        }
        // 下一集起转偏移：与切换后 `cast_start_plan` 一致（本片设了片头偏移则从片头之后起转）
        let start_ms = player::next_cast_start_ms(self);
        let parses = self.state.config().parses.clone();
        let http = self.state.http.clone();
        self.cast.next_epoch = self.cast.next_epoch.wrapping_add(1);
        let epoch = self.cast.next_epoch;
        let tx = self.tx.clone();
        let dev_addr = dev.addr.clone();
        crate::castrelay::dbg_log(&format!(
            "next_prefetch spawn for_ep={} next_ep={} start_ms={} precache_ms={}",
            ep_idx, next_idx, start_ms, precache_ms
        ));
        self.rt.spawn(async move {
            let out = crate::parse::resolve(&http, &raw_url, &parses, force).await;
            if !out.ok || out.raw_url.trim().is_empty() {
                crate::castrelay::dbg_log(&format!(
                    "next_prefetch resolve_fail next_ep={} err={}",
                    next_idx, out.error
                ));
                return;
            }
            let src_msg = out.raw_url.clone();
            let src = out.raw_url.clone();
            let res = tokio::task::spawn_blocking(move || {
                crate::castrelay::Relay::start_prefetch(&src, &ua, &referer, &dev_addr, start_ms, precache_ms)
                    .map(Arc::new)
            })
            .await
            .unwrap_or_else(|e| Err(format!("预转码任务异常：{}", e)));
            let _ = tx.send(Msg::CastNextReady {
                epoch,
                ep_idx: next_idx,
                src: src_msg,
                start_ms,
                res,
            });
        });
    }

    /// 切到下一集时尝试接管已提前转码好的中继（v0.3.24 / v0.3.29）：
    /// 集序号 / 片源地址 / 起转偏移都一致才接管（缓存里已有数据，电视连上即播）；
    /// 接管走平滑切换（旧中继保留到电视切过去为止，不出现中断）；不匹配时返回 false 走新建中继。
    fn try_adopt_next_relay(&mut self, url: &str, title: &str, start_ms: i64) -> bool {
        let Some(ep_idx) = self.player.as_ref().map(|p| p.ep_idx) else {
            return false;
        };
        let ok = self.cast.next_relay.is_some()
            && self.cast.next_ep == Some(ep_idx)
            && self.cast.next_start_ms == start_ms
            && self.cast.next_src.trim() == url.trim();
        if !ok {
            return false;
        }
        let Some(next) = self.cast.next_relay.take() else { return false };
        self.cast.next_ep = None;
        self.cast.next_src.clear();
        self.cast.next_start_ms = 0;
        self.cast.next_epoch = self.cast.next_epoch.wrapping_add(1);
        let pst = next.status();
        crate::castrelay::dbg_log(&format!(
            "next_prefetch adopt ep={} start_ms={} produced={} out_ms={} finished={}",
            ep_idx, start_ms, pst.produced, pst.out_ms, pst.finished
        ));
        if self.cast.active.is_some() && self.cast.compat && self.cast.relay.is_some() {
            let (ua, referer) = self
                .player
                .as_ref()
                .map(|p| (p.ua.clone(), p.referer.clone()))
                .unwrap_or_default();
            let goal = CastGoal {
                url: url.to_string(),
                title: title.to_string(),
                ua,
                referer,
                start_ms,
                manual: true,
            };
            return self.cast_switch_to(goal, Some(next));
        }
        // 没有旧中继可保留（极端情况）：退回直接接管
        let Some(dev) = self.cast.active.clone() else { return false };
        self.drop_relay();
        // 界面时间基准用中继实际起点（HLS 对齐到的分片起点可能略早于请求的位置）
        self.cast.pos_base_ms = pst.start_ms.max(0);
        self.cast.pos_t0 = None;
        self.cast.relay_client = false;
        self.cast.relay_err.clear();
        self.cast.relay_warned = false;
        self.cast.resume_tries = 0;
        self.cast.resume_since = None;
        self.cast.resume_at = None;
        self.cast.resume_failed = false;
        let target = next.url().to_string();
        self.cast.relay = Some(next);
        self.cast.relay_serve_t0 = Some(Instant::now());
        self.spawn_cast_play(dev, target, title.to_string(), "cast-play");
        true
    }

    /// 电视中途断开后自动续播：按断开时电视大致播到的位置重建中继，并向电视重新下发播放。
    fn try_resume_cast(&mut self) {
        let Some(dev) = self.cast.active.clone() else { return };
        let Some((url, title, ua, referer)) = self.player.as_ref().map(|p| {
            (p.resolved.clone(), p.title.clone(), p.ua.clone(), p.referer.clone())
        }) else {
            return;
        };
        if url.trim().is_empty() {
            return;
        }
        // 电视连上当前会话后经过的时间 ≈ 电视已播到的相对位置（留 300ms 余量，宁可重一点不跳内容）
        let elapsed_ms = self.cast.pos_t0.map(|t| t.elapsed().as_millis() as i64).unwrap_or(0);
        let mut target = self.cast.pos_base_ms + (elapsed_ms - 300).max(0);
        if let Some(r) = self.cast.relay.as_ref() {
            let st = r.status();
            target = target.min(st.start_ms + st.out_ms.max(0));
            if st.dur_ms > 0 {
                target = target.min((st.dur_ms - 1000).max(0));
            }
        }
        let target = target.max(self.cast.pos_base_ms);
        self.cast.resume_tries = self.cast.resume_tries.saturating_add(1);
        if self.cast.resume_tries > 6 {
            self.cast.resume_failed = true;
            self.cast.resume_at = None;
            self.cast.busy = false;
            self.toast("投屏连接反复断开，自动重连已停止：请点「投屏中」重新连接");
            return;
        }
        crate::castrelay::dbg_log(&format!(
            "auto_resume try={} from={}ms to={}ms",
            self.cast.resume_tries, self.cast.pos_base_ms, target
        ));
        if let Some(p) = self.player.as_mut() {
            p.time = target as f64 / 1000.0;
        }
        if self.cast.compat {
            // v0.3.47：中继仍在（缓存 / 转码进度都在）时不重建——只让电视重连同一地址，
            // 由中继从上次已发送位置续供（不截断缓存、不重启 ffmpeg，已预缓的几十分钟不丢）；
            // 只有中继已被清掉 / 已停止 / 出错 / 整集已发完时才退回按当前位置重建。
            if let Some(r) = self.cast.relay.clone() {
                let st = r.status();
                let can_resume = !r.is_stopped()
                    && st.err.is_empty()
                    && (st.sent < st.produced || !st.finished);
                if can_resume {
                    let target_url = r.url().to_string();
                    crate::castrelay::dbg_log(&format!(
                        "auto_resume keep_relay sent={} produced={} finished={} from={}ms",
                        st.sent, st.produced, st.finished, target
                    ));
                    self.spawn_cast_play(dev, target_url, title, "cast-resume");
                    return;
                }
            }
            // 后台重建中继（不阻塞界面）；失败由 Msg::CastRelayReady 按续播策略退避重试
            self.spawn_cast_relay(dev, title, url, ua, referer, target);
            return;
        }
        self.reset_cast_session();
        self.spawn_cast_play(dev, url, title, "cast-resume");
    }

    /// 老设备兼容模式下拖动进度：以 `sec` 秒为起点重建中继并让电视从该位置继续播放。
    /// 返回是否已接手（普通投屏 / 非点播返回 false）。
    pub fn cast_seek(&mut self, sec: f64) -> bool {
        if !self.cast.compat || self.cast.relay.is_none() {
            return false;
        }
        let Some(dev) = self.cast.active.clone() else { return false };
        let Some((url, title, ua, referer, dur)) = self.player.as_ref().map(|p| {
            (p.resolved.clone(), p.title.clone(), p.ua.clone(), p.referer.clone(), p.dur)
        }) else {
            return false;
        };
        let Some(r) = self.cast.relay.as_ref() else { return false };
        let rst = r.status();
        let total_ms = if rst.dur_ms > 0 { rst.dur_ms } else { (dur.max(0.0) * 1000.0) as i64 };
        // 进度条夹在 [0, 时长 - 1s]（与中继起点上限一致）
        let max_ms = (total_ms - 1000).max(0);
        let start_ms = ((sec * 1000.0).round() as i64).clamp(0, max_ms);
        crate::castrelay::dbg_log(&format!(
            "cast_seek from={}ms to={}ms url={}",
            rst.start_ms, start_ms, if url.is_empty() { "<empty>" } else { "ok" }
        ));
        if url.trim().is_empty() {
            return false;
        }
        // 新的用户操作：重置自动续播计数
        self.cast.resume_tries = 0;
        self.cast.resume_since = None;
        self.cast.resume_at = None;
        self.cast.resume_failed = false;
        // v0.3.29：平滑切换——旧中继继续给电视供流（电视不中断），新中继后台就绪后再切电视
        let (f_url, f_title, f_ua, f_ref) = (url.clone(), title.clone(), ua.clone(), referer.clone());
        let goal = CastGoal { url, title, ua, referer, start_ms, manual: true };
        if self.cast_switch_to(goal, None) {
            return true;
        }
        if let Some(p) = self.player.as_mut() {
            p.time = start_ms as f64 / 1000.0;
        }
        // 没有旧中继可保留时的兜底：后台重建中继（ffmpeg 探测 / 起转不阻塞界面）
        self.spawn_cast_relay(dev, f_title, f_url, f_ua, f_ref, start_ms);
        true
    }

    /// 投屏起点（毫秒，v0.3.14）：从本机当前播放位置接着投，不再总是从 0 开始。
    /// 位置非法 / 不到 2 秒按从头算；有时长时夹在「时长 - 1 秒」以内（与中继起点的上限一致）。
    pub(crate) fn cast_start_ms(pos: f64, dur: f64) -> i64 {
        if !pos.is_finite() || pos < 2.0 {
            return 0;
        }
        let mut ms = (pos * 1000.0).round() as i64;
        if dur.is_finite() && dur > 0.0 {
            ms = ms.min(((dur - 1.0).max(0.0) * 1000.0).round() as i64);
        }
        ms.max(0)
    }

    /// 本地视频（v0.3.53）投屏下发给设备的地址：兼容模式 = 本地文件路径（本机 ffmpeg 中继直接读文件）；
    /// 普通模式 = 局域网文件服务地址 `http://<本机IP>:<端口>/local/<令牌>`（电视直接拉流）。
    fn local_cast_url(&self, path: &str, dev: &CastDevice) -> Result<String, String> {
        if self.cast.compat {
            return Ok(path.to_string());
        }
        let token = crate::server::local_register(&self.state, std::path::Path::new(path));
        let port = crate::webview::ensure_lan_server(&self.rt, self.state.clone())?;
        let ip = crate::castrelay::pick_local_ip(&dev.addr)
            .ok_or_else(|| "找不到本机局域网地址，请检查网络连接".to_string())?;
        Ok(format!("http://{}:{}/local/{}", ip, port, token))
    }

    /// 连接到所选设备并播放当前片源。
    /// v0.3.6：调用即返回（不阻塞界面）——先进入 `busy`（被点的那一行立刻显示「连接中…」），
    /// 老设备兼容模式把耗时的 `ffmpeg -i` 探测 / 中继启动交给后台线程，就绪后再预热并下发播放。
    /// v0.3.14：老设备兼容投屏从本机当前播放位置接着播（本机先记下进度；普通投屏仍由电视从片源开头拉流）。
    pub fn cast_connect(&mut self, dev: CastDevice) {
        if self.cast.busy {
            return;
        }
        // 先记下本机进度：普通投屏中途断开 / 投屏失败时本机还能接着原位置播
        player::save_progress_quiet(self);
        let Some(p) = self.player.as_ref() else { return };
        let is_local = p.kind == player::PlayerKind::Local;
        let url = p.resolved.clone();
        if url.is_empty() {
            self.toast("片源地址尚未解析完成，请稍候再投屏");
            return;
        }
        let title = p.title.clone();
        let (ua, referer) = (p.ua.clone(), p.referer.clone());
        let (start_ms, intro_skipped) = if p.kind == player::PlayerKind::Vod && self.cast.compat {
            // 老设备兼容投屏：从当前进度接着转；若还在片头内且本片设了片头偏移，直接从片头之后起转（v0.3.17）
            player::cast_start_plan(self)
        } else if p.kind.is_vod() {
            (Self::cast_start_ms(p.time, p.dur), None)
        } else {
            (0, None)
        };
        self.cast.resume_tries = 0;
        self.cast.resume_since = None;
        self.cast.resume_at = None;
        self.cast.resume_failed = false;
        self.cast.err.clear();
        if self.cast.compat {
            // 老设备兼容：后台探测片源并启动中继，从当前播放位置开始转（完成前界面保持响应，设备行显示「连接中…」）
            if let Some(sec) = intro_skipped {
                if let Some(p) = self.player.as_mut() {
                    p.skip_intro_done = true;
                }
                self.toast(format!("已自动跳过片头 {}", player::fmt_mark_time(sec)));
            }
            self.spawn_cast_relay(dev, title, url, ua, referer, start_ms);
            return;
        }
        // 普通投屏：无需探测，直接下发（不阻塞）；本地视频改用局域网文件地址
        let target = if is_local {
            match self.local_cast_url(&url, &dev) {
                Ok(u) => u,
                Err(e) => {
                    self.cast.busy = false;
                    self.cast.err = e.clone();
                    self.toast(format!("投屏失败：{}", e));
                    return;
                }
            }
        } else {
            url
        };
        self.reset_cast_session();
        self.spawn_cast_play(dev, target, title, "cast-play");
    }

    /// 老设备兼容投屏中电视大致播到的位置（秒，v0.3.14）：
    /// 本次中继起点 `pos_base_ms` + 电视连上后经过的时间，不超过中继已转出的媒体时长与片源总时长。
    /// 断开投屏 / 退出播放时按这个位置记进度，本机才能接着电视播到的地方继续。
    pub(crate) fn cast_watch_pos(&self) -> f64 {
        let base = self.cast.pos_base_ms.max(0);
        let elapsed = self.cast.pos_t0.map(|t| t.elapsed().as_millis() as i64).unwrap_or(0).max(0);
        let mut ms = base + elapsed;
        if let Some(r) = self.cast.relay.as_ref() {
            let st = r.status();
            let produced_cap = st.start_ms.max(0) + st.out_ms.max(0);
            ms = ms.min(produced_cap);
            if st.dur_ms > 0 {
                ms = ms.min(st.dur_ms);
            }
        }
        ms.max(0) as f64 / 1000.0
    }

    /// 断开投屏：通知设备停止，并让本机接着当前进度续播当前集 / 从头播放当前频道。
    pub fn cast_stop(&mut self) {
        // 先记下投屏时播到的位置（要在 take 掉 active 之前：save_progress 靠 cast.active 判断按电视播放位置估算），
        // 随后 start_current 会按进度记录在本机回到同一位置继续播
        if self.cast.active.is_some() {
            player::save_progress_quiet(self);
            // 投屏期间 p.time 是中继已转出的媒体时间，不能当作本机位置：
            // 清零，避免随后 start_current 开头的保存把它当成「已播到片尾」而清掉刚记下的进度
            if let Some(p) = self.player.as_mut() {
                p.time = 0.0;
            }
        }
        let Some(dev) = self.cast.active.take() else { return };
        // 先取消平滑切换（丢弃待命中继），再停本机转码中继（Drop 会结束 ffmpeg 与 HTTP 服务）与下一集预转码
        self.cancel_cast_switch();
        self.drop_relay();
        self.drop_next_relay();
        self.cast.next_started = None;
        self.cast.relay_err.clear();
        self.cast.relay_warned = false;
        self.cast.pos_base_ms = 0;
        self.cast.pos_t0 = None;
        self.cast.relay_client = false;
        self.cast.relay_serve_t0 = None;
        self.cast.resume_tries = 0;
        self.cast.resume_since = None;
        self.cast.resume_at = None;
        self.cast.resume_failed = false;
        self.cast.req_seq = self.cast.req_seq.wrapping_add(1);
        let seq = self.cast.req_seq;
        self.cast.busy = false;
        self.cast.err.clear();
        self.reset_cast_remote();
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new()
            .name("cast-stop".into())
            .spawn(move || {
                let res = crate::dlna::stop(&dev);
                let _ = tx.send(Msg::CastStopped { seq, res });
            });
        self.toast("已断开投屏");
        if self.player.is_some() {
            player::start_current(self);
        }
    }

    /// 正在投屏时，把新片源（换集 / 换线路 / 换台 / 自动连播）同步到设备；返回是否已交给投屏。
    /// v0.3.17：老设备兼容投屏时同样套用自动跳片头——新一集中继直接从片头之后起转。
    pub fn cast_play_remote(&mut self, url: &str, title: &str) -> bool {
        self.cast.resume_tries = 0;
        self.cast.resume_since = None;
        self.cast.resume_at = None;
        self.cast.resume_failed = false;
        let is_local = self
            .player
            .as_ref()
            .map(|p| p.kind == player::PlayerKind::Local)
            .unwrap_or(false);
        let (start_ms, intro_skipped) = if is_local && self.cast.compat {
            self.player
                .as_ref()
                .map(|p| (Self::cast_start_ms(p.time, p.dur), None))
                .unwrap_or((0, None))
        } else if self.cast.compat {
            player::cast_start_plan(self)
        } else {
            (0, None)
        };
        if let Some(sec) = intro_skipped {
            if let Some(p) = self.player.as_mut() {
                p.skip_intro_done = true;
            }
            self.toast(format!("已自动跳过片头 {}", player::fmt_mark_time(sec)));
        }
        self.cast_play_at(url, title, start_ms)
    }

    /// 以片源起点 `start_ms` 投屏给当前设备（老设备兼容模式下据此重建中继）；返回是否已交给投屏。
    fn cast_play_at(&mut self, url: &str, title: &str, start_ms: i64) -> bool {
        let Some(dev) = self.cast.active.clone() else { return false };
        if url.trim().is_empty() {
            return false;
        }
        // 本地视频（v0.3.53）：兼容模式中继读本地文件；普通模式换成局域网文件地址
        let is_local = self
            .player
            .as_ref()
            .map(|p| p.kind == player::PlayerKind::Local)
            .unwrap_or(false);
        let target = if is_local {
            match self.local_cast_url(url, &dev) {
                Ok(u) => u,
                Err(e) => {
                    self.toast(format!("投屏失败：{}", e));
                    return false;
                }
            }
        } else {
            url.to_string()
        };
        let url = target.as_str();
        let (ua, referer) = self
            .player
            .as_ref()
            .map(|p| (p.ua.clone(), p.referer.clone()))
            .unwrap_or_default();
        // 老设备兼容：换集 / 换台时平滑切换（旧中继继续播，新中继准备好再切电视），普通模式直接用原地址
        if self.cast.compat {
            if let Some(p) = self.player.as_mut() {
                p.time = start_ms.max(0) as f64 / 1000.0;
            }
            // v0.3.24：下一集已提前转码缓存好（片源 / 起点一致）→ 直接接管，电视秒开
            if self.try_adopt_next_relay(url, title, start_ms) {
                return true;
            }
            // v0.3.29：有旧中继时平滑切换（保留旧中继到新中继就绪并切过电视）
            let goal = CastGoal {
                url: url.to_string(),
                title: title.to_string(),
                ua: ua.clone(),
                referer: referer.clone(),
                start_ms,
                manual: true,
            };
            if self.cast_switch_to(goal, None) {
                return true;
            }
            self.spawn_cast_relay(dev, title.to_string(), url.to_string(), ua, referer, start_ms);
            return true;
        }
        self.reset_cast_session();
        self.spawn_cast_play(dev, url.to_string(), title.to_string(), "cast-play");
        true
    }

    /// 关闭播放器时清理投屏：通知设备停止、作废在途请求、关掉面板。
    pub fn cast_forget(&mut self) {
        self.cast.open = false;
        self.cast.busy = false;
        self.cast.scanning = false;
        self.cast.err.clear();
        self.cancel_cast_switch();
        self.drop_relay();
        self.drop_next_relay();
        self.cast.next_started = None;
        self.cast.relay_err.clear();
        self.cast.relay_warned = false;
        self.cast.pos_base_ms = 0;
        self.cast.pos_t0 = None;
        self.cast.relay_client = false;
        self.cast.relay_serve_t0 = None;
        self.cast.resume_tries = 0;
        self.cast.resume_since = None;
        self.cast.resume_at = None;
        self.cast.resume_failed = false;
        self.cast.scan_seq = self.cast.scan_seq.wrapping_add(1);
        self.cast.req_seq = self.cast.req_seq.wrapping_add(1);
        self.reset_cast_remote();
        if let Some(dev) = self.cast.active.take() {
            let _ = std::thread::Builder::new().name("cast-stop".into()).spawn(move || {
                let _ = crate::dlna::stop(&dev);
            });
        }
    }

    // ───────────── 图片 ─────────────

    pub fn ensure_image(&mut self, url: &str, referer: &str) {
        if url.trim().is_empty() || self.images.contains_key(url) {
            return;
        }
        self.images.insert(url.to_string(), ImgState::Loading);
        let http = self.state.http.clone();
        let tx = self.tx.clone();
        let u = url.to_string();
        let referer = referer.to_string();
        self.rt.spawn(async move {
            let res = fetch_image(&http, &u, &referer).await;
            let _ = tx.send(Msg::Image { url: u, res });
        });
    }

    pub fn tex(&self, url: &str) -> Option<&egui::TextureHandle> {
        match self.images.get(url) {
            Some(ImgState::Ready(t)) => Some(t),
            _ => None,
        }
    }

    // ───────────── 消息处理 ─────────────

    fn handle_msg(&mut self, m: Msg, ctx: &egui::Context) {
        match m {
            Msg::ConfigDone(res) => {
                self.cfg_loading = false;
                let pending = self.cfg_pending.take();
                let from_input = std::mem::take(&mut self.cfg_pending_input);
                match res {
                    Ok(()) => {
                        // 加载成功的配置源记入已保存列表并置顶；输入框加载成功后清空输入
                        if let Some(src) = pending {
                            if remember_source(&mut self.saved_sources, src) {
                                self.save_sources();
                            }
                            if from_input {
                                self.settings_input.clear();
                            }
                        }
                        self.refresh_cfg();
                        self.native.last_site = self
                            .sites
                            .get(self.site_idx)
                            .map(|s| s.key.clone())
                            .unwrap_or_default();
                        self.save_native();
                        self.toast("订阅源已加载");
                        self.load_home();
                    }
                    Err(e) => {
                        self.toast(format!("订阅源加载失败：{}", e));
                    }
                }
            }
            Msg::Home { site, res, ms } => {
                let cur = self.current_site().map(|s| s.key).unwrap_or_default();
                if cur == site {
                    match res {
                        Ok(p) => {
                            self.site_probe.insert(site.clone(), ProbeState::Ok(ms));
                            self.probe_home.insert(site.clone(), p.clone());
                            self.home = Some(p);
                            self.home_load = Load::Done;
                        }
                        Err(e) => {
                            self.home_load = Load::Err(e);
                        }
                    }
                }
            }
            Msg::Probe { epoch, key, out } => {
                if epoch != self.probe_epoch {
                    return;
                }
                match out {
                    Ok((ms, page)) => {
                        self.site_probe.insert(key.clone(), ProbeState::Ok(ms));
                        let cur = self.current_site().map(|s| s.key).unwrap_or_default();
                        if key == cur && self.home.is_none() {
                            // 当前频道还没拿到首页：直接用测速时取回的这一份
                            self.home = Some(page.clone());
                            self.home_load = Load::Done;
                        }
                        self.probe_home.insert(key, page);
                    }
                    Err(()) => {
                        self.site_probe.insert(key, ProbeState::Fail);
                    }
                }
            }
            Msg::List { site, tid, pg, res } => {
                let matched = self
                    .list
                    .as_ref()
                    .map(|l| l.site_key == site && l.tid == tid && l.pg == pg)
                    .unwrap_or(false);
                if matched {
                    if let Some(ls) = &mut self.list {
                        match res {
                            Ok(p) => {
                                ls.data = Some(p);
                                ls.load = Load::Done;
                            }
                            Err(e) => ls.load = Load::Err(e),
                        }
                    }
                }
            }
            Msg::Detail { site, id, res } => {
                let matched = self
                    .detail
                    .as_ref()
                    .map(|d| d.site_key == site && d.id == id)
                    .unwrap_or(false);
                if matched {
                    if let Some(d) = &mut self.detail {
                        match res {
                            Ok(v) => {
                                let ns = v.sources.len().max(1);
                                d.src_idx = d.src_idx.min(ns - 1);
                                let ne = v
                                    .sources
                                    .get(d.src_idx)
                                    .map(|s| s.episodes.len())
                                    .unwrap_or(0)
                                    .max(1);
                                d.ep_idx = d.ep_idx.min(ne - 1);
                                d.data = Some(v);
                                d.load = Load::Done;
                            }
                            Err(e) => d.load = Load::Err(e),
                        }
                    }
                }
            }
            Msg::SearchOne { seq, wd, key, name, res } => {
                if self.search.seq == seq && self.search.loading && self.search.wd.trim() == wd.as_str() {
                    self.search.finished += 1;
                    match res {
                        Ok(items) => {
                            for item in items {
                                self.search.hits.push(SearchHit {
                                    site_key: key.clone(),
                                    site_name: name.clone(),
                                    item,
                                });
                            }
                        }
                        Err(_) => self.search.failed += 1,
                    }
                    ctx.request_repaint();
                }
            }
            Msg::SearchDone { seq, wd } => {
                if self.search.seq == seq && self.search.wd.trim() == wd.as_str() {
                    self.search.loading = false;
                    self.search.done = true;
                    let total_sites = self.search.total;
                    let errs = self.search.failed;
                    if self.search.hits.is_empty() && errs == total_sites && total_sites > 0 {
                        self.search.error = "所有站点的搜索都失败了，请检查网络或订阅源".to_string();
                    } else if self.search.hits.is_empty() {
                        self.search.error = "没有找到相关影片".to_string();
                    }
                }
            }
            Msg::Live { idx, res } => {
                if self.live.source_idx == idx {
                    match res {
                        Ok(g) => {
                            self.live.groups = g;
                            self.live.group_idx = 0;
                            self.live.load = Load::Done;
                        }
                        Err(e) => self.live.load = Load::Err(e),
                    }
                }
            }
            Msg::Resolved { seq, out } => player::on_resolved(self, seq, out),
            Msg::BatchDlResolved { seq, ep_idx, out } => self.on_batch_dl_resolved(seq, ep_idx, out),
            Msg::CastScan { seq, res } => {
                if seq != self.cast.scan_seq {
                    return;
                }
                self.cast.scanning = false;
                match res {
                    Ok(devs) => {
                        // 保留扫描前选中的那台设备（若还在）；v0.3.23 起不再默认选中第一项
                        let sel_key = self.cast.sel.and_then(|i| self.cast.devices.get(i)).map(cast_dev_key);
                        self.cast.devices = devs;
                        order_cast_devices(&mut self.cast.devices, &self.native.cast_recent);
                        self.cast.sel = sel_key
                            .and_then(|k| self.cast.devices.iter().position(|d| cast_dev_key(d) == k));
                    }
                    Err(e) => self.cast.err = e,
                }
                ctx.request_repaint();
            }
            Msg::CastPlayed { seq, dev, res } => {
                if seq != self.cast.req_seq {
                    return;
                }
                self.cast.busy = false;
                match res {
                    Ok(()) => {
                        let was = self
                            .cast
                            .active
                            .as_ref()
                            .map(|d| d.control_url == dev.control_url)
                            .unwrap_or(false);
                        if was {
                            // 换集 / 换台 / 拖动 / 自动续播后的同步投屏：静默成功
                            self.cast.err.clear();
                            // 兼容模式：下发了播放但电视还没来连（拖动后电视起播偏慢等）→ 12 秒后看门狗重试
                            if self.cast.compat {
                                if let Some(r) = self.cast.relay.as_ref() {
                                    if !r.status().client {
                                        self.cast.resume_at = Some(Instant::now() + Duration::from_millis(12_000));
                                    }
                                }
                            }
                        } else {
                            self.cast.active = Some(dev.clone());
                            self.cast.err.clear();
                            self.cast.open = false;
                            self.reset_cast_remote();
                            // 连上后才记入「最近投屏」并持久化：下次打开投屏面板时这台设备排在最前
                            // （连接当时列表顺序不变，等再次进入投屏面板时才调整顺序）
                            note_cast_recent(&mut self.native.cast_recent, &cast_dev_key(&dev), CAST_RECENT_CAP);
                            self.save_native();
                            // 电视接管播放：本机停掉本地播放，界面切到「投屏中」提示
                            if let Some(m) = &self.mpv {
                                m.stop();
                            }
                            if let Some(w) = &mut self.webview {
                                w.stop();
                                w.set_visible(false);
                            }
                            if let Some(p) = self.player.as_mut() {
                                p.paused = false;
                                if self.cast.compat && self.cast.relay.is_some() {
                                    // 老设备兼容：保留片源时长，本机显示时间从本次中继起点起算（由 poll_cast_relay 持续更新）
                                    p.time = self.cast.pos_base_ms as f64 / 1000.0;
                                    let d = self
                                        .cast
                                        .relay
                                        .as_ref()
                                        .map(|r| r.status().dur_ms)
                                        .unwrap_or(0);
                                    if p.dur <= 0.0 && d > 0 {
                                        p.dur = d as f64 / 1000.0;
                                    }
                                } else {
                                    p.time = 0.0;
                                    p.dur = 0.0;
                                }
                            }
                            self.toast(format!("已投屏到 {}", dev.name));
                        }
                        ctx.request_repaint();
                    }
                    Err(e) => {
                        // 本次下发失败：停掉刚启动的本机转码中继（含下一集预转码）
                        self.drop_relay();
                        self.drop_next_relay();
                        self.cast.next_started = None;
                        if self.cast.resume_tries > 0 && !self.cast.resume_failed {
                            // 自动续播途中失败：不打扰用户，稍后重试（次数用尽会统一提示）
                            crate::castrelay::dbg_log(&format!("auto_resume play_err={}", e));
                            self.cast.resume_at = Some(Instant::now() + Duration::from_millis(1500));
                            return;
                        }
                        let msg = format!("投屏失败：{}", e);
                        if self.cast.open {
                            self.cast.err = msg;
                        } else {
                            self.cast.err = msg.clone();
                            self.toast(msg);
                        }
                    }
                }
            }
            Msg::CastRelayReady { seq, dev, title, start_ms, res } => {
                if seq != self.cast.req_seq {
                    // 已被新的请求 / 断开投屏 / 关闭播放器取代：丢弃（Relay 的 Drop 会停掉 ffmpeg）
                    return;
                }
                match res {
                    Ok(relay) => {
                        let target = relay.url().to_string();
                        // 实际起转位置以中继为准：HLS 会按分片对齐（可能比请求的位置早零点几秒到几秒），
                        // 界面时间 / 续播位置都必须用对齐后的起点，否则电视已播位置会算偏
                        let actual_start = relay.status().start_ms.max(0);
                        crate::castrelay::dbg_log(&format!(
                            "relay_ready seq={} req_start_ms={} actual_start_ms={}",
                            seq, start_ms, actual_start
                        ));
                        self.cast.relay = Some(relay);
                        self.cast.relay_serve_t0 = Some(Instant::now());
                        self.cast.pos_base_ms = actual_start;
                        self.cast.pos_t0 = None;
                        self.cast.relay_client = false;
                        self.cast.relay_err.clear();
                        self.cast.relay_warned = false;
                        self.cast.err.clear();
                        // 中继已就绪：后台预热后向电视下发（spawn_cast_play 会再次递增 req_seq 并保持 busy）
                        self.spawn_cast_play(dev, target, title, "cast-play");
                        ctx.request_repaint();
                    }
                    Err(e) => {
                        self.cast.busy = false;
                        let msg = format!("本机转码启动失败：{}", e);
                        self.cast.err = msg.clone();
                        if self.cast.resume_tries > 0 && !self.cast.resume_failed {
                            // 自动续播途中失败：不打扰用户，稍后重试（次数用尽会统一提示）
                            crate::castrelay::dbg_log(&format!("auto_resume relay_err={}", e));
                            self.cast.resume_at = Some(Instant::now() + Duration::from_millis(1500));
                        } else {
                            self.toast(msg);
                        }
                        ctx.request_repaint();
                    }
                }
            }
            Msg::CastSwitchReady { seq, res } => {
                let cur = matches!(self.cast.switch.as_ref(), Some(s) if s.seq == seq && !s.committing);
                if !cur {
                    // 已被更新目标 / 断开投屏取代：丢弃（Relay 的 Drop 会停掉新中继）
                    return;
                }
                match res {
                    Ok(relay) => {
                        let st = relay.status();
                        crate::castrelay::dbg_log(&format!(
                            "switch_ready seq={} start_ms={} produced={} out_ms={}",
                            seq, st.start_ms, st.produced, st.out_ms
                        ));
                        if let Some(sw) = self.cast.switch.as_mut() {
                            if let Some(old) = sw.relay.replace(relay) {
                                old.stop();
                            }
                        }
                        self.begin_cast_switch_push(seq);
                        ctx.request_repaint();
                    }
                    Err(e) => {
                        if e == CAST_SWITCH_CANCELLED {
                            return;
                        }
                        let manual = self.cast.switch.as_ref().map(|s| s.goal.manual).unwrap_or(false);
                        if let Some(sw) = self.cast.switch.take() {
                            if let Some(r) = sw.relay {
                                r.stop();
                            }
                            if let Some(r) = sw.queued_relay {
                                r.stop();
                            }
                        }
                        crate::castrelay::dbg_log(&format!("switch_failed seq={} err={}", seq, e));
                        if manual {
                            self.toast(format!("切换失败，电视继续播放原内容：{}", e));
                        }
                        ctx.request_repaint();
                    }
                }
            }
            Msg::CastSwitchDone { seq, res } => {
                let cur = matches!(self.cast.switch.as_ref(), Some(s) if s.seq == seq && s.committing);
                if !cur {
                    return;
                }
                match res {
                    Ok(()) => {
                        let Some(mut sw) = self.cast.switch.take() else { return };
                        let Some(new_relay) = sw.relay.take() else { return };
                        let pst = new_relay.status();
                        // 提交：新中继接管，旧中继停止（此前旧中继一直服务电视，电视切过去立刻有数据）
                        let old = self.cast.relay.replace(new_relay);
                        if let Some(o) = old {
                            o.stop();
                        }
                        self.cast.relay_serve_t0 = Some(Instant::now());
                        self.cast.pos_base_ms = pst.start_ms.max(0);
                        self.cast.pos_t0 = None;
                        self.cast.relay_client = false;
                        self.cast.relay_err.clear();
                        self.cast.relay_warned = false;
                        self.cast.resume_tries = 0;
                        self.cast.resume_since = None;
                        self.cast.resume_at = None;
                        self.cast.resume_failed = false;
                        self.cast.next_started = None;
                        // 电视迟迟不来连新中继（个别电视 Play 后不拉流）：12 秒后按看门狗重试（连上即清除）
                        if !self.cast.relay.as_ref().map(|r| r.status().client).unwrap_or(true) {
                            self.cast.resume_at = Some(Instant::now() + Duration::from_millis(12_000));
                        }
                        if let Some(p) = self.player.as_mut() {
                            if pst.dur_ms > 0 {
                                p.dur = pst.dur_ms as f64 / 1000.0;
                            }
                            p.time = (pst.start_ms + pst.played_ms).max(0) as f64 / 1000.0;
                            p.buf_end = (pst.start_ms + pst.out_ms).max(0) as f64 / 1000.0;
                        }
                        crate::castrelay::dbg_log(&format!(
                            "switch_commit seq={} start_ms={} produced={} out_ms={}",
                            seq, pst.start_ms, pst.produced, pst.out_ms
                        ));
                        if let Some(goal) = sw.take_queued() {
                            // v0.3.47：排队时可能一并保留了下一集预转码好的中继，直接接上不重转
                            let qr = sw.queued_relay.take();
                            crate::castrelay::dbg_log(&format!(
                                "switch_queued_start seq={} target_ms={} prebuilt={}",
                                seq, goal.start_ms, qr.is_some()
                            ));
                            self.cast_switch_to(goal, qr);
                        } else if let Some(r) = sw.queued_relay.take() {
                            r.stop();
                        }
                        ctx.request_repaint();
                    }
                    Err(e) => {
                        let Some(sw) = self.cast.switch.take() else { return };
                        if let Some(r) = sw.relay {
                            r.stop();
                        }
                        if let Some(r) = sw.queued_relay {
                            r.stop();
                        }
                        crate::castrelay::dbg_log(&format!(
                            "switch_push_failed seq={} err={} manual={}",
                            seq, e, sw.goal.manual
                        ));
                        // 新地址下发失败：旧中继仍在，尽量把电视恢复到旧链接播放
                        let restore = self
                            .cast
                            .active
                            .clone()
                            .zip(self.cast.relay.as_ref().map(|r| r.url().to_string()));
                        if let Some((dev, target)) = restore {
                            let title = self.player.as_ref().map(|p| p.title.clone()).unwrap_or_default();
                            self.spawn_cast_play(dev, target, title, "cast-restore");
                        }
                        if sw.goal.manual {
                            self.toast(format!("切换失败，已继续播放原内容：{}", e));
                        }
                        ctx.request_repaint();
                    }
                }
            }
            Msg::CastNextReady { epoch, ep_idx, src, start_ms, res } => {
                if epoch != self.cast.next_epoch {
                    // 已换集 / 拖动 / 断开：丢弃（Relay 的 Drop 会停掉 ffmpeg）
                    return;
                }
                let still_next = self.cast.active.is_some()
                    && self.cast.compat
                    && self
                        .player
                        .as_ref()
                        .map(|p| {
                            p.kind == player::PlayerKind::Vod
                                && p.ep_idx + 1 == ep_idx
                                && p.sources
                                    .get(p.src_idx)
                                    .map(|s| ep_idx < s.episodes.len())
                                    .unwrap_or(false)
                        })
                        .unwrap_or(false);
                if !still_next {
                    return;
                }
                match res {
                    Ok(relay) => {
                        let stt = relay.status();
                        crate::castrelay::dbg_log(&format!(
                            "next_prefetch ready ep={} produced={} out_ms={} cached_ms={} finished={}",
                            ep_idx, stt.produced, stt.out_ms, stt.cached_ms, stt.finished
                        ));
                        if let Some(old) = self.cast.next_relay.replace(relay) {
                            old.stop();
                        }
                        self.cast.next_ep = Some(ep_idx);
                        self.cast.next_src = src;
                        self.cast.next_start_ms = start_ms;
                        ctx.request_repaint();
                    }
                    Err(e) => {
                        crate::castrelay::dbg_log(&format!("next_prefetch relay_err ep={} err={}", ep_idx, e));
                    }
                }
            }
            Msg::CastStatus { seq, ctl_seq, res } => {
                if seq != self.cast.status_seq {
                    return;
                }
                self.cast.status_inflight = false;
                if ctl_seq != self.cast.ctl_seq {
                    // 这次轮询在最近一次控制动作之前发出：结果可能已是旧状态，作废并立刻重新轮询
                    self.cast.last_poll_at = None;
                    ctx.request_repaint();
                    return;
                }
                if let Ok(st) = res {
                    let now = Instant::now();
                    let r = &mut self.cast.remote;
                    r.state = st.state;
                    r.position_ms = st.position_ms.max(0);
                    r.duration_ms = st.duration_ms.max(0);
                    r.at = Some(now);
                    r.updated_at = Some(now);
                    if let Some(v) = st.volume {
                        r.volume = Some(v);
                    }
                    if let Some(m) = st.muted {
                        r.muted = Some(m);
                    }
                }
                ctx.request_repaint();
            }
            Msg::CastCtlDone { seq, label, res } => {
                if seq != self.cast.ctl_seq {
                    return;
                }
                match res {
                    Ok(()) => {
                        // 动作成功后立刻轮询一次，确认电视真实状态 / 音量
                        self.cast.last_poll_at = None;
                    }
                    Err(e) => {
                        self.toast(format!("{}失败：{}", label, e));
                        // 失败：马上重新轮询，用电视真实状态覆盖乐观更新
                        self.cast.last_poll_at = None;
                    }
                }
                ctx.request_repaint();
            }
            Msg::CastStopped { seq, res } => {
                if seq == self.cast.req_seq {
                    if let Err(e) = res {
                        self.toast(format!("断开投屏时设备无响应：{}", e));
                    }
                }
            }
            Msg::Image { url, res } => match res {
                Ok(ci) => {
                    if self.images.len() > 420 {
                        self.images.clear();
                    }
                    let tex = ctx.load_texture(&url, ci, egui::TextureOptions::LINEAR);
                    self.images.insert(url, ImgState::Ready(tex));
                }
                Err(_) => {
                    self.images.insert(url, ImgState::Failed);
                }
            },
            Msg::Mpv(ev) => player::on_mpv_event(self, ev),
            Msg::WebView(s) => player::on_webview_msg(self, &s),
            Msg::CompVerified { id, res } => {
                match res {
                    Ok(ok) => {
                        self.comp.set_verified(id, ok);
                        if ok {
                            self.toast(format!(
                                "{} 校验通过：与内置组件包 {} 一致",
                                id.file_name(),
                                id.version()
                            ));
                        } else {
                            self.toast(format!(
                                "{} 与内置组件包 {} 不一致（可能是其他版本，仍可使用）",
                                id.file_name(),
                                id.version()
                            ));
                        }
                    }
                    Err(e) => self.toast(format!("校验 {} 失败：{}", id.file_name(), e)),
                }
                ctx.request_repaint();
            }
        }
    }

    // ───────────── 可选组件（v0.3.41） ─────────────

    /// 后台校验已安装组件文件；结果经 `Msg::CompVerified` 回传
    fn comp_verify_bg(&mut self, id: crate::components::CompId) {
        if self.comp.is_downloading(id) {
            return;
        }
        if self.comp.path(id).is_none() {
            self.toast(format!("未找到 {}，无法校验", id.file_name()));
            return;
        }
        self.toast(format!("正在校验 {}…", id.file_name()));
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new()
            .name(format!("rb-comp-verify-{}", id.key()))
            .spawn(move || {
                let res = crate::components::verify_installed(id);
                let _ = tx.send(Msg::CompVerified { id, res });
            });
    }

    /// 在资源管理器里打开组件目录（不存在先创建）
    fn comp_open_dir(&mut self) {
        let dir = crate::components::install_dir();
        let _ = std::fs::create_dir_all(dir);
        match std::process::Command::new("explorer.exe").arg(dir).spawn() {
            Ok(_) => self.toast(format!("已打开组件目录：{}", dir.display())),
            Err(e) => self.toast(format!("无法打开组件目录：{}", e)),
        }
    }

    /// 处理组件下载线程的完成 / 失败 / 取消事件（每帧 `comp.poll()` 得到）
    fn handle_comp_events(&mut self, evs: Vec<crate::components::CompEvent>, ctx: &egui::Context) {
        use crate::components::{CompEvent, CompId};
        for ev in evs {
            match ev {
                CompEvent::Done(id, _dest) => {
                    if id == CompId::Ffmpeg && self.cast_inline_dl {
                        self.cast_inline_dl = false;
                        if !self.cast.compat {
                            self.cast_toggle_compat();
                        }
                        self.toast("转码组件 ffmpeg.exe 已就绪，老设备兼容投屏可以用了");
                    } else {
                        self.toast(format!("{} 已下载并通过校验，可以用了", id.file_name()));
                    }
                    ctx.request_repaint();
                }
                CompEvent::Failed(id, err) => {
                    if id == CompId::Ffmpeg {
                        self.cast_inline_dl = false;
                    }
                    self.toast(format!("{} 下载失败：{}", id.file_name(), err));
                    ctx.request_repaint();
                }
                CompEvent::Cancelled(id) => {
                    if id == CompId::Ffmpeg {
                        self.cast_inline_dl = false;
                    }
                    self.toast(format!("已取消下载 {}", id.file_name()));
                    ctx.request_repaint();
                }
            }
        }
    }

    // ───────────── 动作分发 ─────────────

    fn do_act(&mut self, act: Act, ctx: &egui::Context) {
        match act {
            Act::Go(r) => self.go(r),
            Act::Back => self.go_back(),
            Act::PickSite(i) => {
                if i < self.sites.len() {
                    let key = self.sites[i].key.clone();
                    let changed = self.site_idx != i;
                    self.site_idx = i;
                    if self.native.last_site != key {
                        self.native.last_site = key.clone();
                        self.save_native();
                    }
                    if changed || self.home.is_none() {
                        if let Some(p) = self.probe_home.get(&key).cloned() {
                            // 测速时已取回首页：直接显示，切频道零等待
                            self.home = Some(p);
                            self.home_load = Load::Done;
                        } else {
                            self.load_home();
                        }
                    }
                    // 收藏页里点左侧频道：切到该频道的点播首页（以前停在收藏页，点了没反应）
                    if self.route == Route::Fav {
                        self.go(Route::Home);
                    }
                }
            }
            Act::PickSiteTag(t) => {
                self.site_tag = t;
            }
            Act::ToggleSiteSort => {
                self.site_sort = match self.site_sort {
                    SortMode::Latency => SortMode::Default,
                    SortMode::Default => SortMode::Latency,
                };
                self.native.sort_latency = self.site_sort == SortMode::Latency;
                self.save_native();
            }
            Act::FocusSiteFilter => {
                ctx.memory_mut(|m| m.request_focus(egui::Id::new(ID_SITE_FILTER)));
                ctx.request_repaint();
            }
            Act::ClearSiteFilter => {
                self.site_filter.clear();
                self.site_tag.clear();
            }
            Act::FocusTopSearch => {
                ctx.memory_mut(|m| m.request_focus(egui::Id::new(ID_TOP_SEARCH)));
                ctx.request_repaint();
            }
            Act::ReloadHome => {
                if let Some(s) = self.current_site() {
                    self.probe_home.remove(&s.key);
                }
                self.load_home();
            }
            Act::PickCategory { tid, name } => {
                if let Some(site) = self.current_site() {
                    self.open_list(site.key.clone(), tid, name);
                }
            }
            Act::OpenDetail { site, id } => self.open_detail(site, id),
            Act::ListPage(pg) => {
                if let Some(ls) = &mut self.list {
                    ls.pg = pg.max(1);
                }
                self.load_list();
            }
            Act::DoSearch => {
                self.run_search();
            }
            Act::UseSearchHistory(s) => {
                self.search.wd = s;
                self.run_search();
            }
            Act::RemoveSearchHistory(s) => {
                if remove_search_history(&mut self.native.search_hist, &s) {
                    self.save_native();
                }
            }
            Act::ClearSearchHistory => {
                if !self.native.search_hist.is_empty() {
                    self.native.search_hist.clear();
                    self.save_native();
                }
            }
            Act::SetTheme(pref) => {
                self.native.theme = pref;
                self.save_native();
                ctx.set_theme(pref.to_egui());
                ctx.request_repaint();
            }
            Act::SetEngine(pref) => {
                self.native.engine = pref.as_str().to_string();
                self.save_native();
                // 切换到 MPV 引擎但缺 libmpv-2.dll：提示到「可选组件」卡片下载（v0.3.41）
                if pref == crate::webview::EnginePref::Mpv && !crate::mpv::Mpv::find_dll().is_some() {
                    self.toast("已切换到 MPV 引擎：未找到 libmpv-2.dll，可在设置页「可选组件」里下载，否则播放仍回退 WebView2");
                } else {
                    self.toast(format!("播放引擎已设为「{}」", pref.label()));
                }
                ctx.request_repaint();
            }
            Act::CompDownload(id) => {
                if self.comp.start(id, Some(self.native.component_mirror.clone())) {
                    self.toast(format!(
                        "开始下载 {}（约 {}）",
                        id.file_name(),
                        crate::components::approx_mb(id.file_size())
                    ));
                    ctx.request_repaint();
                }
            }
            Act::CompCancel(id) => {
                self.comp.cancel(id);
                ctx.request_repaint();
            }
            Act::CompVerify(id) => self.comp_verify_bg(id),
            Act::CompOpenDir => self.comp_open_dir(),
            Act::CompCopyUrls => {
                let m = self.native.component_mirror.as_str();
                let text = format!(
                    "{}\n{}",
                    crate::components::archive_url(crate::components::CompId::Ffmpeg, Some(m)),
                    crate::components::archive_url(crate::components::CompId::Mpv, Some(m))
                );
                if crate::win::copy_to_clipboard(&text) {
                    self.toast("已复制两个组件的下载地址（ffmpeg.exe.zip、libmpv-2.dll.zip）");
                } else {
                    self.toast("复制失败：无法访问剪贴板");
                }
            }
            Act::SetCtrlHide(secs) => {
                self.native.ctrl_hide_secs = secs;
                self.save_native();
                if secs == 0 {
                    self.toast("播放时鼠标静止不再自动隐藏底部控制栏");
                } else {
                    self.toast(format!("播放时鼠标静止 {} 秒后自动隐藏底部控制栏", secs));
                }
                ctx.request_repaint();
            }
            Act::SetCastPrecache(secs) => {
                let secs = secs.min(CAST_PRECACHE_MAX_SECS);
                self.native.cast_precache_secs = secs;
                self.save_native();
                // 运行中的当前集中继 / 下一集预转码立即按新上限调整
                let ms = Self::cast_precache_ms(secs);
                if let Some(r) = self.cast.relay.as_ref() {
                    r.set_precache_ms(ms);
                }
                if let Some(r) = self.cast.next_relay.as_ref() {
                    r.set_precache_ms(ms);
                }
                if let Some(r) = self.cast.switch.as_ref().and_then(|s| s.relay.as_ref()) {
                    r.set_precache_ms(ms);
                }
                if secs == 0 {
                    self.toast("已关闭投屏提前缓存（恢复原来的边转边播）");
                } else if secs % 60 == 0 {
                    self.toast(format!("投屏提前缓存已设为 {} 分钟", secs / 60));
                } else {
                    self.toast(format!("投屏提前缓存已设为 {} 秒", secs));
                }
                ctx.request_repaint();
            }
            Act::ToggleTheme => {
                // 右上角按钮：当前是深色就切浅色，当前是浅色就切深色（写成显式偏好）
                let next = if ctx.theme() == egui::Theme::Dark {
                    ThemePref::Light
                } else {
                    ThemePref::Dark
                };
                self.native.theme = next;
                self.save_native();
                ctx.set_theme(next.to_egui());
                ctx.request_repaint();
            }
            Act::RemoveHistory { site, id } => {
                if self.drop_history(&site, &id) {
                    self.toast("已删除该观看记录");
                }
            }
            Act::ClearHistory => {
                if !self.native.history.is_empty() {
                    self.native.history.clear();
                    self.native.resume.clear();
                    self.save_native();
                    self.toast("已清空观看历史");
                }
            }
            Act::LocalGroup(g) => {
                self.local.group = g;
                self.local_fix_group();
                self.local_rebuild();
                ctx.request_repaint();
            }
            Act::LocalPlay(i) => {
                let path = self.local.shown.get(i).map(|e| e.path.clone());
                if let Some(path) = path {
                    if std::path::Path::new(&path).is_file() {
                        if self.player.is_some() {
                            player::close_player(self, ctx);
                        }
                        player::play_local(self, &path);
                    } else {
                        // 文件已被移动 / 删除：提示并重新扫描，避免列表里留着失效条目
                        self.toast("视频文件不存在或已被移动，已刷新列表");
                        self.native.local_files.retain(|f| !crate::local::same_path(&f.path, &path));
                        self.save_native();
                        self.local_rescan();
                    }
                }
            }
            Act::LocalOpenFiles => {
                let init = self.local_pick_dir();
                let picked = crate::win::pick_video_files(self.main_hwnd, init.as_deref());
                if !picked.is_empty() {
                    let mut added = 0usize;
                    let mut skipped = 0usize;
                    for p in picked {
                        match crate::local::file_entry(&p) {
                            Some(f) => {
                                if crate::local::push_ungrouped(&mut self.native.local_files, f) {
                                    added += 1;
                                } else {
                                    skipped += 1;
                                }
                            }
                            None => skipped += 1,
                        }
                    }
                    if added > 0 {
                        self.save_native();
                        self.local.group = LocalGroup::Ungrouped;
                        self.local.query.clear();
                        self.local_rebuild();
                        self.toast(format!("已添加 {} 个本地视频", added));
                    } else if skipped > 0 {
                        self.toast("所选文件已在列表中，或无法读取");
                    }
                }
                ctx.request_repaint();
            }
            Act::LocalOpenFolder => {
                if let Some(dir) = crate::win::pick_folder(self.main_hwnd, "选择本地视频文件夹") {
                    let existing = self
                        .native
                        .local_folders
                        .iter()
                        .position(|x| crate::local::same_path(&x.path, &dir));
                    if let Some(i) = existing {
                        self.local.group = LocalGroup::Folder(i);
                        self.local.query.clear();
                        self.local_rescan();
                        self.toast("该文件夹已在列表中");
                    } else if crate::local::push_folder(&mut self.native.local_folders, &dir) {
                        self.save_native();
                        let idx = self.native.local_folders.len() - 1;
                        let name = self.native.local_folders[idx].name.clone();
                        self.local.group = LocalGroup::Folder(idx);
                        self.local.query.clear();
                        self.local_rescan();
                        let n = self.local.scans.get(idx).map(|s| s.len()).unwrap_or(0);
                        if n == 0 {
                            self.toast(format!("已添加文件夹「{}」，其中没有找到视频文件", name));
                        } else {
                            self.toast(format!("已添加文件夹「{}」，找到 {} 个视频", name, n));
                        }
                    } else {
                        self.toast(format!("最多添加 {} 个文件夹", crate::local::LOCAL_FOLDERS_CAP));
                    }
                }
                ctx.request_repaint();
            }
            Act::LocalRemove(i) => {
                let info = self
                    .local
                    .shown
                    .get(i)
                    .map(|e| (e.path.clone(), e.ungrouped));
                if let Some((path, true)) = info {
                    let before = self.native.local_files.len();
                    self.native
                        .local_files
                        .retain(|f| !crate::local::same_path(&f.path, &path));
                    if self.native.local_files.len() != before {
                        self.save_native();
                        self.local_rebuild();
                        self.toast("已移出列表（不会删除硬盘上的文件）");
                    }
                }
            }
            Act::LocalClearSearch => {
                self.local.query.clear();
                self.local_rebuild();
                ctx.request_repaint();
            }
            Act::FocusLocalSearch => {
                ctx.memory_mut(|m| m.request_focus(egui::Id::new(ID_LOCAL_SEARCH)));
                ctx.request_repaint();
            }
            Act::LiveSource(i) => {
                let n = self.state.config().lives.len();
                if i < n && i != self.live.source_idx {
                    self.live.source_idx = i;
                    self.load_live();
                }
            }
            Act::LiveGroup(i) => {
                if i < self.live.groups.len() {
                    self.live.group_idx = i;
                }
            }
            Act::PlayLive { g, c } => {
                if self.player.is_some() {
                    player::close_player(self, ctx);
                }
                player::play_live(self, g, c);
            }
            Act::DetailSource(i) => {
                if let Some(d) = &mut self.detail {
                    if let Some(data) = &d.data {
                        if i < data.sources.len() && i != d.src_idx {
                            d.src_idx = i;
                            let n = data.sources[i].episodes.len();
                            if d.ep_idx >= n {
                                d.ep_idx = 0;
                            }
                            // v0.3.63：切线路清空本轮批量解析失败记录（旧线路解析继续在后台跑，不阻塞新线路）
                            d.batch_failed.clear();
                        }
                    }
                }
            }
            Act::DetailEp(i) => {
                let mut page = 0usize;
                let mut n = 0usize;
                if let Some(d) = self.detail.as_mut() {
                    page = i;
                    d.ep_idx = i;
                    n = d
                        .data
                        .as_ref()
                        .and_then(|v| v.sources.get(d.src_idx))
                        .map(|s| s.episodes.len())
                        .unwrap_or(0);
                }
                if n > 0 && page < n {
                    if self.player.is_some() {
                        player::close_player(self, ctx);
                    }
                    player::play_from_detail(self);
                }
            }
            Act::Favorite => {
                let info = self.detail.as_ref().and_then(|d| {
                    d.data.as_ref().map(|v| {
                        (d.site_key.clone(), d.id.clone(), v.name.clone(), v.pic.clone(), v.remarks.clone())
                    })
                });
                if let Some((s, id, name, pic, remarks)) = info {
                    self.toggle_fav(&s, &id, &name, &pic, &remarks);
                }
            }
            Act::PlayDetail => {
                let ok = self
                    .detail
                    .as_ref()
                    .and_then(|d| d.data.as_ref())
                    .map(|v| !v.sources.is_empty())
                    .unwrap_or(false);
                if ok {
                    if self.player.is_some() {
                        player::close_player(self, ctx);
                    }
                    player::play_from_detail(self);
                } else {
                    self.toast("该影片没有可播放线路");
                }
            }
            // ── 详情页批量下载（v0.3.63）
            Act::BatchDlEntry => self.batch_dl_entry(),
            Act::BatchDlSingle => self.batch_dl_single(),
            Act::BatchDlClose => {
                if let Some(d) = &mut self.detail {
                    d.batch_popup = None;
                }
            }
            Act::BatchDlClick { idx, shift } => self.batch_dl_click(idx, shift),
            Act::BatchDlSelectAll => self.batch_dl_select(false),
            Act::BatchDlSelectUndownloaded => self.batch_dl_select(true),
            Act::BatchDlClear => {
                if let Some(p) = self.detail.as_mut().and_then(|d| d.batch_popup.as_mut()) {
                    p.sel.clear();
                    p.anchor = None;
                }
            }
            Act::BatchDlStart => self.batch_dl_start(),
            Act::SwitchSource(src) => {
                if !self.cfg_loading && self.active_source().as_ref() != Some(&src) {
                    self.start_load_source(src, false);
                    // 立即重绘：被点的那一行马上切到选中态并显示「加载中…」，再等后台结果
                    ctx.request_repaint();
                }
            }
            Act::RemoveSource(src) => {
                if self.active_source().as_ref() == Some(&src) {
                    self.toast("当前启用的订阅源不能删除，请先切换到其他订阅源");
                } else if self.saved_sources.contains(&src) {
                    self.saved_sources.retain(|s| s != &src);
                    self.save_sources();
                    self.toast("已删除订阅源");
                }
            }
            Act::LoadSettingsConfig => {
                self.load_config_input();
            }
            Act::DlPause(id) => {
                self.dl.pause(id);
                self.dl_snap = self.dl.snapshot();
                ctx.request_repaint();
            }
            Act::DlResume(id) => {
                self.dl.resume(id);
                self.dl_snap = self.dl.snapshot();
                ctx.request_repaint();
            }
            Act::DlDelete(id) => {
                let done = self
                    .dl_snap
                    .iter()
                    .find(|v| v.task.id == id)
                    .map(|v| v.task.state == crate::download::DlState::Done)
                    .unwrap_or(false);
                if done {
                    self.dl.remove(id);
                    self.dl_snap = self.dl.snapshot();
                } else {
                    self.dl_confirm = Some(id);
                }
                ctx.request_repaint();
            }
            Act::DlConfirmYes => {
                if let Some(id) = self.dl_confirm.take() {
                    self.dl.remove(id);
                    self.dl_snap = self.dl.snapshot();
                    self.toast("已取消下载并删除临时文件");
                }
                ctx.request_repaint();
            }
            Act::DlConfirmNo => {
                self.dl_confirm = None;
                ctx.request_repaint();
            }
            Act::DlCopyUrl(id) => {
                let url = self
                    .dl_snap
                    .iter()
                    .find(|v| v.task.id == id)
                    .map(|v| v.task.url.trim().to_string())
                    .unwrap_or_default();
                if url.is_empty() {
                    self.toast("这条任务没有保存下载地址");
                } else if crate::win::copy_to_clipboard(&url) {
                    self.toast("已复制下载地址到剪贴板");
                } else {
                    self.toast("复制失败，无法写入剪贴板");
                }
                ctx.request_repaint();
            }
            Act::DlCopyRaw(id) => {
                let raw = self
                    .dl_snap
                    .iter()
                    .find(|v| v.task.id == id)
                    .map(|v| v.task.raw_url.trim().to_string())
                    .unwrap_or_default();
                if raw.is_empty() {
                    self.toast("这条任务没有保存原始地址");
                } else if crate::win::copy_to_clipboard(&raw) {
                    self.toast("已复制原始地址到剪贴板");
                } else {
                    self.toast("复制失败，无法写入剪贴板");
                }
                ctx.request_repaint();
            }
            Act::DlPlay(id) => {
                let rel = self
                    .dl_snap
                    .iter()
                    .find(|v| v.task.id == id)
                    .map(|v| v.task.file_rel.clone());
                if let Some(rel) = rel {
                    let path = self.dl.dir().join(&rel);
                    let ps = path.to_string_lossy().to_string();
                    if path.is_file() {
                        if self.player.is_some() {
                            player::close_player(self, ctx);
                        }
                        player::play_local(self, &ps);
                    } else {
                        self.toast("文件已被移动或删除，可从「下载」页移除这条记录");
                    }
                }
            }
            Act::DlOpenFile(id) => {
                let rel = self
                    .dl_snap
                    .iter()
                    .find(|v| v.task.id == id)
                    .map(|v| v.task.file_rel.clone());
                if let Some(rel) = rel {
                    let path = self.dl.dir().join(&rel);
                    if path.is_file() {
                        self.open_in_explorer(&format!("/select,\"{}\"", path.display()));
                    } else {
                        self.toast("文件已被移动或删除");
                    }
                }
            }
            Act::DlOpenDir => {
                let dir = self.dl.dir().to_path_buf();
                let _ = std::fs::create_dir_all(&dir);
                self.open_in_explorer(&dir.to_string_lossy());
            }
            Act::DlPauseAll => {
                self.dl.pause_all();
                self.dl_snap = self.dl.snapshot();
                self.toast("已暂停全部下载");
                ctx.request_repaint();
            }
            Act::DlResumeAll => {
                self.dl.resume_all();
                self.dl_snap = self.dl.snapshot();
                self.toast("已继续全部下载");
                ctx.request_repaint();
            }
            Act::DlClearDone => {
                self.dl.clear_done();
                self.dl_snap = self.dl.snapshot();
                self.toast("已清除完成记录（视频文件仍保留在本地视频里）");
                ctx.request_repaint();
            }
            Act::DlGoVod => {
                self.dl_confirm = None;
                self.pending = Some(Act::Go(Route::Home));
            }
            Act::Retry => self.retry(),
            Act::NoOp => {}
        }
    }

    fn retry(&mut self) {
        match self.route {
            Route::Home => self.load_home(),
            Route::List => self.load_list(),
            Route::Detail => self.load_detail(),
            Route::Search => self.run_search(),
            Route::Live => self.load_live(),
            Route::Local => {
                self.local_fix_group();
                self.local_rescan();
            }
            Route::Download => {
                self.dl_snap = self.dl.snapshot();
            }
            _ => {}
        }
    }

    // ───────────── 下载（v0.3.54） ─────────────

    /// 每帧轮询下载任务：刷新快照、处理完成事件（toast + 自动登记本地页「下载」分组）、空闲自动继续。
    fn poll_downloads(&mut self, _ctx: &egui::Context) {
        use crate::download::DlState;
        let snap = self.dl.snapshot();
        self.dl_done_seen
            .retain(|id| snap.iter().any(|v| v.task.id == *id));
        let mut newly_done: Vec<String> = Vec::new();
        for v in &snap {
            if v.task.state == DlState::Done && !self.dl_done_seen.contains(&v.task.id) {
                self.dl_done_seen.insert(v.task.id);
                newly_done.push(v.task.display_name());
            }
        }
        self.dl_snap = snap;
        // 弹窗指向的任务已被移除（取消 / 清除已完成）时自动收起
        if let Some(id) = self.dl_info {
            if !self.dl_snap.iter().any(|v| v.task.id == id) {
                self.dl_info = None;
            }
        }
        for name in newly_done {
            self.on_download_finished(&name);
        }
        // 空闲自动继续：重启前没下完的任务（auto_resume）等「不在播放 / 投屏」并空闲 N 秒后再开始，避免抢资源
        let busy_playing =
            self.player.is_some() || self.cast.active.is_some() || self.cast.relay.is_some();
        if busy_playing {
            self.dl_idle_since = Instant::now();
        } else if self.dl.has_auto_waiting()
            && self.dl_idle_since.elapsed()
                >= Duration::from_secs(crate::download::IDLE_AUTO_RESUME_SECS)
        {
            self.dl.auto_resume_waiting();
            self.dl_idle_since = Instant::now();
            self.dl_snap = self.dl.snapshot();
            self.toast("程序空闲，已自动继续上次未完成的下载");
        }
    }

    /// 下载完成：toast + 首次自动把下载目录登记为本地页「下载」分组 + 刷新本地页
    fn on_download_finished(&mut self, name: &str) {
        self.toast(format!("已下载完成：{} · 已加入本地视频", name));
        if !self.native.dl_folder_added {
            let dir = self.dl.dir().to_string_lossy().to_string();
            let exists = self
                .native
                .local_folders
                .iter()
                .any(|f| crate::local::same_path(&f.path, &dir));
            if !exists && self.native.local_folders.len() < crate::local::LOCAL_FOLDERS_CAP {
                self.native.local_folders.push(crate::local::LocalFolder {
                    path: dir,
                    name: "下载".to_string(),
                });
            }
            self.native.dl_folder_added = true;
            self.save_native();
        }
        if self.route == Route::Local {
            self.local_fix_group();
            self.local_rescan();
        }
    }

    /// 播放器「更多」菜单点「下载本集」：建任务 / 继续 / 仅提示（v0.3.54）
    pub(crate) fn download_current(&mut self) {
        use crate::download::{AddOutcome, DlState};
        let Some(p) = self.player.as_ref() else {
            return;
        };
        if p.kind != player::PlayerKind::Vod {
            return;
        }
        let url = if !p.resolved.trim().is_empty() {
            p.resolved.trim().to_string()
        } else {
            p.raw_url.trim().to_string()
        };
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            self.toast("当前播放地址不支持下载（尚未解析出直链）");
            return;
        }
        let ep_total = p.sources.get(p.src_idx).map(|s| s.episodes.len()).unwrap_or(0);
        let ep_idx = p.ep_idx;
        let ep_label = if ep_total > 1 {
            format!("第{}集", ep_idx + 1)
        } else {
            String::new()
        };
        let title = if p.title.trim().is_empty() {
            "未命名".to_string()
        } else {
            p.title.trim().to_string()
        };
        let spec = crate::download::DlSpec {
            title,
            ep_label,
            ep_idx,
            ep_total,
            url,
            raw_url: p.raw_url.clone(),
            ua: p.ua.clone(),
            referer: p.referer.clone(),
            ad_filter: self.native.ad_filter,
        };
        match self.dl.add(spec) {
            AddOutcome::Created(t) => {
                self.dl_snap = self.dl.snapshot();
                self.toast(format!(
                    "已加入下载：{}（在顶栏「下载」页查看）",
                    t.display_name()
                ));
            }
            AddOutcome::Existing(t) => {
                let name = t.display_name();
                match t.state {
                    DlState::Paused | DlState::Failed => {
                        self.dl.resume(t.id);
                        self.dl_snap = self.dl.snapshot();
                        self.toast(format!("已继续下载：{}", name));
                    }
                    DlState::Done => {
                        self.toast(format!("已下载完成：{}（在「下载」页查看 / 播放）", name));
                    }
                    _ => {
                        let pct = t.percent().map(|x| format!(" {}%", x)).unwrap_or_default();
                        self.toast(format!("正在下载：{}{}", name, pct));
                    }
                }
            }
        }
        self.dl_snap = self.dl.snapshot();
    }

    /// 播放器「更多」菜单「下载本集」右侧状态文字（无任务返回 None）
    pub(crate) fn dl_hint_label(&self, p: &player::PlayerState) -> Option<String> {
        self.dl
            .hint(&p.raw_url, p.ep_idx, p.resolved.trim())
            .map(|h| h.label())
    }

    // ───────────── 详情页批量下载（v0.3.63） ─────────────

    /// 当前详情页 + 当前线路若正在批量解析，返回 `(已返回数, 需解析总数)`（入口按钮显示进度 / 可停止）
    pub(crate) fn batch_active_for_current(&self) -> Option<(usize, usize)> {
        let d = self.detail.as_ref()?;
        let j = self.batch.as_ref()?;
        if self.route != Route::Detail || j.stopped {
            return None;
        }
        if j.site_key == d.site_key && j.detail_id == d.id && j.src_idx == d.src_idx {
            Some((j.processed, j.total))
        } else {
            None
        }
    }

    /// 当前详情页、当前线路各剧集格的状态（按集序）
    fn batch_kinds_for_detail(&self) -> Vec<BatchEpKind> {
        let Some(d) = &self.detail else {
            return Vec::new();
        };
        let Some(data) = &d.data else {
            return Vec::new();
        };
        let Some(src) = data.sources.get(d.src_idx) else {
            return Vec::new();
        };
        src.episodes
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let hint = self.dl.hint(&e.url, i, "");
                let failed = d.batch_failed.contains(&(d.src_idx, i));
                batch_ep_kind(hint.as_ref(), failed)
            })
            .collect()
    }

    /// 详情页入口按钮：批量解析中 → 停止剩余解析；否则打开选集弹窗（默认不预选）
    fn batch_dl_entry(&mut self) {
        if self.batch_active_for_current().is_some() {
            if let Some(j) = self.batch.as_mut() {
                j.stopped = true;
            }
            self.batch_dl_maybe_finish();
        } else if let Some(d) = self.detail.as_mut() {
            if d.data.is_some() {
                d.batch_popup = Some(BatchDlPopup::default());
            }
        }
    }

    /// 单集影片「下载」按钮：直接解析地址并加入队列（不弹窗）
    fn batch_dl_single(&mut self) {
        use crate::download::DlState;
        let Some(d) = self.detail.as_ref() else { return };
        let Some(data) = d.data.as_ref() else { return };
        let Some(src) = data.sources.get(d.src_idx) else { return };
        let Some(ep) = src.episodes.first() else { return };
        let raw = ep.url.clone();
        let site_key = d.site_key.clone();
        let detail_id = d.id.clone();
        let src_idx = d.src_idx;
        let title = if data.name.trim().is_empty() {
            "未命名".to_string()
        } else {
            data.name.trim().to_string()
        };
        let ep_total = src.episodes.len();
        if let Some(h) = self.dl.hint(&raw, 0, "") {
            let pct = h.pct.map(|x| format!(" {}%", x)).unwrap_or_default();
            match h.state {
                DlState::Paused | DlState::Failed => {
                    self.dl.resume(h.id);
                    self.dl_snap = self.dl.snapshot();
                    self.toast(format!("已继续下载：{}", title));
                }
                DlState::Done => {
                    self.toast(format!("已下载完成：{}（在「下载」页查看 / 播放）", title));
                }
                _ => self.toast(format!("正在下载：{}{}", title, pct)),
            }
            return;
        }
        if let Some(j) = self.batch.as_ref() {
            if j.single
                && !j.stopped
                && j.site_key == site_key
                && j.detail_id == detail_id
                && j.src_idx == src_idx
            {
                self.toast("正在解析下载地址，请稍候…");
                return;
            }
        }
        let referer = self
            .sites
            .iter()
            .find(|s| s.key == site_key)
            .map(|s| crate::util::origin_of(&s.api))
            .unwrap_or_default();
        let ad_filter = self.native.ad_filter;
        self.batch_seq = self.batch_seq.wrapping_add(1);
        let seq = self.batch_seq;
        self.batch = Some(BatchJob {
            seq,
            single: true,
            site_key,
            detail_id,
            src_idx,
            title,
            ep_total,
            episodes: src.episodes.clone(),
            queue: vec![0],
            next: 0,
            inflight: 0,
            processed: 0,
            total: 1,
            ok: 0,
            skipped: 0,
            failed: Vec::new(),
            stopped: false,
            referer,
            ad_filter,
            last_name: String::new(),
        });
        self.batch_dl_pump();
        self.toast("正在解析下载地址…");
    }

    /// 点击弹窗剧集格：普通切换勾选 / Shift 区间连选；更新上次点击锚点
    fn batch_dl_click(&mut self, idx: usize, shift: bool) {
        let kinds = self.batch_kinds_for_detail();
        if idx >= kinds.len() {
            return;
        }
        let Some(p) = self.detail.as_mut().and_then(|d| d.batch_popup.as_mut()) else {
            return;
        };
        if shift {
            if let Some(anchor) = p.anchor {
                batch_range_select(&mut p.sel, &kinds, anchor, idx);
                return;
            }
        }
        if !kinds[idx].selectable() {
            return;
        }
        if !p.sel.remove(&idx) {
            p.sel.insert(idx);
        }
        p.anchor = Some(idx);
    }

    /// 弹窗快捷选择：全选 / 仅未下载
    fn batch_dl_select(&mut self, undownloaded_only: bool) {
        let kinds = self.batch_kinds_for_detail();
        let sel = if undownloaded_only {
            batch_select_undownloaded(&kinds)
        } else {
            batch_select_all(&kinds)
        };
        if let Some(p) = self.detail.as_mut().and_then(|d| d.batch_popup.as_mut()) {
            p.sel = sel;
            p.anchor = None;
        }
    }

    /// 「开始下载」：关闭弹窗；失败任务直接重试，其余选中集进批量解析队列
    fn batch_dl_start(&mut self) {
        let Some(d) = self.detail.as_ref() else { return };
        let Some(popup) = d.batch_popup.as_ref() else { return };
        let Some(data) = d.data.as_ref() else { return };
        let Some(src) = data.sources.get(d.src_idx) else { return };
        let site_key = d.site_key.clone();
        let detail_id = d.id.clone();
        let src_idx = d.src_idx;
        let title = if data.name.trim().is_empty() {
            "未命名".to_string()
        } else {
            data.name.trim().to_string()
        };
        let episodes = src.episodes.clone();
        let mut selected: Vec<usize> = popup.sel.iter().copied().collect();
        selected.retain(|i| *i < episodes.len());
        selected.sort_unstable();
        selected.dedup();
        let failed_marks = d.batch_failed.clone();
        // 点「开始下载」立即关闭弹窗
        if let Some(d) = self.detail.as_mut() {
            d.batch_popup = None;
        }
        if selected.is_empty() {
            return;
        }
        let referer = self
            .sites
            .iter()
            .find(|s| s.key == site_key)
            .map(|s| crate::util::origin_of(&s.api))
            .unwrap_or_default();
        let ad_filter = self.native.ad_filter;
        let total_selected = selected.len();
        let mut ok = 0usize;
        let mut skipped = 0usize;
        let mut queue: Vec<usize> = Vec::new();
        for i in &selected {
            let raw = episodes[*i].url.clone();
            let hint = self.dl.hint(&raw, *i, "");
            let parse_failed = failed_marks.contains(&(src_idx, *i));
            match batch_ep_kind(hint.as_ref(), parse_failed) {
                BatchEpKind::Retry => {
                    if let Some(h) = hint {
                        self.dl.resume(h.id);
                        ok += 1;
                    }
                }
                BatchEpKind::Free | BatchEpKind::ParseFailed => queue.push(*i),
                _ => skipped += 1,
            }
        }
        self.dl_snap = self.dl.snapshot();
        if queue.is_empty() {
            self.toast(batch_done_text(ok, skipped, &[], false));
            return;
        }
        self.batch_seq = self.batch_seq.wrapping_add(1);
        let seq = self.batch_seq;
        self.batch = Some(BatchJob {
            seq,
            single: false,
            site_key,
            detail_id,
            src_idx,
            title,
            ep_total: episodes.len(),
            episodes,
            total: queue.len(),
            queue,
            next: 0,
            inflight: 0,
            processed: 0,
            ok,
            skipped,
            failed: Vec::new(),
            stopped: false,
            referer,
            ad_filter,
            last_name: String::new(),
        });
        self.batch_dl_pump();
        self.toast(format!(
            "开始批量下载：共 {} 集，正在解析地址…",
            total_selected
        ));
    }

    /// 提交解析任务直到达到并发上限（`BATCH_RESOLVE_CONCURRENCY = 2`）
    fn batch_dl_pump(&mut self) {
        loop {
            let (seq, ep_idx, raw) = {
                let Some(j) = self.batch.as_mut() else { return };
                if j.stopped || j.inflight >= BATCH_RESOLVE_CONCURRENCY || j.next >= j.queue.len() {
                    return;
                }
                let ep_idx = j.queue[j.next];
                j.next += 1;
                j.inflight += 1;
                (
                    j.seq,
                    ep_idx,
                    j.episodes
                        .get(ep_idx)
                        .map(|e| e.url.clone())
                        .unwrap_or_default(),
                )
            };
            let http = self.state.http.clone();
            let parses = self.state.config().parses.clone();
            let tx = self.tx.clone();
            self.rt.spawn(async move {
                let out = crate::parse::resolve(&http, &raw, &parses, None).await;
                let _ = tx.send(Msg::BatchDlResolved { seq, ep_idx, out });
            });
        }
    }

    /// 全部返回（或停止后进行中的解析都返回）时收尾并弹结果 Toast
    fn batch_dl_maybe_finish(&mut self) {
        let done = match self.batch.as_ref() {
            Some(j) => j.inflight == 0 && (j.stopped || j.next >= j.queue.len()),
            None => false,
        };
        if !done {
            return;
        }
        let Some(j) = self.batch.take() else { return };
        let text = if j.single {
            if j.ok > 0 {
                let name = if j.last_name.is_empty() {
                    j.title.clone()
                } else {
                    j.last_name.clone()
                };
                format!("已加入下载：{}（在顶栏「下载」页查看）", name)
            } else if j.skipped > 0 {
                "已有下载任务（在顶栏「下载」页查看）".to_string()
            } else {
                "下载失败：播放地址解析失败".to_string()
            }
        } else {
            batch_done_text(j.ok, j.skipped, &j.failed, j.stopped)
        };
        self.toast(text);
    }

    /// 单集解析返回：成功即加入下载队列（已有任务计跳过或继续），失败记录红点；随后继续提交 / 收尾
    fn on_batch_dl_resolved(&mut self, seq: u64, ep_idx: usize, out: ResolveOutcome) {
        use crate::download::{AddOutcome, DlSpec, DlState};
        let Some(j) = self.batch.as_mut() else { return };
        if j.seq != seq {
            return;
        }
        j.inflight = j.inflight.saturating_sub(1);
        j.processed += 1;
        let raw = j
            .episodes
            .get(ep_idx)
            .map(|e| e.url.clone())
            .unwrap_or_default();
        let key = (j.site_key.clone(), j.detail_id.clone(), j.src_idx);
        if out.ok {
            let spec = DlSpec {
                title: j.title.clone(),
                ep_label: if j.ep_total > 1 {
                    format!("第{}集", ep_idx + 1)
                } else {
                    String::new()
                },
                ep_idx,
                ep_total: j.ep_total,
                url: out.raw_url.trim().to_string(),
                raw_url: raw,
                ua: String::new(),
                referer: j.referer.clone(),
                ad_filter: j.ad_filter,
            };
            let single = j.single;
            match self.dl.add(spec) {
                AddOutcome::Created(t) => {
                    j.ok += 1;
                    if single {
                        j.last_name = t.display_name();
                    }
                }
                AddOutcome::Existing(t) => match t.state {
                    DlState::Paused | DlState::Failed => {
                        self.dl.resume(t.id);
                        j.ok += 1;
                    }
                    _ => {
                        j.skipped += 1;
                    }
                },
            }
            if let Some(d) = self.detail.as_mut() {
                if d.site_key == key.0 && d.id == key.1 && d.src_idx == key.2 {
                    d.batch_failed.remove(&(key.2, ep_idx));
                }
            }
        } else {
            j.failed.push(ep_idx);
            if let Some(d) = self.detail.as_mut() {
                if d.site_key == key.0 && d.id == key.1 {
                    d.batch_failed.insert((key.2, ep_idx));
                }
            }
        }
        self.dl_snap = self.dl.snapshot();
        self.batch_dl_pump();
        self.batch_dl_maybe_finish();
    }

    fn open_in_explorer(&mut self, arg: &str) {
        if let Err(e) = std::process::Command::new("explorer.exe").arg(arg).spawn() {
            self.toast(format!("无法打开资源管理器：{}", e));
        }
    }

    // ───────────── 键盘 ─────────────

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if self.player.as_ref().map(|p| !p.mini).unwrap_or(false) {
            player::handle_keys(self, ctx);
            return;
        }
        // 详情页批量下载弹窗（v0.3.63）：只处理弹窗内按键，焦点不穿透到底层详情页
        if self.route == Route::Detail
            && self
                .detail
                .as_ref()
                .map(|d| d.batch_popup.is_some())
                .unwrap_or(false)
        {
            let (left, right, up, down, enter, esc, space, tab) = ctx.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowLeft),
                    i.key_pressed(egui::Key::ArrowRight),
                    i.key_pressed(egui::Key::ArrowUp),
                    i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::Enter),
                    i.key_pressed(egui::Key::Escape),
                    i.key_pressed(egui::Key::Space),
                    i.key_pressed(egui::Key::Tab),
                )
            });
            if esc {
                self.pending = Some(Act::BatchDlClose);
                ctx.request_repaint();
                return;
            }
            if tab {
                let dir = if ctx.input(|i| i.modifiers.shift) { -1 } else { 1 };
                if self.focus.cycle(dir, |a| {
                    matches!(
                        a,
                        Act::BatchDlClose
                            | Act::BatchDlSelectAll
                            | Act::BatchDlSelectUndownloaded
                            | Act::BatchDlClear
                            | Act::BatchDlStart
                    )
                }) {
                    ctx.request_repaint();
                }
                return;
            }
            // 弹窗内按键只允许落在弹窗自己的焦点项上（网格格 / 工具按钮 / 取消 / × / 开始下载）
            let is_modal = |a: &Act| {
                matches!(
                    a,
                    Act::BatchDlClose
                        | Act::BatchDlClick { .. }
                        | Act::BatchDlSelectAll
                        | Act::BatchDlSelectUndownloaded
                        | Act::BatchDlClear
                        | Act::BatchDlStart
                )
            };
            let mut moved = false;
            if left {
                moved |= self.focus.move_dir_where(Dir::Left, &is_modal);
            }
            if right {
                moved |= self.focus.move_dir_where(Dir::Right, &is_modal);
            }
            if up {
                moved |= self.focus.move_dir_where(Dir::Up, &is_modal);
            }
            if down {
                moved |= self.focus.move_dir_where(Dir::Down, &is_modal);
            }
            if moved {
                ctx.request_repaint();
            }
            if enter || space {
                if let Some(it) = self.focus.current() {
                    if is_modal(&it.act) {
                        self.pending = Some(it.act);
                    }
                }
            }
            return;
        }
        // 下载页确认框（取消下载并删除临时文件）：Esc = 取消
        if self.dl_confirm.is_some() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.dl_confirm = None;
                ctx.request_repaint();
            }
            return;
        }
        let focused = ctx.memory(|m| m.focused());
        let is_input = |id: &str| focused == Some(egui::Id::new(id));
        let typing = is_input(ID_TOP_SEARCH)
            || is_input(ID_SITE_FILTER)
            || is_input(ID_SETTINGS_INPUT)
            || is_input(ID_LOCAL_SEARCH);

        let (left, right, up, down, enter, esc, back_key, del, space, tab) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Backspace),
                i.key_pressed(egui::Key::Delete),
                i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::Tab),
            )
        });

        if typing {
            // 筛选框内回车：结束输入并把焦点落到筛选结果的第一条频道（Tab → 输入 → Enter → Enter 即可切台）
            if enter && is_input(ID_SITE_FILTER) {
                ctx.memory_mut(|m| {
                    m.surrender_focus(egui::Id::new(ID_SITE_FILTER));
                    m.stop_text_input();
                });
                let order = sites::channel_order(
                    &self.sites,
                    &self.site_labels,
                    &self.site_probe,
                    &self.site_filter,
                    &self.site_tag,
                    self.site_sort,
                );
                if let Some(&first) = order.first() {
                    self.focus.focus_act(|a| matches!(a, Act::PickSite(i) if *i == first));
                }
                ctx.request_repaint();
                return;
            }
            // 本地页搜索框：回车结束输入并把焦点落到第一条结果；Esc 清空搜索词（留在输入框继续输入）
            if is_input(ID_LOCAL_SEARCH) {
                if enter {
                    ctx.memory_mut(|m| {
                        m.surrender_focus(egui::Id::new(ID_LOCAL_SEARCH));
                        m.stop_text_input();
                    });
                    self.focus.focus_act(|a| matches!(a, Act::LocalPlay(_)));
                    ctx.request_repaint();
                    return;
                }
                if esc {
                    self.local.query.clear();
                    self.local_rebuild();
                    ctx.request_repaint();
                    return;
                }
            }
            // 输入态：Esc 退出输入（保留已输入文字，交给控件自己处理其余按键）
            if esc {
                if let Some(id) = focused {
                    ctx.memory_mut(|m| {
                        m.surrender_focus(id);
                        m.stop_text_input();
                    });
                }
                ctx.request_repaint();
            }
            return;
        }

        // 直接敲字：非设置页自动聚焦顶部搜索框（0 点击开搜）；设置页自动聚焦配置输入框
        let typed = ctx.input(|i| {
            i.events.iter().any(|e| {
                matches!(
                    e,
                    egui::Event::Text(t) if !t.is_empty() && !t.chars().all(|c| c.is_control())
                )
            })
        });
        if typed {
            let id = if self.route == Route::Settings {
                ID_SETTINGS_INPUT
            } else if self.route == Route::Local {
                ID_LOCAL_SEARCH
            } else {
                ID_TOP_SEARCH
            };
            // 按 "/" 作为「开搜」快捷键：吃掉这个斜杠，只聚焦搜索框、不把它写进输入框
            if id == ID_TOP_SEARCH {
                let only_slash = ctx.input(|i| {
                    let mut any = false;
                    let mut all_slash = true;
                    for e in &i.events {
                        if let egui::Event::Text(t) = e {
                            any = true;
                            if t != "/" {
                                all_slash = false;
                            }
                        }
                    }
                    any && all_slash
                });
                if only_slash {
                    ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(t) if t == "/")));
                }
            }
            ctx.memory_mut(|m| m.request_focus(egui::Id::new(id)));
            ctx.request_repaint();
            return;
        }

        // Tab：在点播/收藏页一键跳到频道筛选框（1 键直达，不用一路按方向键回到左栏顶部）
        if tab && matches!(self.route, Route::Home | Route::Fav) {
            self.pending = Some(Act::FocusSiteFilter);
            ctx.request_repaint();
            return;
        }
        // Tab：本地页一键跳到本地搜索框
        if tab && self.route == Route::Local {
            self.pending = Some(Act::FocusLocalSearch);
            ctx.request_repaint();
            return;
        }

        let mut moved = false;
        // F：主界面同样支持切换全屏（播放器内由 player::handle_keys 处理）
        if ctx.input(|i| i.key_pressed(egui::Key::F)) {
            player::set_fullscreen(self, ctx, !self.fullscreen);
        }
        if left {
            moved |= self.focus.move_dir(Dir::Left);
        }
        if right {
            moved |= self.focus.move_dir(Dir::Right);
        }
        if up {
            moved |= self.focus.move_dir(Dir::Up);
        }
        if down {
            moved |= self.focus.move_dir(Dir::Down);
        }
        if moved {
            ctx.request_repaint();
        }

        if enter || space {
            if let Some(it) = self.focus.current() {
                self.pending = Some(it.act);
            }
        }
        if (esc || back_key) && self.route != Route::Home {
            self.go_back();
        }
        if del && self.route == Route::Fav {
            if let Some(it) = self.focus.current() {
                if let Act::OpenDetail { site, id } = it.act {
                    self.native.favs.retain(|f| !(f.site == site && f.id == id));
                    self.save_native();
                    self.toast("已移除收藏");
                }
            }
        }
        // 点播首页：悬停在「继续观看」卡片上，或焦点在该卡片上时，按 Delete 删除这条观看记录
        if del && self.route == Route::Home {
            let hover = self
                .hover_hist
                .clone()
                .filter(|(s, i)| self.native.history.iter().any(|h| &h.site == s && &h.id == i));
            let focused = match self.focus.current() {
                Some(it) => match it.act {
                    Act::OpenDetail { site, id }
                        if self.native.history.iter().any(|h| h.site == site && h.id == id) =>
                    {
                        Some((site, id))
                    }
                    _ => None,
                },
                None => None,
            };
            if let Some((site, id)) = hover.or(focused) {
                if self.drop_history(&site, &id) {
                    self.toast("已删除该观看记录");
                    ctx.request_repaint();
                }
            }
        }
    }

    // ───────────── 绘制：顶栏 / toast ─────────────

    /// 顶栏品牌字号（px）。
    const BRAND_SIZE: f32 = 22.0;
    /// 品牌文字大写墨迹的视觉中心到基线的距离（占字号比例）：22px 下实测大写墨迹（含圆体过冲与
    /// 抗锯齿）高约 15.5px，视觉中心在基线上方约 6.85px ≈ 0.311 × 字号；按它把文字对齐到图标中心。
    const BRAND_CENTER_RATIO: f32 = 0.311;

    /// 顶栏品牌文字「RustBox」（v0.3.46）：`Rust`（主色）+ `Box`（强调色）放进同一个布局，
    /// 按实际字形宽度紧贴排列、中间不留空隙（原先按估算字宽定位 `Box`，多出了一段空白）。
    fn brand_galley(p: &egui::Painter, pal: theme::Palette) -> std::sync::Arc<egui::Galley> {
        let fmt = |color| egui::TextFormat {
            font_id: egui::FontId::proportional(Self::BRAND_SIZE),
            color,
            ..Default::default()
        };
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = f32::INFINITY;
        job.append("Rust", 0.0, fmt(pal.text));
        job.append("Box", 0.0, fmt(pal.accent));
        p.layout_job(job)
    }

    /// 品牌文字 galley 左上角 y（v0.3.46）：按实际基线换算大写墨迹的视觉中心，让它落在图标中心
    /// `center_y` 上（不依赖字体的行高 / 上伸部，取 galley 实际基线动态换算）。
    fn brand_y(center_y: f32, galley: &egui::Galley) -> f32 {
        let baseline = galley
            .rows
            .first()
            .and_then(|r| r.glyphs.first())
            .map(|g| g.pos.y)
            .unwrap_or(Self::BRAND_SIZE);
        center_y - (baseline - Self::BRAND_SIZE * Self::BRAND_CENTER_RATIO)
    }

    fn draw_topbar(&mut self, ui: &mut egui::Ui, bar: Rect) {
        let pal = theme::palette();
        let p = ui.painter().clone();
        p.rect_filled(bar, Rounding::ZERO, pal.panel);
        p.line_segment(
            [
                Pos2::new(bar.left(), bar.bottom() - 0.5),
                Pos2::new(bar.right(), bar.bottom() - 0.5),
            ],
            Stroke::new(1.0, pal.line),
        );

        // 品牌：圆角播放标记 + RustBox（Rust 主文字 + Box 强调色，v0.3.46 两段紧贴无空隙、与图标垂直居中）
        let mark = Rect::from_min_size(
            Pos2::new(bar.left() + 20.0, bar.top() + (theme::TOP_H - 28.0) / 2.0),
            Vec2::new(28.0, 28.0),
        );
        p.rect_filled(mark, Rounding::same(8.0), pal.accent);
        theme::icon_play(&p, mark.center() + Vec2::new(1.0, 0.0), 15.0, pal.accent_text);
        let brand = Self::brand_galley(&p, pal);
        let by = Self::brand_y(mark.center().y, &brand);
        p.galley(Pos2::new(mark.right() + 10.0, by), brand, pal.text);

        // 五个顶层入口（胶囊样式，支持悬停反馈）：点播 / 直播 / 本地 / 下载 / 设置（v0.3.54 增加「下载」）
        let on_vod = matches!(
            self.route,
            Route::Home | Route::List | Route::Detail | Route::Fav | Route::Search
        );
        let tabs: [(&str, Route, bool); 5] = [
            ("点播", Route::Home, on_vod),
            ("直播", Route::Live, self.route == Route::Live),
            ("本地", Route::Local, self.route == Route::Local),
            ("下载", Route::Download, self.route == Route::Download),
            ("设置", Route::Settings, self.route == Route::Settings),
        ];
        let dl_active_n = self.dl_snap.iter().filter(|v| v.task.is_active()).count();
        let mut x = bar.left() + 176.0;
        for (label, r, active) in tabs {
            let rect = Rect::from_min_size(
                Pos2::new(x, bar.top() + (theme::TOP_H - 34.0) / 2.0),
                Vec2::new(78.0, 34.0),
            );
            let resp = theme::hit(ui, rect, ("navtab", label));
            let hov = resp.hovered();
            let focused = self.focus.push(rect, Act::Go(r.clone()));
            let fill = if active {
                pal.accent_deep
            } else if focused || hov {
                pal.card_hi
            } else {
                Color32::TRANSPARENT
            };
            if fill != Color32::TRANSPARENT {
                p.rect_filled(rect, Rounding::same(theme::R_BTN), fill);
            }
            if focused {
                theme::focus_ring(&p, rect, theme::R_BTN, pal.accent);
            }
            let tc = if active {
                pal.accent_soft
            } else if focused || hov {
                pal.text
            } else {
                pal.dim
            };
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(15.5),
                tc,
            );
            // 下载标签：有进行中 / 排队任务时右上角带数量角标
            if label == "下载" && dl_active_n > 0 {
                let bc = Pos2::new(rect.right() - 8.0, rect.top() + 6.0);
                p.circle_filled(bc, 8.0, pal.accent);
                p.text(
                    bc,
                    egui::Align2::CENTER_CENTER,
                    if dl_active_n > 99 {
                        "99+".to_string()
                    } else {
                        dl_active_n.to_string()
                    },
                    egui::FontId::proportional(if dl_active_n > 99 { 8.0 } else { 10.0 }),
                    pal.accent_text,
                );
            }
            if resp.clicked() {
                self.pending = Some(Act::Go(r));
            }
            x += 86.0;
        }

        // 右上角：深浅色切换按钮（替代原来的时钟）
        let tbtn = Rect::from_min_size(
            Pos2::new(
                bar.right() - 18.0 - 36.0,
                bar.top() + (theme::TOP_H - 34.0) / 2.0,
            ),
            Vec2::new(36.0, 34.0),
        );
        let tresp = theme::hit(ui, tbtn, "top_theme_btn");
        let thov = tresp.hovered();
        let tfoc = self.focus.push(tbtn, Act::ToggleTheme);
        let tbg = if thov || tfoc {
            p.rect_filled(tbtn, Rounding::same(theme::R_BTN), pal.card_hi);
            pal.card_hi
        } else {
            pal.panel
        };
        if tfoc {
            theme::focus_ring(&p, tbtn, theme::R_BTN, pal.accent);
        }
        if theme::is_dark() {
            theme::icon_moon(&p, tbtn.center(), 9.5, pal.accent, tbg);
        } else {
            theme::icon_sun(&p, tbtn.center(), 9.5, pal.accent);
        }
        let tip = if theme::is_dark() {
            "切换为浅色主题（右键恢复跟随系统）"
        } else {
            "切换为深色主题（右键恢复跟随系统）"
        };
        let tresp = tresp.on_hover_text(tip);
        if tresp.clicked() {
            self.pending = Some(Act::ToggleTheme);
        }
        if tresp.secondary_clicked() && self.native.theme != ThemePref::System {
            self.pending = Some(Act::SetTheme(ThemePref::System));
            self.toast("外观已设为跟随系统");
        }

        // 顶部搜索条（v0.3.9）：输入框 + 「搜索」按钮合并为一个圆角输入条，与顶栏 / 标题栏连成一体
        let group_h = 38.0;
        let btn_w = 60.0;
        let input_w = (bar.width() * 0.30).clamp(190.0, 320.0);
        let search_right = tbtn.left() - 12.0;
        let group_rect = Rect::from_min_size(
            Pos2::new(
                search_right - btn_w - input_w - 6.0,
                bar.top() + (theme::TOP_H - group_h) / 2.0,
            ),
            Vec2::new(btn_w + input_w + 6.0, group_h),
        );
        let btn_rect = Rect::from_min_size(
            Pos2::new(group_rect.right() - btn_w - 3.0, group_rect.top() + 3.0),
            Vec2::new(btn_w, group_h - 6.0),
        );
        let input_rect = Rect::from_min_size(
            Pos2::new(group_rect.left() + 1.0, group_rect.top() + 1.0),
            Vec2::new(group_rect.width() - btn_w - 8.0, group_h - 2.0),
        );
        self.top_search_rect = Some(group_rect);
        theme::draw_field_group(&p, group_rect, false);
        theme::icon_search(
            &p,
            Pos2::new(input_rect.left() + 18.0, group_rect.center().y),
            14.0,
            pal.dim,
        );
        let te_id = egui::Id::new(ID_TOP_SEARCH);
        let resp = ui.put(
            input_rect,
            egui::TextEdit::singleline(&mut self.search.wd)
                .id(te_id)
                .frame(false)
                .hint_text("搜索片名，回车搜索")
                .font(egui::FontId::proportional(14.5))
                .vertical_align(egui::Align::Center)
                .margin(egui::Margin {
                    left: 34.0,
                    right: 8.0,
                    top: 8.0,
                    bottom: 8.0,
                }),
        );
        let s_focus = self.focus.push(input_rect, Act::FocusTopSearch);
        let typing = resp.has_focus();
        if typing {
            // 输入中：整条输入条 2px accent 描边（外扩 0.5）——与设置页订阅输入条完全一致
            p.rect_stroke(
                group_rect.expand(0.5),
                Rounding::same(theme::R_BTN + 0.5),
                Stroke::new(2.0, pal.accent),
            );
        } else if s_focus {
            // 键盘焦点停在搜索框（未进入输入）：用 v0.3.56 统一焦点环（2px、外扩 1px）
            theme::focus_ring(&p, group_rect, theme::R_BTN, pal.accent);
        }
        if resp.lost_focus() {
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            if enter {
                self.pending = Some(Act::DoSearch);
            }
        }
        let bresp = theme::hit(ui, btn_rect, "top_search_btn");
        let bfoc = self.focus.push(btn_rect, Act::DoSearch);
        theme::draw_button(&p, btn_rect, bfoc, bresp.hovered(), "搜索", true);
        if bresp.clicked() {
            self.pending = Some(Act::DoSearch);
        }
    }

    /// toast（v0.3.32）：统一改为窗口上部居中、圆角简洁卡片（状态圆点 + 主文字），按文字长度自适应时长，
    /// 超过最大宽度自动折行（最多 3 行），入场淡入 + 轻微下滑。播放界面由独立浮窗 RustBoxToast 显示
    /// （见 player::draw_player），不被视频子窗口遮挡，也不再压住底部控制条 / 迫使控制条弹出；
    /// 非播放页面在这里用 egui 绘制，位置在顶栏下方居中。
    fn draw_toast(&mut self, ctx: &egui::Context) {
        let Some((msg, at)) = self.toast.clone() else {
            return;
        };
        let total = player::toast_duration_ms(&msg);
        let elapsed = at.elapsed().as_millis() as u64;
        if elapsed >= total {
            self.toast = None;
            return;
        }
        // 入场 / 退场过渡期间高频重绘（淡入淡出 + 轻微下滑），其余时段低频
        let animating = elapsed < player::TOAST_FADE_MS || total - elapsed < player::TOAST_FADE_MS;
        ctx.request_repaint_after(Duration::from_millis(if animating { 16 } else { 80 }));
        let in_player = self.player.as_ref().map(|p| !p.mini).unwrap_or(false);
        #[cfg(windows)]
        if in_player {
            // 播放界面交给独立浮窗 RustBoxToast（player::draw_player 每帧同步），避免被视频子窗口遮挡
            return;
        }
        let (alpha, dy) = player::toast_anim(elapsed, total);
        let pal = if in_player { theme::PLAYER_PAL } else { theme::palette() };
        let screen = ctx.screen_rect();
        let max_w = player::toast_max_w(screen.width(), in_player);
        let (lines, w, h) = player::toast_layout(&msg, max_w);
        let rect = player::toast_rect(screen, w, h, in_player, self.fullscreen)
            .translate(Vec2::new(0.0, dy));
        let fade = |c: Color32| -> Color32 {
            let a = ((c.a() as f32) * alpha).round().clamp(0.0, 255.0) as u8;
            Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
        };
        let black = |a: f32| -> Color32 {
            Color32::from_black_alpha((a * alpha).round().clamp(0.0, 255.0) as u8)
        };
        let (bg, border) = if in_player {
            (
                Color32::from_rgb(
                    player::TOAST_BG_DARK.0,
                    player::TOAST_BG_DARK.1,
                    player::TOAST_BG_DARK.2,
                ),
                Color32::from_rgb(
                    player::TOAST_STROKE_DARK.0,
                    player::TOAST_STROKE_DARK.1,
                    player::TOAST_STROKE_DARK.2,
                ),
            )
        } else if theme::is_dark() {
            (pal.toast_bg, theme::mix(pal.line, pal.text, 0.14))
        } else {
            (pal.toast_bg, pal.line)
        };
        let p = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("toast"),
        ));
        // 轻阴影：两层柔边（极浅黑，贴近卡片、不抢画面）
        p.rect_filled(
            rect.translate(Vec2::new(0.0, 3.0)).expand(2.0),
            Rounding::same(player::TOAST_RADIUS + 2.0),
            black(30.0),
        );
        p.rect_filled(
            rect.translate(Vec2::new(0.0, 1.5)).expand(1.0),
            Rounding::same(player::TOAST_RADIUS + 1.0),
            black(26.0),
        );
        let rad = Rounding::same(player::TOAST_RADIUS);
        p.rect_filled(rect, rad, fade(bg));
        p.rect_stroke(rect, rad, Stroke::new(1.0, fade(border)));
        let dot = Pos2::new(
            rect.left() + player::TOAST_PAD_X + player::TOAST_DOT_D / 2.0,
            rect.center().y,
        );
        p.circle_filled(dot, player::TOAST_DOT_D / 2.0, fade(pal.accent));
        let tx = rect.left() + player::TOAST_PAD_X + player::TOAST_DOT_D + player::TOAST_DOT_GAP;
        let top = rect.top() + player::TOAST_PAD_Y;
        for (i, line) in lines.iter().enumerate() {
            let cy = top + i as f32 * player::TOAST_LINE_H + player::TOAST_LINE_H / 2.0;
            p.text(
                Pos2::new(tx, cy),
                egui::Align2::LEFT_CENTER,
                line,
                egui::FontId::proportional(player::TOAST_FONT),
                fade(pal.text),
            );
        }
    }

    /// 搜索历史浮窗（v0.3.37）：光标焦点在顶栏搜索框时，在其正下方弹出「最近搜索」浮窗——
    /// 复用统一选项列表视觉（圆角容器 `draw_list_frame` + 标题行 + 条目间 1px `line` 细分隔线 + 悬停 `card_hi`），
    /// 点击任一记录即用该词聚合搜索并收起浮窗。
    /// 点击浮窗条目时 egui 会先把焦点从输入框移走：按住 / 松开期间凭上一帧浮窗矩形保持浮窗可见，保证点击不丢。
    fn draw_search_history_popup(&mut self, ctx: &egui::Context) {
        let Some(anchor) = self.top_search_rect else {
            self.search_popup_open = false;
            return;
        };
        let hist: Vec<String> = self
            .native
            .search_hist
            .iter()
            .take(SEARCH_HIST_MAX)
            .cloned()
            .collect();
        let te_id = egui::Id::new(ID_TOP_SEARCH);
        let te_focus = ctx.memory(|m| m.focused()) == Some(te_id);
        let (pointer, pointer_active) = ctx.input(|i| {
            (
                i.pointer.latest_pos(),
                i.pointer.any_down() || i.pointer.any_released(),
            )
        });
        let inside_old = match (pointer, self.search_popup_rect) {
            (Some(pt), Some(r)) => r.contains(pt),
            _ => false,
        };
        let keep = self.search_popup_open && inside_old && pointer_active;
        let show = !hist.is_empty() && (te_focus || keep);
        if !show {
            self.search_popup_open = false;
            if !te_focus {
                self.search_popup_rect = None;
            }
            return;
        }
        let screen = ctx.screen_rect();
        let rect = search_popup_rect(anchor, screen, hist.len());
        self.search_popup_open = true;
        self.search_popup_rect = Some(rect);
        let pal = theme::palette();
        let mut chosen: Option<String> = None;
        let mut removed: Option<usize> = None;
        egui::Area::new(egui::Id::new("rb_search_history_popup"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .movable(false)
            .show(ctx, |ui| {
                ui.set_clip_rect(screen);
                let p = ui.painter().clone();
                // 占位整块浮窗：让本层覆盖整块区域（拦截下方页面的悬停 / 点击）
                let _ = ui.allocate_exact_size(rect.size(), egui::Sense::hover());
                theme::float_shadow(&p, rect, theme::R_LIST);
                theme::draw_list_frame(&p, rect, &pal);
                let head = Rect::from_min_size(rect.min, Vec2::new(rect.width(), SEARCH_POP_HEAD_H));
                p.text(
                    Pos2::new(head.left() + 14.0, head.center().y),
                    egui::Align2::LEFT_CENTER,
                    "最近搜索",
                    egui::FontId::proportional(12.5),
                    pal.dim,
                );
                p.text(
                    Pos2::new(head.right() - 14.0, head.center().y),
                    egui::Align2::RIGHT_CENTER,
                    "点击即可搜索",
                    egui::FontId::proportional(11.5),
                    pal.faint,
                );
                p.line_segment(
                    [
                        Pos2::new(rect.left() + 14.0, head.bottom()),
                        Pos2::new(rect.right() - 14.0, head.bottom()),
                    ],
                    Stroke::new(1.0, pal.line),
                );
                let n = hist.len();
                for (i, word) in hist.iter().enumerate() {
                    let r = Rect::from_min_size(
                        Pos2::new(
                            rect.left(),
                            head.bottom() + i as f32 * SEARCH_POP_ROW_H,
                        ),
                        Vec2::new(rect.width(), SEARCH_POP_ROW_H),
                    );
                    let resp = ui
                        .interact(r, ui.id().with(("search_hist_row", i)), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    // 右侧 × 删除按钮（与设置页订阅源列表一致：命中区 28×28、中心 right − 24）
                    let del_r = Rect::from_min_size(
                        Pos2::new(r.right() - 38.0, r.center().y - 14.0),
                        Vec2::new(28.0, 28.0),
                    );
                    let del_resp = ui
                        .interact(del_r, ui.id().with(("search_hist_del", i)), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text("删除这条搜索记录");
                    let del_hov = del_resp.hovered();
                    let hov = resp.hovered() && !del_hov;
                    let mut rnd = theme::list_row_rounding(i, n, theme::R_LIST);
                    // 上方是标题行：首个条目不带上圆角，仅末条保留下圆角
                    rnd.nw = 0.0;
                    rnd.ne = 0.0;
                    if hov {
                        p.rect_filled(r, rnd, pal.card_hi);
                    }
                    theme::icon_search(
                        &p,
                        Pos2::new(r.left() + 24.0, r.center().y),
                        12.5,
                        if hov { pal.accent } else { pal.dim },
                    );
                    // 文字右侧为 × 按钮留出 48px
                    let text = theme::truncate(word, r.width() - 90.0, 14.0);
                    p.text(
                        Pos2::new(r.left() + 42.0, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        &text,
                        egui::FontId::proportional(14.0),
                        if hov { pal.text } else { pal.chip_text },
                    );
                    theme::icon_close(
                        &p,
                        Pos2::new(r.right() - 24.0, r.center().y),
                        11.0,
                        if del_hov { pal.bad } else { pal.dim },
                    );
                    if i + 1 < n {
                        p.line_segment(
                            [
                                Pos2::new(rect.left() + 14.0, r.bottom()),
                                Pos2::new(rect.right() - 14.0, r.bottom()),
                            ],
                            Stroke::new(1.0, pal.line),
                        );
                    }
                    if del_resp.clicked() {
                        removed = Some(i);
                    } else if resp.clicked() {
                        chosen = Some(word.clone());
                    }
                }
            });
        if let Some(i) = removed {
            if i < self.native.search_hist.len() {
                self.native.search_hist.remove(i);
                self.save_native();
                if self.native.search_hist.is_empty() {
                    self.search_popup_open = false;
                    self.search_popup_rect = None;
                } else {
                    // 条数减少，浮窗高度下一帧重算；保持输入框焦点让浮窗留在这里方便连续删除
                    self.search_popup_rect = None;
                    ctx.memory_mut(|m| m.request_focus(te_id));
                }
                ctx.request_repaint();
            }
        }
        if let Some(word) = chosen {
            self.search_popup_open = false;
            self.search_popup_rect = None;
            ctx.memory_mut(|m| {
                m.surrender_focus(te_id);
                m.stop_text_input();
            });
            self.pending = Some(Act::UseSearchHistory(word));
            ctx.request_repaint();
        }
    }

    /// 进入新页面（或数据刚到达）时，把焦点落到该页最合适的位置，而不是停在顶栏首个标签。
    fn apply_landing(&mut self) {
        let ok = match self.route {
            Route::Detail => {
                let popup = self
                    .detail
                    .as_ref()
                    .map(|d| d.batch_popup.is_some())
                    .unwrap_or(false);
                if popup {
                    // 打开批量下载弹窗：焦点落到第一个可选剧集格（默认不预选）；
                    // 全部不可选（如都已下载完成）时落到右上角 ×，避免停在背景顶栏的焦点项上
                    self.focus.focus_act(|a| matches!(a, Act::BatchDlClick { .. }))
                        || self.focus.focus_act(|a| matches!(a, Act::BatchDlClose))
                } else {
                    let ok = self.focus.focus_act(|a| matches!(a, Act::PlayDetail));
                    // 打开详情时保持页面在顶部（封面 / 标题 / 剧集）：剧集很多时「立即播放」在首屏之外，
                    // 这里只把焦点放上去，不自动滚动过去；之后按方向键移动焦点时再正常滚动。
                    self.focus.reveal_next = false;
                    ok
                }
            }
            Route::List => {
                let hit = self
                    .last_open
                    .clone()
                    .map(|(site, id)| {
                        self.focus.focus_act(|a| {
                            matches!(a, Act::OpenDetail { site: s, id: i } if *s == site && *i == id)
                        })
                    })
                    .unwrap_or(false);
                hit || self.focus.focus_act(|a| matches!(a, Act::OpenDetail { .. }))
            }
            Route::Fav => {
                self.focus.focus_act(|a| matches!(a, Act::OpenDetail { .. }))
                    || self.focus.focus_act(|a| matches!(a, Act::Go(Route::Fav)))
            }
            Route::Search => {
                let hit = self
                    .last_open
                    .clone()
                    .map(|(site, id)| {
                        self.focus.focus_act(|a| {
                            matches!(a, Act::OpenDetail { site: s, id: i } if *s == site && *i == id)
                        })
                    })
                    .unwrap_or(false);
                hit || self.focus.focus_act(|a| matches!(a, Act::OpenDetail { .. }))
                    || self.focus.focus_act(|a| matches!(a, Act::Back))
            }
            Route::Live => self
                .focus
                .focus_act(|a| matches!(a, Act::PlayLive { .. }))
                || self.focus.focus_act(|a| matches!(a, Act::LiveGroup(_))),
            Route::Home => self
                .focus
                .focus_act(|a| matches!(a, Act::PickSite(i) if *i == self.site_idx)),
            Route::Local => {
                self.focus.focus_act(|a| matches!(a, Act::LocalPlay(_)))
                    || self.focus.focus_act(|a| matches!(a, Act::LocalGroup(_)))
                    || self.focus.focus_act(|a| matches!(a, Act::LocalOpenFolder))
            }
            Route::Download => {
                self.focus
                    .focus_act(|a| matches!(a, Act::DlPause(_) | Act::DlResume(_) | Act::DlPlay(_)))
                    || self.focus.focus_act(|a| matches!(a, Act::DlOpenDir))
            }
            Route::Settings => self.focus.focus_act(|a| matches!(a, Act::LoadSettingsConfig)),
        };
        if !ok {
            self.focus.skip_tabs();
        }
    }
}

impl eframe::App for App {
    /// 关闭窗口（点 × / Alt+F4 / 任务栏关闭）时：先记下当前这一集的播放进度（v0.3.14），
    /// 再把最终窗口大小 / 位置 / 是否最大化写回 native.json（v0.3.15），下次启动按它还原。
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        player::save_progress_quiet(self);
        self.persist_window_geom();
        // 下载任务与进度落盘（运行中的任务下次启动变为「等待空闲自动继续」）
        self.dl.flush();
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // 主题：egui 已按「偏好 + 系统主题」解析出当前明暗，自绘调色板跟着切换
        theme::set_dark(ctx.theme() == egui::Theme::Dark);

        // v0.3.20：播放界面点窗口右上角关闭按钮（×）/ Alt+F4 不退出整个程序，而是关闭播放器
        // 回到播放前的页面（保存进度 / 停 mpv / 结束投屏 / 退全屏都在 close_player 里）；非播放界面照常退出
        if ctx.input(|i| i.viewport().close_requested())
            && close_request_returns_to_previous(self.player.as_ref().map(|p| !p.mini).unwrap_or(false))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            player::close_player(self, ctx);
        }

        // 首次拿到主窗口句柄，创建视频子窗口
        if self.main_hwnd.is_none() {
            player::bind_native(self, frame);
        }
        // 每帧确认标题栏 / 任务栏图标仍是 exe 内嵌图标（win/frame 可能再次覆盖 WM_SETICON；一致时只查询不设置）
        #[cfg(windows)]
        if let Some(h) = self.main_hwnd {
            use windows_sys::Win32::Foundation::HWND;
            let hwnd = h as HWND;
            crate::win::ensure_window_icon(hwnd);
            // 标题栏跟随外观（v0.3.9）：普通页面 = 当前主题顶栏同色；播放界面固定暗色（黑）→ 标题栏也暗色，不再突兀
            let (dark, cap, txt, brd) = if self.player.as_ref().map(|p| !p.mini).unwrap_or(false) {
                let p = theme::PLAYER_PAL;
                (
                    true,
                    (0u8, 0u8, 0u8),
                    (p.text.r(), p.text.g(), p.text.b()),
                    (22u8, 27u8, 40u8),
                )
            } else {
                let pal = theme::palette();
                (
                    theme::is_dark(),
                    (pal.panel.r(), pal.panel.g(), pal.panel.b()),
                    (pal.text.r(), pal.text.g(), pal.text.b()),
                    (pal.line.r(), pal.line.g(), pal.line.b()),
                )
            };
            crate::win::ensure_titlebar(hwnd, dark, cap, txt, brd);
        }
        // 窗口大小 / 位置：每帧跟踪并节流落盘（v0.3.15）
        self.track_window_geom(ctx);

        while let Ok(m) = self.rx.try_recv() {
            self.handle_msg(m, ctx);
        }

        player::poll_player(self);
        self.poll_cast_relay(ctx);
        // v0.3.42：投屏面板打开时轮询电视远程状态（播放状态 / 进度 / 音量）
        self.poll_cast_remote(ctx);
        // v0.3.54：下载任务快照 / 完成事件 / 空闲自动继续
        self.poll_downloads(ctx);
        // 可选组件（v0.3.41）：每帧收尾已完成 / 失败 / 取消的下载线程（完成时自动刷新已就绪状态并提示）
        let comp_evs = self.comp.poll();
        if !comp_evs.is_empty() {
            self.handle_comp_events(comp_evs, ctx);
        }

        self.handle_keys(ctx);

        // v0.3.25：窗口标题动态更新（页面 / 播放内容变化时才发指令）
        {
            let wtitle = self.window_title();
            if wtitle != self.win_title {
                self.win_title = wtitle.clone();
                ctx.send_viewport_cmd(egui::ViewportCommand::Title(wtitle));
            }
        }

        // 记录本帧按键移动后的焦点动作：若本帧列表重排（测速/排序/筛选），绘制后把焦点锚回同一动作
        let prev_act = self.focus.current().map(|it| it.act.clone());
        let mut was_entered = false;

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(theme::palette().bg))
            .show(ctx, |ui| {
                let full = ui.available_rect_before_wrap();
                let (bar, _) =
                    ui.allocate_exact_size(Vec2::new(full.width(), theme::TOP_H), egui::Sense::hover());
                let fk = self.focus_key();
                self.focus.begin(&fk);
                was_entered = self.focus.entered;
                self.draw_topbar(ui, bar);
                let content = ui.available_rect_before_wrap();
                match self.route.clone() {
                    Route::Home => self.view_home(ui, content),
                    Route::List => self.view_list(ui, content),
                    Route::Detail => self.view_detail(ui, content),
                    Route::Search => self.view_search(ui, content),
                    Route::Live => self.view_live(ui, content),
                    Route::Local => self.view_local(ui, content),
                    Route::Download => self.view_download(ui, content),
                    Route::Fav => self.view_fav(ui, content),
                    Route::Settings => self.view_settings(ui, content),
                }
                self.focus.clamp();
                if self.focus.entered {
                    self.apply_landing();
                    self.focus.entered = false;
                }
            });

        if !was_entered {
            if let Some(pa) = prev_act {
                let same = self
                    .focus
                    .items
                    .get(self.focus.cur)
                    .map(|it| it.act == pa)
                    .unwrap_or(false);
                if !same {
                    self.focus.reanchor(&pa);
                }
            }
        }

        // 搜索历史浮窗（v0.3.37）：光标焦点在顶栏搜索框时弹出；播放界面不显示
        if self.player.is_none() {
            self.draw_search_history_popup(ctx);
        } else {
            self.search_popup_open = false;
        }

        if self.player.is_some() {
            let (btn, rbtn) = player::draw_player(self, ctx);
            if let Some(btn) = btn {
                player::on_btn(self, btn, ctx);
            }
            if let Some(btn) = rbtn {
                player::on_btn_right(self, btn, ctx);
            }
        } else if self.video_visible {
            player::hide_video(self);
        }

        // 播放器关闭时收起所有独立浮窗（v0.3.26：投屏 / 全屏改为控制条文字按钮，标题栏图标不再使用）
        #[cfg(windows)]
        if self.player.is_none() {
            crate::win::hide_pause_badge();
            crate::win::hide_info_card();
            crate::win::hide_ep_panel();
            crate::win::hide_menu_panel();
            crate::win::hide_menu_tip();
            crate::win::hide_time_bubble();
            crate::win::hide_toast();
            crate::win::hide_player_bar();
        }

        // v0.3.63：批量下载弹窗打开时打断 egui 自带键盘焦点。
        // 弹窗的按键全部由 handle_keys 的弹窗分支处理；若留着 egui 自己的焦点，
        // Tab 会把焦点移到背景控件，随后 Enter/Space 会把背景控件「点」下去（例如切到顶栏其它页或聚焦搜索框）。
        if self.route == Route::Detail
            && self
                .detail
                .as_ref()
                .map(|d| d.batch_popup.is_some())
                .unwrap_or(false)
        {
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
                m.stop_text_input();
            });
        }

        if let Some(a) = self.pending.take() {
            self.do_act(a, ctx);
        }

        self.draw_toast(ctx);
        self.focus.moved = false;
        // 测速进行中 / 播放中 / 投屏面板打开时高频重绘（进度条、控制条显隐、搜索动画）；空闲时降频省电
        let (done, _, _) = self.probe_counts();
        let busy = self.player.is_some()
            || done < self.sites.len()
            || self.video_visible
            || self.cast.open
            || self.cast.scanning
            || self.comp.any_active()
            || self.dl.any_active()
            || self.dl.has_auto_waiting()
            || self.batch.is_some();
        ctx.request_repaint_after(Duration::from_millis(if busy { 80 } else { 400 }));
    }
}

// ───────────────────────────── 图片抓取 ─────────────────────────────

async fn fetch_image(
    http: &reqwest::Client,
    url: &str,
    referer: &str,
) -> Result<egui::ColorImage, String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("非 http 图片地址".to_string());
    }
    let mut req = http
        .get(url)
        .header(reqwest::header::USER_AGENT, crate::util::DEFAULT_UA);
    if !referer.is_empty() {
        req = req.header(reqwest::header::REFERER, referer);
    }
    let resp = tokio::time::timeout(Duration::from_secs(10), req.send())
        .await
        .map_err(|_| "图片超时".to_string())?
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let bytes = tokio::time::timeout(Duration::from_secs(15), resp.bytes())
        .await
        .map_err(|_| "图片读取超时".to_string())?
        .map_err(|e| e.to_string())?;
    if bytes.len() > 12 * 1024 * 1024 {
        return Err("图片过大".to_string());
    }
    let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    let img = if img.width() > 320 || img.height() > 460 {
        img.thumbnail(320, 460)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    Ok(egui::ColorImage::from_rgba_unmultiplied(
        [w as usize, h as usize],
        rgba.as_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hist(site: &str, id: &str) -> HistItem {
        HistItem {
            site: site.into(),
            id: id.into(),
            name: format!("{}-{}", site, id),
            ..Default::default()
        }
    }

    fn dev(name: &str, udn: &str, ctl: &str) -> CastDevice {
        CastDevice {
            name: name.into(),
            model: String::new(),
            addr: "192.168.3.10:9197".into(),
            location: "http://192.168.3.10:9197/dmr".into(),
            control_url: ctl.into(),
            service: String::new(),
            rc_control_url: String::new(),
            rc_service: String::new(),
            udn: udn.into(),
        }
    }

    #[test]
    fn search_history_dedupes_moves_to_front_trims_and_caps() {
        let mut h: Vec<String> = Vec::new();
        push_search_history(&mut h, "  庆余年  ");
        push_search_history(&mut h, "三体");
        assert_eq!(h, vec!["三体", "庆余年"]);
        // 重复关键词：去重并移到最前
        push_search_history(&mut h, "庆余年");
        assert_eq!(h, vec!["庆余年", "三体"]);
        // 空 / 纯空白忽略
        push_search_history(&mut h, "   ");
        assert_eq!(h.len(), 2);
        // 超过上限只保留最近 8 条
        for i in 0..12 {
            push_search_history(&mut h, &format!("词{i}"));
        }
        assert_eq!(h.len(), SEARCH_HIST_MAX);
        assert_eq!(h[0], "词11");
        assert_eq!(h[7], "词4");
        // 删除单条：存在才删并返回 true；不存在的词不影响列表
        assert!(remove_search_history(&mut h, "词11"));
        assert!(!h.contains(&"词11".to_string()));
        assert!(!remove_search_history(&mut h, "不存在"));
        assert_eq!(h.len(), SEARCH_HIST_MAX - 1);
    }

    #[test]
    fn search_popup_sits_below_anchor_and_stays_inside_screen() {
        let screen = Rect::from_min_size(Pos2::new(0.0, 0.0), Vec2::new(1280.0, 720.0));
        let anchor = Rect::from_min_size(Pos2::new(828.0, 10.0), Vec2::new(386.0, 38.0));
        let r = search_popup_rect(anchor, screen, 3);
        assert_eq!(r.left(), 828.0);
        assert_eq!(r.top(), anchor.bottom() + SEARCH_POP_GAP);
        assert_eq!(r.width(), 386.0);
        assert_eq!(r.height(), SEARCH_POP_HEAD_H + 3.0 * SEARCH_POP_ROW_H);
        // 搜索条比最小宽度窄时用下限宽度
        let narrow = Rect::from_min_size(Pos2::new(928.0, 10.0), Vec2::new(256.0, 38.0));
        let rn = search_popup_rect(narrow, screen, 1);
        assert_eq!(rn.width(), SEARCH_POP_MIN_W);
        assert!(rn.right() <= screen.right() - 8.0 && rn.left() >= 8.0);
        assert_eq!(rn.height(), SEARCH_POP_HEAD_H + SEARCH_POP_ROW_H);
        // 贴右缘时左移回屏内；底部空间不足时上移夹在窗口内
        let edge = Rect::from_min_size(Pos2::new(1200.0, 680.0), Vec2::new(80.0, 38.0));
        let re = search_popup_rect(edge, screen, SEARCH_HIST_MAX);
        assert!(re.left() >= 8.0 && re.right() <= screen.right() - 8.0);
        assert!(re.bottom() <= screen.bottom() - 8.0 && re.top() >= 8.0);
    }

    #[test]
    fn cast_recent_moves_to_front_dedupes_and_caps() {
        let mut list: Vec<String> = Vec::new();
        note_cast_recent(&mut list, "udn:a", CAST_RECENT_CAP);
        note_cast_recent(&mut list, "udn:b", CAST_RECENT_CAP);
        note_cast_recent(&mut list, "udn:c", CAST_RECENT_CAP);
        assert_eq!(list, vec!["udn:c", "udn:b", "udn:a"]);
        // 再次投屏已存在的设备：移到最前，不重复
        note_cast_recent(&mut list, "udn:a", CAST_RECENT_CAP);
        assert_eq!(list, vec!["udn:a", "udn:c", "udn:b"]);
        // 空键忽略
        note_cast_recent(&mut list, "", CAST_RECENT_CAP);
        assert_eq!(list.len(), 3);
        // 超过上限只保留最近的 cap 条
        for i in 0..12 {
            note_cast_recent(&mut list, &format!("udn:{i}"), 8);
        }
        assert_eq!(list.len(), 8);
        assert_eq!(list[0], "udn:11");
        assert_eq!(list[7], "udn:4");
    }

    #[test]
    fn cast_precache_defaults_to_thirty_minutes_and_clamps() {
        // v0.3.24：提前缓存 / 预转码默认 30 分钟；旧 native.json 没有该字段时反序列化也用默认值
        let d = NativeData::default();
        assert_eq!(d.cast_precache_secs, 1800);
        assert_eq!(App::cast_precache_ms(d.cast_precache_secs), 1_800_000);
        let old: NativeData = serde_json::from_str("{\"volume\":80.0}").unwrap();
        assert_eq!(old.cast_precache_secs, 1800);
        // 配置项可改：0 = 关闭，任意秒数生效，过大的手改值夹到上限
        assert_eq!(App::cast_precache_ms(0), 0);
        assert_eq!(App::cast_precache_ms(60), 60_000);
        assert_eq!(App::cast_precache_ms(3600), 3_600_000);
        assert_eq!(App::cast_precache_ms(u64::MAX), (CAST_PRECACHE_MAX_SECS as i64) * 1000);
        // 写入 / 读回保持字段值
        let mut custom = NativeData::default();
        custom.cast_precache_secs = 900;
        let back: NativeData = serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
        assert_eq!(back.cast_precache_secs, 900);
    }

    #[test]
    fn cast_devices_sorted_recent_first_then_scan_order() {
        let mut devs = vec![
            dev("卧室盒子", "uuid:yd", "http://192.168.3.11/avt"),
            dev("客厅电视", "uuid:kt", "http://192.168.3.10/avt"),
            dev("书房盒子", "", "http://192.168.3.12/avt"),
            dev("厨房电视", "uuid:cf", "http://192.168.3.13/avt"),
        ];
        // 最近投屏：厨房 -> 客厅（最新的在前）；设备键里的 UDN 统一转小写后再比较
        let recent = vec!["udn:uuid:cf".to_string(), "udn:uuid:kt".to_string()];
        order_cast_devices(&mut devs, &recent);
        let names: Vec<&str> = devs.iter().map(|d| d.name.as_str()).collect();
        // 最近投屏的按记录顺序排前，其余保持扫描顺序
        assert_eq!(names, vec!["厨房电视", "客厅电视", "卧室盒子", "书房盒子"]);
        // 没有 UDN 时回退到控制地址作为设备键
        assert_eq!(cast_dev_key(&dev("x", "", " http://192.168.3.12/avt ")), "url:http://192.168.3.12/avt");
        // 空记录保持原顺序
        let before: Vec<String> = devs.iter().map(|d| d.name.clone()).collect();
        order_cast_devices(&mut devs, &[]);
        let after: Vec<String> = devs.iter().map(|d| d.name.clone()).collect();
        assert_eq!(before, after);
    }

    #[test]
    fn resume_key_is_per_episode_and_tolerates_missing_id() {
        assert_eq!(resume_key_for("mockep", "1", 0).as_deref(), Some("mockep|1|0"));
        assert_eq!(resume_key_for("mockep", "1", 5).as_deref(), Some("mockep|1|5"));
        assert_ne!(resume_key_for("mockep", "1", 0), resume_key_for("mockep", "1", 1));
        assert_eq!(resume_key_for("mockep", "", 0), None);
        assert_eq!(resume_key_for("mockep", "   ", 0), None);
        // 删除历史时只清掉该片各集的进度，别的片不受影响
        let mut map: HashMap<String, ResumePos> = HashMap::new();
        for k in ["a|1|0", "a|1|1", "a|2|0", "b|1|0"] {
            map.insert(k.to_string(), ResumePos { pos: 10.0, dur: 100.0, ts: 1 });
        }
        assert!(purge_resume_for(&mut map, "a", "1"));
        let mut left: Vec<&String> = map.keys().collect();
        left.sort();
        assert_eq!(left, vec!["a|2|0", "b|1|0"]);
        assert!(!purge_resume_for(&mut map, "a", "1"));
    }

    fn switch_goal(ms: i64, manual: bool) -> CastGoal {
        CastGoal {
            url: "https://example/v.m3u8".into(),
            title: "测试剧".into(),
            ua: "UA/1".into(),
            referer: "https://ref/".into(),
            start_ms: ms,
            manual,
        }
    }

    #[test]
    fn cast_switch_prefers_latest_goal_and_queues_while_pushing() {
        // 准备阶段：新目标直接替换旧准备（旧线程被取消、seq 更新），界面提示跟着最新目标
        let cancel = Arc::new(AtomicBool::new(false));
        let mut sw = CastSwitch {
            seq: 1,
            goal: switch_goal(10_000, true),
            cancel: cancel.clone(),
            relay: None,
            committing: false,
            queued: None,
            queued_relay: None,
        };
        assert_eq!(sw.target_ms(), 10_000);
        assert!(sw.overlay_text().contains("正在准备新位置"));
        assert!(sw.accept_new_goal(2, switch_goal(20_000, true)));
        assert_eq!(sw.seq, 2);
        assert_eq!(sw.goal.start_ms, 20_000);
        assert_eq!(sw.target_ms(), 20_000);
        assert!(cancel.load(Ordering::Relaxed), "被替换的准备线程应被通知取消");
        assert!(sw.queued.is_none());
        // 下发阶段：正在切电视时不打断（不改 goal / seq），新目标只排队；界面显示最新排队目标
        let cancel2 = Arc::new(AtomicBool::new(false));
        let mut sw2 = CastSwitch {
            seq: 5,
            goal: switch_goal(30_000, true),
            cancel: cancel2.clone(),
            relay: None,
            committing: true,
            queued: None,
            queued_relay: None,
        };
        assert!(!sw2.accept_new_goal(6, switch_goal(40_000, true)));
        assert_eq!(sw2.goal.start_ms, 30_000, "正在下发的目标不变");
        assert_eq!(sw2.seq, 5, "下发中的请求代号不变（仍等它的回包）");
        assert_eq!(sw2.queued.as_ref().map(|g| g.start_ms), Some(40_000));
        assert_eq!(sw2.target_ms(), 40_000);
        assert!(sw2.overlay_text().contains("正在切换电视"));
        assert!(!cancel2.load(Ordering::Relaxed), "下发阶段不取消当前切换");
        let q = sw2.take_queued().expect("应能取走排队目标");
        assert_eq!(q.start_ms, 40_000);
        assert!(sw2.take_queued().is_none());
    }

    #[test]
    fn cast_start_ms_uses_current_position() {
        // 开头不到 2 秒：按从头投
        assert_eq!(App::cast_start_ms(0.0, 20.0), 0);
        assert_eq!(App::cast_start_ms(1.9, 20.0), 0);
        // 3 分钟位置投屏：从 180 秒接着播
        assert_eq!(App::cast_start_ms(180.0, 3600.0), 180_000);
        assert_eq!(App::cast_start_ms(2.0, 20.0), 2000);
        assert_eq!(App::cast_start_ms(12.3456, 600.0), 12_346);
        // 夹在「时长 - 1 秒」内，避免越过片尾
        assert_eq!(App::cast_start_ms(19.5, 20.0), 19_000);
        assert_eq!(App::cast_start_ms(500.0, 20.0), 19_000);
        // 时长未知：只按位置算；非法位置归零
        assert_eq!(App::cast_start_ms(30.0, 0.0), 30_000);
        assert_eq!(App::cast_start_ms(f64::NAN, 20.0), 0);
        assert_eq!(App::cast_start_ms(-5.0, 20.0), 0);
    }

    #[test]
    fn drop_history_removes_only_matching_item() {
        let mut h = vec![hist("a", "1"), hist("a", "2"), hist("b", "1")];
        assert!(drop_hist(&mut h, "a", "1"));
        assert_eq!(h.len(), 2);
        assert!(h.iter().all(|x| !(x.site == "a" && x.id == "1")));
        assert!(h.iter().any(|x| x.site == "b" && x.id == "1"));
        // 不存在时返回 false 且不改变列表
        assert!(!drop_hist(&mut h, "a", "1"));
        assert!(!drop_hist(&mut h, "zzz", "2"));
        assert_eq!(h.len(), 2);
        // id 相同但 site 不同不能误删
        assert!(!drop_hist(&mut h, "b", "2"));
        assert_eq!(h.len(), 2);
    }

    #[test]
    fn window_geom_sanitizes_and_round_trips() {
        // 正常值原样保留（含最大化标记）
        let ok = WindowGeom { w: 1400.0, h: 900.0, x: 120.0, y: 80.0, max: true };
        assert_eq!(ok.sanitized(), Some(ok));
        // 比最小尺寸还小 → 夹到 960×600
        let small = WindowGeom { w: 300.0, h: 200.0, x: 10.0, y: 10.0, max: false };
        assert_eq!(small.sanitized(), Some(WindowGeom { w: WIN_MIN_W, h: WIN_MIN_H, x: 10.0, y: 10.0, max: false }));
        // 过大 → 夹到上限
        let huge = WindowGeom { w: 99_999.0, h: 99_999.0, x: 0.0, y: 0.0, max: false };
        let hu = huge.sanitized().unwrap();
        assert_eq!((hu.w, hu.h), (8000.0, 6000.0));
        // 未记录 / 非法 / 最小化坐标（-32000）→ 视为无效（回到默认 1280×720）
        assert_eq!(WindowGeom::default().sanitized(), None);
        assert_eq!(WindowGeom { w: f32::NAN, h: 720.0, x: 0.0, y: 0.0, max: false }.sanitized(), None);
        assert_eq!(WindowGeom { w: 1280.0, h: f32::INFINITY, x: 0.0, y: 0.0, max: false }.sanitized(), None);
        assert_eq!(WindowGeom { w: 1280.0, h: 720.0, x: -32000.0, y: -32000.0, max: false }.sanitized(), None);
        assert_eq!(WindowGeom { w: 1280.0, h: 720.0, x: f32::NAN, y: 0.0, max: false }.sanitized(), None);
        // 旧 native.json 没有 window 字段 → None（默认 1280×720）；默认值不序列化 window 字段
        let old: NativeData = serde_json::from_str("{\"volume\":80.0}").unwrap();
        assert_eq!(old.window, None);
        assert!(!serde_json::to_string(&NativeData::default()).unwrap().contains("\"window\""));
        // 写入后能原样读回
        let with = NativeData { window: Some(ok), ..Default::default() };
        let back: NativeData = serde_json::from_str(&serde_json::to_string(&with).unwrap()).unwrap();
        assert_eq!(back.window, Some(ok));
    }

    #[test]
    fn close_request_returns_to_previous_page_only_in_player() {
        // v0.3.20：播放界面点窗口关闭按钮 → 只关闭播放器回到播放前的页面（应用不退出）
        assert!(close_request_returns_to_previous(true));
        // 非播放界面点关闭 → 正常退出应用
        assert!(!close_request_returns_to_previous(false));
    }

    #[test]
    fn window_title_tracks_route_and_playback() {
        // v0.3.25：窗口标题随页面 / 播放内容动态更新
        assert_eq!(route_window_title(&Route::Home, None), "点播 - RustBox");
        assert_eq!(route_window_title(&Route::List, None), "点播 - RustBox");
        assert_eq!(route_window_title(&Route::Live, None), "直播 - RustBox");
        assert_eq!(route_window_title(&Route::Settings, None), "设置 - RustBox");
        assert_eq!(route_window_title(&Route::Search, None), "搜索 - RustBox");
        assert_eq!(route_window_title(&Route::Fav, None), "收藏 - RustBox");
        assert_eq!(route_window_title(&Route::Local, None), "本地 - RustBox");
        assert_eq!(route_window_title(&Route::Detail, Some("长夜")), "长夜 - RustBox");
        assert_eq!(route_window_title(&Route::Detail, None), "详情 - RustBox");
        assert_eq!(route_window_title(&Route::Detail, Some("  ")), "详情 - RustBox");
        // 播放中：多集带集数、单集电影不带、直播用频道名
        assert_eq!(
            player_window_title(player::PlayerKind::Vod, "长夜", 2, 24),
            "长夜 第3集 - RustBox"
        );
        assert_eq!(
            player_window_title(player::PlayerKind::Vod, "长夜", 0, 1),
            "长夜 - RustBox"
        );
        assert_eq!(
            player_window_title(player::PlayerKind::Vod, "  ", 0, 1),
            "播放 - RustBox"
        );
        assert_eq!(
            player_window_title(player::PlayerKind::Live, "CCTV-1", 0, 0),
            "CCTV-1 - RustBox"
        );
        assert_eq!(
            player_window_title(player::PlayerKind::Live, "", 0, 0),
            "直播 - RustBox"
        );
        // 本地视频（v0.3.53）：文件名标题，不拼集数；空标题用「本地播放」
        assert_eq!(
            player_window_title(player::PlayerKind::Local, "我的视频.mp4", 0, 1),
            "我的视频.mp4 - RustBox"
        );
        assert_eq!(
            player_window_title(player::PlayerKind::Local, "", 0, 0),
            "本地播放 - RustBox"
        );
    }
    #[test]
    fn remember_source_keeps_existing_position_and_promote_moves_active_to_top() {
        let a = ConfigSource::url("https://a.example/tv.json");
        let b = ConfigSource::url("https://b.example/tv.json");
        let c = ConfigSource::file("/tmp/c.json");
        let mut saved: Vec<ConfigSource> = Vec::new();
        assert!(remember_source(&mut saved, a.clone()));
        assert_eq!(saved, vec![a.clone()]);
        // 重复记入同一源：列表不变
        assert!(!remember_source(&mut saved, a.clone()));
        assert_eq!(saved, vec![a.clone()]);
        // 新源插到最前
        assert!(remember_source(&mut saved, b.clone()));
        assert_eq!(saved, vec![b.clone(), a.clone()]);
        // 再次加载已保存的源：保持原位置，不马上移到最前（切换当时列表顺序不变）
        assert!(!remember_source(&mut saved, a.clone()));
        assert_eq!(saved, vec![b.clone(), a.clone()]);
        // 展示顺序：按已保存列表原顺序；当前启用不在列表里才补在最前；去重
        assert_eq!(sources_displayed(Some(&a), &saved), vec![b.clone(), a.clone()]);
        assert_eq!(sources_displayed(Some(&b), &saved), vec![b.clone(), a.clone()]);
        assert_eq!(
            sources_displayed(Some(&c), &saved),
            vec![c.clone(), b.clone(), a.clone()]
        );
        assert_eq!(sources_displayed(None, &saved), vec![b.clone(), a.clone()]);
        // 再次进入设置页（promote_source）：把当前启用的源移到最前，只在位置变化时返回 true
        assert!(!promote_source(&mut saved, Some(&b)));
        assert_eq!(saved, vec![b.clone(), a.clone()]);
        assert!(promote_source(&mut saved, Some(&a)));
        assert_eq!(saved, vec![a.clone(), b.clone()]);
        assert!(!promote_source(&mut saved, Some(&a)));
        assert!(!promote_source(&mut saved, Some(&c)), "不在列表里的启用项不插队");
        assert!(!promote_source(&mut saved, None));
        // 超过上限只保留最新的 SOURCES_CAP 条
        for i in 0..SOURCES_CAP + 3 {
            remember_source(&mut saved, ConfigSource::url(&format!("https://s{i}.example/tv.json")));
        }
        assert_eq!(saved.len(), SOURCES_CAP);
        assert_eq!(
            saved[0],
            ConfigSource::url(&format!("https://s{}.example/tv.json", SOURCES_CAP + 2))
        );
        // 序列化往返（sources.json）
        let json = serde_json::to_string(&SavedSources { items: saved.clone() }).unwrap();
        let back: SavedSources = serde_json::from_str(&json).unwrap();
        assert_eq!(back.items, saved);
        // 旧版 / 空文件缺少 items 字段时按空列表处理
        let empty: SavedSources = serde_json::from_str("{}").unwrap();
        assert!(empty.items.is_empty());
    }

    #[test]
    fn cast_remote_position_interpolates_only_while_playing() {
        let now = Instant::now();
        let mut r = CastRemote {
            state: "PLAYING".into(),
            position_ms: 10_000,
            at: Some(now),
            ..Default::default()
        };
        assert_eq!(r.position_with_elapsed(1500), 11_500);
        assert_eq!(r.position_with_elapsed(0), 10_000);
        // 负数 / 缺时刻不倒退、不前进
        assert_eq!(r.position_with_elapsed(-500), 10_000);
        assert_eq!(CastRemote::default().position_with_elapsed(999), 0);
        assert!((r.position_at(now + Duration::from_millis(400)) - 10_400).abs() <= 20);
        // 暂停 / 停止 / 过渡 / 未知状态：进度停住（界面用最近一次轮询值）
        for st in ["PAUSED_PLAYBACK", "STOPPED", "TRANSITIONING", "NO_MEDIA_PRESENT", ""] {
            r.state = st.to_string();
            assert_eq!(r.position_with_elapsed(5000), 10_000, "{st}");
        }
        assert!(CastRemote { state: "PAUSED_PLAYBACK".into(), ..Default::default() }.is_paused());
        assert!(!CastRemote { state: "PLAYING".into(), ..Default::default() }.is_paused());
    }

    #[test]
    fn brand_text_packs_rust_and_box_without_gap_and_centers_on_mark() {
        let ctx = egui::Context::default();
        let mut checked = false;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Background,
                egui::Id::new("brand-test"),
            ));
            let pal = theme::palette();
            let g = App::brand_galley(&painter, pal);
            assert_eq!(g.job.text, "RustBox");
            assert_eq!(g.rows.len(), 1);
            let glyphs = &g.rows[0].glyphs;
            assert_eq!(glyphs.len(), 7);
            // v0.3.46：两段紧贴排布，字形位置与整串 "RustBox" 完全一致（不再有多出来的空白）
            let reference = painter.layout_no_wrap(
                "RustBox".to_owned(),
                egui::FontId::proportional(App::BRAND_SIZE),
                pal.text,
            );
            let ref_glyphs = &reference.rows[0].glyphs;
            assert_eq!(glyphs.len(), ref_glyphs.len());
            for (a, b) in glyphs.iter().zip(ref_glyphs.iter()) {
                assert!((a.pos.x - b.pos.x).abs() < 0.01, "{} vs {}", a.pos.x, b.pos.x);
            }
            assert!((g.size().x - reference.size().x).abs() < 0.01);
            // 两段配色：Rust 主文字色（section 0）、Box 强调色（section 1）
            assert_eq!(glyphs[0].section_index, 0);
            assert_eq!(glyphs[3].section_index, 0);
            assert_eq!(glyphs[4].section_index, 1);
            assert_eq!(glyphs[6].section_index, 1);
            assert_eq!(g.job.sections[0].format.color, pal.text);
            assert_eq!(g.job.sections[1].format.color, pal.accent);
            // 垂直：大写字高的视觉中心与图标中心（顶栏中线 29）重合
            let center_y = theme::TOP_H / 2.0;
            let top = App::brand_y(center_y, &g);
            let baseline = glyphs[0].pos.y;
            let cap_center = top + baseline - App::BRAND_SIZE * App::BRAND_CENTER_RATIO;
            assert!((cap_center - center_y).abs() < 0.01, "{} vs {}", cap_center, center_y);
            checked = true;
        });
        assert!(checked);
    }

    #[test]
    fn local_entries_dedupe_by_path_and_mark_ungrouped() {
        // v0.3.53：本地页分组条目——「全部视频」= 各文件夹扫描结果 + 未分组（按路径忽略大小写去重）
        let f = |p: &str, name: &str| crate::local::LocalFile {
            path: p.to_string(),
            name: name.to_string(),
            size: 100,
        };
        let scan_a = vec![
            f("D:\\Videos\\a.mp4", "a.mp4"),
            f("D:\\Videos\\sub\\b.mkv", "b.mkv"),
        ];
        let scan_b = vec![f("D:\\Videos\\a.mp4", "a.mp4")];
        let ungrouped = vec![
            // 已在文件夹中（路径大小写不同）：不全进「全部视频」，也不再算未分组
            f("d:\\videos\\a.mp4", "a.mp4"),
            f("E:\\下载\\c.ts", "c.ts"),
        ];
        let all = local_all_entries(&[scan_a.clone(), scan_b.clone()], &ungrouped);
        let paths: Vec<&str> = all.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["D:\\Videos\\a.mp4", "D:\\Videos\\sub\\b.mkv", "E:\\下载\\c.ts"]
        );
        // 「全部视频」里：来自文件夹的行只读（不显示 ×），未分组且不在任何文件夹里的行仍可 × 移出
        assert_eq!(all.iter().filter(|e| e.ungrouped).count(), 1);
        assert!(!all[0].ungrouped && !all[1].ungrouped);
        assert!(all[2].ungrouped);
        // 单个文件夹：只读条目（不可单独移出）
        let folder = local_folder_entries(&scan_a);
        assert_eq!(folder.len(), 2);
        assert!(folder.iter().all(|e| !e.ungrouped));
        // 未分组：都带 × 标记
        let ung = local_ungrouped_entries(&ungrouped);
        assert_eq!(ung.len(), 2);
        assert!(ung.iter().all(|e| e.ungrouped));
        // 没有文件夹时，未分组原样进入「全部视频」并保留 × 标记
        let all2 = local_all_entries(&[], &ungrouped);
        assert_eq!(all2.len(), 2);
        assert!(all2.iter().all(|e| e.ungrouped));
        // 搜索过滤：文件名 / 路径不区分大小写，空格分词 AND
        assert_eq!(crate::local::query_terms("SUB  B"), vec!["sub".to_string(), "b".to_string()]);
        let hit = crate::local::filter_entries(&all, "SUB  B");
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].name, "b.mkv");
        // 续播键带 local| 前缀，与点播 / 直播的键空间隔离
        assert_eq!(crate::local::resume_key("D:\\a.mp4"), "local|D:\\a.mp4");
    }

    // ── v0.3.63 点播页批量下载 ──

    fn dl_hint(id: u64, state: crate::download::DlState, pct: Option<u8>) -> crate::download::DlHint {
        crate::download::DlHint {
            id,
            state,
            pct,
            auto_resume: false,
        }
    }

    #[test]
    fn batch_ep_kind_table_covers_all_task_states() {
        use crate::download::DlState;
        use BatchEpKind::*;
        // 无任务 / 解析失败
        assert_eq!(batch_ep_kind(None, false), Free);
        assert_eq!(batch_ep_kind(None, true), ParseFailed);
        assert!(Free.selectable() && ParseFailed.selectable());
        // 任务状态
        assert_eq!(batch_ep_kind(Some(&dl_hint(1, DlState::Failed, None)), false), Retry);
        assert_eq!(batch_ep_kind(Some(&dl_hint(1, DlState::Failed, None)), true), Retry);
        assert!(Retry.selectable());
        assert_eq!(batch_ep_kind(Some(&dl_hint(2, DlState::Done, Some(100))), false), Done);
        assert!(!Done.selectable());
        assert_eq!(batch_ep_kind(Some(&dl_hint(3, DlState::Running, Some(42))), false), Busy(DlState::Running, Some(42)));
        assert_eq!(batch_ep_kind(Some(&dl_hint(4, DlState::Merging, Some(77))), false), Busy(DlState::Merging, Some(77)));
        assert_eq!(batch_ep_kind(Some(&dl_hint(5, DlState::Queued, None)), false), Busy(DlState::Queued, None));
        assert_eq!(batch_ep_kind(Some(&dl_hint(6, DlState::Paused, None)), false), Busy(DlState::Paused, None));
        for k in [
            Busy(DlState::Running, Some(1)),
            Busy(DlState::Merging, None),
            Busy(DlState::Queued, None),
            Busy(DlState::Paused, None),
        ] {
            assert!(!k.selectable());
        }
    }

    #[test]
    fn batch_selection_all_undownloaded_and_range() {
        use crate::download::DlState;
        use BatchEpKind::*;
        // 0=Free 1=Retry 2=Done 3=Running 4=ParseFailed 5=Free 6=Queued
        let kinds = vec![
            Free,
            Retry,
            Done,
            Busy(DlState::Running, Some(10)),
            ParseFailed,
            Free,
            Busy(DlState::Queued, None),
        ];
        let all = batch_select_all(&kinds);
        assert_eq!(all.iter().copied().collect::<Vec<_>>(), vec![0, 1, 4, 5]);
        let un = batch_select_undownloaded(&kinds);
        assert_eq!(un.iter().copied().collect::<Vec<_>>(), vec![0, 5]);
        // Shift 连选 0..=6：只把可选格（0/1/4/5）设为选中，置灰格跳过
        let mut sel = std::collections::BTreeSet::new();
        batch_range_select(&mut sel, &kinds, 0, 6);
        assert_eq!(sel.iter().copied().collect::<Vec<_>>(), vec![0, 1, 4, 5]);
        // 反向区间（锚点大于当前格）同样按集序处理，且保留已有选择
        let mut sel = std::collections::BTreeSet::from([5usize]);
        batch_range_select(&mut sel, &kinds, 4, 0);
        assert_eq!(sel.iter().copied().collect::<Vec<_>>(), vec![0, 1, 4, 5]);
    }

    #[test]
    fn batch_done_text_messages() {
        // 全成功
        assert_eq!(
            batch_done_text(12, 0, &[], false),
            "批量下载已加入 12 集（在顶栏「下载」页查看）"
        );
        // 部分失败：失败集按集序列出（0 起 → 第 N 集）
        assert_eq!(
            batch_done_text(10, 0, &[7, 4], false),
            "批量下载：已加入 10 集，2 集解析失败（第5、8集）"
        );
        // 有已存在任务追加跳过数
        assert_eq!(
            batch_done_text(10, 2, &[4], false),
            "批量下载：已加入 10 集，1 集解析失败（第5集），2 集已有任务已跳过"
        );
        assert_eq!(
            batch_done_text(10, 2, &[], false),
            "批量下载：已加入 10 集，2 集已有任务已跳过"
        );
        // 全失败
        assert_eq!(
            batch_done_text(0, 0, &[0, 1, 2], false),
            "批量下载失败：3 集地址均解析失败"
        );
        // 用户停止
        assert_eq!(batch_done_text(3, 0, &[4], true), "已停止解析（已加入 3 集）");
        // 失败集很多：只列前 6 个并加「等」
        let many: Vec<usize> = (0..8).collect();
        let s = batch_done_text(0, 0, &many, false);
        assert!(s.starts_with("批量下载失败：8 集地址均解析失败"));
        let s = batch_done_text(1, 0, &many, false);
        assert!(s.contains("8 集解析失败（第1、2、3、4、5、6等集）"), "{}", s);
        // 摘要文案
        assert_eq!(
            batch_summary_line1(3),
            "已选 3 集 · 最多同时下载 2 集，其余自动排队"
        );
        assert_eq!(batch_summary_line2(0, 0), None);
        assert_eq!(batch_summary_line2(2, 0).as_deref(), Some("含 2 集重试"));
        assert_eq!(batch_summary_line2(1, 3).as_deref(), Some("含 1 集重试 / 3 集重新解析"));
    }

    #[test]
    fn batch_popup_geometry_and_columns() {
        let full = Rect::from_min_size(Pos2::new(0.0, 48.0), Vec2::new(1280.0, 672.0));
        let card = batch_card_rect(full);
        assert_eq!(card.width(), 720.0);
        assert_eq!(card.height(), 560.0);
        assert!((card.center() - full.center()).length() < 0.01);
        // 极小可用区：卡片被夹到最小尺寸且不超出边界约束
        let small = Rect::from_min_size(Pos2::ZERO, Vec2::new(320.0, 300.0));
        let c2 = batch_card_rect(small);
        assert_eq!(c2.width(), 300.0);
        assert_eq!(c2.height(), 300.0);
        // 列数：默认 6 列；窄卡片依次 5 / 4 列
        assert_eq!(batch_grid_cols(720.0), 6);
        assert_eq!(batch_grid_cols(560.0), 5);
        assert_eq!(batch_grid_cols(460.0), 4);
        assert_eq!(batch_grid_cols(200.0), 2);
    }

    #[test]
    fn focus_tab_cycle_among_modal_buttons() {
        let mut f = Focus::new();
        f.begin("batch");
        let r = |i: usize| Rect::from_min_size(Pos2::new(i as f32 * 60.0, 100.0), Vec2::new(50.0, 28.0));
        f.push(r(0), Act::BatchDlClose);
        f.push(r(1), Act::BatchDlClick { idx: 0, shift: false });
        f.push(r(2), Act::BatchDlClick { idx: 1, shift: false });
        f.push(r(3), Act::BatchDlSelectAll);
        f.push(r(4), Act::BatchDlStart);
        let pred = |a: &Act| {
            matches!(
                a,
                Act::BatchDlClose
                    | Act::BatchDlSelectAll
                    | Act::BatchDlSelectUndownloaded
                    | Act::BatchDlClear
                    | Act::BatchDlStart
            )
        };
        // 从第一个（关闭）前进：跳过中间网格格，落到「全选」，再前进到「开始下载」，再回绕到「关闭」
        f.cur = 0;
        assert!(f.cycle(1, pred));
        assert_eq!(f.cur, 3);
        assert!(f.cycle(1, pred));
        assert_eq!(f.cur, 4);
        assert!(f.cycle(1, pred));
        assert_eq!(f.cur, 0);
        // 反向：从关闭回绕到开始下载，再到全选
        assert!(f.cycle(-1, pred));
        assert_eq!(f.cur, 4);
        assert!(f.cycle(-1, pred));
        assert_eq!(f.cur, 3);
        // 从网格格前进：落到后面的「全选」
        f.cur = 1;
        assert!(f.cycle(1, pred));
        assert_eq!(f.cur, 3);
    }

    #[test]
    fn focus_move_dir_where_stays_in_modal() {
        let mut f = Focus::new();
        f.begin("popup");
        let r = |x: f32, y: f32| Rect::from_min_size(Pos2::new(x, y), Vec2::new(50.0, 28.0));
        // 背景顶栏项（正上方）与底层详情按钮（正下方）都不属于弹窗
        f.push(r(100.0, 20.0), Act::PlayDetail);
        f.push(r(100.0, 160.0), Act::Favorite);
        // 弹窗项：网格两格 + 工具按钮
        f.push(r(100.0, 100.0), Act::BatchDlClick { idx: 0, shift: false });
        f.push(r(160.0, 100.0), Act::BatchDlSelectAll);
        let is_modal = |a: &Act| {
            matches!(
                a,
                Act::BatchDlClose
                    | Act::BatchDlClick { .. }
                    | Act::BatchDlSelectAll
                    | Act::BatchDlSelectUndownloaded
                    | Act::BatchDlClear
                    | Act::BatchDlStart
            )
        };
        f.cur = 2;
        // 弹窗内移动：上 / 下都没有弹窗项可去，不穿透到背景顶栏或底层按钮
        assert!(!f.move_dir_where(Dir::Up, &is_modal));
        assert!(!f.move_dir_where(Dir::Down, &is_modal));
        assert_eq!(f.cur, 2);
        // 弹窗内移动：右到工具按钮
        assert!(f.move_dir_where(Dir::Right, &is_modal));
        assert_eq!(f.cur, 3);
        // 对照：不过滤时同一位置按「上」会穿到背景顶栏项
        f.cur = 2;
        assert!(f.move_dir(Dir::Up));
        assert_eq!(f.cur, 0);
    }
}
