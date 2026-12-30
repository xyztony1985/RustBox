//! 播放器：解析 → 交给 libmpv 嵌入子窗口播放 → 进度轮询 → 失败/换集/换线路/换解析。

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Pos2, Rect, Rounding, Stroke, Vec2};

use super::theme;
use super::{App, Msg};
use crate::cms::PlaySource;
use crate::dlna::CastDevice;
use crate::live::LiveChannel;
use crate::mpv::{self, Mpv, MpvEvent, REASON_EOF, REASON_ERROR};
use crate::parse::{ResolveOutcome, Tried};
use crate::webview::{Engine, EnginePref};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PlayerKind {
    Vod,
    Live,
    /// 本地视频（v0.3.53）：本机文件，无剧集 / 无解析，进度记忆 / 投屏 / 小窗与点播一致
    Local,
}

impl PlayerKind {
    /// 是否是「可续播 / 可拖动进度」的按需视频（点播 + 本地视频）
    pub fn is_vod(self) -> bool {
        matches!(self, PlayerKind::Vod | PlayerKind::Local)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PlayStatus {
    Resolving,
    Starting,
    Playing,
    Failed,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PlayerBtn {
    PlayPause,
    /// 片头偏移标记（v0.3.12；v0.3.30 起移入「更多」菜单）：记录当前进度为本片片头偏移，菜单右键清除
    MarkIntro,
    /// 片尾偏移标记（v0.3.12；v0.3.30 起移入「更多」菜单）：记录距结尾秒数为本片片尾偏移，菜单右键清除
    MarkOutro,
    /// 「更多」按钮（v0.3.26；v0.3.30 悬停展开）：菜单内含「片头」「片尾」「换线路」「换解析」「广告过滤」
    More,
    Source,
    Reparse,
    /// 广告过滤开关（v0.3.45）：自动删除 m3u8 片源里插播的广告分片，默认开
    AdFilter,
    /// 「更多」菜单里的「下载本集」（v0.3.54）：把当前这一集加入后台下载
    Download,
    PrevCh,
    NextCh,
    /// 进度条点击 / 拖动后跳转到绝对秒数
    SeekTo(f64),
    /// 打开投屏面板
    Cast,
    /// 进入 / 退出全屏播放
    Fullscreen,
    /// 小窗播放：视频缩到主界面右下角继续播，主界面可照常浏览；点小窗画面回到整屏播放器
    Mini,
}

/// v0.3.48：下载速率估算器（进度条右下方「↓ 12.3 MB/s」）。
/// 采样照常跟随轮询（约 120ms 一次），但界面读数每 `REFRESH` 秒才刷新一次（1Hz，数字不跳动）：
/// 每次刷新取最近 `WINDOW` 秒的时间加权滑动平均（既过滤瞬时抖动，又能在下载停止 / 缓存填满后
/// 一两个刷新周期内干脆回落到 0，不拖长长的假速率尾巴）。
/// mpv 直接推 `cache-speed` 瞬时样本；只有累计量的来源（投屏中继已转出字节）用 `sample_total`
/// 取相邻两次的增量 ÷ 时间差。从未收到过样本时 `known() == false`，界面不显示速率
/// （本地文件 / WebView2 直连 mp4 等无法测量的情况）。
#[derive(Clone, Debug, Default)]
pub(crate) struct RateTracker {
    /// (采样时刻, 从该时刻起生效的速率 字节/秒)，按时间升序，只保留最近 WINDOW 秒左右
    samples: VecDeque<(Instant, f64)>,
    /// 界面显示用的速率（字节/秒）：每 REFRESH 秒按 WINDOW 秒窗口平均刷新一次
    shown: f64,
    /// 上次刷新界面读数的时刻
    shown_at: Option<Instant>,
    known: bool,
    /// 累计量来源：上一次的（累计字节, 时刻）
    prev_total: Option<(f64, Instant)>,
}

impl RateTracker {
    /// 滑动平均窗口长度（秒）
    const WINDOW: f64 = 1.0;
    /// 界面读数刷新周期（秒）：每秒只更新一次
    const REFRESH: f64 = 1.0;

    /// 推入瞬时速率样本（字节/秒）；非法 / 负值按 0（空闲）处理
    pub(crate) fn sample(&mut self, bps: f64, now: Instant) {
        let s = if bps.is_finite() && bps > 0.0 {
            bps.min(1.0e12)
        } else {
            0.0
        };
        self.known = true;
        // 同一时刻重复推入（多帧同一瞬间）：覆盖最后一个样本
        if let Some(last) = self.samples.back_mut() {
            if last.0 == now {
                last.1 = s;
                self.maybe_refresh(now);
                return;
            }
        }
        self.samples.push_back((now, s));
        // 丢弃窗口外的旧样本：保留「窗口左缘之前最后一个样本」作为锚点（窗口左端到下一个样本之间
        // 仍按它的速率计），其余早于窗口左缘的丢弃
        while self.samples.len() >= 2 {
            let second = self.samples[1].0;
            if now.saturating_duration_since(second).as_secs_f64() > Self::WINDOW {
                self.samples.pop_front();
            } else {
                break;
            }
        }
        self.maybe_refresh(now);
    }

    /// 到达刷新周期（距上次刷新 ≥ 1 秒，或还没刷新过）才更新界面读数
    fn maybe_refresh(&mut self, now: Instant) {
        let due = self
            .shown_at
            .map(|t| now.saturating_duration_since(t).as_secs_f64() >= Self::REFRESH)
            .unwrap_or(true);
        if due {
            self.shown = self.window_rate(now);
            self.shown_at = Some(now);
        }
    }

    /// 推入累计量样本（字节，单调递增）：按相邻两次增量 ÷ 时间差得到速率样本。
    /// 累计量回退（换会话 / 重转）时清零重算；间隔过短（< 50ms）忽略，避免除出尖峰。
    pub(crate) fn sample_total(&mut self, total: f64, now: Instant) {
        if !total.is_finite() || total < 0.0 {
            return;
        }
        match self.prev_total {
            None => {
                // 首次只记基线：起算需要两个点
                self.prev_total = Some((total, now));
                self.known = true;
            }
            Some((prev, t)) => {
                let dt = now.saturating_duration_since(t).as_secs_f64();
                if dt < 0.05 {
                    return;
                }
                let delta = total - prev;
                self.prev_total = Some((total, now));
                if delta < 0.0 {
                    // 累计量重置：清空窗口立即归零
                    self.samples.clear();
                    self.samples.push_back((now, 0.0));
                    self.shown = 0.0;
                    self.shown_at = Some(now);
                } else {
                    self.sample(delta / dt, now);
                }
            }
        }
    }

    /// 最近 WINDOW 秒（或自首个样本以来，若不足 WINDOW 秒）的时间加权平均速率
    fn window_rate(&self, now: Instant) -> f64 {
        let Some(&(t0, _)) = self.samples.front() else {
            return 0.0;
        };
        let win_start = now
            .checked_sub(Duration::from_secs_f64(Self::WINDOW))
            .unwrap_or(t0);
        let start = if t0 > win_start { t0 } else { win_start };
        let span = now.saturating_duration_since(start).as_secs_f64();
        if span <= 1e-6 {
            // 只有一个刚推入的样本：直接采用其速率
            return self.samples.back().map(|x| x.1).unwrap_or(0.0);
        }
        let mut acc = 0.0;
        let n = self.samples.len();
        for i in 0..n {
            let (ts, rate) = self.samples[i];
            let te = if i + 1 < n { self.samples[i + 1].0 } else { now };
            let a = if ts > start { ts } else { start };
            let b = if te < now { te } else { now };
            if b > a {
                acc += rate * b.saturating_duration_since(a).as_secs_f64();
            }
        }
        (acc / span).max(0.0)
    }

    /// 界面显示的速率（字节/秒；每秒刷新一次，未知 / 空闲为 0）
    pub(crate) fn bps(&self) -> f64 {
        self.shown
    }

    /// 是否收到过样本（false = 该来源无法测量，不显示速率）
    pub(crate) fn known(&self) -> bool {
        self.known
    }
}

pub struct PlayerState {
    pub kind: PlayerKind,
    pub title: String,
    pub site_key: String,
    pub site_name: String,
    pub poster: String,
    // 点播
    pub detail_id: String,
    pub sources: Vec<PlaySource>,
    pub src_idx: usize,
    pub ep_idx: usize,
    pub parse_force: Option<usize>,
    pub raw_url: String,
    pub resolved: String,
    pub via: String,
    pub seq: u64,
    // 直播
    pub live_group: usize,
    pub live_ch: usize,
    pub live_channels: Vec<LiveChannel>,
    // 当前文件的请求头
    pub ua: String,
    pub referer: String,
    // 运行状态
    pub status: PlayStatus,
    pub err: String,
    pub tried: Vec<Tried>,
    pub time: f64,
    pub dur: f64,
    /// v0.3.25：已缓冲 / 已提前缓存到的绝对位置（秒，片源时间）：mpv 的 time-pos + demuxer-cache-time、
    /// WebView2 的 buffered 末尾、投屏中继的已转出末尾（start_ms + out_ms）/ 1000；<= time 表示无可见缓冲
    pub buf_end: f64,
    /// v0.3.48：下载速率估算（进度条右下方显示；mpv `cache-speed` / 投屏中继已转出字节）
    pub speed: RateTracker,
    pub paused: bool,
    /// 小窗播放（画中画）：视频缩到主界面右下角继续播、主界面可照常浏览；点小窗回整屏播放器
    pub mini: bool,
    pub btn_focus: bool,
    pub btn_idx: usize,
    pub volume: f64,
    pub started: Instant,
    // ── 选集浮窗（v0.3.10）
    /// 点击「选集」后固定展开（鼠标移开也不收起，直到再点 / Esc / 点空白处 / 选了剧集）
    pub ep_pinned: bool,
    /// 悬停展开状态：指针在按钮或浮窗上时不断续期；过期即自动收起
    pub ep_hover_until: Option<Instant>,
    /// 刚关闭浮窗后抑制「指针还在按钮上就立刻又被悬停展开」，指针离开按钮即解除
    pub ep_hover_off: bool,
    /// 下一帧把光标所在剧集滚入网格视野（打开浮窗 / 键盘移动 / 切集后）
    pub ep_reveal: bool,
    /// 网格滚动偏移（像素）
    pub ep_scroll: f32,
    /// 浮窗内的键盘光标（方向键移动，Enter 切换）
    pub ep_cursor: usize,
    /// 键盘光标环是否可见（方向键 / 键盘打开后为 true，鼠标悬停剧集后为 false）
    pub ep_kbd: bool,
    // ── 自动跳过片头片尾（v0.3.11）
    /// 本集是否已经自动跳过片头（每集只自动跳一次；用户手动拖回片头也不会重复跳）
    pub skip_intro_done: bool,
    /// 本集是否已经自动跳过片尾（触发切下一集 / 重新加载本集时复位）
    pub skip_outro_done: bool,
    // ── 播放进度记忆（v0.3.14）
    /// 当前正在播放的这一集的进度记录键（`site|id|集序号`）；直播 / 无影片标识时为 None
    pub resume_key: Option<String>,
    /// 加载完成后要跳到的上次播放位置（秒）：`start_current` 从进度记录里取出，FileLoaded 时执行一次
    pub resume_to: Option<f64>,
    /// 最近一次把进度写盘的时刻（播放中每 5 秒自动保存一次）
    pub progress_saved_at: Instant,
    // ── 视频信息面板（v0.3.14）
    /// 从 mpv 读到的媒体信息（编码 / 分辨率 / 帧率 / 码率等），播放开始时清空
    pub info: MediaInfo,
    /// 本次加载是否已经读到过媒体信息
    pub info_probed: bool,
    /// 上次刷新媒体信息的时刻（播放中低频刷新，编码等属性在 FileLoaded 后才陆续可用）
    pub info_at: Option<Instant>,
    /// 鼠标悬停在「i」图标或信息卡片上时续期；过期即收起
    pub info_hover_until: Option<Instant>,
    // ── 画面点击暂停 / 播放（v0.3.18）
    /// 上一帧鼠标左键是否按下（用于轮询系统按键做边沿检测）
    pub video_click_down: bool,
    // ── 「更多」菜单（v0.3.26；v0.3.30 悬停展开、片头 / 片尾移入其中）
    /// 菜单是否固定展开（点击「更多」/ 键盘 Enter 固定；鼠标悬停展开不计入这里）
    pub more_open: bool,
    /// 悬停展开状态：指针在「更多」按钮或菜单上时不断续期；过期即自动收起
    pub more_hover_until: Option<Instant>,
    /// 刚收起菜单后抑制「指针还在按钮上就立刻又被悬停展开」，指针离开按钮即解除
    pub more_hover_off: bool,
    /// 键盘在菜单内的光标行
    pub more_idx: usize,
    // ── 底部控制条浮窗（v0.3.61）
    /// 正在按住 / 拖动进度条时的预览比例（0..1，`None` = 未按住）；松开时提交跳转
    pub seek_frac: Option<f32>,
    /// 控制条浮窗当前不透明度（0..1；控制条显隐时在 0 与 1 之间淡入淡出）
    pub ctrl_alpha: f32,
    /// 上次步进 `ctrl_alpha` 的时刻（淡入淡出用）
    pub ctrl_alpha_at: Instant,
}

/// 当前播放媒体的技术信息（v0.3.14 信息面板）：全部来自 mpv 属性，播放器不自己探测。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaInfo {
    /// 视频编码全称（如 `H264 / AVC / MPEG-4 AVC`）
    pub video_codec: String,
    /// 视频编码短名（如 `h264`）
    pub video_format: String,
    /// 音频编码全称（如 `AAC (LC)`）
    pub audio_codec: String,
    /// 视频宽 / 高（像素；0 = 未知）
    pub width: i64,
    pub height: i64,
    /// 帧率（fps；0 = 未知）
    pub fps: f64,
    /// 硬件解码器名（`no` = 软解）
    pub hwdec: String,
    /// 视频 / 音频码率（bps；0 = 未知）
    pub video_bitrate: f64,
    pub audio_bitrate: f64,
    /// 音频采样率（Hz）与声道数（0 = 未知）
    pub sample_rate: i64,
    pub channels: i64,
}

// ───────────────────────────── 窗口 / mpv ─────────────────────────────

/// 取得主窗口句柄、创建承载 mpv 画面的子窗口（只执行一次）。
pub fn bind_native(app: &mut App, frame: &eframe::Frame) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(h) = frame.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(w) = h.as_raw() else {
        return;
    };
    let hwnd = w.hwnd.get() as isize;
    app.main_hwnd = Some(hwnd);
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::HWND;
        let parent = hwnd as HWND;
        crate::win::ensure_clip_children(parent);
        // 标题栏左上角 + 任务栏图标 = exe 内嵌图标（按系统尺寸取 16 / 32px 档，和 exe 图标一致）
        crate::win::ensure_window_icon(parent);
        if let Some(child) = crate::win::create_video_child(parent) {
            app.video_hwnd = Some(child as isize);
        }
    }
}

fn ensure_mpv(app: &mut App) -> Result<(), String> {
    if app.mpv.is_some() {
        return Ok(());
    }
    let Some(hwnd) = app.video_hwnd else {
        return Err("视频窗口尚未就绪，请稍后重试".to_string());
    };
    let m = Mpv::new(hwnd, "")?;
    let arc = Arc::new(m);
    let tx = app.tx.clone();
    mpv::spawn_event_thread(arc.clone(), move |ev| {
        let _ = tx.send(Msg::Mpv(ev));
    });
    app.mpv = Some(arc);
    Ok(())
}

fn ensure_webview(app: &mut App) -> Result<(), String> {
    if app.webview.is_some() {
        return Ok(());
    }
    let Some(hwnd) = app.main_hwnd else {
        return Err("主窗口尚未就绪，请稍后重试".to_string());
    };
    let state = app.state.clone();
    let data_dir = app.state.data_dir.clone();
    let eng = crate::webview::WebEngine::create(&app.rt, state, hwnd, &data_dir)?;
    app.webview = Some(eng);
    Ok(())
}

/// 本地视频（v0.3.53）：WebView2（Chromium）能直接播放的本地容器扩展名。
/// 其余常见本地格式（mkv / avi / ts / rmvb …）在 mpv 可用时自动改用 mpv 引擎。
pub(crate) fn local_prefers_mpv(path: &str) -> bool {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    !matches!(ext.as_str(), "mp4" | "m4v" | "mov" | "webm")
}

/// 起播一个片源（v0.3.22）：按引擎偏好选择 WebView2 或 MPV。
/// 偏好「自动」时系统装了 WebView2 Runtime 就用 WebView2，否则回退 MPV（libmpv-2.dll）。
fn load_media(app: &mut App, url: &str, ua: &str, referer: &str) -> Result<(), String> {
    let pref = EnginePref::parse(&app.native.engine);
    let wv_ok = crate::webview::webview2_installed();
    let mpv_ok = Mpv::find_dll().is_some();
    let mut engine = crate::webview::resolve_engine(pref, wv_ok, mpv_ok)?;
    let is_remote = url.starts_with("http://") || url.starts_with("https://");
    // 本地视频（v0.3.53）：WebView2 播不了的容器（mkv / avi / ts …）自动改用 mpv（若可用）
    if !is_remote && engine == Engine::WebView2 && mpv_ok && local_prefers_mpv(url) {
        engine = Engine::Mpv;
    }
    let vol = app.player.as_ref().map(|p| p.volume).unwrap_or(100.0);
    match engine {
        Engine::WebView2 => {
            ensure_webview(app)?;
            // 本地视频（v0.3.53）：登记文件令牌，经本机文件服务 http://127.0.0.1:<端口>/local/<令牌> 播放
            let load_url = if is_remote {
                url.to_string()
            } else {
                let token = crate::server::local_register(&app.state, std::path::Path::new(url));
                let port = crate::webview::ensure_local_server(&app.rt, app.state.clone())?;
                format!("http://127.0.0.1:{}/local/{}", port, token)
            };
            if let Some(w) = app.webview.as_mut() {
                w.load(&load_url, ua, referer, vol);
            }
            app.engine_active = Some(Engine::WebView2);
        }
        Engine::Mpv => {
            ensure_mpv(app)?;
            // v0.3.45：mpv 引擎改走本机播放代理（与 WebView2 一致），m3u8 才会经过广告过滤。
            // 本机服务（127.0.0.1 随机端口）按需启动，与 WebView2 共用同一个实例。
            let target = if crate::adfilter::enabled() && (url.starts_with("http://") || url.starts_with("https://")) {
                let ref_opt = {
                    let r = referer.trim();
                    if r.is_empty() {
                        None
                    } else {
                        Some(r)
                    }
                };
                let ua_opt = {
                    let u = ua.trim();
                    if u.is_empty() {
                        None
                    } else {
                        Some(u)
                    }
                };
                match crate::webview::ensure_local_server(&app.rt, app.state.clone()) {
                    Ok(port) => format!(
                        "http://127.0.0.1:{}{}",
                        port,
                        crate::proxy::build_proxy_url(url, ref_opt, ua_opt)
                    ),
                    Err(_) => url.to_string(),
                }
            } else {
                url.to_string()
            };
            if let Some(m) = &app.mpv {
                m.set_prop("volume", &format!("{:.0}", vol));
                m.loadfile(&target, ua, referer);
            }
            app.engine_active = Some(Engine::Mpv);
        }
    }
    Ok(())
}

pub fn hide_video(app: &mut App) {
    if app.video_visible {
        if let Some(h) = app.video_hwnd {
            #[cfg(windows)]
            crate::win::show_child(h as windows_sys::Win32::Foundation::HWND, false);
        }
    }
    app.video_visible = false;
    // WebView2 播放画面（子窗口盖在主窗口上）：同样在关闭 / 切走时隐藏
    if let Some(w) = app.webview.as_mut() {
        w.set_visible(false);
    }
}

// ───────────────────────────── 播放入口 ─────────────────────────────

/// 从详情页当前选中的线路 / 剧集开始播放。
pub fn play_from_detail(app: &mut App) {
    let Some(d) = app.detail.clone() else { return };
    let Some(data) = d.data.clone() else { return };
    if data.sources.is_empty() {
        app.toast("该影片没有可播放线路");
        return;
    }
    let src_idx = d.src_idx.min(data.sources.len() - 1);
    let eps_len = data.sources[src_idx].episodes.len();
    if eps_len == 0 {
        app.toast("该线路没有剧集");
        return;
    }
    let ep_idx = d.ep_idx.min(eps_len - 1);
    if let Some(cur) = app.detail.as_mut() {
        cur.src_idx = src_idx;
        cur.ep_idx = ep_idx;
    }
    let referer = app
        .sites
        .iter()
        .find(|s| s.key == d.site_key)
        .map(|s| crate::util::origin_of(&s.api))
        .unwrap_or_default();
    let volume = app.native.volume;
    app.player = Some(PlayerState {
        kind: PlayerKind::Vod,
        title: data.name.clone(),
        site_key: d.site_key.clone(),
        site_name: d.site_name.clone(),
        poster: data.pic.clone(),
        detail_id: d.id.clone(),
        sources: data.sources.clone(),
        src_idx,
        ep_idx,
        parse_force: None,
        raw_url: String::new(),
        resolved: String::new(),
        via: String::new(),
        seq: 0,
        live_group: 0,
        live_ch: 0,
        live_channels: Vec::new(),
        ua: String::new(),
        referer,
        status: PlayStatus::Resolving,
        err: String::new(),
        tried: Vec::new(),
        time: 0.0,
        dur: 0.0,
        buf_end: 0.0,
        speed: RateTracker::default(),
        paused: false,
        mini: false,
        btn_focus: false,
        btn_idx: 0,
        volume,
        started: Instant::now(),
        ep_pinned: false,
        ep_hover_until: None,
        ep_hover_off: false,
        ep_reveal: false,
        ep_scroll: 0.0,
        ep_cursor: ep_idx,
        ep_kbd: false,
        skip_intro_done: false,
        skip_outro_done: false,
        resume_key: None,
        resume_to: None,
        progress_saved_at: Instant::now(),
        info: MediaInfo::default(),
        info_probed: false,
        info_at: None,
        info_hover_until: None,
        video_click_down: true, // 初始视为已按下：进入播放器的那一下点击不切暂停
        more_open: false,
        more_hover_until: None,
        more_hover_off: false,
        more_idx: 0,
        seek_frac: None,
        ctrl_alpha: 1.0,
        ctrl_alpha_at: Instant::now(),
    });
    start_current(app);
}

/// 从直播页播放某个频道。
pub fn play_live(app: &mut App, g: usize, c: usize) {
    let Some(group) = app.live.groups.get(g) else { return };
    let Some(ch) = group.channels.get(c) else { return };
    if ch.url.trim().is_empty() {
        app.toast("该频道没有播放地址");
        return;
    }
    let volume = app.native.volume;
    app.player = Some(PlayerState {
        kind: PlayerKind::Live,
        title: ch.name.clone(),
        site_key: String::new(),
        site_name: String::new(),
        poster: ch.logo.clone(),
        detail_id: String::new(),
        sources: Vec::new(),
        src_idx: 0,
        ep_idx: 0,
        parse_force: None,
        raw_url: ch.url.clone(),
        resolved: ch.url.clone(),
        via: "直播".to_string(),
        seq: 0,
        live_group: g,
        live_ch: c,
        live_channels: group.channels.clone(),
        ua: ch.ua.clone(),
        referer: ch.referer.clone(),
        status: PlayStatus::Starting,
        err: String::new(),
        tried: Vec::new(),
        time: 0.0,
        dur: 0.0,
        buf_end: 0.0,
        speed: RateTracker::default(),
        paused: false,
        mini: false,
        btn_focus: false,
        btn_idx: 1,
        volume,
        started: Instant::now(),
        ep_pinned: false,
        ep_hover_until: None,
        ep_hover_off: false,
        ep_reveal: false,
        ep_scroll: 0.0,
        ep_cursor: 0,
        ep_kbd: false,
        skip_intro_done: false,
        skip_outro_done: false,
        resume_key: None,
        resume_to: None,
        progress_saved_at: Instant::now(),
        info: MediaInfo::default(),
        info_probed: false,
        info_at: None,
        info_hover_until: None,
        video_click_down: true, // 初始视为已按下：进入播放器的那一下点击不切暂停
        more_open: false,
        more_hover_until: None,
        more_hover_off: false,
        more_idx: 0,
        seek_frac: None,
        ctrl_alpha: 1.0,
        ctrl_alpha_at: Instant::now(),
    });
    start_current(app);
}

/// 播放本机视频文件（v0.3.53）：「本地」页点击条目即调用，复用同一播放器
/// （进度记忆 / 投屏 / 小窗 / 全屏 / 视频信息卡片）。
pub fn play_local(app: &mut App, path: &str) {
    let p = std::path::Path::new(path);
    let ok = std::fs::metadata(p).map(|m| m.is_file()).unwrap_or(false);
    if !ok {
        app.toast("视频文件不存在或无法读取");
        return;
    }
    let name = crate::local::file_name_of(p);
    let key = crate::local::resume_key(path);
    let volume = app.native.volume;
    app.player = Some(PlayerState {
        kind: PlayerKind::Local,
        title: name,
        site_key: String::new(),
        site_name: String::new(),
        poster: String::new(),
        detail_id: String::new(),
        sources: Vec::new(),
        src_idx: 0,
        ep_idx: 0,
        parse_force: None,
        raw_url: path.to_string(),
        resolved: path.to_string(),
        via: "本地".to_string(),
        seq: 0,
        live_group: 0,
        live_ch: 0,
        live_channels: Vec::new(),
        ua: String::new(),
        referer: String::new(),
        status: PlayStatus::Starting,
        err: String::new(),
        tried: Vec::new(),
        time: 0.0,
        dur: 0.0,
        buf_end: 0.0,
        speed: RateTracker::default(),
        paused: false,
        mini: false,
        btn_focus: false,
        btn_idx: 0,
        volume,
        started: Instant::now(),
        ep_pinned: false,
        ep_hover_until: None,
        ep_hover_off: false,
        ep_reveal: false,
        ep_scroll: 0.0,
        ep_cursor: 0,
        ep_kbd: false,
        skip_intro_done: false,
        skip_outro_done: false,
        resume_key: Some(key),
        resume_to: None,
        progress_saved_at: Instant::now(),
        info: MediaInfo::default(),
        info_probed: false,
        info_at: None,
        info_hover_until: None,
        video_click_down: true, // 初始视为已按下：进入播放器的那一下点击不切暂停
        more_open: false,
        more_hover_until: None,
        more_hover_off: false,
        more_idx: 0,
        seek_frac: None,
        ctrl_alpha: 1.0,
        ctrl_alpha_at: Instant::now(),
    });
    start_current(app);
}

// ───────────────────────────── 播放进度记忆（v0.3.14） ─────────────────────────────

/// 一次进度记录的判定（纯函数，便于单测）：由当前播放位置与总时长决定 记下 / 清除 / 不动。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PosAct {
    /// 开头 3 秒内（还没开始看）或非法数值：保留原有记录不动
    Skip,
    /// 已播到结尾 3 秒内：清掉该集记录（下次从头播）
    Clear,
    /// 记下该位置（秒，四舍五入到 0.1 秒）
    Save(f64),
}

pub(crate) fn pos_action(pos: f64, dur: f64) -> PosAct {
    if !pos.is_finite() || pos < 0.0 {
        return PosAct::Skip;
    }
    if pos < 3.0 {
        return PosAct::Skip;
    }
    if dur.is_finite() && dur > 0.0 && dur - pos <= 3.0 {
        return PosAct::Clear;
    }
    PosAct::Save((pos * 10.0).round() / 10.0)
}

/// 进度记录上限（不同影片 / 集数很多时只保留最近更新的这么多条）
const RESUME_CAP: usize = 300;

fn clear_resume_entry(app: &mut App, key: &str) -> bool {
    if app.native.resume.remove(key).is_some() {
        app.save_native();
        true
    } else {
        false
    }
}

/// 记下 / 清除当前这一集的播放进度。
/// - `completed = true`：这一集已播完（EOF / 自动跳过片尾切下一集），直接删掉该集记录
/// - `notify = true`：本次确实写入了进度时弹 toast（退出播放时用）
pub(crate) fn save_progress(app: &mut App, completed: bool, notify: bool) -> Option<f64> {
    let (key, pos, dur, allowed) = {
        let p = app.player.as_ref()?;
        if !p.kind.is_vod() {
            return None;
        }
        let key = p.resume_key.clone()?;
        let casting_compat = app.cast.active.is_some() && app.cast.compat;
        let allowed = matches!(p.status, PlayStatus::Playing) || casting_compat;
        // 兼容投屏中 p.time 是中继已转出的媒体时间（本地片源/快网络下一瞬间就跑完），
        // 不能当作「看到了哪里」；改用电视实际播放位置的估算值（中继起点 + 电视连上后经过的时间）
        let pos = if casting_compat { app.cast_watch_pos() } else { p.time };
        (key, pos, p.dur, allowed)
    };
    if completed {
        clear_resume_entry(app, &key);
        return None;
    }
    if !allowed {
        return None;
    }
    match pos_action(pos, dur) {
        PosAct::Skip => None,
        PosAct::Clear => {
            clear_resume_entry(app, &key);
            None
        }
        PosAct::Save(sec) => {
            let ts = crate::util::now_ts();
            app.native.resume.insert(
                key,
                super::ResumePos {
                    pos: sec,
                    dur: if dur.is_finite() && dur > 0.0 { (dur * 10.0).round() / 10.0 } else { 0.0 },
                    ts,
                },
            );
            if app.native.resume.len() > RESUME_CAP {
                let mut items: Vec<(String, u64)> = app
                    .native
                    .resume
                    .iter()
                    .map(|(k, v)| (k.clone(), v.ts))
                    .collect();
                items.sort_by_key(|(_, t)| *t);
                let drop_n = items.len() - RESUME_CAP;
                for (k, _) in items.into_iter().take(drop_n) {
                    app.native.resume.remove(&k);
                }
            }
            app.save_native();
            if notify {
                app.toast(format!("已记住播放进度 {}", fmt_mark_time(sec)));
            }
            Some(sec)
        }
    }
}

/// 静默记下当前进度（投屏开始 / 断开前调用，不弹 toast）。
pub fn save_progress_quiet(app: &mut App) {
    save_progress(app, false, false);
}

/// 播放当前 player 里选中的那一集 / 那个频道。
pub fn start_current(app: &mut App) {
    // 先把要播放的地址与上下文取出来，避免长借用
    enum Job {
        Vod {
            seq: u64,
            url: String,
            parses: Vec<crate::config::ParseRule>,
            force: Option<usize>,
        },
        Live {
            url: String,
            ua: String,
            referer: String,
        },
        /// 本地视频（v0.3.53）：直接加载本机文件
        Local {
            path: String,
        },
        None,
    }
    let job = {
        // 换集 / 换线路 / 换解析 / 断开投屏后重新起播前：先记下上一段播放的进度
        // （仍是同一集时随后会读回来续播；换集时写的是上一集自己的键）
        save_progress(app, false, false);
        let resume_key = app.player.as_ref().and_then(|p| match p.kind {
            PlayerKind::Vod => super::resume_key_for(&p.site_key, &p.detail_id, p.ep_idx),
            PlayerKind::Local => p.resume_key.clone(),
            PlayerKind::Live => None,
        });
        let resume_to = resume_key.as_ref().and_then(|k| {
            app.native
                .resume
                .get(k)
                .map(|r| r.pos)
                .filter(|pos| pos.is_finite() && *pos >= 1.0)
        });
        let Some(p) = app.player.as_mut() else { return };
        p.seq += 1;
        p.err.clear();
        p.tried.clear();
        p.time = 0.0;
        p.dur = 0.0;
        p.buf_end = 0.0;
        p.speed = RateTracker::default();
        p.paused = false;
        p.via.clear();
        p.resolved.clear();
        // 新的一集：允许重新自动跳片头 / 片尾（v0.3.11）
        p.skip_intro_done = false;
        p.skip_outro_done = false;
        // 播放进度（v0.3.14）：本集上次停下的位置在文件加载完成后跳回
        p.resume_key = resume_key;
        p.resume_to = resume_to;
        p.progress_saved_at = Instant::now();
        // 新媒体：技术信息重新探测（v0.3.14 信息面板）
        p.info = MediaInfo::default();
        p.info_probed = false;
        p.info_at = None;
        p.info_hover_until = None;
        match p.kind {
            PlayerKind::Live => {
                let url = p.live_channels.get(p.live_ch).map(|c| c.url.clone()).unwrap_or_default();
                p.raw_url = url.clone();
                p.resolved = url.clone();
                p.status = PlayStatus::Starting;
                let ua = p.ua.clone();
                let referer = p.referer.clone();
                Job::Live { url, ua, referer }
            }
            PlayerKind::Vod => {
                let url = p
                    .sources
                    .get(p.src_idx)
                    .and_then(|s| s.episodes.get(p.ep_idx))
                    .map(|e| e.url.clone())
                    .unwrap_or_default();
                p.raw_url = url.clone();
                p.status = PlayStatus::Resolving;
                let seq = p.seq;
                let force = p.parse_force;
                let parses = app.state.config().parses.clone();
                Job::Vod {
                    seq,
                    url,
                    parses,
                    force,
                }
            }
            PlayerKind::Local => {
                // 本地视频：路径保存在 raw_url（resolved 上面已清空，这里重新填回）
                let path = p.raw_url.clone();
                p.resolved = path.clone();
                p.status = PlayStatus::Starting;
                Job::Local { path }
            }
        }
    };

    match job {
        Job::None => {}
        Job::Live { url, ua, referer } => {
            if url.trim().is_empty() {
                if let Some(p) = app.player.as_mut() {
                    p.status = PlayStatus::Failed;
                    p.err = "该频道没有播放地址".to_string();
                }
                return;
            }
            if app.cast.active.is_some() {
                // 正在投屏：直播地址直接交给电视播放，本机不再加载
                if let Some(p) = app.player.as_mut() {
                    p.status = PlayStatus::Playing;
                    p.time = 0.0;
                    p.dur = 0.0;
                    p.buf_end = 0.0;
                }
                let title = app.player.as_ref().map(|p| p.title.clone()).unwrap_or_default();
                app.cast_play_remote(&url, &title);
            } else if let Err(e) = load_media(app, &url, &ua, &referer) {
                if let Some(p) = app.player.as_mut() {
                    p.status = PlayStatus::Failed;
                    p.err = e;
                }
            }
        }
        Job::Vod {
            seq,
            url,
            parses,
            force,
        } => {
            if url.trim().is_empty() {
                if let Some(p) = app.player.as_mut() {
                    p.status = PlayStatus::Failed;
                    p.err = "该剧集没有播放地址".to_string();
                }
                return;
            }
            let http = app.state.http.clone();
            let tx = app.tx.clone();
            app.rt.spawn(async move {
                let out = crate::parse::resolve(&http, &url, &parses, force).await;
                let _ = tx.send(Msg::Resolved { seq, out });
            });
        }
        Job::Local { path } => {
            if path.trim().is_empty() {
                if let Some(p) = app.player.as_mut() {
                    p.status = PlayStatus::Failed;
                    p.err = "本地视频路径为空".to_string();
                }
                return;
            }
            if app.cast.active.is_some() {
                // 正在投屏：本地文件交给投屏（普通模式转成局域网文件地址 / 兼容模式走中继），本机不再加载
                if let Some(p) = app.player.as_mut() {
                    p.status = PlayStatus::Playing;
                    p.time = 0.0;
                    p.dur = 0.0;
                    p.buf_end = 0.0;
                }
                let title = app.player.as_ref().map(|p| p.title.clone()).unwrap_or_default();
                app.cast_play_remote(&path, &title);
            } else if let Err(e) = load_media(app, &path, "", "") {
                if let Some(p) = app.player.as_mut() {
                    p.status = PlayStatus::Failed;
                    p.err = e;
                }
            }
        }
    }

    // 记录观看历史
    if let Some(p) = app.player.as_ref() {
        if p.kind == PlayerKind::Vod && !p.detail_id.is_empty() {
            let (site_key, id, title, poster, ep, src) = (
                p.site_key.clone(),
                p.detail_id.clone(),
                p.title.clone(),
                p.poster.clone(),
                p.ep_idx,
                p.src_idx,
            );
            app.touch_history(&site_key, &id, &title, &poster, ep, src);
        }
    }
}

pub fn on_resolved(app: &mut App, seq: u64, out: ResolveOutcome) {
    let load = {
        let Some(p) = app.player.as_mut() else { return };
        if p.seq != seq {
            return;
        }
        if !out.ok {
            p.status = PlayStatus::Failed;
            p.err = if out.error.is_empty() {
                "解析失败".to_string()
            } else {
                out.error.clone()
            };
            p.tried = out.tried.clone();
            return;
        }
        p.resolved = out.raw_url.clone();
        p.via = out.via.clone();
        if app.cast.active.is_some() {
            // 正在投屏：解析出的地址直接交给电视播放，本机不再加载
            p.status = PlayStatus::Playing;
            p.time = 0.0;
            p.dur = 0.0;
            p.buf_end = 0.0;
            p.paused = false;
            None
        } else {
            p.status = PlayStatus::Starting;
            Some((p.resolved.clone(), p.ua.clone(), p.referer.clone()))
        }
    };
    match load {
        Some((url, ua, referer)) => {
            if let Err(e) = load_media(app, &url, &ua, &referer) {
                if let Some(p) = app.player.as_mut() {
                    p.status = PlayStatus::Failed;
                    p.err = e;
                }
            }
        }
        None => {
            if app.cast.active.is_some() {
                let title = app.player.as_ref().map(|p| p.title.clone()).unwrap_or_default();
                let url = out.raw_url.clone();
                app.cast_play_remote(&url, &title);
            }
        }
    }
}

pub fn on_mpv_event(app: &mut App, ev: MpvEvent) {
    match ev {
        MpvEvent::FileLoaded => {
            let mut resume: Option<f64> = None;
            if let Some(p) = app.player.as_mut() {
                if matches!(p.status, PlayStatus::Starting) {
                    p.status = PlayStatus::Playing;
                }
                // 文件加载完成：切到上次退出时的播放位置（v0.3.14），只执行一次
                if p.kind.is_vod() && matches!(p.status, PlayStatus::Playing) {
                    if let Some(sec) = p.resume_to.take() {
                        p.time = sec;
                        resume = Some(sec);
                    }
                    // 新媒体：重新读一次技术信息（分辨率 / 编码等此时才就绪）
                    p.info_probed = false;
                }
            }
            if let Some(sec) = resume {
                if let Some(m) = &app.mpv {
                    let _ = m.command(&["seek", &format!("{:.3}", sec), "absolute"]);
                }
                // 已经回到片头之后：本集不再自动跳片头
                let intro = app
                    .player
                    .as_ref()
                    .and_then(skip_mark_key)
                    .and_then(|k| app.native.skip_marks.get(&k))
                    .and_then(|m| m.intro);
                if let Some(p) = app.player.as_mut() {
                    if let Some(i) = intro {
                        if sec >= i {
                            p.skip_intro_done = true;
                        }
                    }
                }
                app.toast(format!("已回到上次播放位置 {}", fmt_mark_time(sec)));
            }
        }
        MpvEvent::EndFile {
            reason,
            error,
            error_text,
        } => {
            // STOP(2) / QUIT(3) 是我们主动切集或关闭造成的，忽略
            if reason == 2 || reason == 3 {
                return;
            }
            let mut auto_next = false;
            let mut eof_finished = false;
            {
                let Some(p) = app.player.as_mut() else { return };
                if matches!(p.status, PlayStatus::Resolving) {
                    return;
                }
                if error != 0 || reason == REASON_ERROR {
                    p.status = PlayStatus::Failed;
                    p.err = if error_text.is_empty() {
                        "播放失败（可能是地址失效或有防盗链）".to_string()
                    } else {
                        format!("播放失败：{}", error_text)
                    };
                } else if reason == REASON_EOF && p.kind.is_vod() {
                    let n = p
                        .sources
                        .get(p.src_idx)
                        .map(|s| s.episodes.len())
                        .unwrap_or(0);
                    auto_next = p.ep_idx + 1 < n;
                    eof_finished = true;
                }
            }
            if eof_finished {
                // 这一集已播完：删掉它的进度记录（下次从该集开头播），再自动连播下一集
                save_progress(app, true, false);
                if let Some(p) = app.player.as_mut() {
                    p.resume_key = None;
                }
            }
            if auto_next {
                advance_next_episode(app);
            }
        }
        MpvEvent::Shutdown => {}
    }
}

/// WebView2 播放页回传的事件（v0.3.22）：语义与 `on_mpv_event` 对齐——
/// 加载完成（续播 / 进入 Playing）、进度与时长同步、暂停状态、播完自动连播下一集、出错置为失败。
pub fn on_webview_msg(app: &mut App, raw: &str) {
    tracing::debug!("webview: 事件 {}", raw);
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else { return };
    let ev = v.get("e").and_then(|x| x.as_str()).unwrap_or("");
    match ev {
        "ready" => {
            if let Some(w) = app.webview.as_mut() {
                w.on_ready();
            }
        }
        "loaded" => {
            let d = v.get("d").and_then(|x| x.as_f64()).unwrap_or(0.0);
            let w = v.get("w").and_then(|x| x.as_i64()).unwrap_or(0);
            let h = v.get("h").and_then(|x| x.as_i64()).unwrap_or(0);
            let mut resume: Option<f64> = None;
            if let Some(p) = app.player.as_mut() {
                if d.is_finite() && d > 0.0 {
                    p.dur = d;
                }
                if matches!(p.status, PlayStatus::Starting) {
                    p.status = PlayStatus::Playing;
                }
                if p.kind.is_vod() && matches!(p.status, PlayStatus::Playing) {
                    if let Some(sec) = p.resume_to.take() {
                        p.time = sec;
                        resume = Some(sec);
                    }
                    // WebView2 引擎能拿到的技术信息只有分辨率（编码等由浏览器内部处理，不对外暴露）
                    if w > 0 && h > 0 {
                        p.info.width = w;
                        p.info.height = h;
                    }
                    p.info_probed = true;
                }
            }
            if let Some(sec) = resume {
                if let Some(w) = app.webview.as_mut() {
                    w.seek(sec);
                }
                let intro = app
                    .player
                    .as_ref()
                    .and_then(skip_mark_key)
                    .and_then(|k| app.native.skip_marks.get(&k))
                    .and_then(|m| m.intro);
                if let Some(p) = app.player.as_mut() {
                    if let Some(i) = intro {
                        if sec >= i {
                            p.skip_intro_done = true;
                        }
                    }
                }
                app.toast(format!("已回到上次播放位置 {}", fmt_mark_time(sec)));
            }
        }
        "dur" => {
            let d = v.get("d").and_then(|x| x.as_f64()).unwrap_or(0.0);
            if d.is_finite() && d > 0.0 {
                if let Some(p) = app.player.as_mut() {
                    p.dur = d;
                }
            }
        }
        "time" => {
            let t = v.get("t").and_then(|x| x.as_f64()).unwrap_or(0.0);
            let d = v.get("d").and_then(|x| x.as_f64()).unwrap_or(0.0);
            // v0.3.25：播放页上报的已缓冲末尾（HTMLMediaElement.buffered），进度条浅色缓冲条用
            let b = v.get("b").and_then(|x| x.as_f64()).unwrap_or(0.0);
            // v0.3.48：播放页估算的下载速率（HLS 带宽估计，字节/秒；null / 缺省 = 量不到，不采样）
            let s = v.get("s").and_then(|x| x.as_f64());
            if let Some(p) = app.player.as_mut() {
                if t.is_finite() && t >= 0.0 {
                    p.time = t;
                }
                if d.is_finite() && d > 0.0 {
                    p.dur = d;
                }
                if b.is_finite() && b > 0.0 {
                    p.buf_end = b.max(p.time);
                }
                if let Some(sp) = s {
                    if sp.is_finite() && sp >= 0.0 {
                        p.speed.sample(sp, Instant::now());
                    }
                }
            }
        }
        "paused" => {
            let pa = v.get("p").and_then(|x| x.as_bool()).unwrap_or(false);
            if let Some(p) = app.player.as_mut() {
                // 只在真正播放中同步：切源时页面销毁旧的 <video> 触发的 pause 事件不影响新一集
                if matches!(p.status, PlayStatus::Playing) {
                    p.paused = pa;
                }
            }
        }
        "playing" => {
            if let Some(p) = app.player.as_mut() {
                if matches!(p.status, PlayStatus::Starting) {
                    p.status = PlayStatus::Playing;
                }
            }
        }
        "ended" => {
            let auto_next = {
                let Some(p) = app.player.as_mut() else { return };
                if !p.kind.is_vod() || !matches!(p.status, PlayStatus::Playing) {
                    return;
                }
                p.sources
                    .get(p.src_idx)
                    .map(|s| p.ep_idx + 1 < s.episodes.len())
                    .unwrap_or(false)
            };
            // 这一集已播完：删掉它的进度记录（下次从该集开头播），再自动连播下一集
            save_progress(app, true, false);
            if let Some(p) = app.player.as_mut() {
                p.resume_key = None;
            }
            if auto_next {
                advance_next_episode(app);
            }
        }
        "error" => {
            let msg = v.get("msg").and_then(|x| x.as_str()).unwrap_or("").to_string();
            if let Some(p) = app.player.as_mut() {
                if matches!(p.status, PlayStatus::Resolving) {
                    return;
                }
                p.status = PlayStatus::Failed;
                p.err = if msg.is_empty() {
                    "播放失败（可能是地址失效、格式不支持或有防盗链）".to_string()
                } else {
                    format!("播放失败：{}", msg)
                };
            }
        }
        _ => {}
    }
}

/// 切换窗口 / 播放器全屏，并刷新“最近操作时间”（全屏下控制条据此显示）。
pub fn set_fullscreen(app: &mut App, ctx: &egui::Context, on: bool) {
    if app.fullscreen != on {
        app.fullscreen = on;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }
    app.fs_last_activity = Instant::now();
    app.fs_cursor = None;
    ctx.request_repaint();
}

/// 进入小窗播放：收起全屏 / 面板 / 浮层，视频缩到主界面右下角继续播，主界面恢复可操作（照常搜索 / 换片 / 改设置）。
pub fn enter_mini(app: &mut App, ctx: &egui::Context) {
    if let Some(p) = app.player.as_mut() {
        p.mini = true;
        p.btn_focus = false;
        p.more_open = false;
        p.more_hover_until = None;
        p.more_hover_off = false;
        p.ep_pinned = false;
        p.ep_hover_until = None;
        p.ep_hover_off = false;
        p.info_hover_until = None;
    }
    if app.fullscreen {
        set_fullscreen(app, ctx, false);
    }
    if app.cast.open {
        app.cast_close();
    }
    crate::win::hide_pause_badge();
    crate::win::hide_info_card();
    crate::win::hide_ep_panel();
    crate::win::hide_menu_panel();
    crate::win::hide_menu_tip();
    crate::win::hide_time_bubble();
    crate::win::hide_toast();
    crate::win::hide_player_bar();
    app.fs_cursor = None;
    ctx.request_repaint();
}

/// 退出小窗、回到整屏播放器（控制条恢复显示）；播放位置 / 暂停状态 / 投屏状态保持不变。
pub fn exit_mini(app: &mut App, ctx: &egui::Context) {
    if let Some(p) = app.player.as_mut() {
        p.mini = false;
        p.btn_focus = false;
    }
    app.fs_last_activity = Instant::now();
    app.fs_cursor = None;
    ctx.request_repaint();
}

pub fn close_player(app: &mut App, ctx: &egui::Context) {
    // 退出播放前记下当前这一集的播放进度（下次播放同一集回到这里；紧邻结尾则清掉记录）
    save_progress(app, false, true);
    if let Some(m) = &app.mpv {
        m.stop();
    }
    if let Some(w) = app.webview.as_mut() {
        w.stop();
        w.set_visible(false);
    }
    app.engine_active = None;
    app.player = None;
    hide_video(app);
    crate::win::hide_info_card();
    crate::win::hide_ep_panel();
    crate::win::hide_menu_panel();
    crate::win::hide_menu_tip();
    crate::win::hide_time_bubble();
    crate::win::hide_toast();
    crate::win::hide_player_bar();
    // 关闭播放器时一并结束投屏、清掉投屏面板；若处于全屏则先退回窗口
    app.cast_forget();
    if app.fullscreen {
        app.fullscreen = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
    }
}

// ───────────────────────────── 控制动作 ─────────────────────────────

fn toggle_pause(app: &mut App) {
    if app.cast.active.is_some() {
        app.toast("投屏中由电视控制播放；在「投屏」面板可断开投屏");
        return;
    }
    let target = app.player.as_ref().map(|p| !p.paused).unwrap_or(false);
    if let Some(p) = app.player.as_mut() {
        p.paused = target;
    }
    if app.engine_active == Some(Engine::WebView2) {
        if let Some(w) = app.webview.as_mut() {
            if target {
                w.pause();
            } else {
                w.play();
            }
        }
        return;
    }
    if let Some(m) = &app.mpv {
        m.set_prop("pause", if target { "yes" } else { "no" });
    }
}

fn seek_rel(app: &mut App, delta: f64) {
    // v0.3.43：投屏中 ←/→ 直接控制电视——老设备兼容走「重建中继 + 电视重新播放」，普通投屏发 DLNA Seek
    if app.cast.active.is_some() {
        if app.cast.compat && app.cast.relay.is_some() {
            let target = match app.player.as_ref() {
                Some(p) if p.kind.is_vod() && p.dur > 0.0 => (p.time + delta).clamp(0.0, (p.dur - 0.3).max(0.0)),
                _ => return,
            };
            cast_seek_to(app, target);
            return;
        }
        app.cast_skip_ms((delta * 1000.0).round() as i64);
        return;
    }
    if let Some(p) = app.player.as_ref() {
        if !p.kind.is_vod() {
            return;
        }
        if p.dur <= 0.0 && delta > 0.0 {
            return;
        }
    }
    if app.engine_active == Some(Engine::WebView2) {
        let target = {
            let Some(p) = app.player.as_mut() else { return };
            let dur = if p.dur > 0.0 { p.dur } else { f64::INFINITY };
            let t = (p.time + delta).clamp(0.0, (dur - 0.3).max(0.0));
            p.time = t;
            t
        };
        if app.cast.active.is_none() {
            if let Some(w) = app.webview.as_mut() {
                w.seek(target);
            }
        }
        return;
    }
    if let Some(m) = &app.mpv {
        let _ = m.command(&["seek", &format!("{:.2}", delta), "relative"]);
    }
}

/// 投屏中（老设备兼容）跳转：让主状态以目标位置重建中继并让电视从该处继续播放。
fn cast_seek_to(app: &mut App, sec: f64) {
    if let Some(p) = app.player.as_mut() {
        let t = sec.clamp(0.0, (p.dur - 0.3).max(0.0));
        p.time = t;
    }
    if !app.cast_seek(sec) {
        // 中继已被清掉（例如刚断开）：退回本地播放器跳转
        local_seek(app, sec);
    }
}

/// 本机播放器绝对跳转（按当前引擎分发给 WebView2 或 mpv）。
fn local_seek(app: &mut App, sec: f64) {
    if app.engine_active == Some(Engine::WebView2) {
        if let Some(w) = app.webview.as_mut() {
            w.seek(sec);
        }
        return;
    }
    if let Some(m) = &app.mpv {
        let _ = m.command(&["seek", &format!("{:.3}", sec), "absolute"]);
    }
}

/// 绝对跳转（进度条点击 / 拖动）：夹在 `[0, 时长 - 0.3s]`，并立即把 UI 时间更新到目标位置。
fn seek_abs(app: &mut App, sec: f64) {
    let target = {
        let Some(p) = app.player.as_mut() else { return };
        if !p.kind.is_vod() || p.dur <= 0.0 || !matches!(p.status, PlayStatus::Playing) {
            return;
        }
        let t = sec.clamp(0.0, (p.dur - 0.3).max(0.0));
        p.time = t;
        t
    };
    if app.cast.active.is_some() && app.cast.compat && app.cast.relay.is_some() {
        cast_seek_to(app, target);
        return;
    }
    if app.cast.active.is_some() {
        // 普通投屏（电视直接拉片源地址）不支持拖动进度
        return;
    }
    local_seek(app, target);
}

fn step_ep(app: &mut App, delta: i64) {
    let mut new_ep: Option<usize> = None;
    {
        let Some(p) = app.player.as_mut() else { return };
        if p.kind != PlayerKind::Vod {
            return;
        }
        let n = p
            .sources
            .get(p.src_idx)
            .map(|s| s.episodes.len())
            .unwrap_or(0);
        if n == 0 {
            return;
        }
        let cur = p.ep_idx as i64;
        let next = cur + delta;
        if next < 0 {
            app.toast("已经是第一集");
        } else if next >= n as i64 {
            app.toast("已经是最后一集");
        } else {
            p.ep_idx = next as usize;
            p.ep_cursor = p.ep_idx;
            p.ep_reveal = true;
            new_ep = Some(p.ep_idx);
        }
    }
    if let Some(ep) = new_ep {
        if let Some(d) = app.detail.as_mut() {
            d.ep_idx = ep;
        }
        start_current(app);
    }
}

/// 收起选集浮窗（含固定展开态）。会抑制「指针还停在选集按钮上时被悬停立刻重新展开」，
/// 指针离开按钮后自动解除抑制。
fn ep_close(app: &mut App) {
    if let Some(p) = app.player.as_mut() {
        p.ep_pinned = false;
        p.ep_hover_until = None;
        p.ep_hover_off = true;
        p.ep_kbd = false;
    }
}

/// 点击「选集」/ 键盘 Enter：悬停已展开则固定，未展开则固定展开，已固定则收起。
fn ep_toggle(app: &mut App) {
    let Some(p) = app.player.as_mut() else { return };
    if p.kind != PlayerKind::Vod {
        return;
    }
    if p.ep_pinned {
        p.ep_pinned = false;
        p.ep_hover_until = None;
        p.ep_hover_off = true;
        p.ep_kbd = false;
    } else {
        p.ep_pinned = true;
        p.ep_hover_until = None;
        p.ep_reveal = true;
        p.ep_cursor = p.ep_idx;
        p.more_open = false;
        p.more_hover_until = None;
        p.more_hover_off = true;
    }
}

/// 收起「更多」菜单（含悬停展开态）；指针离开按钮 / 菜单前不再被悬停立刻重新展开。
fn more_close(app: &mut App) {
    if let Some(p) = app.player.as_mut() {
        p.more_open = false;
        p.more_hover_until = None;
        p.more_hover_off = true;
    }
}

/// 点击「更多」/ 键盘 Enter：固定展开或收起菜单；展开时一并收起选集浮窗。
fn more_toggle(app: &mut App) {
    let Some(p) = app.player.as_mut() else { return };
    if p.kind != PlayerKind::Vod {
        return;
    }
    if p.more_open {
        p.more_open = false;
        p.more_hover_until = None;
        p.more_hover_off = true;
    } else {
        p.more_open = true;
        p.more_hover_until = None;
        p.more_idx = 0;
        p.ep_pinned = false;
        p.ep_hover_until = None;
    }
}

/// 在浮窗里选中某一集：立即切换并收起浮窗；选中的就是当前集则只收起不重播。
fn ep_pick(app: &mut App, idx: usize) {
    let changed = {
        let Some(p) = app.player.as_mut() else { return };
        if p.kind != PlayerKind::Vod {
            return;
        }
        let n = p.sources.get(p.src_idx).map(|s| s.episodes.len()).unwrap_or(0);
        if idx >= n {
            return;
        }
        let changed = idx != p.ep_idx;
        p.ep_idx = idx;
        p.ep_cursor = idx;
        p.ep_reveal = true;
        p.ep_pinned = false;
        p.ep_hover_until = None;
        p.ep_hover_off = true;
        p.ep_kbd = false;
        changed
    };
    if changed {
        if let Some(d) = app.detail.as_mut() {
            d.ep_idx = idx;
        }
        start_current(app);
    }
}

/// 浮窗头部的「上一集 / 下一集」：复用 `step_ep`，并把光标与滚动跟到新的一集。
fn ep_step(app: &mut App, delta: i64) {
    step_ep(app, delta);
    if let Some(p) = app.player.as_mut() {
        if p.kind == PlayerKind::Vod {
            p.ep_cursor = p.ep_idx;
            p.ep_reveal = true;
        }
    }
}

fn step_ch(app: &mut App, delta: i64) {
    let mut target: Option<usize> = None;
    {
        let Some(p) = app.player.as_mut() else { return };
        if p.kind != PlayerKind::Live {
            return;
        }
        let n = p.live_channels.len();
        let next = p.live_ch as i64 + delta;
        if next < 0 || next >= n as i64 {
            app.toast("没有更多频道了");
            return;
        }
        let ni = next as usize;
        if p.live_channels[ni].url.trim().is_empty() {
            app.toast("该频道没有播放地址");
            return;
        }
        p.live_ch = ni;
        p.title = p.live_channels[ni].name.clone();
        p.ua = p.live_channels[ni].ua.clone();
        p.referer = p.live_channels[ni].referer.clone();
        target = Some(ni);
    }
    if target.is_some() {
        start_current(app);
    }
}

fn switch_source(app: &mut App) {
    let mut ok = false;
    {
        let Some(p) = app.player.as_mut() else { return };
        if p.kind != PlayerKind::Vod || p.sources.len() < 2 {
            return;
        }
        p.src_idx = (p.src_idx + 1) % p.sources.len();
        let n = p.sources[p.src_idx].episodes.len();
        if n > 0 && p.ep_idx >= n {
            p.ep_idx = 0;
        }
        p.ep_cursor = p.ep_idx;
        p.ep_reveal = true;
        ok = true;
    }
    if ok {
        if let Some(p) = app.player.as_ref() {
            let (src, ep) = (p.src_idx, p.ep_idx);
            if let Some(d) = app.detail.as_mut() {
                d.src_idx = src;
                d.ep_idx = ep;
            }
        }
        start_current(app);
    }
}

fn next_parse(app: &mut App) {
    let n = app.state.config().parses.len();
    if let Some(p) = app.player.as_mut() {
        p.parse_force = match p.parse_force {
            None => {
                if n > 0 {
                    Some(0)
                } else {
                    None
                }
            }
            Some(i) => {
                if i + 1 < n {
                    Some(i + 1)
                } else {
                    None
                }
            }
        };
    }
    start_current(app);
}

pub fn on_btn(app: &mut App, btn: PlayerBtn, ctx: &egui::Context) {
    match btn {
        PlayerBtn::PlayPause => toggle_pause(app),
        PlayerBtn::MarkIntro => {
            more_close(app);
            mark_intro(app, false);
        }
        PlayerBtn::MarkOutro => {
            more_close(app);
            mark_outro(app, false);
        }
        PlayerBtn::More => more_toggle(app),
        PlayerBtn::Source => {
            more_close(app);
            switch_source(app);
        }
        PlayerBtn::Reparse => {
            more_close(app);
            next_parse(app);
        }
        PlayerBtn::AdFilter => {
            more_close(app);
            let on = app.ad_filter_toggle();
            app.toast(if on {
                "广告过滤已开启（下次起播生效）"
            } else {
                "广告过滤已关闭（下次起播生效）"
            });
        }
        PlayerBtn::Download => {
            more_close(app);
            app.download_current();
        }
        PlayerBtn::PrevCh => step_ch(app, -1),
        PlayerBtn::NextCh => step_ch(app, 1),
        PlayerBtn::SeekTo(sec) => seek_abs(app, sec),
        PlayerBtn::Cast => {
            more_close(app);
            app.cast_open();
        }
        PlayerBtn::Fullscreen => set_fullscreen(app, ctx, !app.fullscreen),
        PlayerBtn::Mini => enter_mini(app, ctx),
    }
}

/// 播放底栏按钮的右键动作：只有「片头」「片尾」两个偏移标记按钮支持——右键清除本片已记录的偏移。
pub fn on_btn_right(app: &mut App, btn: PlayerBtn, _ctx: &egui::Context) {
    match btn {
        PlayerBtn::MarkIntro => mark_intro(app, true),
        PlayerBtn::MarkOutro => mark_outro(app, true),
        _ => {}
    }
}

// ───────────────────────────── 键盘 ─────────────────────────────

pub fn handle_keys(app: &mut App, ctx: &egui::Context) {
    let (left, right, up, down, enter, space, esc, full_key, page_up, page_down, cast_key) = ctx.input(|i| {
        (
            i.key_pressed(egui::Key::ArrowLeft),
            i.key_pressed(egui::Key::ArrowRight),
            i.key_pressed(egui::Key::ArrowUp),
            i.key_pressed(egui::Key::ArrowDown),
            i.key_pressed(egui::Key::Enter),
            i.key_pressed(egui::Key::Space),
            i.key_pressed(egui::Key::Escape),
            i.key_pressed(egui::Key::F),
            i.key_pressed(egui::Key::PageUp),
            i.key_pressed(egui::Key::PageDown),
            // v0.3.18：投屏按钮移到标题栏后，全屏（无标题栏）下用 C 打开投屏面板
            i.key_pressed(egui::Key::C),
        )
    });
    // 任意按键都算“有操作”：全屏隐藏控制条后按键会重新显示
    let any_key = ctx.input(|i| {
        i.events
            .iter()
            .any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))
    });
    if any_key {
        app.fs_last_activity = Instant::now();
    }
    // 投屏面板优先：方向键选设备、Enter 连接所选设备、Esc 关闭面板
    // （v0.3.23：初始不选中任何一项，方向键才选中第一项；点列表项也会直接连接）
    if app.cast.open {
        if esc {
            app.cast_close();
            return;
        }
        let n = app.cast.devices.len();
        if n > 0 {
            if up {
                app.cast.sel = Some(match app.cast.sel {
                    Some(i) => i.saturating_sub(1),
                    None => 0,
                });
            }
            if down {
                app.cast.sel = Some(match app.cast.sel {
                    Some(i) => (i + 1).min(n - 1),
                    None => 0,
                });
            }
        }
        if enter && !app.cast.busy && !app.cast.scanning {
            if let Some(dev) = app.cast.sel.and_then(|i| app.cast.devices.get(i)).cloned() {
                app.cast_connect(dev);
            }
        }
        return;
    }
    // M：切到小窗播放（视频缩到主界面右下角，主界面可照常浏览）
    if ctx.input(|i| i.key_pressed(egui::Key::M)) {
        enter_mini(app, ctx);
        return;
    }
    // 「更多」菜单展开时（固定 / 悬停展开）：方向键在菜单项间移动、Enter 执行、Esc 只收起菜单
    let more_vis = app
        .player
        .as_ref()
        .map(|p| {
            p.kind == PlayerKind::Vod
                && (p.more_open || p.more_hover_until.map(|t| Instant::now() < t).unwrap_or(false))
        })
        .unwrap_or(false);
    if more_vis {
        if esc {
            more_close(app);
            return;
        }
        let parse_total = app.state.config().parses.len();
        let mut choose: Option<PlayerBtn> = None;
        let mut count = 0usize;
        if let Some(p) = app.player.as_ref() {
            let marks = skip_mark_key(p)
                .and_then(|k| app.native.skip_marks.get(&k).copied())
                .unwrap_or_default();
            let dl = app.dl_hint_label(p);
            let items = more_menu_items(
                p.sources.len(),
                parse_total,
                marks.intro,
                marks.outro,
                app.native.ad_filter,
                dl.as_deref(),
            );
            count = items.len();
            if count > 0 && enter {
                choose = items.get(p.more_idx.min(count - 1)).map(|it| it.btn);
            }
        }
        if up || down {
            if let Some(p) = app.player.as_mut() {
                if count > 0 {
                    let cur = p.more_idx.min(count - 1);
                    p.more_idx = if up { (cur + count - 1) % count } else { (cur + 1) % count };
                }
            }
        }
        if let Some(b) = choose {
            on_btn(app, b, ctx);
            return;
        }
        if up || down || left || right || enter {
            return;
        }
    }
    // 选集浮窗打开时：方向键在剧集网格里移动光标、Enter 切换、Esc 只收起浮窗（不退出播放）
    let ep_open = app
        .player
        .as_ref()
        .map(|p| p.kind == PlayerKind::Vod && (p.ep_pinned || p.ep_hover_until.is_some()))
        .unwrap_or(false);
    if ep_open {
        if esc {
            ep_close(app);
            return;
        }
        let (n, cur) = app
            .player
            .as_ref()
            .map(|p| {
                (
                    p.sources.get(p.src_idx).map(|s| s.episodes.len()).unwrap_or(0),
                    p.ep_cursor,
                )
            })
            .unwrap_or((0, 0));
        if n > 0 && (left || right || up || down) {
            if let Some(p) = app.player.as_mut() {
                let dx = if left { -1 } else if right { 1 } else { 0 };
                let dy = if up { -1 } else if down { 1 } else { 0 };
                p.ep_cursor = ep_move_cursor(cur, n, dx, dy, EP_COLS);
                p.ep_reveal = true;
                p.ep_kbd = true;
            }
            return;
        }
        if enter && n > 0 {
            ep_pick(app, cur);
            return;
        }
    }
    if esc {
        if app.fullscreen {
            // 全屏播放时第一次 Esc 只退出全屏，再按一次才关闭播放器
            set_fullscreen(app, ctx, false);
        } else {
            close_player(app, ctx);
        }
        return;
    }
    if full_key {
        set_fullscreen(app, ctx, !app.fullscreen);
    }
    if cast_key {
        app.cast_open();
        return;
    }
    // 上一集 / 下一集快捷入口（全屏、浮窗关闭时都可直接按）
    if page_up || page_down {
        if app.player.as_ref().map(|p| p.kind == PlayerKind::Vod).unwrap_or(false) {
            ep_step(app, if page_up { -1 } else { 1 });
        }
        return;
    }

    let mut act: Option<PlayerBtn> = None;
    let mut seek: Option<f64> = None;
    {
        let Some(p) = app.player.as_mut() else { return };
        let ep_total = p.sources.get(p.src_idx).map(|s| s.episodes.len()).unwrap_or(0);
        let n = btn_list(p.kind, p.sources.len(), app.state.config().parses.len(), ep_total).len();
        if p.btn_idx >= n {
            p.btn_idx = 0;
        }
        if up && !p.btn_focus {
            p.btn_focus = true;
            if p.kind == PlayerKind::Vod {
                p.btn_idx = p.btn_idx.min(n.saturating_sub(1));
            }
        }
        if down && p.btn_focus {
            p.btn_focus = false;
        }
        if left {
            if p.btn_focus && n > 0 {
                p.btn_idx = (p.btn_idx + n - 1) % n;
            } else {
                seek = Some(-10.0);
            }
        }
        if right {
            if p.btn_focus && n > 0 {
                p.btn_idx = (p.btn_idx + 1) % n;
            } else {
                seek = Some(10.0);
            }
        }
        if space {
            act = Some(PlayerBtn::PlayPause);
        }
        if enter {
            let btns = btn_list(p.kind, p.sources.len(), app.state.config().parses.len(), ep_total);
            if p.btn_focus {
                act = btns.get(p.btn_idx).map(|b| b.0);
            } else {
                act = Some(PlayerBtn::PlayPause);
            }
        }
    }
    if let Some(d) = seek {
        seek_rel(app, d);
    }
    if let Some(b) = act {
        // v0.3.43：投屏中空格 / 回车 = 电视暂停 / 继续（本机播放器此时没有在播）
        if b == PlayerBtn::PlayPause && app.cast.active.is_some() {
            app.cast_toggle_pause();
        } else {
            on_btn(app, b, ctx);
        }
    }
}

// ───────────────────────────── 属性轮询 ─────────────────────────────

/// 从 mpv 读取当前媒体的技术信息（v0.3.14 信息面板）：编码 / 分辨率 / 帧率 / 码率 / 硬解。
/// 任一属性在当前片源或 mpv 版本上不可用时留空，信息面板按空值省略对应行。
fn read_media_info(m: &Mpv) -> MediaInfo {
    let raw = |k: &str| -> String {
        m.get_prop_string(k).map(|v| v.trim().to_string()).unwrap_or_default()
    };
    let numv = |k: &str| -> f64 {
        if let Some(v) = m.get_prop_f64(k) {
            if v.is_finite() && v > 0.0 {
                return v;
            }
        }
        m.get_prop_i64(k).map(|v| v as f64).filter(|v| *v > 0.0).unwrap_or(0.0)
    };
    let intv = |k: &str| -> i64 {
        if let Some(v) = m.get_prop_i64(k) {
            if v > 0 {
                return v;
            }
        }
        m.get_prop_f64(k)
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| v.round() as i64)
            .unwrap_or(0)
    };
    let mut width = intv("width");
    let mut height = intv("height");
    if width <= 0 || height <= 0 {
        width = intv("dwidth");
        height = intv("dheight");
    }
    let mut fps = numv("container-fps");
    if fps <= 0.0 {
        fps = numv("estimated-vf-fps");
    }
    if fps > 1000.0 {
        fps = 0.0;
    }
    let hwdec_raw = raw("hwdec-current");
    let hwdec = if hwdec_raw == "no" { "no".to_string() } else { hwdec_raw };
    MediaInfo {
        video_codec: raw("video-codec"),
        video_format: raw("video-format"),
        audio_codec: raw("audio-codec"),
        width,
        height,
        fps,
        hwdec,
        video_bitrate: numv("video-bitrate"),
        audio_bitrate: numv("audio-bitrate"),
        sample_rate: intv("audio-params/samplerate"),
        channels: intv("audio-params/channel-count"),
    }
}

pub fn poll_player(app: &mut App) {
    if app.player.is_none() {
        return;
    }
    if app.last_probe.elapsed() < Duration::from_millis(120) {
        return;
    }
    app.last_probe = Instant::now();
    let mpv = app.mpv.clone();
    let is_webview = app.engine_active == Some(Engine::WebView2);
    if mpv.is_none() && !is_webview {
        return;
    }
    let now = Instant::now();
    let casting = app.cast.active.is_some();
    let mut want_info = false;
    let mut want_save = false;
    if let Some(m) = &mpv {
        let time = m.get_prop_f64("time-pos");
        let dur = m.get_prop_f64("duration");
        let paused = m.get_prop_flag("pause");
        // v0.3.25：已缓冲到的位置 = 当前播放位置 + mpv 前向缓存时长（demuxer-cache-time），进度条上以浅色显示
        let cache_ahead = m.get_prop_f64("demuxer-cache-time").unwrap_or(0.0);
        // v0.3.48：mpv 的 I/O 读取速度（字节/秒，读入缓存的速度），作为进度条右下方的下载速率；投屏中本机不播时不取。
        // mpv 的 `cache-speed` 在缓存填满 / 下载完毕停读后会停在最后一次读数上（不归零），
        // 因此配合 `demuxer-cache-idle`（缓存已满 / 已读完 / 无需再读）判空闲：空闲时推 0 样本，速率随窗口回落。
        let cache_idle = if casting { None } else { m.get_prop_flag("demuxer-cache-idle") };
        let cache_speed = if casting || cache_idle == Some(true) {
            None
        } else {
            m.get_prop_f64("cache-speed")
        };
        if let Some(p) = app.player.as_mut() {
            if let Some(t) = time {
                if t.is_finite() && t >= 0.0 {
                    p.time = t;
                    if cache_ahead.is_finite() {
                        p.buf_end = t + cache_ahead.max(0.0);
                    }
                }
            }
            if let Some(d) = dur {
                if d.is_finite() && d > 0.0 {
                    p.dur = d;
                }
            }
            if let Some(pa) = paused {
                p.paused = pa;
            }
            if cache_idle == Some(true) {
                p.speed.sample(0.0, now);
            } else if let Some(s) = cache_speed {
                p.speed.sample(s, now);
            }
        }
    }
    // WebView2 引擎的进度 / 时长 / 暂停状态由播放页事件（on_webview_msg）直接写入 PlayerState，
    // 这里只做两种引擎共用的信息刷新判定与 5 秒定时存进度。
    // v0.3.48：WebView2 暂停时页面不再上报 time 事件，持续推 0 样本让速率随窗口回落到 0
    if is_webview && !casting {
        if let Some(p) = app.player.as_mut() {
            if p.paused {
                p.speed.sample(0.0, now);
            }
        }
    }
    if let Some(p) = app.player.as_mut() {
        if p.kind.is_vod() && matches!(p.status, PlayStatus::Playing) {
            // 信息面板：刚起播 / 每秒半刷新一次（编码等属性在 FileLoaded 后才陆续就绪；仅 MPV 引擎需要）
            if mpv.is_some()
                && !casting
                && (!p.info_probed
                    || p.info_at
                        .map(|t| now.duration_since(t) >= Duration::from_millis(1500))
                        .unwrap_or(true))
            {
                want_info = true;
                p.info_at = Some(now);
            }
            // 播放进度：每 5 秒自动写盘一次（异常退出 / 直接关窗口也不丢进度）
            if p.progress_saved_at.elapsed() >= Duration::from_secs(5) {
                p.progress_saved_at = now;
                want_save = true;
            }
        }
    }
    if want_info {
        if let Some(m) = &mpv {
            let info = read_media_info(m);
            if let Some(p) = app.player.as_mut() {
                p.info = info;
                p.info_probed = true;
            }
        }
    }
    if want_save {
        save_progress(app, false, false);
    }
    apply_auto_skip(app);
}

// ───────────────────────────── 片头片尾偏移与自动跳过（v0.3.12） ─────────────────────────────

/// 自动跳过片头 / 片尾的判定结果。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SkipAct {
    None,
    /// 跳到指定秒数（跳过片头）
    SeekTo(f64),
    /// 自动切到下一集（跳过片尾）
    NextEp,
}

/// 片头 / 片尾偏移的键：与观看历史同键（`site|id`），每部片单独记录；没有影片标识时为 None。
fn skip_mark_key(p: &PlayerState) -> Option<String> {
    if p.detail_id.trim().is_empty() {
        return None;
    }
    Some(format!("{}|{}", p.site_key, p.detail_id))
}

pub(crate) fn fmt_mark_time(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// 由点击「片头」时的播放位置得到片头偏移：四舍五入到 0.1 秒；位置在开头 1 秒以内返回 None（太靠前、没有可跳的片头）。
/// 清除改由右键完成（见 `mark_intro(app, true)`），不再靠「在开头点一下」判断。
pub(crate) fn intro_mark_at(pos: f64) -> Option<f64> {
    if !pos.is_finite() || pos < 0.0 {
        return None;
    }
    let p = (pos * 10.0).round() / 10.0;
    if p < 1.0 {
        None
    } else {
        Some(p)
    }
}

/// 由点击「片尾」时的播放位置与总时长得到片尾偏移（距结尾秒数，四舍五入到 0.1 秒）：
/// 总时长未知 / 非法，或已在结尾 1 秒以内（没有可跳的片尾）返回 None。
pub(crate) fn outro_mark_at(pos: f64, dur: f64) -> Option<f64> {
    if !pos.is_finite() || !dur.is_finite() || dur <= 0.0 {
        return None;
    }
    let tail = ((dur - pos.max(0.0)).max(0.0) * 10.0).round() / 10.0;
    if tail < 1.0 {
        None
    } else {
        Some(tail)
    }
}

/// 滚轮调整片头 / 片尾偏移（纯函数，便于测试）：`cur` 当前值（None = 未设置，不调整）；
/// `notches` 滚轮格数（正 = 向上 = 偏移增大，每格 ±1 秒）；`dur` 本集总时长（秒，未知为 0）。
/// 结果夹在 [1 秒, 时长 - 5 秒]（时长未知时上限 6 小时），0.1 秒精度；无变化返回 None。
pub(crate) fn wheel_adjust_mark(cur: Option<f64>, notches: f64, dur: f64) -> Option<f64> {
    let cur = cur.filter(|v| v.is_finite() && *v > 0.0)?;
    if !notches.is_finite() || notches == 0.0 {
        return None;
    }
    let max = if dur.is_finite() && dur > 6.0 {
        (dur - 5.0).max(1.0)
    } else {
        6.0 * 3600.0
    };
    let next = (((cur + notches).clamp(1.0, max)) * 10.0).round() / 10.0;
    let old = (cur * 10.0).round() / 10.0;
    if (next - old).abs() < 0.05 {
        None
    } else {
        Some(next)
    }
}

/// 鼠标悬停在「片头」「片尾」按钮上滚动滚轮：按格数加减已记录的偏移值并落盘。
fn wheel_mark(app: &mut App, btn: PlayerBtn, notches: f64) {
    if app.cast.active.is_some() {
        return;
    }
    let Some((key, cur, dur)) = app
        .player
        .as_ref()
        .filter(|p| p.kind == PlayerKind::Vod)
        .and_then(|p| {
            let key = skip_mark_key(p)?;
            let mark = app.native.skip_marks.get(&key).copied().unwrap_or_default();
            let cur = match btn {
                PlayerBtn::MarkIntro => mark.intro,
                PlayerBtn::MarkOutro => mark.outro,
                _ => None,
            };
            Some((key, cur, p.dur))
        })
    else {
        return;
    };
    let Some(newv) = wheel_adjust_mark(cur, notches, dur) else {
        if cur.is_none() {
            let name = if btn == PlayerBtn::MarkIntro { "片头" } else { "片尾" };
            app.toast(format!(
                "尚未设置{}偏移：先用左键记录当前位置，再用滚轮微调",
                name
            ));
        }
        return;
    };
    let entry = app.native.skip_marks.entry(key).or_default();
    match btn {
        PlayerBtn::MarkIntro => entry.intro = Some(newv),
        PlayerBtn::MarkOutro => entry.outro = Some(newv),
        _ => return,
    }
    app.save_native();
    if let Some(p) = app.player.as_mut() {
        if btn == PlayerBtn::MarkIntro {
            p.skip_intro_done = true;
        } else {
            p.skip_outro_done = false;
        }
    }
}

/// 清除本片指定的偏移（右键）：返回是否确实清掉了某个值；两项皆无时整条移除并落盘。
fn clear_skip_mark(app: &mut App, key: &str, intro: bool) -> bool {
    let mut had = false;
    let mut empty = false;
    if let Some(m) = app.native.skip_marks.get_mut(key) {
        if intro {
            had = m.intro.take().is_some();
        } else {
            had = m.outro.take().is_some();
        }
        empty = m.intro.is_none() && m.outro.is_none();
    }
    if empty {
        app.native.skip_marks.remove(key);
    }
    if had {
        app.save_native();
    }
    had
}

/// 点「片头」：左键把当前播放进度记为本片的片头偏移；右键清除本片已记录的片头偏移。
/// 只记录、不回跳；下一次开播 / 切到下一集起生效。
fn mark_intro(app: &mut App, clear: bool) {
    if app.cast.active.is_some() {
        app.toast("投屏中无法记录或清除片头片尾偏移（断开投屏、在本机播放时再操作）");
        return;
    }
    if clear {
        let Some(key) = app
            .player
            .as_ref()
            .filter(|p| p.kind == PlayerKind::Vod)
            .and_then(skip_mark_key)
        else {
            app.toast("无法清除片头偏移（缺少影片标识）");
            return;
        };
        if clear_skip_mark(app, &key, true) {
            app.toast("已清除本片片头偏移");
        } else {
            app.toast("本片尚未设置片头偏移");
        }
        if let Some(p) = app.player.as_mut() {
            p.skip_intro_done = true;
        }
        return;
    }
    let ready = app
        .player
        .as_ref()
        .map(|p| p.kind == PlayerKind::Vod && matches!(p.status, PlayStatus::Playing))
        .unwrap_or(false);
    if !ready {
        app.toast("开始播放后才能记录片头偏移");
        return;
    }
    let Some((key, pos)) = app
        .player
        .as_ref()
        .and_then(|p| skip_mark_key(p).map(|k| (k, p.time)))
    else {
        app.toast("无法记录片头偏移（缺少影片标识）");
        return;
    };
    match intro_mark_at(pos) {
        None => {
            app.toast("当前位置太靠前，无法记录片头偏移（先拖到片头结束后再点）");
        }
        Some(sec) => {
            app.native.skip_marks.entry(key).or_default().intro = Some(sec);
            app.save_native();
            app.toast(format!(
                "片头偏移已记录：{}（本片每集自动跳过片头）",
                fmt_mark_time(sec)
            ));
            // 当前位置就是刚记录的片头点：本集不再回跳（下一集 / 下次播放生效）
            if let Some(p) = app.player.as_mut() {
                p.skip_intro_done = true;
            }
        }
    }
}

/// 点「片尾」：左键把当前位置距结尾的秒数记为本片的片尾偏移；右键清除本片已记录的片尾偏移。
/// 总时长未知时无法换算成距结尾的偏移，提示稍后再点。
fn mark_outro(app: &mut App, clear: bool) {
    if app.cast.active.is_some() {
        app.toast("投屏中无法记录或清除片头片尾偏移（断开投屏、在本机播放时再操作）");
        return;
    }
    if clear {
        let Some(key) = app
            .player
            .as_ref()
            .filter(|p| p.kind == PlayerKind::Vod)
            .and_then(skip_mark_key)
        else {
            app.toast("无法清除片尾偏移（缺少影片标识）");
            return;
        };
        if clear_skip_mark(app, &key, false) {
            app.toast("已清除本片片尾偏移");
        } else {
            app.toast("本片尚未设置片尾偏移");
        }
        if let Some(p) = app.player.as_mut() {
            p.skip_outro_done = true;
        }
        return;
    }
    let ready = app
        .player
        .as_ref()
        .map(|p| p.kind == PlayerKind::Vod && matches!(p.status, PlayStatus::Playing))
        .unwrap_or(false);
    if !ready {
        app.toast("开始播放后才能记录片尾偏移");
        return;
    }
    let Some((key, pos, dur)) = app
        .player
        .as_ref()
        .and_then(|p| skip_mark_key(p).map(|k| (k, p.time, p.dur)))
    else {
        app.toast("无法记录片尾偏移（缺少影片标识）");
        return;
    };
    if !dur.is_finite() || dur <= 0.0 {
        app.toast("总时长未知，暂时无法记录片尾偏移");
        return;
    }
    match outro_mark_at(pos, dur) {
        None => {
            app.toast("当前位置在结尾 1 秒内，无法记录片尾偏移（先拖回一点再点）");
        }
        Some(tail) => {
            app.native.skip_marks.entry(key).or_default().outro = Some(tail);
            app.save_native();
            app.toast(format!(
                "片尾偏移已记录：距结尾 {}（本片每集自动跳过片尾）",
                fmt_mark_time(tail)
            ));
            // 当前位置就是新的片尾点：若已满足切集条件，下一次判定即自动切下一集
            if let Some(p) = app.player.as_mut() {
                p.skip_outro_done = false;
            }
        }
    }
}

/// 自动跳过片头 / 片尾判定（纯函数，便于单测）。
/// - `pos` / `dur`：当前播放位置与总时长（秒）
/// - `intro` / `outro`：本片记录的片头 / 片尾偏移（秒，<= 0 视为未设置）
/// - `intro_done` / `outro_done`：本集是否已自动跳过（每集只自动触发一次；手动拖回片头不重复跳）
/// - `has_next`：当前线路是否还有下一集（最后一集不跳片尾，让它自然播完）
/// 守卫：跳过片头后至少还剩 5 秒正片、跳过片尾时同样要求总时长比片尾长 5 秒以上，
/// 避免短片段被整段跳掉。
pub(crate) fn skip_action(
    pos: f64,
    dur: f64,
    intro: f64,
    intro_done: bool,
    outro: f64,
    outro_done: bool,
    has_next: bool,
) -> SkipAct {
    if !pos.is_finite() || !dur.is_finite() || pos < 0.0 || dur <= 0.0 {
        return SkipAct::None;
    }
    // 片尾优先：只在还有下一集、且总时长足够长时才自动切下一集
    if !outro_done && outro > 0.0 && has_next && dur > outro + 5.0 && pos >= dur - outro {
        return SkipAct::NextEp;
    }
    // 片头：播放位置还在片头区间内时跳到片头之后
    if !intro_done && intro > 0.0 && dur > intro + 5.0 && pos < intro {
        return SkipAct::SeekTo(intro);
    }
    SkipAct::None
}

/// 投屏起点的「跳片头」判定（纯函数，v0.3.17）：老设备兼容投屏起转 / 投屏中换集时用。
/// 本片有片头偏移（`intro > 0`）、当前还在片头内（`pos < intro`）、本集尚未自动跳过一次（`!intro_done`），
/// 且总时长足够（未知视为可跳——投屏换集时还没拿到新一集时长；已知时必须 `dur > intro + 5`，避免把短片段整段跳掉）→ 返回片头偏移秒数。
pub(crate) fn cast_intro_start(pos: f64, dur: f64, intro: f64, intro_done: bool) -> Option<f64> {
    if !pos.is_finite() || pos < 0.0 || !intro.is_finite() || intro <= 0.0 || intro_done {
        return None;
    }
    if pos >= intro {
        return None;
    }
    if dur.is_finite() && dur > 0.0 && dur <= intro + 5.0 {
        return None;
    }
    Some(intro)
}

/// 老设备兼容投屏的起点规划（v0.3.17）：返回 (中继起转毫秒, 被自动跳过的片头秒数)。
/// - 平时沿用「接着当前进度」的 `App::cast_start_ms` 规则（<2 秒从头、夹到 时长 - 1 秒）；
/// - 本片设了片头偏移且当前还在片头内（例如投屏中自动连播到下一集、换线路后从头起播）→ 直接从中继起点跳到片头之后。
pub(crate) fn cast_start_plan(app: &App) -> (i64, Option<f64>) {
    let Some(p) = app.player.as_ref() else { return (0, None) };
    if p.kind != PlayerKind::Vod {
        return (0, None);
    }
    if let Some(mark) = skip_mark_key(p).and_then(|k| app.native.skip_marks.get(&k)) {
        if let Some(intro) =
            cast_intro_start(p.time, p.dur, mark.intro.unwrap_or(0.0), p.skip_intro_done)
        {
            return (((intro * 1000.0).round() as i64).max(0), Some(intro));
        }
    }
    (App::cast_start_ms(p.time, p.dur), None)
}

/// 下一集提前预转码的起转偏移（毫秒，v0.3.24）：与切到下一集后 `cast_start_plan` 的判定一致——
/// 本片设了片头偏移（>0）时直接从片头之后起转（下一集刚切过去时位置 0、时长未知），否则从 0 开始。
pub(crate) fn next_cast_start_ms(app: &App) -> i64 {
    let Some(p) = app.player.as_ref() else { return 0 };
    if p.kind != PlayerKind::Vod {
        return 0;
    }
    let intro = skip_mark_key(p)
        .and_then(|k| app.native.skip_marks.get(&k))
        .and_then(|m| m.intro)
        .unwrap_or(0.0);
    if cast_intro_start(0.0, 0.0, intro, false).is_some() {
        ((intro * 1000.0).round() as i64).max(0)
    } else {
        0
    }
}

/// 按本片的片头 / 片尾偏移与当前播放位置执行一次自动跳过（每帧轮询时间后调用）。
/// 投屏中（v0.3.17）：老设备兼容投屏（本机中继在跑、电视已连上）同样生效——
/// 按电视播放位置估算值（`cast_watch_pos`）判定，片头以「中继从片头之后重建」实现，片尾切下一集；
/// 普通投屏由电视直接拉片源地址，本机既不知道电视进度也无法让它跳转，不参与自动跳过。
fn apply_auto_skip(app: &mut App) {
    let casting = app.cast.active.is_some();
    if casting && !(app.cast.compat && app.cast.relay.is_some() && app.cast.pos_t0.is_some()) {
        return;
    }
    // v0.3.29：平滑切换新位置期间电视仍在播旧内容，不按旧位置触发自动跳过（避免重复跳 / 重复切集）
    if app.cast.switch.is_some() {
        return;
    }
    let Some((act, _intro, outro)) = ({
        let Some(p) = app.player.as_ref() else { return };
        if p.kind != PlayerKind::Vod || !matches!(p.status, PlayStatus::Playing) {
            return;
        }
        let Some(key) = skip_mark_key(p) else { return };
        let Some(mark) = app.native.skip_marks.get(&key) else { return };
        let intro = mark.intro.unwrap_or(0.0);
        let outro = mark.outro.unwrap_or(0.0);
        if intro <= 0.0 && outro <= 0.0 {
            return;
        }
        let has_next = p
            .sources
            .get(p.src_idx)
            .map(|s| p.ep_idx + 1 < s.episodes.len())
            .unwrap_or(false);
        // 投屏中按「电视大致播到的位置」判定（中继起点 + 电视连上后经过的时间）：
        // 兼容投屏时 p.time 是中继已转出的媒体时间，比电视超前，不能拿来判片尾
        let pos = if casting { app.cast_watch_pos() } else { p.time };
        let act = skip_action(
            pos,
            p.dur,
            intro,
            p.skip_intro_done,
            outro,
            p.skip_outro_done,
            has_next,
        );
        Some((act, intro, outro))
    }) else {
        return;
    };
    match act {
        SkipAct::None => {}
        SkipAct::SeekTo(sec) => {
            if let Some(p) = app.player.as_mut() {
                p.skip_intro_done = true;
            }
            if casting {
                // 老设备兼容投屏：中继以片头之后为起点重建，电视重新从该处接着播
                cast_seek_to(app, sec);
            } else {
                seek_abs(app, sec);
            }
            app.toast(format!("已自动跳过片头 {}", fmt_mark_time(sec)));
        }
        SkipAct::NextEp => {
            if let Some(p) = app.player.as_mut() {
                p.skip_outro_done = true;
            }
            if advance_next_episode(app) {
                app.toast(format!("已自动跳过片尾 {}，播放下一集", fmt_mark_time(outro)));
            }
        }
    }
}

/// 自动连播 / 跳过片尾：切到当前线路的下一集并开始播放（没有下一集时返回 false）。
/// 同步详情页当前选中的剧集（退出播放器回到详情时高亮不会停在上一集）与选集浮窗光标。
fn advance_next_episode(app: &mut App) -> bool {
    let can = app
        .player
        .as_ref()
        .map(|p| {
            p.kind == PlayerKind::Vod
                && p.sources
                    .get(p.src_idx)
                    .map(|s| p.ep_idx + 1 < s.episodes.len())
                    .unwrap_or(false)
        })
        .unwrap_or(false);
    if !can {
        return false;
    }
    // 当前这一集到此为止（播完 / 跳过片尾）：清掉它的进度记录，再切下一集
    save_progress(app, true, false);
    let next = {
        let Some(p) = app.player.as_mut() else { return false };
        p.resume_key = None;
        p.ep_idx += 1;
        p.ep_cursor = p.ep_idx;
        p.ep_reveal = true;
        p.ep_idx
    };
    if let Some(d) = app.detail.as_mut() {
        d.ep_idx = next;
    }
    start_current(app);
    true
}

// ───────────────────────────── 绘制 ─────────────────────────────

/// 底部控制条的按钮列表（整行右对齐）：左→右顺序
/// - 点播：播放/暂停、小窗、全屏、投屏、更多——「小窗」紧挨「全屏」左侧，「更多」永远在最右
///   （`-` 快进 / 快退只由键盘 ←/→ 完成；片头 / 片尾 / 换线路 / 换解析等不常用功能在「更多」菜单里）；
/// - 直播：上一频道、播放/暂停、下一频道、小窗、全屏、投屏（没有「更多」菜单）。
fn btn_list(
    kind: PlayerKind,
    _src_total: usize,
    _parse_total: usize,
    _ep_total: usize,
) -> Vec<(PlayerBtn, String, bool)> {
    match kind {
        PlayerKind::Vod => vec![
            (PlayerBtn::PlayPause, String::new(), true),
            (PlayerBtn::Mini, "小窗".to_string(), false),
            (PlayerBtn::Fullscreen, "全屏".to_string(), false),
            (PlayerBtn::Cast, "投屏".to_string(), false),
            (PlayerBtn::More, "更多".to_string(), false),
        ],
        PlayerKind::Live => vec![
            (PlayerBtn::PrevCh, "上一频道".to_string(), false),
            (PlayerBtn::PlayPause, String::new(), true),
            (PlayerBtn::NextCh, "下一频道".to_string(), false),
            (PlayerBtn::Mini, "小窗".to_string(), false),
            (PlayerBtn::Fullscreen, "全屏".to_string(), false),
            (PlayerBtn::Cast, "投屏".to_string(), false),
        ],
        // 本地视频（v0.3.53）：播放/暂停、小窗、全屏、投屏（没有选集与「更多」）
        PlayerKind::Local => vec![
            (PlayerBtn::PlayPause, String::new(), true),
            (PlayerBtn::Mini, "小窗".to_string(), false),
            (PlayerBtn::Fullscreen, "全屏".to_string(), false),
            (PlayerBtn::Cast, "投屏".to_string(), false),
        ],
    }
}

/// 「更多」菜单的一项：按钮动作 + 文案 + 右侧辅助文字（片头 / 片尾的偏移量或「未设置」）。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MoreRow {
    pub btn: PlayerBtn,
    pub label: &'static str,
    /// 片头 / 片尾已记录的偏移量（`mm:ss`）；未记录为 None（菜单里显示灰色「未设置」）
    pub sub: Option<String>,
    /// 右侧辅助文字是否强调（已记录偏移用强调色，未记录用灰字）
    pub sub_active: bool,
}

/// 「更多」菜单项（v0.3.30）：固定有「片头」「片尾」（原底栏按钮移入），多线路时加「换线路」，
/// 配置了解析器时加「换解析」；v0.3.45 起有「广告过滤」开关（右侧显示 开 / 关）；
/// v0.3.54 起末尾固定有「下载本集」，`download` 为该集任务状态文字（无任务传 None）。
pub(crate) fn more_menu_items(
    src_total: usize,
    parse_total: usize,
    intro: Option<f64>,
    outro: Option<f64>,
    ad_filter: bool,
    download: Option<&str>,
) -> Vec<MoreRow> {
    let mark = |btn: PlayerBtn, label: &'static str, val: Option<f64>| MoreRow {
        btn,
        label,
        sub: val.map(fmt_mark_time),
        sub_active: val.is_some(),
    };
    let mut v = vec![
        mark(PlayerBtn::MarkIntro, "片头", intro),
        mark(PlayerBtn::MarkOutro, "片尾", outro),
    ];
    if src_total > 1 {
        v.push(MoreRow {
            btn: PlayerBtn::Source,
            label: "换线路",
            sub: None,
            sub_active: false,
        });
    }
    if parse_total > 0 {
        v.push(MoreRow {
            btn: PlayerBtn::Reparse,
            label: "换解析",
            sub: None,
            sub_active: false,
        });
    }
    v.push(MoreRow {
        btn: PlayerBtn::AdFilter,
        label: "广告过滤",
        sub: Some(if ad_filter { "开".to_string() } else { "关".to_string() }),
        sub_active: ad_filter,
    });
    // v0.3.54：下载本集（右侧：空 / 42% / 已完成 / 已暂停 / 排队中 / 失败）
    v.push(MoreRow {
        btn: PlayerBtn::Download,
        label: "下载本集",
        sub: download.map(|s| s.to_string()),
        sub_active: download.is_some(),
    });
    v
}

// ───────────────────────────── 「更多」菜单（v0.3.26；v0.3.30 悬停展开） ─────────────────────────────

pub(crate) const MORE_MENU_W: f32 = 176.0;
pub(crate) const MORE_ROW_H: f32 = 40.0;
pub(crate) const MORE_PAD: f32 = 6.0;
/// 鼠标从「更多」按钮移到菜单上（含跨过按钮与菜单之间的空隙）的宽限时间
const MORE_HOVER_GRACE: Duration = Duration::from_millis(280);

/// 「更多」菜单面板矩形：浮在控制条上方、右缘对齐「更多」按钮右缘，并夹在屏幕内。
pub(crate) fn more_menu_geom(screen: Rect, bar_top: f32, anchor: Rect, rows: usize) -> Rect {
    let rows = rows.max(1) as f32;
    let w = MORE_MENU_W.min((screen.width() - 16.0).max(120.0));
    let h = MORE_PAD * 2.0 + rows * MORE_ROW_H;
    let min_x = screen.left() + 8.0;
    let max_x = (screen.right() - 8.0 - w).max(min_x);
    let x = (anchor.right() - w).clamp(min_x, max_x);
    let y = (bar_top - 10.0 - h).max(screen.top() + 8.0);
    Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
}

/// 菜单第 `idx` 行的命中矩形（逻辑坐标）。
pub(crate) fn more_menu_row_rect(panel: Rect, idx: usize) -> Rect {
    Rect::from_min_size(
        Pos2::new(
            panel.left() + MORE_PAD,
            panel.top() + MORE_PAD + idx as f32 * MORE_ROW_H,
        ),
        Vec2::new((panel.width() - MORE_PAD * 2.0).max(10.0), MORE_ROW_H),
    )
}

/// 指针位置对应的菜单行（不在任何行返回 None）。
pub(crate) fn more_menu_row_at(panel: Rect, rows: usize, pt: Pos2) -> Option<usize> {
    if rows == 0 || !panel.contains(pt) {
        return None;
    }
    (0..rows).find(|&i| more_menu_row_rect(panel, i).contains(pt))
}

/// 菜单绘制指令（独立浮窗用）：圆角卡片 + 每行（悬停高亮）+ 左侧文案 + 右侧辅助文字
/// （片头 / 片尾偏移量，未设置显示灰色「未设置」；换线路 / 换解析不占右侧列）。
pub(crate) fn more_menu_ops(
    panel: Rect,
    items: &[MoreRow],
    hover: Option<usize>,
) -> Vec<crate::win::OverlayOp> {
    use crate::win::OverlayOp;
    let w = panel.width();
    let h = panel.height();
    let mut ops: Vec<OverlayOp> = Vec::with_capacity(items.len() * 3 + 2);
    ops.push(OverlayOp::RoundRect {
        rect: [0.0, 0.0, w, h],
        radius: 12.0,
        fill: Some((18, 22, 33)),
        stroke: Some(((54, 64, 86), 1.0)),
    });
    if items.is_empty() {
        ops.push(OverlayOp::Text {
            rect: [MORE_PAD, MORE_PAD, w - MORE_PAD * 2.0, MORE_ROW_H],
            text: "暂无可切换的线路或解析".to_string(),
            size: 13.0,
            rgb: (140, 150, 170),
            align: 1,
        });
        return ops;
    }
    for (i, row) in items.iter().enumerate() {
        let r = more_menu_row_rect(panel, i);
        let rx = r.left() - panel.left();
        let ry = r.top() - panel.top();
        if hover == Some(i) {
            ops.push(OverlayOp::RoundRect {
                rect: [rx + 2.0, ry + 3.0, r.width() - 4.0, r.height() - 6.0],
                radius: 8.0,
                fill: Some((44, 56, 84)),
                stroke: None,
            });
        }
        let is_mark = matches!(row.btn, PlayerBtn::MarkIntro | PlayerBtn::MarkOutro);
        // v0.3.45：广告过滤行同样占右侧辅助列（显示 开 / 关）；v0.3.54：下载本集行显示任务状态
        let has_sub = is_mark || matches!(row.btn, PlayerBtn::AdFilter | PlayerBtn::Download);
        let sub_w = if has_sub { 72.0 } else { 0.0 };
        ops.push(OverlayOp::Text {
            rect: [rx + 14.0, ry, r.width() - 28.0 - sub_w, r.height()],
            text: row.label.to_string(),
            size: 14.0,
            rgb: if hover == Some(i) {
                (236, 240, 248)
            } else {
                (206, 214, 230)
            },
            align: 0,
        });
        if has_sub {
            // 片头 / 片尾未记录显示灰色「未设置」；下载本集无任务时不显示右侧文字
            let sub_opt = match (&row.sub, row.sub_active) {
                (Some(t), true) => Some((t.clone(), (255, 226, 156))),
                (Some(t), false) if !is_mark => Some((t.clone(), (140, 150, 170))),
                _ if is_mark => Some(("未设置".to_string(), (140, 150, 170))),
                _ => None,
            };
            if let Some((text, rgb)) = sub_opt {
                ops.push(OverlayOp::Text {
                    rect: [rx + r.width() - 14.0 - sub_w, ry, sub_w, r.height()],
                    text,
                    size: 12.5,
                    rgb,
                    align: 2,
                });
            }
        }
    }
    ops
}

// ───────────────────────────── 「更多」菜单行悬停说明（v0.3.31） ─────────────────────────────

pub(crate) const MORE_TIP_FONT: f32 = 12.5;
pub(crate) const MORE_TIP_PAD: f32 = 10.0;
pub(crate) const MORE_TIP_LINE_H: f32 = 18.0;

/// 「更多」菜单某行的友好说明（悬停该行时在菜单左侧弹出说明浮窗；按行拆开防止单行过长）。
pub(crate) fn more_row_help(btn: PlayerBtn) -> Option<&'static [&'static str]> {
    Some(match btn {
        PlayerBtn::MarkIntro => &[
            "左键点击：把当前播放位置记为片头，",
            "后续每集自动跳过片头",
            "右键点击：清除已设置的片头偏移",
            "悬停本行滚动滚轮：微调偏移（每格 ±1 秒）",
        ],
        PlayerBtn::MarkOutro => &[
            "左键点击：把当前播放位置记为片尾，",
            "后续每集播到片尾前自动切下一集",
            "右键点击：清除已设置的片尾偏移",
            "悬停本行滚动滚轮：微调偏移（每格 ±1 秒）",
        ],
        PlayerBtn::Source => &[
            "当前线路打不开、播放卡顿或缺少剧集时，",
            "换一条线路重新加载本集",
        ],
        PlayerBtn::Reparse => &[
            "片源需要网页 / 接口解析才能取得播放地址，",
            "或解析失败、播放出错时，换一个解析器重试",
        ],
        PlayerBtn::AdFilter => &[
            "自动删除片源（m3u8）里插播的广告分片：",
            "片头 / 片中 / 片尾的短广告块会被识别并跳过",
            "左键点击切换 开 / 关，默认开启；",
            "切换后从下一次起播 / 换集 / 换线路开始生效",
            "已烧进画面的广告、水印无法通过本功能去除",
        ],
        PlayerBtn::Download => &[
            "把当前这一集加入后台下载（用当前线路 / 当前解析结果；",
            "开启广告过滤时，HLS 下载自动跳过广告分片）",
            "下载中再点 = 提示进度；已暂停 / 失败时点 = 继续 / 重试",
            "退出播放界面不中断，进度与任务在顶栏「下载」页查看",
            "下载完成后自动进入本地视频，可播放 / 投屏",
        ],
        _ => return None,
    })
}

/// 菜单行说明浮窗矩形：在菜单面板左侧 8px，纵向对齐悬停行中心；夹在屏幕内。
pub(crate) fn more_tip_geom(screen: Rect, panel: Rect, row: Rect, lines: &[&str]) -> Rect {
    let tw = lines
        .iter()
        .map(|l| theme::text_w(l, MORE_TIP_FONT))
        .fold(0.0_f32, f32::max);
    let w = (tw + MORE_TIP_PAD * 2.0)
        .clamp(150.0, 360.0)
        .min((screen.width() - 16.0).max(120.0));
    let h = MORE_TIP_PAD * 2.0 + lines.len().max(1) as f32 * MORE_TIP_LINE_H;
    let x = (panel.left() - 8.0 - w).max(screen.left() + 8.0);
    let top = screen.top() + 8.0;
    let y = (row.center().y - h / 2.0).clamp(top, (screen.bottom() - 8.0 - h).max(top));
    Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, h))
}

/// 菜单行说明浮窗的绘制指令：圆角 8 深色卡片 + 每行一条 12.5px 文字。
pub(crate) fn more_tip_ops(rect: Rect, lines: &[&str]) -> Vec<crate::win::OverlayOp> {
    use crate::win::OverlayOp;
    let w = rect.width();
    let h = rect.height();
    let mut ops = Vec::with_capacity(lines.len() + 1);
    ops.push(OverlayOp::RoundRect {
        rect: [0.0, 0.0, w, h],
        radius: 8.0,
        fill: Some((18, 22, 33)),
        stroke: Some(((54, 64, 86), 1.0)),
    });
    for (i, line) in lines.iter().enumerate() {
        ops.push(OverlayOp::Text {
            rect: [
                MORE_TIP_PAD,
                MORE_TIP_PAD + i as f32 * MORE_TIP_LINE_H,
                w - MORE_TIP_PAD * 2.0,
                MORE_TIP_LINE_H,
            ],
            text: (*line).to_string(),
            size: MORE_TIP_FONT,
            rgb: (214, 222, 236),
            align: 0,
        });
    }
    ops
}

/// 「选集」入口文案：`选集 3/24`（超过 999 集时只显示「选集」，避免把入口撑宽）。
fn ep_btn_label(ep_idx: usize, ep_total: usize) -> String {
    if ep_total > 999 {
        return "选集".to_string();
    }
    let cur = ep_idx.min(ep_total.saturating_sub(1)) + 1;
    format!("选集 {}/{}", cur, ep_total)
}

/// 画面点击切换暂停 / 播放的命中判定（纯函数，便于测试）：
/// 只在鼠标左键「按下沿」、正在本机播放（非投屏）、没有面板 / 浮窗 / 信息卡片挡住、且光标落在画面区时触发。
pub(crate) fn video_click_toggles(
    down: bool,
    prev_down: bool,
    playing: bool,
    overlay_open: bool,
    cursor: Option<Pos2>,
    video: Rect,
) -> bool {
    down && !prev_down && playing && !overlay_open && cursor.map(|c| video.contains(c)).unwrap_or(false)
}

/// 控制条高度（窗口 / 全屏；v0.3.30：进度条下方新增一行左对齐时间，控制条略增高）
pub(crate) const BAR_H_WIN: f32 = 104.0;
pub(crate) const BAR_H_FS: f32 = 84.0;
/// 控制条按钮行中线相对控制条顶部的偏移（窗口 / 全屏）；v0.3.23 起进度条移到按钮行上方。
pub(crate) const BAR_ROW_WIN: f32 = 68.0;
pub(crate) const BAR_ROW_FS: f32 = 58.0;
/// 左侧「i」圆圈与剧名之间在圆圈右侧留的空隙
pub(crate) const INFO_TITLE_GAP: f32 = 8.0;

/// 「选集」胶囊内的文字字号（v0.3.30：放大并改用强调色描边 + 强调色文字，更显眼）
pub(crate) const EP_CHIP_FONT: f32 = 13.5;
/// 「选集」胶囊高度（窗口 / 全屏；v0.3.30 从「与剧名等高」放大到明显可点的胶囊）
pub(crate) fn ep_chip_h(fullscreen: bool) -> f32 {
    if fullscreen {
        26.0
    } else {
        30.0
    }
}

/// 剧名旁「选集」入口几何（纯计算，便于测试）：返回 (截断后的剧名, 入口矩形)。
/// 左侧先放「i」视频信息圆圈，剧名从圆圈右侧开始；v0.3.26：选集胶囊与剧名同等高度（= 剧名字号），
/// 并与剧名文字中线对齐。`ep_label` 为空（非点播 / 只有 1 集）时不画入口，剧名可用满左侧信息区。
pub(crate) fn ep_chip_geom(
    screen: Rect,
    fullscreen: bool,
    bar_top: f32,
    title: &str,
    ep_label: &str,
) -> (String, Option<Rect>) {
    let left_pad = if fullscreen { 24.0 } else { 22.0 };
    let left_w = if fullscreen {
        (screen.width() * 0.24).clamp(170.0, 320.0)
    } else {
        (screen.width() * 0.30).clamp(240.0, 400.0)
    };
    let (title_size, title_y) = title_metrics(fullscreen, bar_top);
    let x0 = screen.left() + left_pad;
    let icon_w = info_btn_r(fullscreen) * 2.0 + INFO_TITLE_GAP;
    let title_x = x0 + icon_w;
    let avail = (left_w - 8.0).max(80.0);
    let title_avail = (avail - icon_w).max(40.0);
    if ep_label.is_empty() {
        return (theme::truncate(title, title_avail, title_size), None);
    }
    // v0.3.30：入口放大成明显的强调色胶囊（窗口高 30 / 全屏 26），与剧名中线对齐
    let chip_h = ep_chip_h(fullscreen);
    let chip_w = (theme::text_w(ep_label, EP_CHIP_FONT) + chip_h * 1.3).clamp(chip_h * 2.6, 168.0);
    let title_max = (title_avail - chip_w - 12.0).max(40.0);
    let t = theme::truncate(title, title_max, title_size);
    let tw = theme::text_w(&t, title_size);
    let cx = (title_x + tw + 12.0).min(title_x + title_avail - chip_w).max(title_x);
    let title_cy = title_y + title_size / 2.0;
    let chip = Rect::from_min_size(Pos2::new(cx, title_cy - chip_h / 2.0), Vec2::new(chip_w, chip_h));
    (t, Some(chip))
}

// ───────────────────────────── 选集浮窗 ─────────────────────────────

const EP_COLS: usize = 6;
const EP_CHIP_H: f32 = 36.0;
const EP_GAP: f32 = 8.0;
const EP_MAX_ROWS: usize = 7;
const EP_PAD: f32 = 16.0;
const EP_HEAD_H: f32 = 62.0;
const EP_FOOT_H: f32 = 48.0;
/// 鼠标离开「选集」按钮与浮窗后，浮窗保留的时间（便于从按钮平滑移到浮窗上）
const EP_HOVER_GRACE: Duration = Duration::from_millis(280);

/// 选集浮窗底部「上一集 / 下一集」按钮矩形（纯计算，便于测试）：
/// v0.3.19 从头部挪到底部左侧——鼠标在控制条上的选集入口时，这是离鼠标最近的一排，横向移动一点点就能点到。
pub(crate) fn ep_quick_rects(panel: Rect) -> (Rect, Rect) {
    let w = 80.0;
    let h = 30.0;
    let gap = 8.0;
    let bottom_pad = 9.0;
    let y = panel.bottom() - bottom_pad - h;
    let prev = Rect::from_min_size(Pos2::new(panel.left() + EP_PAD, y), Vec2::new(w, h));
    let next = Rect::from_min_size(Pos2::new(prev.right() + gap, y), Vec2::new(w, h));
    (prev, next)
}

/// 选集浮窗几何（纯计算，便于测试）：浮在控制条上方、水平对齐「选集」按钮并夹在屏幕内。
#[derive(Clone, Copy, Debug)]
pub(crate) struct EpPanelGeom {
    pub panel: Rect,
    pub grid: Rect,
    pub cols: usize,
    pub chip_w: f32,
    pub rows_total: usize,
    pub grid_h: f32,
    pub content_h: f32,
    pub max_scroll: f32,
}

impl EpPanelGeom {
    fn row_h(&self) -> f32 {
        EP_CHIP_H + EP_GAP
    }

    fn chip_rect(&self, idx: usize, scroll: f32) -> Rect {
        let r = idx / self.cols;
        let c = idx % self.cols;
        Rect::from_min_size(
            Pos2::new(
                self.grid.left() + c as f32 * (self.chip_w + EP_GAP),
                self.grid.top() + r as f32 * self.row_h() - scroll,
            ),
            Vec2::new(self.chip_w, EP_CHIP_H),
        )
    }

    /// 把某一行滚到网格视野中央（夹在合法滚动范围里）。
    fn scroll_to_row(&self, row: usize) -> f32 {
        (row as f32 * self.row_h() - (self.grid_h - EP_CHIP_H) / 2.0).clamp(0.0, self.max_scroll)
    }
}

pub(crate) fn ep_panel_geom(screen: Rect, bar_top: f32, anchor: Rect, ep_total: usize) -> EpPanelGeom {
    let cols = EP_COLS;
    let w = 560.0_f32.min(screen.width() - 32.0);
    let rows_total = ep_total.div_ceil(cols).max(1);
    // 浮窗在控制条上方，与屏幕顶部留 16px；窗口很矮时按可用高度减少可见行数
    let avail = (bar_top - 10.0 - screen.top() - 16.0).max(200.0);
    let chrome = EP_HEAD_H + EP_FOOT_H;
    let max_rows_by_h =
        (((avail - chrome + EP_GAP) / (EP_CHIP_H + EP_GAP)).floor().max(1.0)) as usize;
    let rows_vis = rows_total.min(EP_MAX_ROWS).min(max_rows_by_h);
    let grid_h = rows_vis as f32 * EP_CHIP_H + (rows_vis.saturating_sub(1)) as f32 * EP_GAP;
    let grid_w = w - EP_PAD * 2.0;
    let chip_w = (grid_w - EP_GAP * (cols as f32 - 1.0)) / cols as f32;
    let content_h = rows_total as f32 * EP_CHIP_H + (rows_total.saturating_sub(1)) as f32 * EP_GAP;
    let h = chrome + grid_h;
    let max_x = (screen.right() - 16.0 - w).max(screen.left() + 16.0);
    let x = (anchor.center().x - w / 2.0).clamp(screen.left() + 16.0, max_x);
    let bottom = bar_top - 10.0;
    let panel = Rect::from_min_size(Pos2::new(x, bottom - h), Vec2::new(w, h));
    let grid = Rect::from_min_size(
        Pos2::new(panel.left() + EP_PAD, panel.top() + EP_HEAD_H),
        Vec2::new(grid_w, grid_h),
    );
    EpPanelGeom {
        panel,
        grid,
        cols,
        chip_w,
        rows_total,
        grid_h,
        content_h,
        max_scroll: (content_h - grid_h).max(0.0),
    }
}

/// 剧集网格里的键盘光标移动：左右 ±1，上下 ±一行（列数 `cols`）；越界夹住，末行不满时贴到该行末尾。
pub(crate) fn ep_move_cursor(cur: usize, n: usize, dx: i32, dy: i32, cols: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let cols = cols.max(1);
    let cur = cur.min(n - 1);
    let max_row = (n - 1) / cols;
    let row = ((cur / cols) as i32 + dy).clamp(0, max_row as i32) as usize;
    let row_start = row * cols;
    let row_n = (n - row_start).min(cols);
    let col = ((cur % cols) as i32 + dx).clamp(0, row_n as i32 - 1) as usize;
    row_start + col
}

// ───────────────────────────── 控制条自动隐藏 & 视频信息（v0.3.14） ─────────────────────────────

/// 默认鼠标静止多少秒后自动隐藏底部控制栏（v0.3.23 抽为配置项 `native.json` 的 `ctrl_hide_secs`）
pub(crate) const CTRL_IDLE_SECS: u64 = 10;
/// 暂停时画面正中大号「播放」浮标的直径（逻辑像素，v0.3.19）
pub(crate) const PAUSE_BADGE_D: f32 = 136.0;

/// 控制条自动隐藏的等待毫秒数（纯函数便于测试）：`secs = 0` 表示永不隐藏（返回 None）。
pub(crate) fn ctrl_idle_ms(secs: u64) -> Option<u64> {
    if secs == 0 {
        None
    } else {
        Some(secs.saturating_mul(1000))
    }
}

/// 显隐（自动隐藏）模式下控制条浮窗显示时的整窗不透明度（v0.3.62）：半透明地浮在画面之上，
/// 仍能透出后面的播放画面；淡入淡出在 0 ↔ 该值之间渐变。
pub(crate) const CTRL_AUTO_SHOW_ALPHA: f32 = 0.8;

/// 控制条自动隐藏是否启用（`ctrl_hide_secs != 0`；0 = 永不隐藏）。
pub(crate) fn ctrl_auto_hide(secs: u64) -> bool {
    ctrl_idle_ms(secs).is_some()
}

/// 控制条显示时的整窗不透明度（v0.3.62）：显隐模式下为半透明 `CTRL_AUTO_SHOW_ALPHA`；
/// 未启用显隐（永不隐藏）模式下为 1.0 不透明（此时画面区底部让出控制条高度，控制条不叠在画面上）。
pub(crate) fn ctrl_shown_alpha(ctrl_hide_secs: u64) -> f32 {
    if ctrl_auto_hide(ctrl_hide_secs) {
        CTRL_AUTO_SHOW_ALPHA
    } else {
        1.0
    }
}

/// 画面区矩形（v0.3.62）：
/// - 显隐模式（自动隐藏）：恒定铺满整屏，控制条半透明浮在画面上、按需淡入淡出，画面区尺寸不变；
/// - 未启用显隐（永不隐藏）：底部让出控制条高度（`base_bar_top` 以上为画面区），控制条不遮挡画面。
pub(crate) fn player_video_rect(screen: Rect, base_bar_top: f32, auto_hide: bool) -> Rect {
    if auto_hide {
        Rect::from_min_max(screen.min, screen.max)
    } else {
        Rect::from_min_max(screen.min, Pos2::new(screen.right(), base_bar_top))
    }
}

/// 是否显示暂停大浮标（纯函数，v0.3.19）：本机播放中、已暂停、且没有被投屏面板 / 选集浮窗盖住
/// （v0.3.21 起视频信息卡片是独立浮窗、不遮画面中心，不再影响浮标）。
pub(crate) fn pause_badge_wanted(
    status: PlayStatus,
    paused: bool,
    casting: bool,
    overlay_open: bool,
) -> bool {
    paused && matches!(status, PlayStatus::Playing) && !casting && !overlay_open
}
/// 「i」圆圈半径（v0.3.24：缩小到与剧名文字等高——窗口模式 18px 字 → r=9，全屏 15.5px 字 → r=7.75）。
/// 圆圈直径 = 剧名字号，纵向中心 = 剧名文字中线（见 `info_btn_center` / `title_metrics`）。
pub(crate) fn info_btn_r(fullscreen: bool) -> f32 {
    if fullscreen {
        7.75
    } else {
        9.0
    }
}
/// 剧名文字的字号与左上角 y（窗口 / 全屏同一套公式，绘制与「i」图标对齐共用）。
pub(crate) fn title_metrics(fullscreen: bool, bar_top: f32) -> (f32, f32) {
    let row_cy = if fullscreen { bar_top + BAR_ROW_FS } else { bar_top + BAR_ROW_WIN };
    let size = if fullscreen { 15.5 } else { 18.0 };
    let y = if fullscreen { row_cy - 8.0 } else { row_cy - 12.5 };
    (size, y)
}
pub(crate) const INFO_CARD_W: f32 = 480.0;
pub(crate) const INFO_PAD: f32 = 16.0;
pub(crate) const INFO_LABEL_W: f32 = 62.0;
pub(crate) const INFO_HEAD_H: f32 = 62.0;
pub(crate) const INFO_ROW_H: f32 = 20.0;
pub(crate) const INFO_URL_LINE_H: f32 = 16.5;
/// 地址块右侧「复制」按钮边长与文字到按钮的间距（v0.3.31）
pub(crate) const INFO_COPY_BTN: f32 = 20.0;
pub(crate) const INFO_COPY_GAP: f32 = 6.0;

/// 「i」圆圈中心（v0.3.23：移到最左侧——剧名左边；v0.3.24：缩小后与剧名文字等高、垂直居中对齐文字）。
pub(crate) fn info_btn_center(screen: Rect, fullscreen: bool, bar_top: f32) -> Pos2 {
    let left_pad = if fullscreen { 24.0 } else { 22.0 };
    let r = info_btn_r(fullscreen);
    let (_size, title_y) = title_metrics(fullscreen, bar_top);
    Pos2::new(screen.left() + left_pad + r, title_y + r)
}

fn fmt_fps(fps: f64) -> String {
    if !fps.is_finite() || fps <= 0.0 {
        return String::new();
    }
    if (fps - fps.round()).abs() < 0.005 {
        format!("{} fps", fps.round() as i64)
    } else {
        format!("{:.2} fps", fps)
    }
}

pub(crate) fn fmt_bitrate(bps: f64) -> String {
    if !bps.is_finite() || bps <= 0.0 {
        return String::new();
    }
    if bps >= 1_000_000.0 {
        format!("{:.2} Mbps", bps / 1_000_000.0)
    } else {
        format!("{} kbps", ((bps / 1000.0).round() as i64).max(1))
    }
}

fn fmt_hz(hz: i64) -> String {
    if hz <= 0 {
        return String::new();
    }
    if hz % 1000 == 0 {
        format!("{} kHz", hz / 1000)
    } else {
        format!("{} Hz", hz)
    }
}

/// 信息卡片里的地址行（标签 + 地址 + 最多折行数，v0.3.16）：
/// - `播放地址`：片源地址（优先解析后的最终地址，没有则原始地址，都没有给占位说明）；
/// - `转码地址`：仅老设备兼容投屏中且中继已启动时出现——本机转码 / 封装的 MPEG-TS 中继地址
///   （`http://<本机 IP>:<端口>/cast/<token>.ts`，即真正下发给电视的地址；普通投屏电视直接拉片源地址，不另列）；
/// - `原始地址`：与解析后地址不同时另列。
pub(crate) fn info_url_rows(
    resolved: &str,
    raw_url: &str,
    cast_url: Option<&str>,
) -> Vec<(&'static str, String, usize)> {
    let resolved_t = resolved.trim();
    let raw_t = raw_url.trim();
    let play_url = if !resolved_t.is_empty() {
        resolved_t.to_string()
    } else if !raw_t.is_empty() {
        raw_t.to_string()
    } else {
        "（尚未解析出播放地址）".to_string()
    };
    let mut rows: Vec<(&'static str, String, usize)> = vec![("播放地址", play_url, 3)];
    if let Some(u) = cast_url {
        let u = u.trim();
        if !u.is_empty() {
            rows.push(("转码地址", u.to_string(), 2));
        }
    }
    // 原始地址：只在解析出最终地址、且与原始地址不同时另列（没有最终地址时播放地址本身就是原始地址）
    if !resolved_t.is_empty() && !raw_t.is_empty() && raw_t != resolved_t {
        rows.push(("原始地址", raw_t.to_string(), 2));
    }
    rows
}

/// 信息卡片里的技术信息行（标签 + 值）：视频编码、画面、音频编码、解码方式、码率。
/// 投屏中本机不解码：只给一行说明（标题 / 地址仍由卡片头部与地址块展示）。
pub(crate) fn info_tech_rows(info: &MediaInfo, casting: bool) -> Vec<(&'static str, String)> {
    let mut rows: Vec<(&'static str, String)> = Vec::new();
    if casting {
        rows.push(("状态", "投屏中：由电视播放，本机不解码".to_string()));
        return rows;
    }
    let vc = if info.video_codec.is_empty() {
        info.video_format.clone()
    } else if info.video_format.is_empty()
        || info
            .video_codec
            .to_ascii_lowercase()
            .contains(&info.video_format.to_ascii_lowercase())
    {
        info.video_codec.clone()
    } else {
        format!("{}（{}）", info.video_codec, info.video_format)
    };
    if !vc.is_empty() {
        rows.push(("视频编码", vc));
    }
    let mut pic: Vec<String> = Vec::new();
    if info.width > 0 && info.height > 0 {
        pic.push(format!("{} × {}", info.width, info.height));
    }
    let fps = fmt_fps(info.fps);
    if !fps.is_empty() {
        pic.push(fps);
    }
    if !pic.is_empty() {
        rows.push(("画面", pic.join(" · ")));
    }
    let mut ac: Vec<String> = Vec::new();
    if !info.audio_codec.is_empty() {
        ac.push(info.audio_codec.clone());
    }
    let hz = fmt_hz(info.sample_rate);
    if !hz.is_empty() {
        ac.push(hz);
    }
    if info.channels > 0 {
        ac.push(format!("{} 声道", info.channels));
    }
    if !ac.is_empty() {
        rows.push(("音频编码", ac.join(" · ")));
    }
    if !info.hwdec.is_empty() {
        let d = if info.hwdec == "no" {
            "软件解码".to_string()
        } else {
            format!("硬件解码（{}）", info.hwdec)
        };
        rows.push(("解码方式", d));
    } else if !info.video_codec.is_empty() {
        // 只有编码信息、拿不到 hwdec 时按软解显示；WebView2 引擎（v0.3.22）只有分辨率、
        // 编码 / 硬解都由浏览器内部处理，没有这一行
        rows.push(("解码方式", "软件解码".to_string()));
    }
    let vb = fmt_bitrate(info.video_bitrate);
    let ab = fmt_bitrate(info.audio_bitrate);
    if !vb.is_empty() || !ab.is_empty() {
        let mut parts = Vec::new();
        if !vb.is_empty() {
            parts.push(format!("视频 {}", vb));
        }
        if !ab.is_empty() {
            parts.push(format!("音频 {}", ab));
        }
        rows.push(("码率", parts.join(" · ")));
    }
    rows
}

/// 信息卡片里的「来源」行（v0.3.18）：原先显示在剧名底下的那行信息（集数 / 集名 / 站点 / 线路 / 解析 / 投屏中）
/// 收敛进视频信息卡片，控制条只留剧名 + 选集入口。
pub(crate) struct SourceCtx<'a> {
    pub ep_idx: usize,
    pub ep_total: usize,
    pub ep_name: &'a str,
    pub site_name: &'a str,
    pub via: &'a str,
    /// 1 起的解析器序号（手动指定的解析器）
    pub parse_no: Option<usize>,
    pub cast_name: Option<&'a str>,
    pub live_ch: usize,
    pub live_total: usize,
    /// 本地视频（v0.3.53）：文件大小（字节；0 = 未知 / 非本地）
    pub local_size: u64,
}

pub(crate) fn info_source_rows(kind: PlayerKind, s: &SourceCtx) -> Vec<(&'static str, String)> {
    let mut rows: Vec<(&'static str, String)> = Vec::new();
    match kind {
        PlayerKind::Vod => {
            if s.ep_total > 0 {
                rows.push(("剧集", format!("第 {} / {} 集", s.ep_idx + 1, s.ep_total)));
            }
            if !s.ep_name.trim().is_empty() {
                rows.push(("集名", s.ep_name.trim().to_string()));
            }
            if !s.site_name.trim().is_empty() {
                rows.push(("站点", s.site_name.trim().to_string()));
            }
            if !s.via.trim().is_empty() {
                rows.push(("线路", s.via.trim().to_string()));
            }
            if let Some(n) = s.parse_no {
                rows.push(("解析", format!("解析#{}", n)));
            }
        }
        PlayerKind::Live => {
            if s.live_total > 0 {
                rows.push(("频道", format!("第 {} / {} 台", s.live_ch + 1, s.live_total)));
            }
            if s.live_total > 0 {
                rows.push(("来源", "频道列表来自当前直播源".to_string()));
            }
        }
        PlayerKind::Local => {
            let sz = crate::local::fmt_size(s.local_size);
            let src = if sz.is_empty() {
                "本地文件".to_string()
            } else {
                format!("本地文件 · {}", sz)
            };
            rows.push(("来源", src));
        }
    }
    if let Some(cn) = s.cast_name {
        rows.push(("投屏", format!("投屏中：{}", cn)));
    }
    rows
}

/// 按字符数把长地址折行（最多 `max_lines` 行；截断时末行以省略号结尾）。
pub(crate) fn wrap_chars(s: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    let max_chars = max_chars.max(8);
    let max_lines = max_lines.max(1);
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() && out.len() < max_lines {
        let end = (i + max_chars).min(chars.len());
        let mut line: String = chars[i..end].iter().collect();
        if out.len() + 1 == max_lines && end < chars.len() {
            line.pop();
            line.push('…');
        }
        out.push(line);
        i = end;
    }
    out
}

/// 信息卡片高度：头部 + 技术行（20px/行）+ 地址块（16.5px/行）+ 上下留白。
pub(crate) fn info_card_height(tech_rows: usize, url_line_counts: &[usize]) -> f32 {
    let mut h = INFO_HEAD_H + tech_rows as f32 * INFO_ROW_H;
    let url_lines: usize = url_line_counts.iter().sum();
    if url_lines > 0 {
        if tech_rows > 0 {
            h += 6.0;
        }
        h += url_lines as f32 * INFO_URL_LINE_H;
    }
    h + 12.0
}

/// 信息卡片矩形：贴在「i」圆圈与控制条上方；v0.3.23「i」移到最左侧后改为左对齐到圆圈、
/// 夹在屏幕内；顶部不越界。
pub(crate) fn info_card_rect(screen: Rect, anchor: Pos2, bar_top: f32, h: f32, fullscreen: bool) -> Rect {
    let w = INFO_CARD_W.min((screen.width() - 32.0).max(240.0));
    let min_x = screen.left() + 12.0;
    let max_x = (screen.right() - 12.0 - w).max(min_x);
    let x = (anchor.x - info_btn_r(fullscreen)).clamp(min_x, max_x);
    let top = (bar_top - 12.0 - h).max(screen.top() + 12.0);
    Rect::from_min_size(Pos2::new(x, top), Vec2::new(w, h))
}

fn draw_info_icon(p: &egui::Painter, pal: &theme::Palette, center: Pos2, hovered: bool, r: f32) {
    let fill = if hovered { pal.accent_deep } else { Color32::from_rgb(24, 29, 44) };
    let border = if hovered { pal.accent } else { Color32::from_rgb(58, 69, 94) };
    p.circle_filled(center, r, fill);
    p.circle_stroke(center, r, Stroke::new((r * 0.14).clamp(0.9_f32, 1.2_f32), border));
    let col = if hovered { pal.accent_soft } else { pal.dim };
    // 小写 i：上面一个圆点 + 下面一根圆角竖条；按原 r=14 的比例随半径缩放（v0.3.24 缩小后仍清晰）
    let k = r / 14.0;
    p.circle_filled(Pos2::new(center.x, center.y - 5.2 * k), 1.9 * k, col);
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(center.x - 1.7 * k, center.y - 1.6 * k),
            Vec2::new(3.4 * k, 8.2 * k),
        ),
        Rounding::same(1.6 * k),
        col,
    );
}

/// 视频信息卡片里的文字行（逻辑坐标相对卡片左上角；v0.3.21 起卡片改由独立浮窗用 GDI 绘制，
/// 悬停时不再隐藏 mpv 子窗口，视频保持可见）。布局与截断规则沿用 egui 版本：头部标题 /
/// 副标题、技术行（标签在左、值在 x+62，行距 20）、地址块（等宽 11.5px、行高 16.5px）。
/// 颜色取自播放器深色调色板；头部分隔线由浮窗自绘。
pub(crate) fn info_card_ops(
    card: Rect,
    subtitle: &str,
    tech: &[(&'static str, String)],
    urls: &[(&'static str, Vec<String>)],
    pal: &theme::Palette,
) -> Vec<crate::win::InfoCardText> {
    let rgb = |c: egui::Color32| (c.r(), c.g(), c.b());
    let mut out: Vec<crate::win::InfoCardText> = Vec::new();
    let x = INFO_PAD;
    let right = card.width() - INFO_PAD;
    let vx = x + INFO_LABEL_W;
    let vw = (right - vx).max(40.0);
    let mut push = |px: f32, py: f32, pw: f32, text: String, size: f32, mono: bool, c: egui::Color32| {
        out.push(crate::win::InfoCardText {
            x: px,
            y: py,
            w: pw,
            text,
            size,
            mono,
            rgb: rgb(c),
        });
    };
    push(x, 12.0, right - x, "视频信息".to_string(), 15.5, false, pal.text);
    push(
        x,
        35.0,
        right - x,
        theme::truncate(subtitle, right - x, 12.0),
        12.0,
        false,
        pal.dim,
    );
    let mut y = INFO_HEAD_H;
    for (label, val) in tech {
        push(x, y, INFO_LABEL_W - 4.0, (*label).to_string(), 12.0, false, pal.dim);
        push(vx, y - 0.5, vw, theme::truncate(val, vw, 12.5), 12.5, false, pal.text);
        y += INFO_ROW_H;
    }
    if !urls.is_empty() {
        if !tech.is_empty() {
            y += 6.0;
        }
        // 地址文字右侧留出复制按钮（20px + 6px 间距），不压住图标
        let vw_url = (vw - INFO_COPY_BTN - INFO_COPY_GAP).max(40.0);
        for (label, lines) in urls {
            for (i, line) in lines.iter().enumerate() {
                if i == 0 {
                    push(x, y + 1.0, INFO_LABEL_W - 4.0, (*label).to_string(), 12.0, false, pal.dim);
                }
                push(vx, y, vw_url, line.clone(), 11.5, true, pal.content);
                y += INFO_URL_LINE_H;
            }
        }
    }
    out
}

/// 信息卡片各地址块右侧的「复制」按钮（逻辑坐标相对卡片左上角；v0.3.31）。
/// `blocks` = (地址类别, 完整地址（空串 = 不可复制，如「尚未解析出播放地址」占位）, 该块显示行数)，
/// 顺序与 `info_card_ops` 的 `urls` 一致；按钮放在每块第一行的最右侧（行高 16.5 与 20px 按钮垂直居中）。
pub(crate) fn info_card_copy_btns(
    card: Rect,
    tech_rows: usize,
    blocks: &[(&'static str, &str, usize)],
) -> Vec<crate::win::InfoCopyBtn> {
    let right = card.width() - INFO_PAD;
    let x = right - INFO_COPY_BTN;
    let mut y = INFO_HEAD_H + tech_rows as f32 * INFO_ROW_H;
    if !blocks.is_empty() && tech_rows > 0 {
        y += 6.0;
    }
    let mut out = Vec::new();
    for (label, url, lines) in blocks {
        let n = (*lines).max(1);
        if !url.is_empty() {
            out.push(crate::win::InfoCopyBtn {
                label,
                x,
                y: y + (INFO_URL_LINE_H - INFO_COPY_BTN) / 2.0,
                w: INFO_COPY_BTN,
                h: INFO_COPY_BTN,
                url: (*url).to_string(),
            });
        }
        y += n as f32 * INFO_URL_LINE_H;
    }
    out
}

/// 计算控制条上每个按钮的矩形（绘制与悬停判定共用同一套布局）。
/// v0.3.30：右侧按钮行整体右对齐——最后一个按钮右缘贴控制条右内边距（与时间标签 / 进度条右缘同列）。
fn layout_player_buttons(
    screen: Rect,
    fullscreen: bool,
    bar_top: f32,
    list: &[(PlayerBtn, String, bool)],
) -> Vec<Rect> {
    let left_pad = if fullscreen { 24.0 } else { 22.0 };
    let left_w = if fullscreen {
        (screen.width() * 0.24).clamp(170.0, 320.0)
    } else {
        (screen.width() * 0.30).clamp(240.0, 400.0)
    };
    let right_pad = if fullscreen { 22.0 } else { 16.0 };
    let btns_cy = if fullscreen { bar_top + BAR_ROW_FS } else { bar_top + BAR_ROW_WIN };
    let bh = if fullscreen { 34.0 } else { 42.0 };
    // 按钮行可用范围：左侧信息块右缘 → 屏幕右缘内边距
    let area_left = screen.left() + left_pad + left_w;
    let area_right = screen.right() - right_pad;
    let area_w = (area_right - area_left).max(120.0);
    let n = list.len();
    let widths: Vec<f32> = list
        .iter()
        .map(|(_, l, _)| {
            let tw: f32 = l.chars().map(|c| if c.is_ascii() { 8.0 } else { 15.0 }).sum();
            (tw + if fullscreen { 22.0 } else { 30.0 })
                .clamp(if fullscreen { 48.0 } else { 56.0 }, if fullscreen { 118.0 } else { 132.0 })
        })
        .collect();
    let gap = if fullscreen { 8.0 } else { 10.0 };
    let total: f32 = widths.iter().sum::<f32>() + gap * (n.saturating_sub(1)) as f32;
    let scale = (area_w / total.max(1.0)).min(1.0);
    let gap = gap * scale;
    let mut x = area_right - total * scale;
    let mut rects = Vec::with_capacity(n);
    for w in widths {
        let w = w * scale;
        rects.push(Rect::from_min_size(
            Pos2::new(x, btns_cy - bh / 2.0),
            Vec2::new(w, bh),
        ));
        x += w + gap;
    }
    rects
}

/// 控制条按钮行高度统一字号（与 theme::draw_button_with_sub 一致）
pub(crate) const CTRL_BTN_FONT: f32 = 15.0;
/// 控制条浮窗淡入 / 淡出时长（毫秒）
pub(crate) const CTRL_FADE_MS: u32 = 140;

/// 进度条命中区（比可见轨道高，方便鼠标点按 / 拖动；不侵占下方按钮行，v0.3.61 从 egui 交互搬到控制条浮窗）
pub(crate) fn progress_hit_rect(track: Rect, bar_top: f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(track.left() - 10.0, bar_top + 2.0),
        Pos2::new(track.right() + 10.0, bar_top + 27.0),
    )
}

/// 控制条浮窗点击命中：先按钮（含「更多」），再选集胶囊，再进度条命中区。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CtrlHit {
    /// 第几个右侧按钮（下标与 `btn_list` 一致）
    Btn(usize),
    /// 「选集」胶囊
    EpChip,
    /// 进度条：比例 0..1（x 换算，已夹在 0..1）
    Progress(f32),
}

pub(crate) fn ctrl_bar_hit(
    pt: Pos2,
    btn_rects: &[Rect],
    ep_chip: Option<Rect>,
    progress_hit: Option<Rect>,
    track: Rect,
) -> Option<CtrlHit> {
    for (i, r) in btn_rects.iter().enumerate() {
        if r.contains(pt) {
            return Some(CtrlHit::Btn(i));
        }
    }
    if let Some(r) = ep_chip {
        if r.contains(pt) {
            return Some(CtrlHit::EpChip);
        }
    }
    if let Some(hit) = progress_hit {
        if hit.contains(pt) {
            let f = ((pt.x - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0);
            return Some(CtrlHit::Progress(f));
        }
    }
    None
}

/// 控制条浮窗的绘制输入（v0.3.61：控制条从 egui 迁到独立分层浮窗后，全部走 GDI 指令绘制）。
/// 所有坐标都是屏幕逻辑坐标；输出指令的坐标相对控制条矩形左上角。
pub(crate) struct CtrlBarPaint<'a> {
    /// 控制条矩形（屏幕底部整条：与屏幕同宽，高 = BAR_H_WIN / BAR_H_FS）
    pub bar: Rect,
    pub fullscreen: bool,
    /// 剧名（已按可用宽度截断）与 title_metrics 给的字号 / 左上角 y
    pub title: &'a str,
    pub title_size: f32,
    pub title_y: f32,
    pub info_center: Pos2,
    pub info_r: f32,
    pub info_hover: bool,
    pub ep_chip: Option<Rect>,
    pub ep_label: &'a str,
    /// 「选集」胶囊高亮（悬停或浮窗已展开）
    pub ep_hot: bool,
    pub btns: &'a [(PlayerBtn, String, bool)],
    pub btn_rects: &'a [Rect],
    pub btn_focus: bool,
    pub btn_idx: usize,
    pub more_open: bool,
    pub casting: bool,
    pub cursor: Option<Pos2>,
    pub time: f64,
    pub dur: f64,
    pub buf_end: f64,
    /// 按住 / 拖动进度条时的预览比例（`None` = 未拖动）
    pub seek_frac: Option<f32>,
    /// 光标是否在进度条命中区（悬停加粗拖柄）
    pub over_progress: bool,
    pub can_seek: bool,
    /// 进度条左下方时间标签文案（拖动 / 悬停时为预览时间）
    pub time_label: &'a str,
    /// 进度条右下方下载速率文案
    pub speed_label: Option<&'a str>,
}

/// 生成控制条浮窗的绘制指令（纯函数，便于单测）。
pub(crate) fn ctrl_bar_ops(v: &CtrlBarPaint) -> Vec<crate::win::OverlayOp> {
    use crate::win::OverlayOp;
    let pal = theme::PLAYER_PAL;
    let rgb = |c: Color32| (c.r(), c.g(), c.b());
    let bar = v.bar;
    let ox = bar.left();
    let oy = bar.top();
    let mut ops: Vec<OverlayOp> = Vec::with_capacity(48 + v.btns.len() * 3);

    // 背景条 + 顶部分隔线
    ops.push(OverlayOp::RoundRect {
        rect: [0.0, 0.0, bar.width(), bar.height()],
        radius: 0.0,
        fill: Some((7, 9, 15)),
        stroke: None,
    });
    ops.push(OverlayOp::Line {
        x0: 0.0,
        y0: 0.0,
        x1: bar.width(),
        y1: 0.0,
        width: 1.0,
        rgb: rgb(pal.line),
    });

    // 「i」视频信息圆圈（与 egui 版 draw_info_icon 同样的圆形 + 小写 i）
    {
        let cx = v.info_center.x - ox;
        let cy = v.info_center.y - oy;
        let r = v.info_r.max(1.0);
        let fill = if v.info_hover {
            pal.accent_deep
        } else {
            Color32::from_rgb(24, 29, 44)
        };
        let border = if v.info_hover {
            pal.accent
        } else {
            Color32::from_rgb(58, 69, 94)
        };
        let bw = (r * 0.14).clamp(0.9, 1.2);
        ops.push(OverlayOp::RoundRect {
            rect: [cx - r, cy - r, r * 2.0, r * 2.0],
            radius: r,
            fill: Some(rgb(fill)),
            stroke: Some((rgb(border), bw)),
        });
        let col = if v.info_hover { pal.accent_soft } else { pal.dim };
        let k = r / 14.0;
        let dr = 1.9 * k;
        ops.push(OverlayOp::RoundRect {
            rect: [cx - dr, cy - 5.2 * k - dr, dr * 2.0, dr * 2.0],
            radius: dr,
            fill: Some(rgb(col)),
            stroke: None,
        });
        ops.push(OverlayOp::RoundRect {
            rect: [cx - 1.7 * k, cy - 1.6 * k, 3.4 * k, 8.2 * k],
            radius: 1.6 * k,
            fill: Some(rgb(col)),
            stroke: None,
        });
    }

    // 剧名（左侧信息块内、圆圈右侧）
    {
        let left_pad = if v.fullscreen { 24.0 } else { 22.0 };
        let left_w = if v.fullscreen {
            (bar.width() * 0.24).clamp(170.0, 320.0)
        } else {
            (bar.width() * 0.30).clamp(240.0, 400.0)
        };
        let title_x = v.info_center.x + v.info_r + INFO_TITLE_GAP;
        let right_limit = match v.ep_chip {
            Some(chip) => chip.left() - 12.0,
            None => bar.left() + left_pad + left_w,
        };
        let tw = (right_limit - title_x).max(10.0);
        let cy = v.title_y + v.title_size / 2.0 - oy;
        ops.push(OverlayOp::Text {
            rect: [title_x - ox, cy - v.title_size * 0.75, tw, v.title_size * 1.5],
            text: v.title.to_string(),
            size: v.title_size,
            rgb: rgb(pal.text),
            align: 0,
        });
    }

    // 「选集」胶囊（强调色胶囊：悬停 / 展开时提亮）
    if let Some(chip) = v.ep_chip {
        let (fill, border, tc) = if v.ep_hot {
            (pal.accent, pal.ring_strong, pal.accent_text)
        } else {
            (pal.accent_deep, pal.accent, pal.accent_soft)
        };
        ops.push(OverlayOp::RoundRect {
            rect: [chip.left() - ox, chip.top() - oy, chip.width(), chip.height()],
            radius: chip.height() / 2.0,
            fill: Some(rgb(fill)),
            stroke: Some((rgb(border), 1.3)),
        });
        ops.push(OverlayOp::Text {
            rect: [chip.left() - ox, chip.top() - oy, chip.width(), chip.height()],
            text: v.ep_label.to_string(),
            size: EP_CHIP_FONT,
            rgb: rgb(tc),
            align: 1,
        });
    }

    // 右侧按钮：主按钮强调色实心；次按钮卡片底 + 描边；投屏中绿边绿字；键盘焦点次按钮画外圈焦点环
    for (i, (btn, label, primary)) in v.btns.iter().enumerate() {
        let Some(rect) = v.btn_rects.get(i).copied() else { continue };
        let focused = v.btn_focus && v.btn_idx == i;
        let hov = v.cursor.map(|c| rect.contains(c)).unwrap_or(false);
        let active = *btn == PlayerBtn::More && v.more_open;
        let hot = hov || active;
        let (fill, tc, stroke, ring, ring_col) = if *btn == PlayerBtn::Cast && v.casting {
            let fill = if hot || focused {
                theme::mix(pal.card_hi, pal.ok, 0.14)
            } else {
                pal.card
            };
            (fill, pal.ok, Some((rgb(pal.ok), 1.5_f32)), focused, pal.ok)
        } else {
            let (fill, tc) = theme::button_fill_colors(&pal, *primary, focused, hot);
            let stroke = if *primary {
                None
            } else {
                let border = if focused || hot {
                    theme::mix(pal.line, pal.accent, 0.5)
                } else {
                    pal.line
                };
                Some((rgb(border), 1.0_f32))
            };
            let ring = focused && theme::button_focus_draws_ring(*primary);
            (fill, tc, stroke, ring, pal.accent)
        };
        ops.push(OverlayOp::RoundRect {
            rect: [rect.left() - ox, rect.top() - oy, rect.width(), rect.height()],
            radius: theme::R_BTN,
            fill: Some(rgb(fill)),
            stroke,
        });
        if ring {
            ops.push(OverlayOp::RoundRect {
                rect: [
                    rect.left() - ox - 1.0,
                    rect.top() - oy - 1.0,
                    rect.width() + 2.0,
                    rect.height() + 2.0,
                ],
                radius: theme::R_BTN + 1.0,
                fill: None,
                stroke: Some((rgb(ring_col), 2.0)),
            });
        }
        ops.push(OverlayOp::Text {
            rect: [rect.left() - ox, rect.top() - oy, rect.width(), rect.height()],
            text: label.clone(),
            size: CTRL_BTN_FONT,
            rgb: rgb(tc),
            align: 1,
        });
    }

    // 进度条 + 时间 / 速率标签
    {
        let dur = v.dur.max(0.0);
        // bar 与屏幕同宽、左右边界一致，progress_* 只用到左右边界与 bar_top（= bar.top()），直接传 bar
        let track = progress_track_rect(bar, v.fullscreen, bar.top());
        let cy = progress_bar_cy(bar.top());
        let tl = track.left() - ox;
        let tw = track.width().max(1.0);
        let cyr = cy - oy;
        let dragging = v.seek_frac.is_some();
        let thick = if dragging || v.over_progress { 6.0 } else { 4.0 };
        let frac = v.seek_frac.unwrap_or(if dur > 0.0 {
            (v.time / dur).clamp(0.0, 1.0) as f32
        } else {
            0.0
        });
        let track_bg = Color32::from_rgb(40, 46, 60);
        ops.push(OverlayOp::RoundRect {
            rect: [tl, cyr - thick / 2.0, tw, thick],
            radius: thick / 2.0,
            fill: Some(rgb(track_bg)),
            stroke: None,
        });
        // 缓冲段（已缓冲 / 已预缓到的位置）
        if let Some(bf) = buffer_frac(v.time, v.buf_end, dur) {
            let bw = tw * bf;
            if bw > 0.5 {
                let buf_col = theme::mix(track_bg, Color32::from_rgb(196, 206, 226), 0.42);
                ops.push(OverlayOp::RoundRect {
                    rect: [tl, cyr - thick / 2.0, bw, thick],
                    radius: thick / 2.0,
                    fill: Some(rgb(buf_col)),
                    stroke: None,
                });
            }
        }
        // 已播进度
        if frac > 0.0 {
            ops.push(OverlayOp::RoundRect {
                rect: [tl, cyr - thick / 2.0, tw * frac, thick],
                radius: thick / 2.0,
                fill: Some(rgb(pal.accent)),
                stroke: None,
            });
        }
        // 拖柄（可拖动时始终显示；悬停 / 拖动时放大）
        let knob_x = tl + tw * frac;
        if v.can_seek {
            let kr = if dragging || v.over_progress { 7.5 } else { 5.5 };
            ops.push(OverlayOp::RoundRect {
                rect: [knob_x - kr, cyr - kr, kr * 2.0, kr * 2.0],
                radius: kr,
                fill: Some(rgb(pal.accent)),
                stroke: None,
            });
        }
        let tsize = if v.fullscreen { 13.0 } else { 12.5 };
        let tp = progress_time_pos(bar, v.fullscreen, bar.top());
        ops.push(OverlayOp::Text {
            rect: [tp.x - ox, tp.y - oy - tsize * 0.75, 220.0, tsize * 1.5],
            text: v.time_label.to_string(),
            size: tsize,
            rgb: rgb(pal.dim),
            align: 0,
        });
        if let Some(sl) = v.speed_label {
            if track.width() >= 280.0 {
                let sp = progress_speed_pos(bar, v.fullscreen, bar.top());
                let sw = 220.0_f32.min((sp.x - bar.left() - 4.0).max(40.0));
                ops.push(OverlayOp::Text {
                    rect: [sp.x - ox - sw, sp.y - oy - tsize * 0.75, sw, tsize * 1.5],
                    text: sl.to_string(),
                    size: tsize,
                    rgb: rgb(pal.dim),
                    align: 2,
                });
            }
        }
    }
    ops
}

enum EpIntent {
    Pick(usize),
    Prev,
    Next,
}

/// 选集浮窗的绘制指令（v0.3.23：改为独立弹窗、浮在视频之上，不再为了露出浮窗而隐藏视频导致黑屏）。
/// 返回 (绘制指令, 当前悬停的剧集下标)；指令坐标相对浮窗左上角，颜色与布局沿用原 egui 版本。
pub(crate) fn ep_panel_ops(
    g: &EpPanelGeom,
    ep_idx: usize,
    ep_cursor: usize,
    kbd: bool,
    scroll: f32,
    n: usize,
    cur_name: &str,
    chips: &[(usize, String)],
    pointer: Option<Pos2>,
) -> (Vec<crate::win::OverlayOp>, Option<usize>) {
    use crate::win::OverlayOp;
    let pal = theme::PLAYER_PAL;
    let rgb = |c: Color32| (c.r(), c.g(), c.b());
    let panel = g.panel;
    let ox = panel.left();
    let oy = panel.top();
    let pw = panel.width();
    let ph = panel.height();
    let mut ops: Vec<OverlayOp> = Vec::with_capacity(chips.len() * 3 + 16);
    // 卡片底
    ops.push(OverlayOp::RoundRect {
        rect: [0.0, 0.0, pw, ph],
        radius: 14.0,
        fill: Some((18, 22, 33)),
        stroke: Some(((54, 64, 86), 1.0)),
    });
    // 头部：标题 + 当前集计数 + 当前集名 / 共几集
    let hx = EP_PAD;
    ops.push(OverlayOp::Text {
        rect: [hx, 10.0, 48.0, 24.0],
        text: "选集".to_string(),
        size: 16.0,
        rgb: rgb(pal.text),
        align: 3,
    });
    ops.push(OverlayOp::Text {
        rect: [hx + 40.0, 13.0, (pw - EP_PAD - (hx + 40.0)).max(40.0), 20.0],
        text: format!("第 {} / {} 集", ep_idx + 1, n),
        size: 12.5,
        rgb: rgb(pal.dim),
        align: 3,
    });
    let sub = if cur_name.is_empty() {
        format!("共 {} 集", n)
    } else {
        format!("正在播放：{}", cur_name)
    };
    ops.push(OverlayOp::Text {
        rect: [hx, 33.0, (pw - EP_PAD * 2.0).max(40.0), 20.0],
        text: theme::truncate(&sub, pw - EP_PAD * 2.0, 12.5),
        size: 12.5,
        rgb: rgb(pal.dim),
        align: 3,
    });
    // 头部分隔线
    let line_y = g.grid.top() - 10.0 - oy;
    ops.push(OverlayOp::Line {
        x0: EP_PAD,
        y0: line_y,
        x1: pw - EP_PAD,
        y1: line_y,
        width: 1.0,
        rgb: (36, 43, 60),
    });

    // 剧集网格（按网格裁剪；悬停高亮按指针位置算）
    let grid_rel = [g.grid.left() - ox, g.grid.top() - oy, g.grid.width(), g.grid.height()];
    ops.push(OverlayOp::Clip { rect: grid_rel });
    let mut hover_chip: Option<usize> = None;
    for (idx, label) in chips {
        let idx = *idx;
        let r = g.chip_rect(idx, scroll);
        if r.bottom() <= g.grid.top() || r.top() >= g.grid.bottom() {
            continue;
        }
        let vis = r.intersect(g.grid);
        let hov = pointer.map(|pt| vis.contains(pt)).unwrap_or(false);
        if hov {
            hover_chip = Some(idx);
        }
        let active = idx == ep_idx;
        let ring = kbd && idx == ep_cursor;
        let (fill, tc, border, bw) = if active {
            (
                if hov { theme::mix(pal.accent_deep, pal.accent, 0.16) } else { pal.accent_deep },
                pal.accent_soft,
                if ring { pal.accent } else { pal.accent_deep },
                if ring { 2.0_f32 } else { 1.0_f32 },
            )
        } else if ring {
            (pal.card_hi, pal.text, pal.accent, 2.0_f32)
        } else if hov {
            (pal.card_hi, pal.text, theme::mix(pal.line, pal.accent, 0.55), 1.0_f32)
        } else {
            (Color32::from_rgb(24, 29, 44), pal.btn_text, Color32::from_rgb(42, 50, 68), 1.0_f32)
        };
        ops.push(OverlayOp::RoundRect {
            rect: [r.left() - ox, r.top() - oy, r.width(), r.height()],
            radius: 8.0,
            fill: Some(rgb(fill)),
            stroke: Some((rgb(border), bw)),
        });
        ops.push(OverlayOp::Text {
            rect: [r.left() - ox + 4.0, r.top() - oy, r.width() - 8.0, r.height()],
            text: theme::truncate(label, g.chip_w - 12.0, 13.0),
            size: 13.0,
            rgb: rgb(tc),
            align: 1,
        });
    }
    ops.push(OverlayOp::ClipEnd);
    // 滚动条（仅当一屏放不下时出现）
    if g.max_scroll > 0.0 {
        let tx = panel.right() - 9.0 - ox;
        let ty = g.grid.top() - oy;
        ops.push(OverlayOp::RoundRect {
            rect: [tx, ty, 4.0, g.grid_h],
            radius: 2.0,
            fill: Some((30, 36, 52)),
            stroke: None,
        });
        let thumb_h = (g.grid_h * g.grid_h / g.content_h).clamp(28.0, g.grid_h);
        let thy = (scroll / g.max_scroll) * (g.grid_h - thumb_h);
        ops.push(OverlayOp::RoundRect {
            rect: [tx, ty + thy, 4.0, thumb_h],
            radius: 2.0,
            fill: Some((86, 100, 136)),
            stroke: None,
        });
    }

    // 底部（v0.3.19）：上一集 / 下一集放在浮窗最下面一排左侧，提示文字靠右
    let (prev_r, next_r) = ep_quick_rects(panel);
    let mut quick = |r: Rect, label: &str, enabled: bool| {
        let hov = enabled && pointer.map(|pt| r.contains(pt)).unwrap_or(false);
        let (fill, border, tc) = if !enabled {
            (Color32::from_rgb(22, 26, 38), Color32::from_rgb(38, 45, 62), pal.faint)
        } else if hov {
            (pal.card_hi, pal.accent, pal.text)
        } else {
            (Color32::from_rgb(28, 34, 50), Color32::from_rgb(58, 69, 94), pal.text)
        };
        ops.push(OverlayOp::RoundRect {
            rect: [r.left() - ox, r.top() - oy, r.width(), r.height()],
            radius: 8.0,
            fill: Some(rgb(fill)),
            stroke: Some((rgb(border), 1.0)),
        });
        ops.push(OverlayOp::Text {
            rect: [r.left() - ox, r.top() - oy, r.width(), r.height()],
            text: label.to_string(),
            size: 13.5,
            rgb: rgb(tc),
            align: 1,
        });
    };
    quick(prev_r, "上一集", ep_idx > 0);
    quick(next_r, "下一集", ep_idx + 1 < n);
    let hint = if g.max_scroll > 0.0 {
        "滚轮滚动 · 点击切换 · PgUp / PgDn 上下集"
    } else {
        "点击剧集切换 · PgUp / PgDn 上一集 / 下一集"
    };
    let hint_w = (panel.right() - EP_PAD - 12.0 - next_r.right()).max(60.0);
    ops.push(OverlayOp::Text {
        rect: [next_r.right() - ox + 12.0, prev_r.top() - oy, hint_w, prev_r.height()],
        text: theme::truncate(hint, hint_w, 11.5),
        size: 11.5,
        rgb: rgb(pal.faint),
        align: 2,
    });
    (ops, hover_chip)
}

/// 加载中的旋转圆点指示（v0.3.23）：一圈圆点按时间相位绕中心旋转、由浅到深，提示正在等待。
fn draw_spinner(p: &egui::Painter, center: Pos2, radius: f32, time: f32, color: Color32) {
    let n = 10usize;
    let phase = (time * 1.1).fract();
    for i in 0..n {
        let a = i as f32 / n as f32;
        let ang = (a + phase) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let pos = center + Vec2::new(ang.cos(), ang.sin()) * radius;
        let alpha = ((0.12 + 0.88 * a) * 255.0).round().clamp(0.0, 255.0) as u8;
        let col = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha);
        p.circle_filled(pos, 3.6, col);
    }
}

/// 进度条上「缓冲 / 提前缓存」段的右端比例（v0.3.25）：已缓冲末尾相对总时长的比例。
/// 仅当时长有效、已缓冲位置明显超出当前播放位置时返回 `Some`（否则不画浅色缓冲条）。
pub(crate) fn buffer_frac(time: f64, buf_end: f64, dur: f64) -> Option<f32> {
    if !dur.is_finite() || dur <= 0.0 || !time.is_finite() || !buf_end.is_finite() {
        return None;
    }
    let played = (time.max(0.0) / dur).clamp(0.0, 1.0);
    let buf = (buf_end.max(0.0) / dur).clamp(0.0, 1.0);
    // 已缓冲不超过播放位置（或仅多出不到 0.1% 时）不画，避免遮挡
    if buf > played + 0.001 {
        Some(buf as f32)
    } else {
        None
    }
}

pub(crate) fn fmt_time(sec: f64) -> String {
    if !sec.is_finite() || sec < 0.0 {
        return "00:00".to_string();
    }
    let s = sec as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// 进度条中线 y（v0.3.30：控制条顶部下方 15px）
pub(crate) fn progress_bar_cy(bar_top: f32) -> f32 {
    bar_top + 15.0
}

/// 进度条轨道矩形（v0.3.30：时间显示移到进度条左下方后，进度条拉满 100% 宽度）。
pub(crate) fn progress_track_rect(screen: Rect, fullscreen: bool, bar_top: f32) -> Rect {
    let pad = if fullscreen { 24.0 } else { 22.0 };
    let cy = progress_bar_cy(bar_top);
    Rect::from_min_max(
        Pos2::new(screen.left() + pad, cy - 2.0),
        Pos2::new(screen.right() - pad, cy + 2.0),
    )
}

/// 进度条时间标签位置（v0.3.30：进度条左下方，左对齐轨道左缘）。
pub(crate) fn progress_time_pos(screen: Rect, fullscreen: bool, bar_top: f32) -> Pos2 {
    let track = progress_track_rect(screen, fullscreen, bar_top);
    Pos2::new(track.left(), progress_bar_cy(bar_top) + 17.0)
}

/// 进度条下载速率标签位置（v0.3.48：进度条右下方，右对齐轨道右缘，与时间标签同一行）。
pub(crate) fn progress_speed_pos(screen: Rect, fullscreen: bool, bar_top: f32) -> Pos2 {
    let track = progress_track_rect(screen, fullscreen, bar_top);
    Pos2::new(track.right(), progress_time_pos(screen, fullscreen, bar_top).y)
}

/// v0.3.48：进度条右下方的下载速率文本（`Some("↓ 6.1 MB/s")`；`None` = 不显示）。
/// - 未起播（解析中 / 加载中 / 失败）不显示
/// - 投屏直连（电视自己拉片源，没有本机下载）不显示；老设备兼容中继显示本机转出速率
/// - 本机播放仅 http(s) 地址显示（本地文件没有「下载」可言）
/// - 来源量不到速率（`known == false`）不显示；低于 100 B/s 视作空闲显示 `0 KB/s`
pub(crate) fn speed_label(
    status: PlayStatus,
    casting: bool,
    has_relay: bool,
    url: &str,
    known: bool,
    speed_bps: f64,
) -> Option<String> {
    if !matches!(status, PlayStatus::Playing) {
        return None;
    }
    if casting {
        if !has_relay {
            return None;
        }
    } else {
        let u = url.trim().to_ascii_lowercase();
        if !(u.starts_with("http://") || u.starts_with("https://")) {
            return None;
        }
    }
    if !known {
        return None;
    }
    let bps = if speed_bps.is_finite() && speed_bps >= 100.0 {
        speed_bps
    } else {
        0.0
    };
    Some(format!("↓ {}", crate::components::fmt_speed(bps)))
}

/// 进度条目标时间气泡（`cy` = 进度条中心线，`px` = 预览位置对应的 x）。
/// 64×24 小浮层，中心在预览位置上方 `cy - 25`（浮在控制条上方的画面区），
/// 水平方向夹在轨道两端各内缩 32px 内；轨道过窄（< 64px）时居中。
/// v0.3.30：改用独立分层浮窗（鼠标穿透）显示，浮在视频子窗口之上，不再被正在播放的画面挡住。
pub(crate) fn progress_bubble_rect(track: Rect, cy: f32, px: f32) -> Rect {
    let lo = track.left() + 32.0;
    let hi = track.right() - 32.0;
    let bx = if lo <= hi { px.clamp(lo, hi) } else { track.center().x };
    Rect::from_center_size(Pos2::new(bx, cy - 25.0), Vec2::new(64.0, 24.0))
}

/// 时间气泡的浮窗绘制指令（独立分层浮窗用）：底色圆角 6 + 强调色 1px 描边 + 居中时间文字。
pub(crate) fn time_bubble_ops(rect: Rect, text: &str) -> Vec<crate::win::OverlayOp> {
    use crate::win::OverlayOp;
    let pal = &theme::PLAYER_PAL;
    let rgb = |c: Color32| (c.r(), c.g(), c.b());
    vec![
        OverlayOp::RoundRect {
            rect: [0.0, 0.0, rect.width(), rect.height()],
            radius: 6.0,
            fill: Some(rgb(pal.toast_bg)),
            stroke: Some((rgb(pal.accent), 1.0)),
        },
        OverlayOp::Text {
            rect: [0.0, 0.0, rect.width(), rect.height()],
            text: text.to_string(),
            size: 12.5,
            rgb: rgb(pal.text),
            align: 1,
        },
    ]
}

// ───────────────────────────── toast 样式与排版（v0.3.32） ─────────────────────────────
// 统一改为窗口上部居中（播放界面在画面顶部居中，非播放页面在顶栏下方居中）：
// 圆角 12 的简洁卡片，左侧状态圆点 + 14px 主文字；去掉亮黄整圈粗描边，改柔和细描边 + 轻阴影；
// 超过最大宽度自动折行（最多 3 行），停留时长按文字长度自适应，入场淡入 + 轻微下滑。
pub(crate) const TOAST_RADIUS: f32 = 12.0;
pub(crate) const TOAST_FONT: f32 = 14.0;
pub(crate) const TOAST_LINE_H: f32 = 20.0;
pub(crate) const TOAST_PAD_X: f32 = 16.0;
pub(crate) const TOAST_PAD_Y: f32 = 9.0;
pub(crate) const TOAST_DOT_D: f32 = 7.0;
pub(crate) const TOAST_DOT_GAP: f32 = 9.0;
pub(crate) const TOAST_MAX_LINES: usize = 3;
/// 入场 / 退场淡入淡出时长（ms）
pub(crate) const TOAST_FADE_MS: u64 = 120;
/// 入场从上方滑入的距离（px）
pub(crate) const TOAST_SLIDE: f32 = 6.0;
/// 播放画面上的 toast 固定暗色底与描边（与页面主题无关）
pub(crate) const TOAST_BG_DARK: (u8, u8, u8) = (18, 22, 33);
pub(crate) const TOAST_STROKE_DARK: (u8, u8, u8) = (69, 78, 95);

/// 单字宽度估算：ASCII 半角 ≈ 0.5em，中日韩等全角 = 1em（与雅黑 14px 渲染接近）。
pub(crate) fn toast_char_w(c: char, size: f32) -> f32 {
    if c.is_ascii() {
        size * 0.5
    } else {
        size
    }
}

/// toast 停留时长：按字数自适应 `2.2 秒 + 60ms/字`，夹在 2.2～5 秒。
pub(crate) fn toast_duration_ms(msg: &str) -> u64 {
    (2200 + 60 * msg.chars().count() as u64).clamp(2200, 5000)
}

/// 按最大文字宽度折行（最多 3 行；超出时末行以 `…` 结尾）。
pub(crate) fn toast_lines(msg: &str, max_w: f32) -> Vec<String> {
    let max_w = max_w.max(TOAST_FONT * 3.0);
    let chars: Vec<char> = msg.trim().chars().collect();
    if chars.is_empty() {
        return vec![String::new()];
    }
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0.0_f32;
    let mut truncated = false;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            out.push(std::mem::take(&mut cur));
            cur_w = 0.0;
            i += 1;
            if out.len() >= TOAST_MAX_LINES {
                truncated = i < chars.len();
                break;
            }
            continue;
        }
        let cw = toast_char_w(c, TOAST_FONT);
        if cur_w + cw > max_w && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
            cur_w = 0.0;
            if out.len() >= TOAST_MAX_LINES {
                truncated = true;
                break;
            }
        }
        cur.push(c);
        cur_w += cw;
        i += 1;
    }
    if !truncated && !cur.is_empty() {
        out.push(cur);
    }
    if truncated {
        out.truncate(TOAST_MAX_LINES);
        if let Some(last) = out.last_mut() {
            let mut w: f32 = last.chars().map(|c| toast_char_w(c, TOAST_FONT)).sum();
            while !last.is_empty() && w + toast_char_w('…', TOAST_FONT) > max_w {
                if let Some(ch) = last.pop() {
                    w -= toast_char_w(ch, TOAST_FONT);
                }
            }
            last.push('…');
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

/// toast 卡片排版：返回 (折好的行, 卡片宽, 卡片高)；`max_w` 为卡片最大宽度。
pub(crate) fn toast_layout(msg: &str, max_w: f32) -> (Vec<String>, f32, f32) {
    let pad = TOAST_PAD_X * 2.0 + TOAST_DOT_D + TOAST_DOT_GAP;
    let text_max = (max_w - pad).max(TOAST_FONT * 3.0);
    let lines = toast_lines(msg, text_max);
    let text_w = lines
        .iter()
        .map(|l| l.chars().map(|c| toast_char_w(c, TOAST_FONT)).sum::<f32>())
        .fold(0.0_f32, f32::max);
    let w = (pad + text_w).ceil().max(96.0).min(max_w.max(96.0));
    let h = (TOAST_PAD_Y * 2.0 + lines.len() as f32 * TOAST_LINE_H).ceil();
    (lines, w, h)
}

/// toast 卡片最大宽度：播放画面 `min(560, 屏宽 − 64)`，非播放页面 `min(520, 屏宽 − 48)`。
pub(crate) fn toast_max_w(screen_w: f32, in_player: bool) -> f32 {
    let (cap, margin): (f32, f32) = if in_player { (560.0, 64.0) } else { (520.0, 48.0) };
    cap.min((screen_w - margin).max(200.0))
}

/// toast 卡片位置：水平居中；播放界面窗口模式在画面（客户区）顶部下方 16px、全屏 18px；
/// 非播放页面在顶栏下方 12px。
pub(crate) fn toast_rect(screen: Rect, w: f32, h: f32, in_player: bool, fullscreen: bool) -> Rect {
    let top = if in_player {
        screen.top() + if fullscreen { 18.0 } else { 16.0 }
    } else {
        screen.top() + theme::TOP_H + 12.0
    };
    Rect::from_min_size(Pos2::new(screen.center().x - w / 2.0, top), Vec2::new(w, h))
}

/// 入场 / 退场动画：返回 (整体不透明度 0..1, 纵向偏移 px)。
/// 入场 120ms 淡入并从上方 6px 滑到位（ease-out），退场 120ms 淡出。
pub(crate) fn toast_anim(elapsed_ms: u64, total_ms: u64) -> (f32, f32) {
    let total = total_ms.max(1) as f32;
    let t = (elapsed_ms as f32).clamp(0.0, total);
    let fade = TOAST_FADE_MS as f32;
    let p_in = (t / fade).clamp(0.0, 1.0);
    let p_out = ((total - t) / fade).clamp(0.0, 1.0);
    let alpha = p_in.min(p_out);
    let ease = 1.0 - (1.0 - p_in) * (1.0 - p_in);
    let dy = -(1.0 - ease) * TOAST_SLIDE;
    (alpha, dy)
}

/// 播放界面 toast 的浮窗绘制指令（固定暗色底 + 柔和细描边 + 左侧状态圆点 + 逐行文字）。
pub(crate) fn toast_ops(lines: &[String], w: f32, h: f32) -> Vec<crate::win::OverlayOp> {
    use crate::win::OverlayOp;
    let pal = &theme::PLAYER_PAL;
    let rgb = |c: Color32| (c.r(), c.g(), c.b());
    let mut ops = Vec::new();
    ops.push(OverlayOp::RoundRect {
        rect: [0.0, 0.0, w, h],
        radius: TOAST_RADIUS,
        fill: Some(TOAST_BG_DARK),
        stroke: Some((TOAST_STROKE_DARK, 1.0)),
    });
    let dot_x = TOAST_PAD_X;
    let dot_y = (h - TOAST_DOT_D) / 2.0;
    ops.push(OverlayOp::RoundRect {
        rect: [dot_x, dot_y, TOAST_DOT_D, TOAST_DOT_D],
        radius: TOAST_DOT_D / 2.0,
        fill: Some(rgb(pal.accent)),
        stroke: None,
    });
    let text_x = TOAST_PAD_X + TOAST_DOT_D + TOAST_DOT_GAP;
    let text_h = lines.len() as f32 * TOAST_LINE_H;
    let top = (h - text_h) / 2.0;
    for (i, line) in lines.iter().enumerate() {
        ops.push(OverlayOp::Text {
            rect: [
                text_x,
                top + i as f32 * TOAST_LINE_H,
                (w - text_x - TOAST_PAD_X).max(1.0),
                TOAST_LINE_H,
            ],
            text: line.clone(),
            size: TOAST_FONT,
            rgb: rgb(pal.text),
            align: 0,
        });
    }
    ops
}

/// 「投屏中」按钮（v0.3.30）：投屏期间改为绿色边框 + 绿色文字，一眼可辨当前正在投屏。
pub(crate) fn draw_cast_active_button(
    p: &egui::Painter,
    pal: &theme::Palette,
    rect: Rect,
    focused: bool,
    hovered: bool,
    label: &str,
) {
    let fill = if hovered || focused {
        theme::mix(pal.card_hi, pal.ok, 0.14)
    } else {
        pal.card
    };
    p.rect_filled(rect, Rounding::same(theme::R_BTN), fill);
    p.rect_stroke(rect, Rounding::same(theme::R_BTN), Stroke::new(1.5_f32, pal.ok));
    if focused {
        theme::focus_ring(p, rect, theme::R_BTN, pal.ok);
    }
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(15.0),
        pal.ok,
    );
}

fn fit_16_9(max: Vec2) -> (f32, f32) {
    let mut w = max.x;
    let mut h = w * 9.0 / 16.0;
    if h > max.y {
        h = max.y;
        w = h * 16.0 / 9.0;
    }
    (w.max(16.0), h.max(9.0))
}

/// 中继进度文案：`转码 00:12 / 45:10`（直播或时长未知：`转码 · 已转 00:12`）。
/// 显示的是片源绝对位置 = 本会话起点 + 已转出的媒体时间。
fn relay_progress(r: &crate::castrelay::Status) -> String {
    let m = r.mode.map(|m| m.label()).unwrap_or("转码");
    let pos = (r.start_ms + r.out_ms).max(0);
    if r.live || r.dur_ms <= 0 {
        format!("{} · 已转 {}", m, crate::castrelay::fmt_ms(pos))
    } else {
        format!(
            "{} {} / {}",
            m,
            crate::castrelay::fmt_ms(pos),
            crate::castrelay::fmt_ms(r.dur_ms)
        )
    }
}

/// 提前缓存进度文案（v0.3.24）：`已预缓 05:00 / 30:00`；未启用提前缓存 / 直播时为空。
fn relay_cache_text(r: &crate::castrelay::Status) -> String {
    if r.precache_ms > 0 && !r.live {
        format!(
            "已预缓 {} / {}",
            crate::castrelay::fmt_ms(r.cached_ms.clamp(0, r.precache_ms)),
            crate::castrelay::fmt_ms(r.precache_ms)
        )
    } else {
        String::new()
    }
}

/// 画面中「正在投屏」时的第二行：老设备兼容模式下显示本机转码进度、提前缓存进度与连接状态。
fn relay_overlay_text(r: &crate::castrelay::Status) -> String {
    if !r.err.is_empty() {
        return format!("本机转码出错：{}", r.err);
    }
    let verb = if r.mode == Some(crate::castrelay::Mode::Copy) { "本机封装" } else { "本机转码" };
    // 覆盖层里动词已含「封装 / 转码」，不再重复模式名，只显示「位置 / 总时长」
    let pos = (r.start_ms + r.out_ms).max(0);
    let prog = if r.live || r.dur_ms <= 0 {
        format!("已转 {}", crate::castrelay::fmt_ms(pos))
    } else {
        format!("{} / {}", crate::castrelay::fmt_ms(pos), crate::castrelay::fmt_ms(r.dur_ms))
    };
    let tail = if r.finished && r.sent >= r.produced {
        "已全部发送"
    } else if r.client {
        if r.throttled && r.precache_ms > 0 {
            "电视已连接，已预缓到上限"
        } else {
            "电视已连接，边转边播"
        }
    } else if r.finished {
        "转码完成，等待电视连接…"
    } else if r.had_client {
        "电视连接中断，正在自动续播…"
    } else if r.throttled && r.precache_ms > 0 {
        "已预缓到上限，等待电视连接…"
    } else {
        "等待电视连接…"
    };
    let cache = relay_cache_text(r);
    if cache.is_empty() {
        format!("{} {} · {}", verb, prog, tail)
    } else {
        format!("{} {}（{}）· {}", verb, prog, cache, tail)
    }
}

/// v0.3.43：投屏中画面覆盖层右侧控制卡——尺寸 / 间距常量。
/// 卡片宽 452 = 内容列 388 + 内边距 32×2；按钮高 46；两行按钮各三格，列宽比 118 / 124 / 118、间隔 14
pub(crate) const CAST_CARD_W: f32 = 452.0;
pub(crate) const CAST_CARD_PAD: f32 = 32.0;
pub(crate) const CAST_CARD_BTN_H: f32 = 46.0;
pub(crate) const CAST_CARD_GAP: f32 = 14.0;

/// v0.3.44：音量 −/+ 按钮单步（百分比；v0.3.43 为 5，现改为 1）。
pub(crate) const CAST_VOL_STEP: i32 = 1;

/// 音量步进：`dir` = -1 / +1，结果夹在 0–100。
pub(crate) fn cast_vol_step(vol: u8, dir: i32) -> u8 {
    (vol as i32 + dir * CAST_VOL_STEP).clamp(0, 100) as u8
}

/// 控制卡高度：有音量组 342（内边距 32 + 标题 24 + 24 + 播放组 46 + 24 + 进度条 6 + 10 + 时间行 18
/// + 28 + 分隔线 + 24 + 音量标签行 18 + 10 + 音量组 46 + 底部内边距 32）；无音量组 216（时间行下直接收底）。
pub(crate) fn cast_card_height(has_volume: bool) -> f32 {
    if has_volume { 342.0 } else { 216.0 }
}

/// 控制卡矩形（v0.3.43）：放在画面区右半区正中（右半区水平居中、画面区内垂直居中）；
/// 窗口偏窄时收窄（最小 320 宽），仍保证左缘不越过画面中线。
pub(crate) fn cast_card_rect(video: Rect, has_volume: bool) -> Rect {
    let half_w = video.width() * 0.5;
    let w = CAST_CARD_W.min((half_w - 48.0).max(320.0));
    let cx = video.left() + video.width() * 0.75;
    let cy = video.center().y;
    Rect::from_center_size(Pos2::new(cx, cy), Vec2::new(w, cast_card_height(has_volume)))
}

/// 控制卡内各元素几何（绝对坐标，v0.3.43）。自上而下：
/// ① 标题行 + 状态徽标 → ② 播放控制组（后退 / 暂停继续 / 前进）→ ③ 进度条 → ④ 时间行 → ⑤ 分隔线
/// → ⑥ 音量标签行 → ⑦ 音量控制组（减少 / 静音 / 增加）。
pub(crate) struct CastCardGeom {
    /// 标题「电视控制」左上角
    pub title: Pos2,
    /// 右上角状态徽标
    pub badge: Rect,
    /// [后退 10 秒, 暂停/继续, 前进 10 秒]
    pub play_row: [Rect; 3],
    /// 进度条轨道（6px 高）
    pub bar: Rect,
    /// 进度条命中区（可点击 / 拖动）
    pub bar_hit: Rect,
    /// 时间行（左：当前位置，右：总时长）
    pub time_row: Rect,
    /// 分隔线 y（仅设备支持音量时绘制）
    pub sep_y: f32,
    /// 音量标签行（仅设备支持音量）
    pub vol_label: Option<Rect>,
    /// [音量减, 静音, 音量加]（仅设备支持音量）
    pub vol_row: Option<[Rect; 3]>,
}

pub(crate) fn cast_card_geom(card: Rect, has_volume: bool) -> CastCardGeom {
    let left = card.left() + CAST_CARD_PAD;
    let right = card.right() - CAST_CARD_PAD;
    let cw = (right - left).max(3.0);
    let gap = CAST_CARD_GAP;
    let usable = (cw - gap * 2.0).max(3.0);
    let w_side = usable * 118.0 / 360.0;
    let w_mid = usable * 124.0 / 360.0;
    let top = card.top() + CAST_CARD_PAD;
    let title = Pos2::new(left, top);
    let badge = Rect::from_min_size(Pos2::new(right - 84.0, top), Vec2::new(84.0, 24.0));
    let cells = |y: f32| -> [Rect; 3] {
        let x0 = left;
        let x1 = x0 + w_side + gap;
        let x2 = x1 + w_mid + gap;
        [
            Rect::from_min_size(Pos2::new(x0, y), Vec2::new(w_side, CAST_CARD_BTN_H)),
            Rect::from_min_size(Pos2::new(x1, y), Vec2::new(w_mid, CAST_CARD_BTN_H)),
            Rect::from_min_size(Pos2::new(x2, y), Vec2::new((right - x2).max(1.0), CAST_CARD_BTN_H)),
        ]
    };
    let play_y = top + 24.0 + 24.0;
    let play_row = cells(play_y);
    let bar_y = play_y + CAST_CARD_BTN_H + 24.0;
    let bar = Rect::from_min_size(Pos2::new(left, bar_y), Vec2::new(cw, 6.0));
    let bar_hit = Rect::from_min_max(
        Pos2::new(left - 10.0, bar_y - 12.0),
        Pos2::new(right + 10.0, bar_y + 18.0),
    );
    let time_y = bar_y + 6.0 + 10.0;
    let time_row = Rect::from_min_size(Pos2::new(left, time_y), Vec2::new(cw, 18.0));
    let sep_y = time_y + 18.0 + 28.0;
    let (vol_label, vol_row) = if has_volume {
        let vy = sep_y + 24.0;
        let label = Rect::from_min_size(Pos2::new(left, vy), Vec2::new(cw, 18.0));
        (Some(label), Some(cells(vy + 18.0 + 10.0)))
    } else {
        (None, None)
    };
    CastCardGeom { title, badge, play_row, bar, bar_hit, time_row, sep_y, vol_label, vol_row }
}

/// 电视回报状态 → 控制卡状态徽标文案（未知时按「投屏中」）。
pub(crate) fn cast_badge_label(state: &str) -> &'static str {
    match state {
        "PLAYING" => "播放中",
        "PAUSED_PLAYBACK" | "PAUSED_RECORDING" => "已暂停",
        "TRANSITIONING" => "缓冲中",
        "STOPPED" => "已停止",
        "NO_MEDIA_PRESENT" => "无媒体",
        _ => "投屏中",
    }
}

/// 状态徽标 / 状态点颜色：播放中绿、暂停浅黄、缓冲中强调黄、已停止警示、未知绿。
pub(crate) fn cast_badge_color(state: &str, pal: &theme::Palette) -> Color32 {
    match state {
        "PAUSED_PLAYBACK" | "PAUSED_RECORDING" => pal.accent_soft,
        "TRANSITIONING" => pal.accent,
        "STOPPED" | "NO_MEDIA_PRESENT" => pal.warn,
        _ => pal.ok,
    }
}

/// 主按钮文案：暂停中显示「继续」，已停止显示「播放」，其余（含未知 / 播放中）显示「暂停」。
pub(crate) fn cast_play_btn_label(state: &str) -> &'static str {
    match state {
        "PAUSED_PLAYBACK" | "PAUSED_RECORDING" => "继续",
        "STOPPED" | "NO_MEDIA_PRESENT" => "播放",
        _ => "暂停",
    }
}

/// 控制卡按钮图标（v0.3.43）：双三角快退 / 快进、暂停竖条、播放三角、喇叭（减 / 静音 / 加）。
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum CastBtnIcon {
    SkipBack,
    SkipFwd,
    Pause,
    Play,
    VolDown,
    VolMute,
    VolUp,
}

fn draw_cast_btn_icon(p: &egui::Painter, c: Pos2, icon: CastBtnIcon, color: Color32) {
    let tri = |p: &egui::Painter, pts: [(f32, f32); 3]| {
        let v: Vec<Pos2> = pts.iter().map(|(x, y)| Pos2::new(c.x + *x, c.y + *y)).collect();
        p.add(egui::Shape::convex_polygon(v, color, Stroke::NONE));
    };
    match icon {
        CastBtnIcon::SkipBack => {
            tri(p, [(-1.0, -6.0), (-1.0, 6.0), (-9.0, 0.0)]);
            tri(p, [(9.0, -6.0), (9.0, 6.0), (1.0, 0.0)]);
        }
        CastBtnIcon::SkipFwd => {
            tri(p, [(-9.0, -6.0), (-9.0, 6.0), (-1.0, 0.0)]);
            tri(p, [(1.0, -6.0), (1.0, 6.0), (9.0, 0.0)]);
        }
        CastBtnIcon::Pause => {
            p.rect_filled(
                Rect::from_min_size(Pos2::new(c.x - 7.0, c.y - 7.0), Vec2::new(4.5, 14.0)),
                Rounding::same(1.0),
                color,
            );
            p.rect_filled(
                Rect::from_min_size(Pos2::new(c.x + 2.5, c.y - 7.0), Vec2::new(4.5, 14.0)),
                Rounding::same(1.0),
                color,
            );
        }
        CastBtnIcon::Play => {
            tri(p, [(-4.5, -7.0), (-4.5, 7.0), (6.5, 0.0)]);
        }
        CastBtnIcon::VolDown | CastBtnIcon::VolMute | CastBtnIcon::VolUp => {
            // 喇叭：小方块 + 扩音锥
            p.rect_filled(
                Rect::from_min_size(Pos2::new(c.x - 10.0, c.y - 3.0), Vec2::new(5.0, 6.0)),
                Rounding::same(0.8),
                color,
            );
            let cone = vec![
                Pos2::new(c.x - 5.0, c.y - 3.0),
                Pos2::new(c.x + 1.0, c.y - 8.5),
                Pos2::new(c.x + 1.0, c.y + 8.5),
                Pos2::new(c.x - 5.0, c.y + 3.0),
            ];
            p.add(egui::Shape::convex_polygon(cone, color, Stroke::NONE));
            match icon {
                CastBtnIcon::VolUp => {
                    // 声波弧线
                    let mut pts = Vec::new();
                    for k in 0..=6 {
                        let a = (-52.0 + 104.0 * k as f32 / 6.0).to_radians();
                        pts.push(Pos2::new(c.x + 1.0 + a.cos() * 7.5, c.y + a.sin() * 7.5));
                    }
                    p.add(egui::Shape::line(pts, Stroke::new(1.5, color)));
                }
                CastBtnIcon::VolMute => {
                    // 静音斜线
                    p.line_segment(
                        [Pos2::new(c.x - 7.0, c.y - 9.0), Pos2::new(c.x + 8.0, c.y + 9.0)],
                        Stroke::new(1.6, color),
                    );
                }
                _ => {}
            }
        }
    }
}

/// 控制卡按钮：图标（左 / 右）+ 数字文案；主按钮强调色填充，禁用态灰底灰字，悬停 / 按下高亮。
#[allow(clippy::too_many_arguments)]
fn draw_cast_card_btn(
    p: &egui::Painter,
    pal: &theme::Palette,
    r: Rect,
    label: &str,
    icon: CastBtnIcon,
    icon_right: bool,
    primary: bool,
    enabled: bool,
    lit: bool,
) {
    let rad = Rounding::same(10.0);
    if !enabled {
        p.rect_filled(r, rad, Color32::from_rgb(22, 27, 40));
        p.rect_stroke(r, rad, Stroke::new(1.0, Color32::from_rgb(36, 44, 60)));
    } else if primary {
        let fill = if lit { theme::mix(pal.accent, Color32::WHITE, 0.10) } else { pal.accent };
        p.rect_filled(r, rad, fill);
    } else {
        let fill = if lit { Color32::from_rgb(31, 40, 60) } else { Color32::from_rgb(21, 27, 41) };
        let border = if lit {
            theme::mix(Color32::from_rgb(46, 58, 82), pal.accent, 0.5)
        } else {
            Color32::from_rgb(46, 58, 82)
        };
        p.rect_filled(r, rad, fill);
        p.rect_stroke(r, rad, Stroke::new(1.0, border));
    }
    let (tcol, icol) = if !enabled {
        (pal.faint, pal.faint)
    } else if primary {
        (pal.accent_text, pal.accent_text)
    } else {
        (Color32::from_rgb(231, 236, 245), Color32::from_rgb(200, 210, 226))
    };
    let g = p.layout_no_wrap(label.to_owned(), egui::FontId::proportional(14.0), tcol);
    let tw = g.size().x;
    let iw = 18.0;
    let gap = 8.0;
    let x0 = r.center().x - (iw + gap + tw) / 2.0;
    let cy = r.center().y;
    if icon_right {
        p.galley(Pos2::new(x0, cy - g.size().y / 2.0), g, tcol);
        draw_cast_btn_icon(p, Pos2::new(x0 + tw + gap + iw / 2.0, cy), icon, icol);
    } else {
        draw_cast_btn_icon(p, Pos2::new(x0 + iw / 2.0, cy), icon, icol);
        p.galley(Pos2::new(x0 + iw + gap, cy - g.size().y / 2.0), g, tcol);
    }
}

thread_local! {
    /// 音量 −/+ 长按连发状态：`Some((方向 -1 / +1, 下次连发时刻秒))`
    static CAST_VOL_HOLD: std::cell::RefCell<Option<(i32, f64)>> = std::cell::RefCell::new(None);
}

/// 居中自动换行文字（最多 max_lines 行，末行超出以省略号截断），返回占用高度。
/// 按字宽估算逐字贪心折行，每行单独用 `CENTER_CENTER` 绘制（不依赖 LayoutJob 的 halign）。
/// 投屏中画面左侧「断开投屏」按钮（v0.3.52 · 方案 D-1）：沿用控制条普通按钮的样式（卡片底 + 细描边 + 常规文字），
/// 不引入新颜色；位置在左侧提示行正下方、以信息列中线水平居中。
pub(crate) const CAST_DISC_BTN_W: f32 = 136.0;
pub(crate) const CAST_DISC_BTN_H: f32 = 42.0;
/// 按钮上缘与提示行下缘的间距
pub(crate) const CAST_DISC_BTN_GAP: f32 = 12.0;
pub(crate) const CAST_DISC_LABEL: &str = "断开投屏";
/// 普通投屏（非老设备兼容）左侧提示：断开操作已由下方按钮承担，这行只说明本机续播与「投屏中」面板入口。
pub(crate) const CAST_HINT_NORMAL: &str = "断开后本机接着播 · 点「投屏中」可切换设备或重新连接";

/// 「断开投屏」按钮矩形（纯函数便于测试）：`hint_bottom` 为提示行（可能多行）的下缘，
/// 按钮在其下方留 `CAST_DISC_BTN_GAP` 间隔、以 `cx` 水平居中。
pub(crate) fn cast_disc_rect(cx: f32, hint_bottom: f32) -> Rect {
    Rect::from_center_size(
        Pos2::new(cx, hint_bottom + CAST_DISC_BTN_GAP + CAST_DISC_BTN_H / 2.0),
        Vec2::new(CAST_DISC_BTN_W, CAST_DISC_BTN_H),
    )
}

fn centered_wrapped(
    p: &egui::Painter,
    cx: f32,
    top: f32,
    max_w: f32,
    s: &str,
    size: f32,
    color: Color32,
    max_lines: usize,
) -> f32 {
    let s = s.trim();
    if s.is_empty() || max_w < 8.0 || max_lines == 0 {
        return 0.0;
    }
    let chars: Vec<char> = s.chars().collect();
    let cw = |ch: char| if ch.is_ascii() { size * 0.56 } else { size };
    let mut lines: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() && lines.len() < max_lines {
        let last = lines.len() + 1 == max_lines;
        let mut line = String::new();
        let mut w = 0.0f32;
        while i < chars.len() {
            let ch = chars[i];
            let c = cw(ch);
            if w + c > max_w && !line.is_empty() {
                if last {
                    // 最后一行：放不下剩余内容时截到宽度内并补省略号
                    while !line.is_empty() && w + size > max_w {
                        if let Some(pop) = line.pop() {
                            w -= cw(pop);
                        }
                    }
                    line.push('…');
                    i = chars.len();
                }
                break;
            }
            line.push(ch);
            w += c;
            i += 1;
        }
        lines.push(line);
    }
    let lh = size * 1.5;
    for (k, ln) in lines.iter().enumerate() {
        p.text(
            Pos2::new(cx, top + k as f32 * lh + lh / 2.0),
            egui::Align2::CENTER_CENTER,
            ln,
            egui::FontId::proportional(size),
            color,
        );
    }
    lines.len() as f32 * lh
}

/// 画面覆盖层控制卡快照（v0.3.43）：投屏中且投屏面板未打开时显示。
struct CastCardSnap {
    state: String,
    pos_ms: i64,
    dur_ms: i64,
    volume: u8,
    muted: bool,
    has_volume: bool,
    can_seek: bool,
    busy: bool,
}

/// 画面区右半区的电视控制卡（v0.3.43）：标题+徽标 / 播放控制组 / 进度条+时间行 / 分隔线 / 音量标签+音量组。
/// 点击 / 拖动结果写进 `out`，由调用方在绘制闭包外统一落到 `App::cast_*`。
fn draw_cast_overlay_card(
    ui: &mut egui::Ui,
    p: &egui::Painter,
    pal: &theme::Palette,
    video: Rect,
    cc: &CastCardSnap,
    out: &mut Option<CastIntent>,
) {
    let card = cast_card_rect(video, cc.has_volume);
    let g = cast_card_geom(card, cc.has_volume);
    let card_bg = Color32::from_rgb(17, 22, 34);
    p.rect_filled(card, Rounding::same(14.0), card_bg);
    p.rect_stroke(card, Rounding::same(14.0), Stroke::new(1.0, Color32::from_rgb(42, 52, 72)));

    // ① 标题 + 状态徽标
    p.text(
        g.title,
        egui::Align2::LEFT_TOP,
        "电视控制",
        egui::FontId::proportional(18.0),
        pal.text,
    );
    let bcol = cast_badge_color(&cc.state, pal);
    p.rect_filled(g.badge, Rounding::same(12.0), theme::mix(card_bg, bcol, 0.16));
    p.rect_stroke(g.badge, Rounding::same(12.0), Stroke::new(1.0, theme::mix(card_bg, bcol, 0.55)));
    p.circle_filled(Pos2::new(g.badge.left() + 13.0, g.badge.center().y), 3.0, bcol);
    p.text(
        Pos2::new(g.badge.left() + 22.0, g.badge.center().y),
        egui::Align2::LEFT_CENTER,
        cast_badge_label(&cc.state),
        egui::FontId::proportional(11.5),
        bcol,
    );

    // ② 播放控制组：后退 10 秒 / 暂停继续 / 前进 10 秒
    let busy = cc.busy;
    let can_skip = cc.can_seek && !busy;
    let mut rb = ui.interact(g.play_row[0], ui.id().with("castc_back"), egui::Sense::click());
    let mut rp = ui.interact(g.play_row[1], ui.id().with("castc_play"), egui::Sense::click());
    let mut rf = ui.interact(g.play_row[2], ui.id().with("castc_fwd"), egui::Sense::click());
    if can_skip {
        rb = rb.on_hover_cursor(egui::CursorIcon::PointingHand);
        rf = rf.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    if !busy {
        rp = rp.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    draw_cast_card_btn(
        p, pal, g.play_row[0], "-10秒", CastBtnIcon::SkipBack, false, false, can_skip,
        rb.hovered() || rb.is_pointer_button_down_on(),
    );
    if can_skip && rb.clicked() {
        *out = Some(CastIntent::SkipMs(-10_000));
    }
    let play_label = cast_play_btn_label(&cc.state);
    let play_icon = if play_label == "暂停" { CastBtnIcon::Pause } else { CastBtnIcon::Play };
    draw_cast_card_btn(
        p, pal, g.play_row[1], play_label, play_icon, false, true, !busy,
        rp.hovered() || rp.is_pointer_button_down_on(),
    );
    if !busy && rp.clicked() {
        *out = Some(CastIntent::TogglePause);
    }
    draw_cast_card_btn(
        p, pal, g.play_row[2], "+10秒", CastBtnIcon::SkipFwd, true, false, can_skip,
        rf.hovered() || rf.is_pointer_button_down_on(),
    );
    if can_skip && rf.clicked() {
        *out = Some(CastIntent::SkipMs(10_000));
    }

    // ③ 进度条 + ④ 时间行
    let dur = cc.dur_ms.max(0);
    let pos = if dur > 0 { cc.pos_ms.clamp(0, dur) } else { cc.pos_ms.max(0) };
    let frac = if dur > 0 { (pos as f32 / dur as f32).clamp(0.0, 1.0) } else { 0.0 };
    let mut drag_frac: Option<f32> = None;
    let mut dragging = false;
    let mut seek_hover = false;
    if cc.can_seek {
        let r = ui
            .interact(g.bar_hit, ui.id().with("castc_seek"), egui::Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        seek_hover = r.hovered();
        let holding = r.is_pointer_button_down_on() || r.dragged();
        let finished = r.clicked() || r.drag_stopped();
        if holding || finished {
            if let Some(pt) = r.interact_pointer_pos().or_else(|| ui.input(|i| i.pointer.latest_pos())) {
                let f = ((pt.x - g.bar.left()) / g.bar.width().max(1.0)).clamp(0.0, 1.0);
                drag_frac = Some(f);
                dragging = holding;
                if finished {
                    *out = Some(CastIntent::SeekMs((f as f64 * dur as f64).round() as i64));
                }
            }
        }
    }
    let show_frac = drag_frac.unwrap_or(frac);
    let thick = if dragging || seek_hover { 8.0 } else { 6.0 };
    let bcy = g.bar.center().y;
    let track = Rect::from_min_max(
        Pos2::new(g.bar.left(), bcy - thick / 2.0),
        Pos2::new(g.bar.right(), bcy + thick / 2.0),
    );
    p.rect_filled(track, Rounding::same(thick / 2.0), Color32::from_rgb(30, 39, 56));
    let knob_x = g.bar.left() + g.bar.width() * show_frac;
    if show_frac > 0.0 {
        p.rect_filled(
            Rect::from_min_max(track.min, Pos2::new(knob_x, track.max.y)),
            Rounding::same(thick / 2.0),
            if cc.can_seek { pal.accent } else { pal.dim },
        );
    }
    if cc.can_seek {
        p.circle_filled(
            Pos2::new(knob_x, bcy),
            if dragging || seek_hover { 9.0 } else { 8.0 },
            pal.ring_strong,
        );
    }
    let show_pos = drag_frac
        .map(|f| (f as f64 * dur as f64).round() as i64)
        .unwrap_or(pos);
    let ty = g.time_row.center().y;
    p.text(
        Pos2::new(g.time_row.left(), ty),
        egui::Align2::LEFT_CENTER,
        if dur > 0 { crate::castrelay::fmt_ms(show_pos) } else { "直播".to_string() },
        egui::FontId::proportional(12.0),
        pal.text,
    );
    if dur > 0 {
        p.text(
            Pos2::new(g.time_row.right(), ty),
            egui::Align2::RIGHT_CENTER,
            crate::castrelay::fmt_ms(dur),
            egui::FontId::proportional(12.0),
            pal.dim,
        );
    }

    // ⑤ 分隔线 + ⑥ 音量标签行 + ⑦ 音量控制组（设备支持 RenderingControl 时）
    if let (Some(label_r), Some(row)) = (g.vol_label, g.vol_row) {
        let sx0 = card.left() + CAST_CARD_PAD;
        let sx1 = card.right() - CAST_CARD_PAD;
        p.line_segment(
            [Pos2::new(sx0, g.sep_y), Pos2::new(sx1, g.sep_y)],
            Stroke::new(1.0, Color32::from_rgb(38, 49, 72)),
        );
        p.text(
            Pos2::new(label_r.left(), label_r.center().y),
            egui::Align2::LEFT_CENTER,
            "音量",
            egui::FontId::proportional(11.5),
            pal.dim,
        );
        p.text(
            Pos2::new(label_r.right(), label_r.center().y),
            egui::Align2::RIGHT_CENTER,
            if cc.muted { "已静音".to_string() } else { format!("{}%", cc.volume.min(100)) },
            egui::FontId::proportional(12.0),
            if cc.muted { pal.accent_soft } else { pal.content },
        );
        let r_minus = ui
            .interact(row[0], ui.id().with("castc_vold"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let r_mute = ui
            .interact(row[1], ui.id().with("castc_mute"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let r_plus = ui
            .interact(row[2], ui.id().with("castc_volu"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        // 音量 −/+：按下立即步进一档，长按 0.45 秒后每 0.12 秒连发
        let now_t = ui.input(|i| i.time);
        let mut step: i32 = 0;
        CAST_VOL_HOLD.with(|cell| {
            let mut st = cell.borrow_mut();
            let pressed = if r_minus.is_pointer_button_down_on() {
                -1i32
            } else if r_plus.is_pointer_button_down_on() {
                1i32
            } else {
                0i32
            };
            match (pressed, *st) {
                (0, _) => *st = None,
                (p, None) => {
                    *st = Some((p, now_t + 0.45));
                    step = p;
                }
                (p, Some((cur, next))) => {
                    if cur != p {
                        *st = Some((p, now_t + 0.45));
                        step = p;
                    } else if now_t >= next {
                        *st = Some((cur, now_t + 0.12));
                        step = p;
                    }
                }
            }
        });
        if step != 0 {
            let nv = cast_vol_step(cc.volume, step);
            *out = Some(CastIntent::SetVolume(nv));
        }
        if r_minus.is_pointer_button_down_on() || r_plus.is_pointer_button_down_on() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(60));
        }
        let mute_label = if cc.muted { "取消静音" } else { "静音" };
        draw_cast_card_btn(
            p, pal, row[0], "-1%", CastBtnIcon::VolDown, false, false, true,
            r_minus.hovered() || r_minus.is_pointer_button_down_on(),
        );
        draw_cast_card_btn(
            p, pal, row[1], mute_label, CastBtnIcon::VolMute, false, cc.muted, true,
            r_mute.hovered() || r_mute.is_pointer_button_down_on(),
        );
        draw_cast_card_btn(
            p, pal, row[2], "+1%", CastBtnIcon::VolUp, true, false, true,
            r_plus.hovered() || r_plus.is_pointer_button_down_on(),
        );
        if r_mute.clicked() {
            *out = Some(CastIntent::ToggleMute);
        }
    }
}

struct CastSnap {
    scanning: bool,
    busy: bool,
    err: String,
    devices: Vec<CastDevice>,
    /// 当前选中的设备下标（v0.3.23：None = 尚未选中任何一项，点设备行即连接）
    sel: Option<usize>,
    active: Option<String>,
    tick: u128,
    /// 老设备兼容（本机转码）开关
    compat: bool,
    /// 未找到转码组件 ffmpeg.exe（v0.3.22：仅启用老设备兼容时才需要它，缺少时面板给出提示）
    ffmpeg_missing: bool,
    /// v0.3.41：面板内联下载 ffmpeg.exe 的当前进度（None = 没有进行中 / 刚结束的任务）
    ffmpeg_dl: Option<crate::components::Progress>,
    /// v0.3.41：最近一次 ffmpeg 下载失败原因（状态行显示「重试」）
    ffmpeg_err: Option<String>,
    /// 本机转码中继状态（未启用时为 None）
    relay: Option<crate::castrelay::Status>,
}

enum CastIntent {
    Scan,
    Connect(usize),
    Disconnect,
    Close,
    /// 切换「老设备兼容：本机转码」开关
    ToggleCompat,
    /// v0.3.41：缺转码组件时在面板内直接下载 / 取消 / 重试（下载完成后自动开启兼容）
    DownloadFfmpeg,
    CancelFfmpeg,
    /// v0.3.42：投屏中远程控制——暂停/继续、拖动到毫秒、快进/后退、音量、静音
    TogglePause,
    SeekMs(i64),
    SkipMs(i64),
    SetVolume(u8),
    ToggleMute,
}

/// 绘制播放界面（画面 + 控制条 + 工具栏 + 浮窗），返回 (左键点击的按钮, 右键点击的按钮)。
/// 右键只对「片头」「片尾」有意义（清除本片偏移，见 `on_btn_right`）。
pub fn draw_player(app: &mut App, ctx: &egui::Context) -> (Option<PlayerBtn>, Option<PlayerBtn>) {
    // 小窗播放（画中画）：只画右下角小窗，主界面（顶栏 + 当前页面）照常显示与操作
    if app.player.as_ref().map(|p| p.mini).unwrap_or(false) {
        return draw_mini_player(app, ctx);
    }
    let screen = ctx.screen_rect();
    let ppp = ctx.pixels_per_point();
    let parse_total = app.state.config().parses.len();
    // 播放层固定暗色（不随浅色主题变化）
    let pal = theme::PLAYER_PAL;
    let fullscreen = app.fullscreen;
    let cast_name: Option<String> = app.cast.active.as_ref().map(|d| d.name.clone());

    // 全屏播放时鼠标可能停在 mpv 子窗口上（父窗口收不到移动消息），直接轮询光标位置判断“有没有动”
    if let Some(h) = app.main_hwnd {
        if let Some(pos) = crate::win::client_cursor_pos(h as windows_sys::Win32::Foundation::HWND) {
            if app.fs_cursor != Some(pos) {
                app.fs_cursor = Some(pos);
                app.fs_last_activity = Instant::now();
            }
        }
    }
    let relay_status: Option<crate::castrelay::Status> = app.cast.relay.as_ref().map(|r| r.status());
    // v0.3.29：老设备兼容平滑切换中的提示（旧中继继续播，新中继就绪后才切电视）
    let cast_switch_text: Option<String> = app.cast.switch.as_ref().map(|s| s.overlay_text());
    // v0.3.42：投屏中面板的控制数据——老设备兼容用本机显示位置（与叠加层一致），普通投屏用电视回报位置
    let cast_ctl_has_volume = app
        .cast
        .active
        .as_ref()
        .map(|d| d.has_rendering_control())
        .unwrap_or(false);
    let (cast_ctl_pos_ms, cast_ctl_dur_ms) = if app.cast.active.is_some() {
        if app.cast.compat {
            let (pos, dur) = app
                .player
                .as_ref()
                .map(|p| (p.time, p.dur))
                .unwrap_or((0.0, 0.0));
            let rdur = relay_status.as_ref().map(|r| r.dur_ms).unwrap_or(0);
            let dur_ms = if dur.is_finite() && dur > 0.0 {
                (dur * 1000.0).round() as i64
            } else {
                rdur.max(0)
            };
            let pos_ms = if pos.is_finite() && pos > 0.0 {
                (pos * 1000.0).round() as i64
            } else {
                0
            };
            (pos_ms, dur_ms.max(0))
        } else {
            let r = &app.cast.remote;
            let pos = r.position_at(Instant::now());
            let dur = r.duration_ms.max(0);
            ((if dur > 0 { pos.min(dur) } else { pos }).max(0), dur)
        }
    } else {
        (0, 0)
    };
    let cast_can_seek = app.cast.active.is_some()
        && cast_ctl_dur_ms > 0
        && !app.cast.busy
        && (!app.cast.compat || app.cast.relay.is_some());
    let cast_snap = if app.cast.open {
        Some(CastSnap {
            scanning: app.cast.scanning,
            busy: app.cast.busy,
            err: app.cast.err.clone(),
            devices: app.cast.devices.clone(),
            sel: app.cast.sel,
            active: app.cast.active.as_ref().map(|d| d.name.clone()),
            tick: app.started.elapsed().as_millis(),
            compat: app.cast.compat,
            ffmpeg_missing: crate::castrelay::find_ffmpeg().is_none(),
            ffmpeg_dl: app.comp.row(crate::components::CompId::Ffmpeg).progress,
            ffmpeg_err: app.comp.row(crate::components::CompId::Ffmpeg).last_err,
            relay: relay_status.clone(),
        })
    } else {
        None
    };
    // v0.3.43：画面覆盖层右侧控制卡快照——投屏中且投屏面板未打开时显示（面板打开时由面板接管输入）
    let cast_card = if app.cast.active.is_some() && !app.cast.open {
        Some(CastCardSnap {
            state: app.cast.remote.state.clone(),
            pos_ms: cast_ctl_pos_ms,
            dur_ms: cast_ctl_dur_ms,
            volume: app.cast.remote.volume.unwrap_or(0),
            muted: app.cast.remote.muted.unwrap_or(false),
            has_volume: cast_ctl_has_volume,
            can_seek: cast_can_seek,
            busy: app.cast.busy,
        })
    } else {
        None
    };

    struct Snap {
        kind: PlayerKind,
        title: String,
        /// v0.3.18：原剧名底下的信息行内容（集名 / 站点 / 线路 / 解析 / 直播频道）并入视频信息卡片
        ep_name: String,
        site_name: String,
        via: String,
        parse_no: Option<usize>,
        live_ch: usize,
        live_total: usize,
        status: PlayStatus,
        err: String,
        tried: Vec<Tried>,
        time: f64,
        dur: f64,
        /// v0.3.25：已缓冲 / 已预缓到的绝对位置（秒），进度条浅色缓冲条
        buf_end: f64,
        /// v0.3.48：进度条右下方下载速率文本（None = 不显示）
        speed_text: Option<String>,
        paused: bool,
        btn_focus: bool,
        btn_idx: usize,
        casting: bool,
        cast_name: Option<String>,
        cast_relay: Option<crate::castrelay::Status>,
        /// v0.3.29：老设备兼容平滑切换提示（准备新位置 / 正在切换电视）
        cast_switch: Option<String>,
        /// 投屏中是否允许拖动进度（老设备兼容 + 中继在跑时可拖动）
        cast_seekable: bool,
        btn_list: Vec<(PlayerBtn, String, bool)>,
        /// 当前线路的剧集总数（选集浮窗用）
        ep_total: usize,
        /// 当前集序号（信息卡片副标题用）
        ep_idx: usize,
        /// 本片已记录的片头 / 片尾偏移（秒）：按钮激活态 + 按钮内小字 mm:ss
        intro_mark: Option<f64>,
        outro_mark: Option<f64>,
        /// 「更多」菜单是否展开（固定 / 悬停）+ 菜单项（片头 / 片尾 / 换线路 / 换解析）
        more_open: bool,
        more_hover: bool,
        more_idx: usize,
        more_items: Vec<MoreRow>,
        /// 播放地址（解析后的最终地址 / 原始地址）与媒体技术信息（v0.3.14 信息面板）
        resolved: String,
        raw_url: String,
        info: MediaInfo,
        /// 本地视频（v0.3.53）：文件大小（字节；非本地为 0）
        local_size: u64,
    }
    let snap = {
        let Some(p) = app.player.as_ref() else { return (None, None) };
        let ep_total = p.sources.get(p.src_idx).map(|s| s.episodes.len()).unwrap_or(0);
        let mut btns = btn_list(p.kind, p.sources.len(), parse_total, ep_total);
        for b in btns.iter_mut() {
            match b.0 {
                PlayerBtn::PlayPause => {
                    b.1 = if p.paused { "播放".to_string() } else { "暂停".to_string() };
                }
                PlayerBtn::Fullscreen => {
                    b.1 = if fullscreen { "退出全屏" } else { "全屏" }.to_string();
                }
                PlayerBtn::Cast => {
                    b.1 = if cast_name.is_some() { "投屏中" } else { "投屏" }.to_string();
                }
                _ => {}
            }
        }
        let ep_name = p
            .sources
            .get(p.src_idx)
            .and_then(|s| s.episodes.get(p.ep_idx))
            .map(|e| e.name.clone())
            .unwrap_or_default();
        let parse_no = if p.kind == PlayerKind::Vod && p.parse_force.is_some() && parse_total > 0 {
            p.parse_force.map(|i| i + 1)
        } else {
            None
        };
        // 本片是否已记录片头 / 片尾偏移（按钮激活态用）
        let mark = skip_mark_key(p)
            .and_then(|k| app.native.skip_marks.get(&k).copied())
            .unwrap_or_default();
        // v0.3.48：进度条右下方的下载速率（本机 http(s) 播放 / 老设备兼容投屏本机转出）
        let surl = if p.resolved.trim().is_empty() {
            p.raw_url.as_str()
        } else {
            p.resolved.as_str()
        };
        let speed_text = speed_label(
            p.status,
            cast_name.is_some(),
            relay_status.is_some(),
            surl,
            p.speed.known(),
            p.speed.bps(),
        );
        Snap {
            kind: p.kind,
            title: p.title.clone(),
            ep_name,
            site_name: p.site_name.clone(),
            via: p.via.clone(),
            parse_no,
            live_ch: p.live_ch,
            live_total: p.live_channels.len(),
            status: p.status,
            err: p.err.clone(),
            tried: p.tried.clone(),
            time: p.time,
            dur: p.dur,
            buf_end: p.buf_end,
            speed_text,
            paused: p.paused,
            btn_focus: p.btn_focus,
            btn_idx: p.btn_idx,
            casting: cast_name.is_some(),
            cast_name: cast_name.clone(),
            cast_seekable: cast_name.is_some() && app.cast.compat && relay_status.is_some(),
            cast_relay: relay_status.clone(),
            cast_switch: cast_switch_text.clone(),
            btn_list: btns,
            ep_total,
            ep_idx: p.ep_idx,
            intro_mark: mark.intro,
            outro_mark: mark.outro,
            more_open: p.kind == PlayerKind::Vod && p.more_open,
            more_hover: p.kind == PlayerKind::Vod && p.more_hover_until.is_some(),
            more_idx: p.more_idx,
            more_items: if p.kind == PlayerKind::Vod {
                let dl = app.dl_hint_label(p);
                more_menu_items(
                    p.sources.len(),
                    parse_total,
                    mark.intro,
                    mark.outro,
                    app.native.ad_filter,
                    dl.as_deref(),
                )
            } else {
                Vec::new()
            },
            resolved: p.resolved.clone(),
            raw_url: p.raw_url.clone(),
            info: p.info.clone(),
            local_size: if p.kind == PlayerKind::Local {
                std::fs::metadata(&p.raw_url).map(|m| m.len()).unwrap_or(0)
            } else {
                0
            },
        }
    };

    // 布局（v0.3.14 / v0.3.23 / v0.3.61）：视频画面恒定铺满整屏——底部控制条迁到独立浮层
    // （win::sync_player_bar），浮在画面之上、按需淡入淡出；控制条显隐不再改变画面区大小，
    // mpv / WebView2 子窗口不会反复重排。进度条 / 按钮 / 选集胶囊等几何以「控制条展开时的顶部」为基准。
    // 本机播放中鼠标静止 N 秒（配置项 ctrl_hide_secs，默认 10 秒，0 = 永不隐藏）后自动隐藏控制条，
    // 鼠标再动 / 靠近底部 / 按键 / 暂停 / 投屏 / 浮窗打开 / 拖动进度条时重新出现。
    let base_bar_h = if fullscreen { BAR_H_FS } else { BAR_H_WIN };
    let base_bar_top = screen.bottom() - base_bar_h;
    let bar_rect = Rect::from_min_max(Pos2::new(screen.left(), base_bar_top), screen.max);
    let cursor_pt = app.fs_cursor.map(|(x, y)| (x as f32 / ppp, y as f32 / ppp));

    // 「i」视频信息圆圈与信息卡片（v0.3.14）：卡片内容只依赖快照，先算好用于悬停判定与绘制
    let info_center = info_btn_center(screen, fullscreen, base_bar_top);
    let info_r = info_btn_r(fullscreen);
    let info_rect = Rect::from_center_size(info_center, Vec2::splat(info_r * 2.0));
    // 来源行（v0.3.18：原剧名底下的信息行）+ 技术信息行
    let info_tech: Vec<(&'static str, String)> = {
        let src = info_source_rows(
            snap.kind,
            &SourceCtx {
                ep_idx: snap.ep_idx,
                ep_total: snap.ep_total,
                ep_name: &snap.ep_name,
                site_name: &snap.site_name,
                via: &snap.via,
                parse_no: snap.parse_no,
                cast_name: snap.cast_name.as_deref(),
                live_ch: snap.live_ch,
                live_total: snap.live_total,
                local_size: snap.local_size,
            },
        );
        let mut v = src;
        v.extend(info_tech_rows(&snap.info, snap.casting));
        v
    };
    // 地址行（v0.3.16）：投屏中若启用老设备兼容中继，额外列出「转码地址」（下发给电视的中继地址）
    let cast_url = snap
        .cast_relay
        .as_ref()
        .map(|r| r.url.clone())
        .filter(|u| !u.trim().is_empty());
    let info_url_src = info_url_rows(&snap.resolved, &snap.raw_url, cast_url.as_deref());
    let info_card_w = INFO_CARD_W.min((screen.width() - 32.0).max(240.0));
    let url_chars = (((info_card_w - INFO_PAD * 2.0 - INFO_LABEL_W - INFO_COPY_BTN - INFO_COPY_GAP) / 6.9)
        .floor() as usize)
        .max(16);
    let info_urls: Vec<(&'static str, Vec<String>)> = info_url_src
        .iter()
        .map(|(l, u, ml)| (*l, wrap_chars(u, url_chars, *ml)))
        .collect();
    // 地址块复制按钮（v0.3.31）：播放地址 / 转码地址 / 原始地址旁的复制图标（占位文案不可复制）
    let info_copy_blocks: Vec<(&'static str, &str, usize)> = info_url_src
        .iter()
        .zip(info_urls.iter())
        .map(|((label, url, _), (_, lines))| {
            let copyable = !url.starts_with('（');
            (*label, if copyable { url.as_str() } else { "" }, lines.len())
        })
        .collect();
    let info_line_counts: Vec<usize> = info_urls.iter().map(|(_, ls)| ls.len()).collect();
    let info_h = info_card_height(info_tech.len(), &info_line_counts);
    let info_card = info_card_rect(screen, info_center, base_bar_top, info_h, fullscreen);
    // 卡片副标题只留剧名（集数 / 集名等已作为来源行列在卡片里，避免重复）
    let info_sub = snap.title.clone();
    // 「i」悬停：指针在圆圈或卡片上时续期（260ms 宽限，方便从圆圈移到卡片上）
    {
        let now = Instant::now();
        let over_icon = cursor_pt
            .map(|(x, y)| info_rect.expand(2.0).contains(Pos2::new(x, y)))
            .unwrap_or(false);
        let prev_open = app
            .player
            .as_ref()
            .and_then(|p| p.info_hover_until)
            .map(|t| now < t)
            .unwrap_or(false);
        let over_card = prev_open
            && cursor_pt
                .map(|(x, y)| info_card.contains(Pos2::new(x, y)))
                .unwrap_or(false);
        if let Some(p) = app.player.as_mut() {
            if over_icon || over_card {
                p.info_hover_until = Some(now + Duration::from_millis(260));
            }
        }
    }
    let info_open = app
        .player
        .as_ref()
        .and_then(|p| p.info_hover_until)
        .map(|t| Instant::now() < t)
        .unwrap_or(false);

    // 左键是否按下：用系统按键状态轮询（v0.3.61 起控制条在独立浮窗里，主窗口 egui 收不到那边的按下）
    let pointer_down = crate::win::left_button_state().0;
    let near_bottom = cursor_pt.map(|(_, y)| y > screen.bottom() - 120.0).unwrap_or(false);
    let playing = matches!(snap.status, PlayStatus::Playing) && !snap.paused && !snap.casting;
    let ep_was_open = app
        .player
        .as_ref()
        .map(|p| p.kind == PlayerKind::Vod && (p.ep_pinned || p.ep_hover_until.is_some()))
        .unwrap_or(false);
    let seek_dragging = app.player.as_ref().map(|p| p.seek_frac.is_some()).unwrap_or(false);
    let ctrl_hide_secs = app.native.ctrl_hide_secs;
    // 自动隐藏是否启用（v0.3.62）：显隐模式 = 浮窗半透明、画面恒定整屏；永不隐藏 = 控制条不透明、画面区让出底部
    let ctrl_auto = ctrl_auto_hide(ctrl_hide_secs);
    let show_ctrl = !playing
        || app.cast.open
        || ep_was_open
        || snap.more_open
        || snap.more_hover
        || info_open
        || snap.btn_focus
        || pointer_down
        || near_bottom
        || seek_dragging
        || ctrl_idle_ms(ctrl_hide_secs)
            .map(|ms| app.fs_last_activity.elapsed() < Duration::from_millis(ms))
            .unwrap_or(true);
    // 控制条浮窗淡入淡出（v0.3.61 / v0.3.62）：显示 / 隐藏的目标不透明度为
    // 「ctrl_shown_alpha（显隐模式半透明 0.8；永不隐藏模式 1.0）」/ 0，约 CTRL_FADE_MS 毫秒渐变；
    // 不透明度 > 0 期间浮窗可见（淡出完成才真正隐藏）
    let ctrl_shown = ctrl_shown_alpha(ctrl_hide_secs);
    let ctrl_target = if show_ctrl { ctrl_shown } else { 0.0_f32 };
    let ctrl_alpha = {
        let now = Instant::now();
        if let Some(p) = app.player.as_mut() {
            let dt = now.saturating_duration_since(p.ctrl_alpha_at).as_secs_f32().min(0.08);
            p.ctrl_alpha_at = now;
            let step = dt / (CTRL_FADE_MS as f32 / 1000.0);
            if p.ctrl_alpha < ctrl_target {
                p.ctrl_alpha = (p.ctrl_alpha + step).min(ctrl_target);
            } else if p.ctrl_alpha > ctrl_target {
                p.ctrl_alpha = (p.ctrl_alpha - step).max(ctrl_target);
            }
            p.ctrl_alpha
        } else {
            0.0
        }
    };
    let ctrl_window_visible = ctrl_alpha > 0.001;
    if (ctrl_alpha - ctrl_target).abs() > 0.001 {
        // 淡入 / 淡出进行中：按帧推进动画
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    // v0.3.61：显隐模式下画面区恒定铺满整屏（控制条浮在画面之上，不再挤占底部让视频子窗口改尺寸）；
    // v0.3.62：未启用显隐（永不隐藏）时底部让出控制条高度，控制条不再遮挡画面
    // v0.3.31：全屏退出按钮已回到控制条，原先「鼠标移到屏幕顶部才出现」的自绘顶栏整块去掉
    let video_rect = player_video_rect(screen, base_bar_top, ctrl_auto);

    // 控制条按钮矩形（与绘制共用）；「选集」入口在剧名旁（v0.3.18），由 ep_chip_geom 计算
    let btn_rects = layout_player_buttons(screen, fullscreen, base_bar_top, &snap.btn_list);
    let more_btn_rect = snap
        .btn_list
        .iter()
        .position(|b| b.0 == PlayerBtn::More)
        .and_then(|i| btn_rects.get(i).copied());
    // 「更多」菜单（v0.3.30）：鼠标悬停「更多」按钮或菜单即展开（离开保留 280ms 宽限，含按钮与菜单之间
    // 的空隙桥接区）；点击 / 键盘 Enter 可固定展开；Esc / 点空白收起
    let more_panel_geom = more_btn_rect.map(|r| more_menu_geom(screen, base_bar_top, r, snap.more_items.len()));
    {
        let now = Instant::now();
        let pointer = app.fs_cursor.map(|(x, y)| Pos2::new(x as f32 / ppp, y as f32 / ppp));
        let over_btn = more_btn_rect
            .zip(pointer)
            .map(|(r, pt)| r.contains(pt))
            .unwrap_or(false);
        // 菜单面板本身 + 「更多」按钮正上方到面板下沿的竖向桥接区（跨过按钮与菜单之间的空隙）
        let over_panel_strict = more_panel_geom
            .zip(pointer)
            .map(|(g, pt)| g.contains(pt))
            .unwrap_or(false);
        let over_panel = over_panel_strict
            || more_panel_geom
                .zip(more_btn_rect)
                .zip(pointer)
                .map(|((g, b), pt)| {
                    pt.x >= b.left() - 6.0
                        && pt.x <= b.right() + 8.0
                        && pt.y >= g.bottom()
                        && pt.y <= b.bottom() + 2.0
                })
                .unwrap_or(false);
        if let Some(p) = app.player.as_mut() {
            if p.kind != PlayerKind::Vod || !show_ctrl {
                p.more_open = false;
                p.more_hover_until = None;
                p.more_hover_off = false;
            } else {
                // 与选集悬停一致：关掉菜单后指针离开「更多」按钮即可再次悬停展开
                // （选完某行后指针在菜单里，直接移回「更多」按钮也能重新展开）
                if p.more_hover_off && !over_btn {
                    p.more_hover_off = false;
                }
                if !p.more_open {
                    let was = p.more_hover_until.map(|t| now < t).unwrap_or(false) || snap.more_hover;
                    let opening = (over_btn && !p.more_hover_off) || (was && over_panel);
                    if opening {
                        p.more_hover_until = Some(now + MORE_HOVER_GRACE);
                    } else if let Some(t) = p.more_hover_until {
                        if now >= t {
                            p.more_hover_until = None;
                            p.more_hover_off = false;
                        }
                    }
                } else {
                    p.more_hover_until = None;
                }
            }
        }
    }
    let more_hover_open = app
        .player
        .as_ref()
        .map(|p| p.kind == PlayerKind::Vod && p.more_hover_until.is_some())
        .unwrap_or(false);
    let more_open = (snap.more_open || more_hover_open) && show_ctrl && more_btn_rect.is_some();
    let more_panel = if more_open { more_panel_geom } else { None };
    let title_full = match (&snap.cast_name, fullscreen) {
        (Some(cn), true) => format!("{}  ·  投屏中：{}", snap.title, cn),
        _ => snap.title.clone(),
    };
    let ep_label = if snap.kind == PlayerKind::Vod && snap.ep_total > 1 {
        ep_btn_label(snap.ep_idx, snap.ep_total)
    } else {
        String::new()
    };
    let (title_disp, ep_btn_rect) = ep_chip_geom(screen, fullscreen, base_bar_top, &title_full, &ep_label);
    let ep_geom = match (snap.kind, ep_btn_rect) {
        (PlayerKind::Vod, Some(br)) if snap.ep_total > 1 => {
            Some(ep_panel_geom(screen, base_bar_top, br, snap.ep_total))
        }
        _ => None,
    };

    // 选集浮窗的展开状态：悬停在按钮上或浮窗上即展开（离开后保留一小段宽限时间），点击则固定 / 收起
    {
        let now = Instant::now();
        // 用每帧轮询的系统光标位置（换算成逻辑像素），而不是 egui 指针事件：
        // 画面区被 mpv 子窗口盖住时鼠标在画面上移动，主窗口收不到移动消息，egui 的指针位置会停在旧坐标
        let pointer = app
            .fs_cursor
            .map(|(x, y)| Pos2::new(x as f32 / ppp, y as f32 / ppp));
        let over_btn = ep_btn_rect
            .map(|r| r.contains(pointer.unwrap_or(Pos2::new(-9999.0, -9999.0))))
            .unwrap_or(false);
        let over_panel = ep_was_open
            && pointer
                .zip(ep_geom.as_ref())
                .map(|(pt, g)| g.panel.contains(pt))
                .unwrap_or(false);
        if let Some(p) = app.player.as_mut() {
            if p.kind != PlayerKind::Vod {
                p.ep_pinned = false;
                p.ep_hover_until = None;
                p.ep_hover_off = false;
            } else {
                // 指针离开按钮后解除「刚关闭不立即重开」的抑制
                if p.ep_hover_off && !over_btn {
                    p.ep_hover_off = false;
                }
                if !p.ep_pinned {
                    let opening = (over_btn && !p.ep_hover_off) || (ep_was_open && over_panel);
                    if opening {
                        if !ep_was_open {
                            // 刚从悬停展开：光标回到当前集，状态栏滚到当前集
                            p.ep_cursor = p.ep_idx;
                            p.ep_reveal = true;
                            p.ep_kbd = false;
                        }
                        p.ep_hover_until = Some(now + EP_HOVER_GRACE);
                    } else if let Some(t) = p.ep_hover_until {
                        if now >= t {
                            p.ep_hover_until = None;
                        }
                    }
                }
            }
        }
    }
    let ep_open = app
        .player
        .as_ref()
        .map(|p| p.kind == PlayerKind::Vod && (p.ep_pinned || p.ep_hover_until.is_some()))
        .unwrap_or(false);

    // 画面左键点击切换暂停 / 播放（v0.3.18）：mpv 子窗口吃掉了画面区的鼠标事件（主窗口收不到点击），
    // 所以每帧轮询系统鼠标左键状态取“按下沿”，再按轮询到的光标位置判断是否落在画面区。
    // 投屏中 / 选表面板打开 / 信息卡片打开 / 控制条区域都不触发。
    // v0.3.61：控制条浮窗可见时，底部控制条整条不算画面区（点在控制条上的点击由浮窗自己处理）
    // v0.3.62：未启用显隐时 video_rect 本身已不含底部控制条；显隐模式浮窗可见时仍要排除底部整条
    let click_rect = if !ctrl_auto || ctrl_window_visible {
        Rect::from_min_max(screen.min, Pos2::new(screen.right(), base_bar_top))
    } else {
        screen
    };
    let mut mouse_down_edge = false;
    {
        let down = crate::win::left_button_state().0;
        let prev = app.player.as_ref().map(|p| p.video_click_down).unwrap_or(false);
        mouse_down_edge = down && !prev;
        if let Some(p) = app.player.as_mut() {
            p.video_click_down = down;
        }
        // WebView2 子窗口被点到时可能把键盘焦点带走：点击后把焦点还给主窗口，保证播放快捷键仍有效
        if down && !prev && app.engine_active == Some(Engine::WebView2) {
            if let Some(h) = app.main_hwnd {
                #[cfg(windows)]
                crate::win::focus_window(h as windows_sys::Win32::Foundation::HWND);
            }
        }
        let can_toggle = matches!(snap.status, PlayStatus::Playing)
            && !snap.casting
            && !app.cast.open
            && !ep_open
            && !more_open
            && !info_open;
        if video_click_toggles(
            down,
            prev,
            can_toggle,
            false,
            cursor_pt.map(|(x, y)| Pos2::new(x, y)),
            click_rect,
        ) {
            toggle_pause(app);
        }
    }

    // 同步视频画面（MPV 子窗口 / WebView2 子窗口）的位置与可见性（投屏中由电视播放，本机不显示视频；
    // 投屏面板打开时也要隐藏——子窗口永远盖在 egui 画布之上，不隐藏面板会被视频挡住；
    // 视频信息卡片（v0.3.21）、选集浮窗（v0.3.23）都是独立浮窗、浮在视频之上，不需要隐藏画面；
    // v0.3.23：未真正起播（解析 / 连接中）前也先不显示子窗口，避免白屏 / 黑屏盖住加载提示，
    // 页面就绪（Playing）后再显示并同步位置）
    let want_visible = !snap.casting
        && !app.cast.open
        && matches!(snap.status, PlayStatus::Playing);
    let active_engine = app.engine_active;
    if let Some(h) = app.video_hwnd {
        let px = (
            (video_rect.min.x * ppp).round() as i32,
            (video_rect.min.y * ppp).round() as i32,
            (video_rect.width() * ppp).round().max(1.0) as i32,
            (video_rect.height() * ppp).round().max(1.0) as i32,
        );
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::HWND;
            let hw = h as HWND;
            let show_mpv = want_visible && active_engine != Some(Engine::WebView2);
            if show_mpv {
                if px != app.video_rect_px {
                    crate::win::set_child_rect(hw, px.0, px.1, px.2, px.3);
                    app.video_rect_px = px;
                }
                if !app.video_visible {
                    crate::win::show_child(hw, true);
                    app.video_visible = true;
                }
            } else if app.video_visible {
                crate::win::show_child(hw, false);
                app.video_visible = false;
            }
        }
    }
    // WebView2 引擎（v0.3.22）：WebView2 子窗口直接承载视频画面，随 video_rect 定位 / 显隐。
    // v0.3.23：解析 / 连接中（Resolving / Starting）也要保持显示——WebView2 子窗口一隐藏，
    // Chromium 就会把页面当成后台标签页、延迟媒体资源请求（实测视频根本不会开始下载，一直卡在加载中）；
    // 等待期间的 loading 提示由播放页自带的 `#load` 加载层显示（正在加载视频… / 正在缓冲…）
    let webview_wanted = !snap.casting
        && !app.cast.open
        && matches!(
            snap.status,
            PlayStatus::Playing | PlayStatus::Resolving | PlayStatus::Starting
        );
    if let Some(w) = app.webview.as_mut() {
        if webview_wanted && active_engine == Some(Engine::WebView2) {
            w.set_bounds(video_rect.min.x, video_rect.min.y, video_rect.width(), video_rect.height());
            w.set_visible(true);
        } else {
            w.set_visible(false);
        }
    }

    // 暂停时画面正中的大号「播放」浮标（v0.3.19）：画面被 mpv 子窗口盖住，用分层弹窗浮在视频上方；
    // 点击浮标和点击画面一样由上面的左键轮询判定，所以点它即可恢复播放。
    #[cfg(windows)]
    if let Some(h) = app.main_hwnd {
        let badge = pause_badge_wanted(
            snap.status,
            snap.paused,
            snap.casting,
            app.cast.open || ep_open || more_open,
        );
        crate::win::sync_pause_badge(
            h as windows_sys::Win32::Foundation::HWND,
            badge,
            (video_rect.center().x, video_rect.center().y),
            PAUSE_BADGE_D,
            ppp,
        );
    }

    // 视频信息卡片浮窗（v0.3.14；v0.3.21 改为独立浮窗）：悬停「i」时浮在控制条上方，
    // 直接压在视频之上，mpv 子窗口保持可见、视频照常播放（不再为露出卡片而黑屏）
    #[cfg(windows)]
    if let Some(h) = app.main_hwnd {
        let (card_items, card_copies) = if info_open {
            (
                info_card_ops(info_card, &info_sub, &info_tech, &info_urls, &pal),
                info_card_copy_btns(info_card, info_tech.len(), &info_copy_blocks),
            )
        } else {
            (Vec::new(), Vec::new())
        };
        crate::win::sync_info_card(
            h as windows_sys::Win32::Foundation::HWND,
            info_open,
            (info_card.min.x, info_card.min.y, info_card.width(), info_card.height()),
            ppp,
            ctx,
            card_items,
            card_copies,
        );
        // 点了信息卡片上的复制图标：弹 toast 反馈（「已复制播放地址到剪贴板」等）
        while let Some(msg) = crate::win::take_info_copy_toast() {
            app.toast(msg);
        }
    }

    let mut clicked: Option<PlayerBtn> = None;
    let mut right_clicked: Option<PlayerBtn> = None;
    let mut ep_clicked = false;
    // v0.3.43：画面覆盖层控制卡的点击 / 拖动结果（在下方 Area 闭包里写入，闭包外统一落到 App::cast_*）
    let mut cast_card_intent: Option<CastIntent> = None;
    // v0.3.30：进度条悬停 / 拖动的时间气泡（独立分层浮窗，浮在视频之上，不被播放画面挡住）
    let mut time_bubble_view: Option<(Rect, String)> = None;

    // ── 控制条浮窗（v0.3.61）：显隐 / 悬停 / 点击 / 进度条拖动都在这里处理 ──
    // 浮窗自己收鼠标点击（坐标相对浮窗左上角 = 控制条左上角），悬停用轮询到的系统光标判定
    let dur = snap.dur.max(0.0);
    let can_seek = snap.kind.is_vod()
        && dur > 0.0
        && matches!(snap.status, PlayStatus::Playing)
        && (!snap.casting || snap.cast_seekable);
    let track = progress_track_rect(screen, fullscreen, base_bar_top);
    let progress_hit = if can_seek {
        Some(progress_hit_rect(track, base_bar_top))
    } else {
        None
    };
    let down_now = crate::win::left_button_state().0;
    #[cfg(windows)]
    {
        for ev in crate::win::take_player_bar_events() {
            match ev {
                crate::win::EpEvent::Click(lx, ly) => {
                    let pt = Pos2::new(bar_rect.left() + lx, bar_rect.top() + ly);
                    match ctrl_bar_hit(pt, &btn_rects, ep_btn_rect, progress_hit, track) {
                        Some(CtrlHit::Btn(i)) => {
                            if let Some((b, _, _)) = snap.btn_list.get(i) {
                                clicked = Some(*b);
                            }
                        }
                        Some(CtrlHit::EpChip) => {
                            ep_clicked = true;
                        }
                        Some(CtrlHit::Progress(f)) => {
                            if let Some(p) = app.player.as_mut() {
                                p.seek_frac = Some(f);
                            }
                        }
                        None => {}
                    }
                }
                crate::win::EpEvent::RClick(lx, ly) => {
                    let pt = Pos2::new(bar_rect.left() + lx, bar_rect.top() + ly);
                    if let Some(CtrlHit::Btn(i)) =
                        ctrl_bar_hit(pt, &btn_rects, ep_btn_rect, None, track)
                    {
                        if let Some((b, _, _)) = snap.btn_list.get(i) {
                            right_clicked = Some(*b);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // 进度条按住拖动：按下后每帧用轮询到的光标位置更新预览比例，松开时提交一次 SeekTo
    {
        let cur_frac = app.player.as_ref().and_then(|p| p.seek_frac);
        if let Some(f0) = cur_frac {
            let f = cursor_pt
                .map(|c| ((c.0 - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0))
                .unwrap_or(f0);
            if let Some(p) = app.player.as_mut() {
                p.seek_frac = if down_now { Some(f) } else { None };
            }
            if !down_now && can_seek {
                clicked = Some(PlayerBtn::SeekTo(f as f64 * dur));
            }
            if down_now {
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        }
    }
    let seek_frac = app.player.as_ref().and_then(|p| p.seek_frac);
    // 进度条悬停：按光标 x 换算预览比例
    let over_progress = progress_hit
        .zip(cursor_pt)
        .map(|(h, c)| h.contains(Pos2::new(c.0, c.1)))
        .unwrap_or(false);
    let hover_frac: Option<f32> = if over_progress && can_seek {
        cursor_pt.map(|c| ((c.0 - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0))
    } else {
        None
    };
    let preview_frac = seek_frac.or(hover_frac);
    let tlabel = if snap.kind.is_vod() && dur > 0.0 {
        let t = preview_frac.map(|f| f as f64 * dur).unwrap_or(snap.time);
        format!("{} / {}", fmt_time(t), fmt_time(dur))
    } else if snap.kind == PlayerKind::Live {
        "直播".to_string()
    } else {
        fmt_time(snap.time)
    };
    // 时间气泡（独立分层浮窗、鼠标穿透）：拖动跟随拖柄，悬停跟随光标所指位置
    if can_seek && dur > 0.0 {
        if let Some(pf) = preview_frac {
            let px = track.left() + track.width() * pf;
            let bubble = progress_bubble_rect(track, progress_bar_cy(base_bar_top), px);
            let text = fmt_time(pf as f64 * dur);
            time_bubble_view = Some((bubble, text));
        }
    }
    // 「i」悬停高亮（鼠标在圆圈或信息卡片上，与旧版 draw_info_icon 传 info_open 一致）、
    // 选集胶囊高亮（悬停或浮窗已展开）；按钮悬停由 ctrl_bar_ops 按光标判定
    let ep_hot = ep_btn_rect
        .zip(cursor_pt)
        .map(|(r, c)| r.contains(Pos2::new(c.0, c.1)))
        .unwrap_or(false)
        || ep_open;
    // 同步控制条浮窗（显隐 + 淡入淡出整窗透明度；v0.3.62 起显隐模式显示态为半透明 0.8，永不隐藏模式 1.0）；隐藏时收起浮窗
    #[cfg(windows)]
    if let Some(h) = app.main_hwnd {
        if ctrl_window_visible {
            let (title_size, title_y) = title_metrics(fullscreen, base_bar_top);
            let paint = CtrlBarPaint {
                bar: bar_rect,
                fullscreen,
                title: &title_disp,
                title_size,
                title_y,
                info_center,
                info_r,
                info_hover: info_open,
                ep_chip: ep_btn_rect,
                ep_label: &ep_label,
                ep_hot,
                btns: &snap.btn_list,
                btn_rects: &btn_rects,
                btn_focus: snap.btn_focus,
                btn_idx: snap.btn_idx,
                more_open,
                casting: snap.casting,
                cursor: cursor_pt.map(|c| Pos2::new(c.0, c.1)),
                time: snap.time,
                dur,
                buf_end: snap.buf_end,
                seek_frac,
                over_progress,
                can_seek,
                time_label: &tlabel,
                speed_label: snap.speed_text.as_deref(),
            };
            let ops = ctrl_bar_ops(&paint);
            let a = (ctrl_alpha * 255.0).round().clamp(1.0, 255.0) as u8;
            crate::win::sync_player_bar(
                h as windows_sys::Win32::Foundation::HWND,
                true,
                (bar_rect.min.x, bar_rect.min.y, bar_rect.width(), bar_rect.height()),
                ppp,
                ctx,
                ops,
                a,
            );
        } else {
            crate::win::hide_player_bar();
        }
    }
    egui::Area::new(egui::Id::new("tvbox_player_ui"))
        .order(egui::Order::Foreground)
        .fixed_pos(Pos2::ZERO)
        .show(ctx, |ui| {
            ui.set_clip_rect(screen);
            let p = ui.painter().clone();
            // 背景：遮住底下的页面，并吃掉鼠标点击
            ui.interact(screen, ui.id().with("bg"), egui::Sense::click());
            p.rect_filled(screen, Rounding::ZERO, Color32::from_rgb(0, 0, 0));
            p.rect_filled(video_rect, Rounding::ZERO, Color32::from_rgb(0, 0, 0));

            // 视频信息卡片已改由独立浮窗显示（v0.3.21，见上方 sync_info_card）：egui 层不再绘制

            // 画面区域中的状态提示（v0.3.43：投屏中改为左右分栏——左半区保留原投屏信息，右半区是电视控制卡）
            if let Some(cn) = &snap.cast_name {
                if let Some(cc) = &cast_card {
                    let cx = video_rect.left() + video_rect.width() * 0.25;
                    let cy = video_rect.center().y;
                    let maxw = (video_rect.width() * 0.5 - 72.0).max(200.0);
                    p.circle_filled(
                        Pos2::new(cx, cy - 54.0),
                        30.0,
                        Color32::from_rgba_unmultiplied(255, 198, 64, 26),
                    );
                    theme::icon_cast(&p, Pos2::new(cx, cy - 54.0), 34.0, pal.accent);
                    let title = format!("正在投屏到 {}", cn);
                    theme::text_c(
                        &p,
                        Pos2::new(cx, cy - 2.0),
                        &theme::truncate(&title, maxw, 20.0),
                        20.0,
                        pal.text,
                    );
                    let hint_h = if let Some(r) = &snap.cast_relay {
                        let (line, color) = if !r.err.is_empty() {
                            (relay_overlay_text(r), pal.bad)
                        } else {
                            (relay_overlay_text(r), pal.accent)
                        };
                        theme::text_c(
                            &p,
                            Pos2::new(cx, cy + 26.0),
                            &theme::truncate(&line, maxw, 14.0),
                            14.0,
                            color,
                        );
                        let hint = if let Some(sw) = snap.cast_switch.as_deref() {
                            sw
                        } else if r.err.is_empty() && !r.client && r.had_client && !r.finished {
                            "电视连接中断：正在按当前位置自动续播，请稍候…（若长时间无反应，点「投屏中」重新连接）"
                        } else {
                            "老设备兼容：由本机边转边播，可拖动进度条 / 按 ← → 跳转；首次使用如弹出 Windows 防火墙提示请选「允许访问」"
                        };
                        let hint_col = if snap.cast_switch.is_some() { pal.accent } else { pal.dim };
                        centered_wrapped(&p, cx, cy + 44.0, maxw, hint, 12.5, hint_col, 2)
                    } else {
                        centered_wrapped(
                            &p,
                            cx,
                            cy + 44.0,
                            maxw,
                            CAST_HINT_NORMAL,
                            13.5,
                            pal.dim,
                            2,
                        )
                    };
                    // v0.3.52（方案 D-1）：提示行正下方给「断开投屏」按钮，直接断开、本机接着播；
                    // 右下角绿色「投屏中」保持不变（点开面板：切设备 / 重新搜索 / 老设备兼容开关）。
                    let disc_rect = cast_disc_rect(cx, cy + 44.0 + hint_h);
                    let disc_resp = theme::hit(ui, disc_rect, ("cast_disc", 0usize));
                    theme::draw_button_with_sub(
                        &p,
                        &pal,
                        disc_rect,
                        false,
                        disc_resp.hovered(),
                        CAST_DISC_LABEL,
                        None,
                        false,
                    );
                    if disc_resp.clicked() {
                        cast_card_intent = Some(CastIntent::Disconnect);
                    }
                    // 中间淡竖分隔线
                    let mid_x = video_rect.center().x;
                    p.line_segment(
                        [
                            Pos2::new(mid_x, video_rect.top() + 48.0),
                            Pos2::new(mid_x, video_rect.bottom() - 48.0),
                        ],
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(120, 136, 168, 26)),
                    );
                    // 右半区电视控制卡：标题+徽标 / 播放组 / 进度条+时间 / 分隔线 / 音量标签 / 音量组
                    draw_cast_overlay_card(ui, &p, &pal, video_rect, cc, &mut cast_card_intent);
                }
            } else {
                match snap.status {
                    PlayStatus::Resolving | PlayStatus::Starting => {
                        // v0.3.23：等待期间不显示视频子窗口（避免白屏 / 黑屏），统一绘制旋转加载指示 + 文字提示
                        ctx.request_repaint_after(Duration::from_millis(50));
                        let t = ctx.input(|i| i.time) as f32;
                        let c = video_rect.center();
                        draw_spinner(&p, Pos2::new(c.x, c.y - 30.0), 22.0, t, pal.accent);
                        let msg = if snap.status == PlayStatus::Resolving {
                            "正在解析播放地址…".to_string()
                        } else {
                            "正在连接视频流…".to_string()
                        };
                        theme::text_c(&p, c + Vec2::new(0.0, 24.0), &msg, 20.0, pal.text);
                        let hint = if snap.status == PlayStatus::Resolving && snap.kind == PlayerKind::Vod && parse_total > 0 {
                            "自动尝试订阅源里的解析器，也可以用 [换解析] 手动切换"
                        } else if snap.status == PlayStatus::Starting && snap.kind == PlayerKind::Vod && parse_total > 0 {
                            "如长时间无画面，可按 ↑ 选中 [换解析] 或 [换线路]"
                        } else if snap.status == PlayStatus::Starting {
                            "首次加载可能需要几秒，请稍候…"
                        } else {
                            "请稍候…"
                        };
                        theme::text_c(&p, c + Vec2::new(0.0, 54.0), hint, 14.0, pal.faint);
                    }
                    PlayStatus::Failed => {
                        let card_w = (video_rect.width() * 0.78).clamp(360.0, 760.0);
                        let card_h = (video_rect.height() * 0.7).clamp(200.0, 320.0);
                        let card = Rect::from_center_size(video_rect.center(), Vec2::new(card_w, card_h));
                        p.rect_filled(card, Rounding::same(12.0), Color32::from_rgb(20, 24, 36));
                        p.rect_stroke(card, Rounding::same(12.0), Stroke::new(1.0, pal.bad));
                        let cx = card.left() + 22.0;
                        p.text(
                            Pos2::new(cx, card.top() + 18.0),
                            egui::Align2::LEFT_TOP,
                            "播放失败",
                            egui::FontId::proportional(22.0),
                            pal.bad,
                        );
                        let err = if snap.err.is_empty() { "未知错误".to_string() } else { snap.err.clone() };
                        let r = Rect::from_min_size(
                            Pos2::new(cx, card.top() + 56.0),
                            Vec2::new(card.width() - 44.0, 50.0),
                        );
                        theme::wrapped(&p, r, &err, 14.0, pal.text, 2);

                        let mut y = card.top() + 112.0;
                        if !snap.tried.is_empty() {
                            p.text(
                                Pos2::new(cx, y),
                                egui::Align2::LEFT_TOP,
                                "解析器尝试记录：",
                                egui::FontId::proportional(13.0),
                                pal.dim,
                            );
                            y += 22.0;
                            for t in snap.tried.iter().take(5) {
                                let line = format!("· {}：{}", t.name, theme::truncate(&t.error, card.width() - 80.0, 12.5));
                                p.text(
                                    Pos2::new(cx, y),
                                    egui::Align2::LEFT_TOP,
                                    line,
                                    egui::FontId::proportional(12.5),
                                    pal.faint,
                                );
                                y += 19.0;
                            }
                        }
                        let hint = if snap.kind == PlayerKind::Vod {
                            "按 ↑ 选中按钮：换解析 / 换线路 重试，Esc 退出"
                        } else if snap.kind == PlayerKind::Live {
                            "按 ↑ 选中 [上一频道] / [下一频道] 或 Esc 退出"
                        } else {
                            "按 Esc 退出"
                        };
                        p.text(
                            Pos2::new(cx, card.bottom() - 26.0),
                            egui::Align2::LEFT_TOP,
                            hint,
                            egui::FontId::proportional(13.0),
                            pal.dim,
                        );
                    }
                    PlayStatus::Playing => {}
                }
            }
        });

    // v0.3.43：画面覆盖层控制卡的点击 / 拖动结果（暂停继续 / 跳转 / ±10 秒 / 音量 / 静音）
    if let Some(intent) = cast_card_intent {
        match intent {
            CastIntent::Disconnect => app.cast_stop(),
            CastIntent::TogglePause => app.cast_toggle_pause(),
            CastIntent::SeekMs(ms) => app.cast_seek_ms(ms),
            CastIntent::SkipMs(delta) => app.cast_skip_ms(delta),
            CastIntent::SetVolume(v) => app.cast_set_volume(v),
            CastIntent::ToggleMute => app.cast_toggle_mute(),
            _ => {}
        }
        ctx.request_repaint();
    }

    // 进度条时间气泡浮窗（v0.3.30）：浮在视频之上、鼠标穿透；不显示时收起
    #[cfg(windows)]
    if let Some(h) = app.main_hwnd {
        if let Some((br, text)) = time_bubble_view.as_ref() {
            let ops = time_bubble_ops(*br, text);
            crate::win::sync_time_bubble(
                h as windows_sys::Win32::Foundation::HWND,
                true,
                (br.min.x, br.min.y, br.width(), br.height()),
                ppp,
                ctx,
                ops,
            );
        } else {
            crate::win::hide_time_bubble();
        }
    }
    #[cfg(not(windows))]
    let _ = &time_bubble_view;

    // toast 浮窗（v0.3.32）：操作提示改到画面顶部居中、独立分层浮窗（不被视频子窗口遮挡，
    // 也不压在底部控制条上，更不会迫使控制条弹出）；按文字长度自适应时长，入场淡入 + 轻微下滑。
    #[cfg(windows)]
    if let Some(h) = app.main_hwnd {
        if let Some((msg, at)) = app.toast.as_ref() {
            let total = toast_duration_ms(msg);
            let elapsed = at.elapsed().as_millis() as u64;
            if elapsed < total {
                let (alpha, dy) = toast_anim(elapsed, total);
                let max_w = toast_max_w(screen.width(), true);
                let (lines, w, hgt) = toast_layout(msg, max_w);
                let r = toast_rect(screen, w, hgt, true, fullscreen).translate(Vec2::new(0.0, dy));
                let a = (alpha * 255.0).round().clamp(1.0, 255.0) as u8;
                let ops = toast_ops(&lines, w, hgt);
                crate::win::sync_toast(
                    h as windows_sys::Win32::Foundation::HWND,
                    true,
                    (r.min.x, r.min.y, r.width(), r.height()),
                    ppp,
                    ctx,
                    ops,
                    a,
                );
            } else {
                crate::win::hide_toast();
            }
        } else {
            crate::win::hide_toast();
        }
    }

    // 「选集」按钮被点击：悬停展开态 → 固定展开；已固定 → 收起
    if ep_clicked {
        ep_toggle(app);
    }
    let ep_open_after = ep_open
        && !app.cast.open
        && app
            .player
            .as_ref()
            .map(|p| p.kind == PlayerKind::Vod && (p.ep_pinned || p.ep_hover_until.is_some()))
            .unwrap_or(false);

    // 选集浮窗（v0.3.23：独立弹窗，浮在视频之上；视频保持可见、继续播放，不再为了露出浮窗而黑屏）。
    // 浮窗窗口自己收点击 / 滚轮 / 移动消息（经 win::take_ep_events 每帧取走），悬停位置用轮询到的全局光标判断。
    #[cfg(windows)]
    {
        if ep_open_after {
            if let Some(g) = ep_geom {
                let pointer = app
                    .fs_cursor
                    .map(|(x, y)| Pos2::new(x as f32 / ppp, y as f32 / ppp));
                let n = app
                    .player
                    .as_ref()
                    .and_then(|p| p.sources.get(p.src_idx).map(|s| s.episodes.len()))
                    .unwrap_or(0);
                let mut intent: Option<EpIntent> = None;
                if n > 0 {
                    let (scroll_cur, ep_idx) = app
                        .player
                        .as_ref()
                        .map(|p| (p.ep_scroll, p.ep_idx.min(n.saturating_sub(1))))
                        .unwrap_or((0.0, 0));
                    let mut scroll = scroll_cur;
                    for ev in crate::win::take_ep_events() {
                        match ev {
                            crate::win::EpEvent::Wheel(d) => {
                                scroll = (scroll - d * 44.0).clamp(0.0, g.max_scroll);
                            }
                            crate::win::EpEvent::Click(lx, ly) => {
                                let pt = Pos2::new(g.panel.left() + lx, g.panel.top() + ly);
                                let (prev_r, next_r) = ep_quick_rects(g.panel);
                                if prev_r.contains(pt) {
                                    if ep_idx > 0 {
                                        intent = Some(EpIntent::Prev);
                                    }
                                } else if next_r.contains(pt) {
                                    if ep_idx + 1 < n {
                                        intent = Some(EpIntent::Next);
                                    }
                                } else if g.grid.contains(pt) {
                                    if let Some(i) =
                                        (0..n).find(|&i| g.chip_rect(i, scroll).contains(pt))
                                    {
                                        intent = Some(EpIntent::Pick(i));
                                    }
                                }
                            }
                            // 选集浮窗不需要右键（RClick 只给「更多」菜单清除片头 / 片尾偏移用）
                            crate::win::EpEvent::RClick(_, _) | crate::win::EpEvent::Leave => {}
                        }
                    }
                    if let Some(p) = app.player.as_mut() {
                        p.ep_scroll = scroll;
                    }
                }
                // 点浮窗与「选集」按钮之外的地方收起浮窗（视频子窗口吃掉鼠标消息，用轮询到的左键按下沿判定）
                if mouse_down_edge && !ep_clicked {
                    let in_btn = pointer
                        .map(|pt| ep_btn_rect.map(|r| r.contains(pt)).unwrap_or(false))
                        .unwrap_or(false);
                    let in_panel = pointer.map(|pt| g.panel.contains(pt)).unwrap_or(false);
                    if !in_panel && !in_btn {
                        ep_close(app);
                    }
                }
                match intent {
                    Some(EpIntent::Pick(i)) => ep_pick(app, i),
                    Some(EpIntent::Prev) => ep_step(app, -1),
                    Some(EpIntent::Next) => ep_step(app, 1),
                    None => {}
                }
                let still_open = !app.cast.open
                    && app
                        .player
                        .as_ref()
                        .map(|p| p.kind == PlayerKind::Vod && (p.ep_pinned || p.ep_hover_until.is_some()))
                        .unwrap_or(false);
                if still_open {
                    let mut ops_out: Option<Vec<crate::win::OverlayOp>> = None;
                    if let Some(p) = app.player.as_mut() {
                        if n > 0 {
                            // 状态收敛：光标不越界；刚打开 / 刚切集时把光标所在行滚到视野中央；滚动不越界
                            p.ep_cursor = p.ep_cursor.min(n - 1);
                            if p.ep_reveal {
                                p.ep_scroll = g.scroll_to_row(p.ep_cursor / g.cols);
                                p.ep_reveal = false;
                            }
                            p.ep_scroll = p.ep_scroll.clamp(0.0, g.max_scroll);
                            let ep_idx = p.ep_idx.min(n - 1);
                            let cur_name = p
                                .sources
                                .get(p.src_idx)
                                .and_then(|s| s.episodes.get(ep_idx))
                                .map(|e| e.name.clone())
                                .unwrap_or_default();
                            // 只取可见行的剧集名称（克隆少量字符串，避免与下面的可变借用冲突）
                            let mut chips: Vec<(usize, String)> = Vec::new();
                            if let Some(src) = p.sources.get(p.src_idx) {
                                for i in 0..n {
                                    let r = g.chip_rect(i, p.ep_scroll);
                                    if r.bottom() <= g.grid.top() || r.top() >= g.grid.bottom() {
                                        continue;
                                    }
                                    let name = src
                                        .episodes
                                        .get(i)
                                        .map(|e| e.name.trim().to_string())
                                        .unwrap_or_default();
                                    let label = if name.is_empty() {
                                        format!("第{}集", i + 1)
                                    } else {
                                        name
                                    };
                                    chips.push((i, label));
                                }
                            }
                            let (ops, hover_chip) = ep_panel_ops(
                                &g,
                                ep_idx,
                                p.ep_cursor,
                                p.ep_kbd,
                                p.ep_scroll,
                                n,
                                &cur_name,
                                &chips,
                                pointer,
                            );
                            // 鼠标移到某个剧集上后，键盘光标环隐藏（回到鼠标模式）
                            if hover_chip.is_some() {
                                p.ep_kbd = false;
                            }
                            ops_out = Some(ops);
                        }
                    }
                    if let Some(h) = app.main_hwnd {
                        if let Some(ops) = ops_out {
                            crate::win::sync_ep_panel(
                                h as windows_sys::Win32::Foundation::HWND,
                                true,
                                (g.panel.min.x, g.panel.min.y, g.panel.width(), g.panel.height()),
                                ppp,
                                ctx,
                                ops,
                            );
                        } else {
                            crate::win::hide_ep_panel();
                        }
                    }
                } else {
                    crate::win::hide_ep_panel();
                }
            } else {
                crate::win::hide_ep_panel();
            }
        } else {
            crate::win::hide_ep_panel();
        }
    }

    // 「更多」菜单（v0.3.30）：悬停「更多」按钮或菜单即展开（含片头 / 片尾、换线路、换解析），
    // 独立浮窗显示在控制条上方；右键片头 / 片尾行清除偏移，滚轮悬停其上微调偏移
    let more_open_after = more_open
        && !app.cast.open
        && app
            .player
            .as_ref()
            .map(|p| p.kind == PlayerKind::Vod && (p.more_open || p.more_hover_until.is_some()))
            .unwrap_or(false);
    #[cfg(windows)]
    {
        if more_open_after {
            if let (Some(panel), Some(h)) = (more_panel, app.main_hwnd) {
                let pointer = app
                    .fs_cursor
                    .map(|(x, y)| Pos2::new(x as f32 / ppp, y as f32 / ppp));
                // 浮窗（WS_EX_NOACTIVATE）可能拿不到滚轮；兼容主窗口 egui 收到的滚轮事件
                let egui_wheel: f32 = ctx.input(|i| {
                    i.events
                        .iter()
                        .map(|e| match e {
                            egui::Event::MouseWheel { unit, delta, .. } => match unit {
                                egui::MouseWheelUnit::Line => delta.y,
                                egui::MouseWheelUnit::Page => delta.y * 3.0,
                                _ => delta.y / 50.0,
                            },
                            _ => 0.0,
                        })
                        .sum()
                });
                let mut slot_wheel: f64 = 0.0;
                let mut rclick: Option<PlayerBtn> = None;
                let mut close_out = false;
                for ev in crate::win::take_menu_events() {
                    match ev {
                        crate::win::EpEvent::Click(lx, ly) => {
                            let pt = Pos2::new(panel.left() + lx, panel.top() + ly);
                            if let Some(i) = more_menu_row_at(panel, snap.more_items.len(), pt) {
                                if let Some(row) = snap.more_items.get(i) {
                                    clicked = Some(row.btn);
                                    if let Some(p) = app.player.as_mut() {
                                        p.more_open = false;
                                    }
                                }
                            } else if !panel.contains(pt)
                                && !more_btn_rect.map(|r| r.contains(pt)).unwrap_or(false)
                            {
                                close_out = true;
                            }
                        }
                        crate::win::EpEvent::RClick(lx, ly) => {
                            // 右键：清除本片已记录的片头 / 片尾偏移
                            let pt = Pos2::new(panel.left() + lx, panel.top() + ly);
                            if let Some(i) = more_menu_row_at(panel, snap.more_items.len(), pt) {
                                if let Some(row) = snap.more_items.get(i) {
                                    if matches!(row.btn, PlayerBtn::MarkIntro | PlayerBtn::MarkOutro) {
                                        rclick = Some(row.btn);
                                    }
                                }
                            }
                        }
                        crate::win::EpEvent::Wheel(d) => slot_wheel += d as f64,
                        crate::win::EpEvent::Leave => {}
                    }
                }
                if close_out {
                    more_close(app);
                }
                let hover_row = pointer.and_then(|pt| more_menu_row_at(panel, snap.more_items.len(), pt));
                if let Some(btn) = rclick {
                    match btn {
                        PlayerBtn::MarkIntro => mark_intro(app, true),
                        PlayerBtn::MarkOutro => mark_outro(app, true),
                        _ => {}
                    }
                }
                // 滚轮悬停在片头 / 片尾行上：±1 秒微调偏移
                let wheel = slot_wheel + egui_wheel as f64;
                if wheel != 0.0 {
                    if let Some(i) = hover_row {
                        if let Some(row) = snap.more_items.get(i) {
                            if matches!(row.btn, PlayerBtn::MarkIntro | PlayerBtn::MarkOutro) {
                                wheel_mark(app, row.btn, wheel);
                            }
                        }
                    }
                }
                let hi = hover_row.or_else(|| {
                    if snap.btn_focus && !snap.more_items.is_empty() {
                        Some(snap.more_idx.min(snap.more_items.len() - 1))
                    } else {
                        None
                    }
                });
                let ops = more_menu_ops(panel, &snap.more_items, hi);
                crate::win::sync_menu_panel(
                    h as windows_sys::Win32::Foundation::HWND,
                    true,
                    (panel.min.x, panel.min.y, panel.width(), panel.height()),
                    ppp,
                    ctx,
                    ops,
                );
                // v0.3.31：悬停 / 键盘选中的菜单行在面板左侧弹出友好说明浮窗（片头 / 片尾操作、换线路 / 换解析何时用）
                let mut tip_shown = false;
                if let Some(i) = hi {
                    if let Some(row) = snap.more_items.get(i) {
                        if let Some(lines) = more_row_help(row.btn) {
                            let r = more_menu_row_rect(panel, i);
                            let tr = more_tip_geom(screen, panel, r, lines);
                            let tip_ops = more_tip_ops(tr, lines);
                            crate::win::sync_menu_tip(
                                h as windows_sys::Win32::Foundation::HWND,
                                true,
                                (tr.min.x, tr.min.y, tr.width(), tr.height()),
                                ppp,
                                ctx,
                                tip_ops,
                            );
                            tip_shown = true;
                        }
                    }
                }
                if !tip_shown {
                    crate::win::hide_menu_tip();
                }
            }
        } else {
            crate::win::hide_menu_panel();
            crate::win::hide_menu_tip();
        }
    }
    // 点菜单 / 「更多」按钮以外的地方收起菜单（视频子窗口吃鼠标消息，用左键按下沿 + 全局光标判断）
    if more_open_after && mouse_down_edge {
        let pointer = app
            .fs_cursor
            .map(|(x, y)| Pos2::new(x as f32 / ppp, y as f32 / ppp));
        let in_panel = pointer
            .zip(more_panel)
            .map(|(pt, p)| p.contains(pt))
            .unwrap_or(false);
        let on_btn = pointer
            .map(|pt| more_btn_rect.map(|r| r.contains(pt)).unwrap_or(false))
            .unwrap_or(false);
        let toggling = clicked == Some(PlayerBtn::More);
        if !in_panel && !on_btn && !toggling {
            more_close(app);
        }
    }

    // 投屏面板（独立前景层，盖在播放器之上）
    if let Some(cs) = &cast_snap {
        if let Some(intent) = draw_cast_modal(ctx, screen, cs) {
            match intent {
                CastIntent::Scan => app.cast_scan(),
                CastIntent::Connect(i) => {
                    if let Some(dev) = app.cast.devices.get(i).cloned() {
                        // 点哪台就选中哪台并立即连接（列表高亮与「连接中…」跟到被点的那一行）
                        app.cast.sel = Some(i);
                        app.cast_connect(dev);
                    }
                }
                CastIntent::Disconnect => app.cast_stop(),
                CastIntent::Close => app.cast_close(),
                CastIntent::ToggleCompat => {
                    app.cast_toggle_compat();
                }
                CastIntent::DownloadFfmpeg => {
                    if app.comp.start(
                        crate::components::CompId::Ffmpeg,
                        Some(app.native.component_mirror.clone()),
                    ) {
                        app.cast_inline_dl = true;
                        app.toast("开始下载转码组件 ffmpeg.exe（约 105 MB）");
                    }
                }
                CastIntent::CancelFfmpeg => {
                    app.comp.cancel(crate::components::CompId::Ffmpeg);
                }
                CastIntent::TogglePause => app.cast_toggle_pause(),
                CastIntent::SeekMs(ms) => app.cast_seek_ms(ms),
                CastIntent::SkipMs(delta) => app.cast_skip_ms(delta),
                CastIntent::SetVolume(v) => app.cast_set_volume(v),
                CastIntent::ToggleMute => app.cast_toggle_mute(),
            }
            // 立刻再画一帧：点击设备行后选中高亮与「连接中…」马上出现（v0.3.6；不等下一次鼠标移动 / 定时重绘）
            ctx.request_repaint();
        }
    }

    (clicked, right_clicked)
}

// ───────────────────────────── 小窗播放（画中画） ─────────────────────────────

/// 小窗宽度（屏宽不足时缩到「屏宽 − 32」，最小 240）
pub(crate) const MINI_W: f32 = 400.0;
/// 小窗底部信息条高度
pub(crate) const MINI_FOOT_H: f32 = 34.0;
/// 小窗距主窗口右 / 下边距
pub(crate) const MINI_MARGIN: f32 = 16.0;
/// 小窗底部按钮尺寸与间距
pub(crate) const MINI_BTN_W: f32 = 46.0;
pub(crate) const MINI_BTN_H: f32 = 26.0;
pub(crate) const MINI_BTN_GAP: f32 = 6.0;
/// 小窗底部按钮距右边距
pub(crate) const MINI_BTN_PAD: f32 = 10.0;

/// 小窗几何：返回 (卡片, 视频区, 底部信息条)。
/// 卡片贴主窗口右下角（右 / 下各留 16px），上方 16:9 为视频区，底部固定 34px 信息条（标题 + 三个按钮）。
pub(crate) fn mini_card_geom(screen: Rect) -> (Rect, Rect, Rect) {
    let w = MINI_W.min((screen.width() - MINI_MARGIN * 2.0).max(240.0));
    let vh = (w * 9.0 / 16.0).round();
    let card = Rect::from_min_size(
        Pos2::new(
            screen.right() - MINI_MARGIN - w,
            screen.bottom() - MINI_MARGIN - (vh + MINI_FOOT_H),
        ),
        Vec2::new(w, vh + MINI_FOOT_H),
    );
    let video = Rect::from_min_size(card.min, Vec2::new(w, vh));
    let foot = Rect::from_min_size(
        Pos2::new(card.left(), video.bottom()),
        Vec2::new(w, MINI_FOOT_H),
    );
    (card, video, foot)
}

/// 小窗底部三个按钮矩形，返回 (暂停/播放, 全屏, 关闭)：靠右排列，间距 6、距右边 10，垂直居中。
pub(crate) fn mini_foot_buttons(foot: Rect) -> (Rect, Rect, Rect) {
    let y = foot.center().y - MINI_BTN_H / 2.0;
    let close_x = foot.right() - MINI_BTN_PAD - MINI_BTN_W;
    let full_x = close_x - MINI_BTN_GAP - MINI_BTN_W;
    let pause_x = full_x - MINI_BTN_GAP - MINI_BTN_W;
    let mk = |x: f32| Rect::from_min_size(Pos2::new(x, y), Vec2::new(MINI_BTN_W, MINI_BTN_H));
    (mk(pause_x), mk(full_x), mk(close_x))
}

/// 小窗底部标题可用宽度（左侧内边距 12、右侧让出三个按钮与 8px 间距）。
pub(crate) fn mini_title_max_w(foot: Rect, pause_btn: Rect) -> f32 {
    (pause_btn.left() - foot.left() - 12.0 - 8.0).max(40.0)
}

/// 小窗播放（画中画）的界面：主界面照常显示，视频子窗口缩到右下角小窗；点小窗画面 / 「全屏」回到整屏播放器，
/// 「暂停」切换播放暂停，「关闭」结束播放并留在当前页面。
/// 小窗模式下不显示控制条、菜单、选集浮窗、信息卡片、暂停浮标、时间气泡与 toast 浮窗。
fn draw_mini_player(app: &mut App, ctx: &egui::Context) -> (Option<PlayerBtn>, Option<PlayerBtn>) {
    let screen = ctx.screen_rect();
    let ppp = ctx.pixels_per_point();
    let pal = theme::PLAYER_PAL;
    // 画面被视频子窗口盖住时主窗口收不到鼠标消息：每帧轮询系统光标（逻辑坐标 = 像素 / ppp）
    #[cfg(windows)]
    if let Some(h) = app.main_hwnd {
        if let Some(pos) = crate::win::client_cursor_pos(h as windows_sys::Win32::Foundation::HWND) {
            app.fs_cursor = Some(pos);
        }
    }
    let (card, video_rect, foot) = mini_card_geom(screen);
    let (status, paused, casting, err, title) = {
        let Some(p) = app.player.as_ref() else {
            return (None, None);
        };
        let title = if p.kind == PlayerKind::Vod {
            let ep_total = p.sources.get(p.src_idx).map(|s| s.episodes.len()).unwrap_or(0);
            if ep_total > 1 {
                format!("{} · 第 {} 集 / 共 {} 集", p.title, p.ep_idx + 1, ep_total)
            } else {
                p.title.clone()
            }
        } else {
            p.title.clone()
        };
        (
            p.status,
            p.paused,
            app.cast.active.as_ref().map(|d| d.name.clone()),
            p.err.clone(),
            title,
        )
    };

    // 小窗模式不显示播放界面的独立浮窗（保留页面自己的 toast，由 draw_toast 画在顶栏下方）
    #[cfg(windows)]
    {
        crate::win::hide_pause_badge();
        crate::win::hide_info_card();
        crate::win::hide_ep_panel();
        crate::win::hide_menu_panel();
        crate::win::hide_menu_tip();
        crate::win::hide_time_bubble();
        crate::win::hide_toast();
    }

    // 同步视频画面到小窗矩形（策略与整屏播放器一致：投屏中由电视播放不显示；解析 / 连接中 WebView2 保持显示）
    let active_engine = app.engine_active;
    let want_visible = casting.is_none() && matches!(status, PlayStatus::Playing);
    if let Some(h) = app.video_hwnd {
        let px = (
            (video_rect.min.x * ppp).round() as i32,
            (video_rect.min.y * ppp).round() as i32,
            (video_rect.width() * ppp).round().max(1.0) as i32,
            (video_rect.height() * ppp).round().max(1.0) as i32,
        );
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::HWND;
            let hw = h as HWND;
            let show_mpv = want_visible && active_engine != Some(Engine::WebView2);
            if show_mpv {
                if px != app.video_rect_px {
                    crate::win::set_child_rect(hw, px.0, px.1, px.2, px.3);
                    app.video_rect_px = px;
                }
                if !app.video_visible {
                    crate::win::show_child(hw, true);
                    app.video_visible = true;
                }
            } else if app.video_visible {
                crate::win::show_child(hw, false);
                app.video_visible = false;
            }
        }
        #[cfg(not(windows))]
        let _ = px;
    }
    let webview_wanted = casting.is_none()
        && matches!(
            status,
            PlayStatus::Playing | PlayStatus::Resolving | PlayStatus::Starting
        );
    if let Some(w) = app.webview.as_mut() {
        if webview_wanted && active_engine == Some(Engine::WebView2) {
            w.set_bounds(
                video_rect.min.x,
                video_rect.min.y,
                video_rect.width(),
                video_rect.height(),
            );
            w.set_visible(true);
        } else {
            w.set_visible(false);
        }
    }

    // 点小窗画面 → 回到整屏播放器（画面被视频子窗口盖住时主窗口收不到点击，按系统光标 + 左键按下沿判定）
    let pointer = app.fs_cursor.map(|(x, y)| Pos2::new(x as f32 / ppp, y as f32 / ppp));
    let mut restore = false;
    {
        let down = crate::win::left_button_state().0;
        let prev = app.player.as_ref().map(|p| p.video_click_down).unwrap_or(false);
        if let Some(p) = app.player.as_mut() {
            p.video_click_down = down;
        }
        if down && !prev && pointer.map(|pt| video_rect.contains(pt)).unwrap_or(false) {
            restore = true;
        }
    }

    let (m_pause, m_full, m_close) = mini_foot_buttons(foot);
    let mut pause_clicked = false;
    let mut close_clicked = false;
    egui::Area::new(egui::Id::new("tvbox_mini_player"))
        .order(egui::Order::Foreground)
        .fixed_pos(Pos2::ZERO)
        .show(ctx, |ui| {
            ui.set_clip_rect(screen);
            let p = ui.painter().clone();
            // 卡片：两层轻阴影 + 深色底 + 1px 描边，圆角 12
            p.rect_filled(
                card.translate(Vec2::new(0.0, 4.0)).expand(2.0),
                Rounding::same(14.0),
                Color32::from_black_alpha(64),
            );
            p.rect_filled(
                card.translate(Vec2::new(0.0, 1.5)).expand(1.0),
                Rounding::same(13.0),
                Color32::from_black_alpha(40),
            );
            p.rect_filled(card, Rounding::same(12.0), Color32::from_rgb(18, 22, 33));
            // 卡片区域吃掉点击，不穿透到下面的页面
            let _ = ui.interact(card, ui.id().with("mini_bg"), egui::Sense::click());
            p.rect_filled(video_rect, Rounding::ZERO, Color32::from_rgb(0, 0, 0));
            p.rect_stroke(card, Rounding::same(12.0), Stroke::new(1.0, Color32::from_rgb(54, 64, 86)));
            let vresp = ui.interact(video_rect, ui.id().with("mini_video"), egui::Sense::click());
            if vresp.clicked() {
                restore = true;
            }
            // 视频区状态提示（投屏 / 等待 / 失败）
            if let Some(cn) = &casting {
                let c = video_rect.center();
                theme::icon_cast(&p, c + Vec2::new(0.0, -16.0), 24.0, pal.accent);
                theme::text_c(
                    &p,
                    c + Vec2::new(0.0, 20.0),
                    &theme::truncate(&format!("正在投屏到 {}", cn), video_rect.width() - 24.0, 13.5),
                    13.5,
                    pal.text,
                );
            } else {
                match status {
                    PlayStatus::Resolving | PlayStatus::Starting => {
                        ctx.request_repaint_after(Duration::from_millis(50));
                        let t = ctx.input(|i| i.time) as f32;
                        let c = video_rect.center();
                        draw_spinner(&p, Pos2::new(c.x, c.y - 14.0), 14.0, t, pal.accent);
                        let msg = if status == PlayStatus::Resolving {
                            "正在解析播放地址…"
                        } else {
                            "正在连接视频流…"
                        };
                        theme::text_c(&p, c + Vec2::new(0.0, 16.0), msg, 12.5, pal.dim);
                    }
                    PlayStatus::Failed => {
                        let c = video_rect.center();
                        theme::text_c(&p, c + Vec2::new(0.0, -10.0), "播放失败", 14.0, pal.bad);
                        let hint = if err.trim().is_empty() {
                            "点小窗回到全屏查看详情".to_string()
                        } else {
                            format!("{} · 点小窗回全屏查看详情", err)
                        };
                        theme::text_c(
                            &p,
                            c + Vec2::new(0.0, 12.0),
                            &theme::truncate(&hint, video_rect.width() - 24.0, 11.0),
                            11.0,
                            pal.dim,
                        );
                    }
                    PlayStatus::Playing => {}
                }
            }
            // 底部信息条：分隔线 + 标题 +（暂停/播放 · 全屏 · 关闭）
            p.line_segment(
                [
                    Pos2::new(foot.left() + 1.0, foot.top()),
                    Pos2::new(foot.right() - 1.0, foot.top()),
                ],
                Stroke::new(1.0, pal.line),
            );
            p.text(
                Pos2::new(foot.left() + 12.0, foot.center().y),
                egui::Align2::LEFT_CENTER,
                theme::truncate(&title, mini_title_max_w(foot, m_pause), 13.0),
                egui::FontId::proportional(13.0),
                pal.text,
            );
            let pp_label = if paused { "播放" } else { "暂停" };
            let pr = theme::hit(ui, m_pause, "mini_pause");
            theme::draw_button_with(&p, &pal, m_pause, false, pr.hovered(), pp_label, false);
            if pr.clicked() {
                pause_clicked = true;
            }
            let fr = theme::hit(ui, m_full, "mini_full");
            theme::draw_button_with(&p, &pal, m_full, false, fr.hovered(), "全屏", false);
            if fr.clicked() {
                restore = true;
            }
            let cr = theme::hit(ui, m_close, "mini_close");
            theme::draw_button_with(&p, &pal, m_close, false, cr.hovered(), "关闭", false);
            if cr.clicked() {
                close_clicked = true;
            }
        });

    if pause_clicked {
        toggle_pause(app);
    }
    if close_clicked {
        close_player(app, ctx);
    } else if restore {
        exit_mini(app, ctx);
    }
    (None, None)
}

// ───────────────────────────── 投屏面板 ─────────────────────────────

/// 投屏面板状态行色调（v0.3.39 方案 A 单行短状态）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CastHintTone {
    Faint,
    Dim,
    Warn,
}

/// 投屏面板纵向布局（v0.3.39 方案 A「单行动作栏」）：相对卡片顶返回
/// `(卡片高, 列表顶, 动作栏顶, 短状态行顶)`；`rows` 为已截到 ≤6 的设备行数。
/// 动作栏高 36（兼容开关芯片 + 重新搜索 + 断开投屏同一行），其下只有一行 12px 短状态（缺 ffmpeg 不再加高）。
pub(crate) fn cast_panel_metrics(rows: usize) -> (f32, f32, f32, f32) {
    let rows = if rows == 0 { 1 } else { rows.min(6) };
    let list_h = rows as f32 * 44.0;
    let list_top = 78.0;
    let btn_y = list_top + list_h + 14.0;
    let hint_y = btn_y + 36.0 + 10.0;
    (166.0 + list_h, list_top, btn_y, hint_y)
}

/// 投屏面板设备行右侧状态（v0.3.60）：返回 `(状态文字, 是否用胶囊包裹)`。
/// - 已连上（`connected` = 当前正在投屏到该设备）：胶囊「投屏中」；
/// - 已选中且正在连接（`busy && selected`）：纯文字「连接中…」（连接中不用胶囊，完成后才用胶囊）；
/// - 其它：无右侧内容（选中行只保留高亮）；原右侧打勾逻辑已去掉。
pub(crate) fn cast_row_status(
    selected: bool,
    connected: bool,
    busy: bool,
) -> Option<(&'static str, bool)> {
    if connected {
        Some(("投屏中", true))
    } else if busy && selected {
        Some(("连接中…", false))
    } else {
        None
    }
}

/// 投屏面板底部一行短状态（v0.3.39 方案 A）：缺组件（琥珀警示）/ 已开兼容（中继说明）/ 默认（局域网提示）。
pub(crate) fn cast_hint(compat: bool, ffmpeg_missing: bool) -> (&'static str, CastHintTone) {
    if compat && ffmpeg_missing {
        (
            "缺少转码组件 ffmpeg.exe · 点右侧「下载」自动安装",
            CastHintTone::Warn,
        )
    } else if compat {
        (
            "本机转码中继 · 首次使用请在 Windows 防火墙弹窗点「允许访问」",
            CastHintTone::Dim,
        )
    } else {
        ("同一局域网 · 电视需能直接访问片源", CastHintTone::Faint)
    }
}

/// 投屏面板动作栏三块矩形（v0.3.40）：左侧「老设备兼容」开关芯片（`left + 20`，122×36）；
/// 「重新搜索」「断开投屏」都靠右，按实际显示的按钮从右往左依次排——断开投屏显示时它在最右、
/// 重新搜索在它左侧（间隔 10）；未投屏（无断开按钮）时重新搜索直接占最右位（`right − 20`）。
pub(crate) fn cast_action_row(card: Rect, btn_y: f32, active: bool) -> (Rect, Rect, Option<Rect>) {
    let chip = Rect::from_min_size(Pos2::new(card.left() + 20.0, btn_y), Vec2::new(122.0, 36.0));
    let dc = if active {
        Some(Rect::from_min_size(
            Pos2::new(card.right() - 20.0 - 104.0, btn_y),
            Vec2::new(104.0, 36.0),
        ))
    } else {
        None
    };
    let scan_right = dc.map(|r| r.left() - 10.0).unwrap_or(card.right() - 20.0);
    let scan = Rect::from_min_size(Pos2::new(scan_right - 104.0, btn_y), Vec2::new(104.0, 36.0));
    (chip, scan, dc)
}

/// 「老设备兼容」开关芯片的悬停提示（v0.3.39 方案 A）：首句是不技术化的白话（旧设备投屏失败才打开），
/// 空一行后是原技术说明；缺转码组件时再追加一句。长说明不再铺在面板底部。
pub(crate) fn cast_compat_tip(ffmpeg_missing: bool) -> String {
    let mut t = String::from(
        "旧设备投屏失败才打开这个选项\n\n开启后由本机把片流转成电视能播的格式再发送：电视不支持 HLS（m3u8）或片源有防盗链时使用，可拖动进度；首次使用请在 Windows 防火墙弹窗点「允许访问」。",
    );
    if ffmpeg_missing {
        t.push_str("\n未找到转码组件 ffmpeg.exe：点状态行右侧的「下载」即可自动安装（也可手动放到 rustbox.exe 同目录）。");
    }
    t
}

/// 状态行右侧内联下载按钮（v0.3.41）：显示时返回 `(文字可用最大宽, 按钮矩形)`，否则 `(宽 − 48, None)`。
/// 按钮靠卡片右缘（`right − 20`），与动作栏右侧按钮同一条基准线；状态文字在它左侧截断。
pub(crate) fn cast_hint_row(card: Rect, hint_y: f32, has_btn: bool) -> (f32, Option<Rect>) {
    let w = card.width();
    if !has_btn {
        return (w - 48.0, None);
    }
    let btn = Rect::from_min_size(
        Pos2::new(card.right() - 20.0 - 84.0, hint_y - 8.0),
        Vec2::new(84.0, 28.0),
    );
    (btn.left() - 10.0 - (card.left() + 24.0), Some(btn))
}

fn draw_cast_modal(ctx: &egui::Context, screen: Rect, s: &CastSnap) -> Option<CastIntent> {
    let pal = theme::PLAYER_PAL;
    let w = 566.0f32.min(screen.width() - 40.0);
    let rows = s.devices.len().min(6);
    let row_h = 44.0f32;
    // v0.3.39（方案 A · 单行动作栏）：78（标题+状态） + 列表 + 14 + 36（动作栏：老设备兼容开关 | 重新搜索 …… 断开投屏）
    // + 10 + 16（一行短状态） + 12（下边距）；缺 ffmpeg 不再多占一行（状态行原地变琥珀色警示）
    // v0.3.43：投屏面板恢复 v0.3.41 原样（设备列表 / 动作栏 / 状态行不变），电视控制在画面覆盖层右侧（见 draw_cast_overlay_card）
    let (h, list_top_rel, btn_y_rel, hint_y_rel) = cast_panel_metrics(rows);
    let card = Rect::from_center_size(screen.center(), Vec2::new(w, h));
    let list_top = card.top() + list_top_rel;
    let btn_y = card.top() + btn_y_rel;
    let hint_y = card.top() + hint_y_rel;
    let mut intent: Option<CastIntent> = None;

    egui::Area::new(egui::Id::new("rb_cast_modal"))
        .order(egui::Order::Foreground)
        .fixed_pos(card.min)
        .movable(false)
        .show(ctx, |ui| {
            ui.set_clip_rect(screen);
            let p = ui.painter().clone();
            // 整屏压暗遮罩；点空白处关闭
            p.rect_filled(screen, Rounding::ZERO, Color32::from_black_alpha(150));
            let outside = ui.interact(screen, ui.id().with("outside"), egui::Sense::click());
            if outside.clicked() {
                let inside = ctx.input(|i| i.pointer.interact_pos()).map(|pt| card.contains(pt)).unwrap_or(false);
                if !inside {
                    intent = Some(CastIntent::Close);
                }
            }
            // 卡片
            p.rect_filled(card.translate(Vec2::new(0.0, 6.0)), Rounding::same(18.0), Color32::from_black_alpha(70));
            p.rect_filled(card, Rounding::same(16.0), Color32::from_rgb(18, 22, 33));
            p.rect_stroke(card, Rounding::same(16.0), Stroke::new(1.0, Color32::from_rgb(54, 64, 86)));
            ui.interact(card, ui.id().with("card"), egui::Sense::click());

            // 标题 + 关闭按钮
            p.text(
                Pos2::new(card.left() + 24.0, card.top() + 18.0),
                egui::Align2::LEFT_TOP,
                "投屏到电视 / 盒子",
                egui::FontId::proportional(18.0),
                pal.text,
            );
            let xbtn = Rect::from_min_size(
                Pos2::new(card.right() - 18.0 - 30.0, card.top() + 12.0),
                Vec2::new(30.0, 30.0),
            );
            let xr = ui
                .interact(xbtn, ui.id().with("cast_x"), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("关闭（Esc）");
            if xr.hovered() {
                p.circle_filled(xbtn.center(), 15.0, Color32::from_rgb(34, 42, 60));
            }
            theme::icon_close(&p, xbtn.center(), 12.0, if xr.hovered() { pal.text } else { pal.dim });
            if xr.clicked() {
                intent = Some(CastIntent::Close);
            }

            // 状态行（有错误时优先显示错误）
            let dots = ((s.tick / 380) % 4) as usize;
            let (status, scolor) = if !s.err.is_empty() {
                (s.err.clone(), pal.bad)
            } else if let Some(r) = s.relay.as_ref().filter(|r| !r.err.is_empty()) {
                (format!("本机转码出错：{}", r.err), pal.bad)
            } else if let Some(a) = &s.active {
                let mut t = format!("已投屏到：{}", a);
                if let Some(r) = &s.relay {
                    t.push_str(&format!(" · 本机{}", relay_progress(r)));
                }
                (t, pal.ok)
            } else if s.scanning {
                (
                    format!("正在搜索局域网里的投屏设备{}", ".".repeat(dots)),
                    pal.dim,
                )
            } else if s.devices.is_empty() {
                ("未发现投屏设备，可点击「重新搜索」".to_string(), pal.dim)
            } else if s.devices.len() > 6 {
                (
                    format!("发现 {} 台设备（显示前 6 台），点击设备或按 Enter 连接", s.devices.len()),
                    pal.dim,
                )
            } else {
                (
                    format!("发现 {} 台设备，点击设备或按 Enter 连接", s.devices.len()),
                    pal.dim,
                )
            };
            p.text(
                Pos2::new(card.left() + 24.0, card.top() + 50.0),
                egui::Align2::LEFT_TOP,
                &theme::truncate(&status, w - 48.0, 13.0),
                egui::FontId::proportional(13.0),
                scolor,
            );

            // 设备列表：与设置页订阅源统一的「选项列表」样式——一个圆角矩形容器 + 行间细分隔线；
            // 悬停行变色（card_hi），选中 / 已投屏行另一种颜色（accent_deep）；
            // 右侧显示状态：连接中为纯文字「连接中…」，投屏中为胶囊「投屏中」（选择性高亮后不画勾）。
            let list_rect = Rect::from_min_size(
                Pos2::new(card.left() + 20.0, list_top),
                Vec2::new(w - 40.0, rows.max(1) as f32 * row_h),
            );
            theme::draw_list_frame(&p, list_rect, &pal);
            if rows == 0 {
                p.text(
                    list_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    if s.scanning { "搜索中…" } else { "暂无可用投屏设备" },
                    egui::FontId::proportional(13.5),
                    if s.scanning { pal.dim } else { pal.faint },
                );
            } else {
                for i in 0..rows {
                    let d = &s.devices[i];
                    let r = Rect::from_min_size(
                        Pos2::new(list_rect.left(), list_rect.top() + i as f32 * row_h),
                        Vec2::new(list_rect.width(), row_h),
                    );
                    let dr = ui
                        .interact(r, ui.id().with(("cast_dev", i)), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    let hov = dr.hovered();
                    // 未开始连接前不默认选中任何一项；点哪一行就选中并触发连接
                    let selected = s.sel == Some(i);
                    let connected = s.active.as_deref().map(|a| a == d.name).unwrap_or(false);
                    let picked = selected || connected;
                    let status = cast_row_status(selected, connected, s.busy);
                    let rnd = theme::list_row_rounding(i, rows, theme::R_LIST);
                    if picked {
                        p.rect_filled(
                            r,
                            rnd,
                            if hov { theme::mix(pal.accent_deep, pal.accent, 0.10) } else { pal.accent_deep },
                        );
                    } else if hov {
                        p.rect_filled(r, rnd, pal.card_hi);
                    }
                    // 左侧投屏图标
                    theme::icon_cast(
                        &p,
                        Pos2::new(r.left() + 24.0, r.center().y),
                        20.0,
                        if picked { pal.accent_soft } else { pal.accent },
                    );
                    // 右侧按状态给文字 / 胶囊留位
                    let right_reserve = match status {
                        Some((label, true)) => {
                            theme::STATUS_PILL_RIGHT + theme::status_pill_w(label) + 10.0
                        }
                        Some((label, false)) => {
                            theme::STATUS_PILL_RIGHT + theme::text_w(label, 11.5) + 10.0
                        }
                        None => 16.0,
                    };
                    let name = theme::truncate(&d.name, r.width() - 46.0 - right_reserve, 14.5);
                    p.text(
                        Pos2::new(r.left() + 46.0, r.top() + 5.0),
                        egui::Align2::LEFT_TOP,
                        name,
                        egui::FontId::proportional(14.5),
                        if picked { pal.accent_soft } else { pal.text },
                    );
                    let sub = if d.model.is_empty() {
                        d.addr.clone()
                    } else {
                        format!("{} · {}", d.addr, d.model)
                    };
                    p.text(
                        Pos2::new(r.left() + 46.0, r.top() + 24.0),
                        egui::Align2::LEFT_TOP,
                        &theme::truncate(&sub, r.width() - 46.0 - right_reserve, 11.5),
                        egui::FontId::proportional(11.5),
                        if picked { pal.accent_soft } else { pal.dim },
                    );
                    if let Some((label, pill)) = status {
                        if pill {
                            theme::draw_status_pill(&p, &pal, r, label);
                        } else {
                            p.text(
                                Pos2::new(r.right() - theme::STATUS_PILL_RIGHT, r.center().y),
                                egui::Align2::RIGHT_CENTER,
                                label,
                                egui::FontId::proportional(11.5),
                                pal.accent_soft,
                            );
                        }
                    }
                    if dr.clicked() && !s.busy && !s.scanning {
                        intent = Some(CastIntent::Connect(i));
                    }
                }
                // 行间细分隔线（最后一行下方不画）
                for j in 1..rows {
                    let y = list_rect.top() + j as f32 * row_h;
                    p.line_segment(
                        [
                            Pos2::new(list_rect.left() + 14.0, y),
                            Pos2::new(list_rect.right() - 14.0, y),
                        ],
                        Stroke::new(1.0, pal.line),
                    );
                }
            }
            // 容器描边最后重描一遍，保证行填充不压住边线
            p.rect_stroke(list_rect, Rounding::same(theme::R_LIST), Stroke::new(1.0, pal.line));

            // ── 动作栏（v0.3.39 方案 A / v0.3.40 调整）：左「老设备兼容」开关芯片；右侧「重新搜索」「断开投屏」──
            // 芯片是开关不是普通按钮：勾选态不整体标黄，保持卡片底色，只把勾选框填成强调色 + 文字变 `accent_soft`
            // （描边略偏强调色）；悬停 `card_hi`。未开启且缺 ffmpeg 时置灰（仍可点，点了按既有逻辑 toast 提示缺组件）。
            // 长说明全收进悬停提示。
            let on = s.compat;
            let muted = !on && s.ffmpeg_missing;
            let (chip_r, rs_r, dc_r) = cast_action_row(card, btn_y, s.active.is_some());
            let cr = ui
                .interact(chip_r, ui.id().with("cast_compat"), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(cast_compat_tip(s.ffmpeg_missing));
            let chov = cr.hovered();
            let (cfill, cstroke, ctext) = if on {
                (
                    if chov { pal.card_hi } else { pal.card },
                    if chov { theme::mix(pal.line, pal.accent, 0.6) } else { theme::mix(pal.line, pal.accent, 0.45) },
                    pal.accent_soft,
                )
            } else if muted {
                (Color32::from_rgb(24, 29, 42), Color32::from_rgb(42, 50, 68), pal.faint)
            } else if chov {
                (pal.card_hi, theme::mix(pal.line, pal.accent, 0.5), pal.text)
            } else {
                (pal.card, pal.line, pal.dim)
            };
            p.rect_filled(chip_r, Rounding::same(theme::R_BTN), cfill);
            p.rect_stroke(chip_r, Rounding::same(theme::R_BTN), Stroke::new(1.0, cstroke));
            let cb = Rect::from_min_size(
                Pos2::new(chip_r.left() + 12.0, chip_r.center().y - 8.0),
                Vec2::new(16.0, 16.0),
            );
            if on {
                p.rect_filled(cb, Rounding::same(4.0), pal.accent);
                p.line_segment(
                    [Pos2::new(cb.left() + 4.0, cb.center().y + 0.5), Pos2::new(cb.left() + 7.0, cb.center().y + 3.5)],
                    Stroke::new(1.8, pal.accent_text),
                );
                p.line_segment(
                    [Pos2::new(cb.left() + 7.0, cb.center().y + 3.5), Pos2::new(cb.left() + 12.0, cb.center().y - 3.0)],
                    Stroke::new(1.8, pal.accent_text),
                );
            } else {
                p.rect_filled(cb, Rounding::same(4.0), Color32::from_rgb(22, 27, 40));
                p.rect_stroke(
                    cb,
                    Rounding::same(4.0),
                    Stroke::new(
                        1.2,
                        if muted { Color32::from_rgb(54, 64, 86) } else { Color32::from_rgb(70, 84, 112) },
                    ),
                );
            }
            p.text(
                Pos2::new(chip_r.left() + 36.0, chip_r.center().y),
                egui::Align2::LEFT_CENTER,
                "老设备兼容",
                egui::FontId::proportional(13.5),
                ctext,
            );
            if cr.clicked() && !s.busy {
                intent = Some(CastIntent::ToggleCompat);
            }

            // 动作栏其余按钮（v0.3.40）：都靠右，按实际显示的按钮从右往左排——「断开投屏」显示时在最右、
            // 「重新搜索」在它左边；未投屏时「重新搜索」直接占最右位。点设备行即连接，面板用右上角 × / 空白 / Esc 关闭。
            let mk_btn = |ui: &mut egui::Ui,
                          p: &egui::Painter,
                          r: Rect,
                          label: &str,
                          primary: bool,
                          enabled: bool,
                          id: (&'static str, usize)|
             -> bool {
                let resp = theme::hit(ui, r, ("cast_btn", id));
                let hov = resp.hovered() && enabled;
                if enabled {
                    theme::draw_button_with(p, &pal, r, false, hov, label, primary);
                } else {
                    // 禁用态：灰底灰字
                    p.rect_filled(r, Rounding::same(theme::R_BTN), Color32::from_rgb(24, 29, 42));
                    p.rect_stroke(r, Rounding::same(theme::R_BTN), Stroke::new(1.0, Color32::from_rgb(42, 50, 68)));
                    p.text(
                        r.center(),
                        egui::Align2::CENTER_CENTER,
                        label,
                        egui::FontId::proportional(14.0),
                        pal.faint,
                    );
                }
                enabled && resp.clicked()
            };
            let rs_label = if s.scanning { "搜索中…" } else { "重新搜索" };
            if mk_btn(ui, &p, rs_r, rs_label, false, !s.scanning, ("scan", 0)) {
                intent = Some(CastIntent::Scan);
            }
            if let Some(dc_r) = dc_r {
                if mk_btn(ui, &p, dc_r, "断开投屏", false, true, ("stop", 0)) {
                    intent = Some(CastIntent::Disconnect);
                }
            }

            // ── 一行短状态（v0.3.39 方案 A / v0.3.41 内联下载）──
            // 缺 ffmpeg 且开了兼容：琥珀色警示 + 右侧「下载 / 重试」按钮；下载中：进度文案 + 「取消」+ 底部细进度条；
            // 已开兼容 → dim 中继说明；默认 → faint 一句话；详细说明都在兼容芯片的悬停提示里。
            let dl_active = s.ffmpeg_dl.as_ref().map(|p| p.active()).unwrap_or(false);
            let inline = dl_active || (s.compat && s.ffmpeg_missing);
            let (hint, hcolor, btn_label, btn_primary) = if dl_active {
                let (t, _) = crate::components::cast_missing_hint(
                    crate::components::CompId::Ffmpeg,
                    s.ffmpeg_dl.as_ref(),
                    None,
                );
                (t, pal.accent_soft, "取消", false)
            } else if inline {
                let (t, _) = crate::components::cast_missing_hint(
                    crate::components::CompId::Ffmpeg,
                    None,
                    s.ffmpeg_err.as_deref(),
                );
                (
                    t,
                    pal.warn,
                    if s.ffmpeg_err.is_some() { "重试" } else { "下载" },
                    true,
                )
            } else {
                let (t, tone) = cast_hint(s.compat, s.ffmpeg_missing);
                let c = match tone {
                    CastHintTone::Warn => pal.warn,
                    CastHintTone::Dim => pal.dim,
                    CastHintTone::Faint => pal.faint,
                };
                (t.to_string(), c, "", false)
            };
            let (hint_w, hbtn) = cast_hint_row(card, hint_y, inline);
            p.text(
                Pos2::new(card.left() + 24.0, hint_y + 6.0),
                egui::Align2::LEFT_CENTER,
                &theme::truncate(&hint, hint_w, 12.0),
                egui::FontId::proportional(12.0),
                hcolor,
            );
            if let Some(br) = hbtn {
                let resp = theme::hit(ui, br, ("cast_hint_btn", 0));
                let hov = resp.hovered();
                theme::draw_button_with(&p, &pal, br, false, hov, btn_label, btn_primary);
                if resp.clicked() {
                    intent = Some(if dl_active {
                        CastIntent::CancelFfmpeg
                    } else {
                        CastIntent::DownloadFfmpeg
                    });
                }
            }
            // 下载中：状态行下方一条 3px 细进度条（面板高度不变，借底部留白）
            if dl_active {
                let frac = s.ffmpeg_dl.as_ref().map(|p| p.frac()).unwrap_or(0.0);
                let bar = Rect::from_min_size(
                    Pos2::new(card.left() + 24.0, hint_y + 19.0),
                    Vec2::new(w - 48.0, 3.0),
                );
                p.rect_filled(bar, Rounding::same(1.5), Color32::from_rgb(34, 42, 60));
                if frac > 0.0 {
                    p.rect_filled(
                        Rect::from_min_size(bar.min, Vec2::new(bar.width() * frac, 3.0)),
                        Rounding::same(1.5),
                        pal.accent,
                    );
                }
            }
        });
    intent
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0))
    }

    #[test]
    fn ep_panel_anchors_above_bar_and_clamps_inside_screen() {
        let sc = screen();
        let bar_top = 628.0;
        // 选集按钮在控制条靠右：浮窗仍不能超出屏幕右边界
        let anchor = Rect::from_min_size(Pos2::new(1240.0, bar_top + 23.0), Vec2::new(110.0, 42.0));
        let g = ep_panel_geom(sc, bar_top, anchor, 24);
        assert_eq!(g.panel.right(), sc.right() - 16.0);
        assert_eq!(g.panel.bottom(), bar_top - 10.0);
        assert!(g.panel.left() >= sc.left() + 16.0);
        assert_eq!(g.rows_total, 4);
        assert_eq!(g.max_scroll, 0.0);
        // 24 集一屏放得下：4 行 * 36 + 3 * 8 = 168
        assert!((g.grid_h - 168.0).abs() < 0.01);
        // 锚点在最左侧：浮窗贴屏幕左边界而不出界
        let anchor_l = Rect::from_min_size(Pos2::new(10.0, bar_top + 23.0), Vec2::new(100.0, 42.0));
        let gl = ep_panel_geom(sc, bar_top, anchor_l, 24);
        assert_eq!(gl.panel.left(), sc.left() + 16.0);
        // 第二行第二格的坐标按网格计算（与滚动偏移相加）
        let chip = g.chip_rect(7, 0.0);
        assert!((chip.left() - (g.grid.left() + g.chip_w + EP_GAP)).abs() < 0.01);
        assert!((chip.top() - (g.grid.top() + EP_CHIP_H + EP_GAP)).abs() < 0.01);
        let scrolled = g.chip_rect(7, 30.0);
        assert!((chip.top() - scrolled.top() - 30.0).abs() < 0.01);
    }

    #[test]
    fn ep_panel_scrolls_only_when_rows_overflow() {
        let sc = screen();
        let bar_top = 628.0;
        let anchor = Rect::from_min_size(Pos2::new(820.0, bar_top + 23.0), Vec2::new(110.0, 42.0));
        let g = ep_panel_geom(sc, bar_top, anchor, 100);
        assert_eq!(g.rows_total, 17);
        // 100 集：最多显示 7 行（7*36 + 6*8 = 300），其余靠滚动
        assert!((g.grid_h - 300.0).abs() < 0.01);
        assert!(g.max_scroll > 0.0);
        // 把第 60 集（第 10 行，从 0 数第 9 行）滚到视野中部，且不越界
        let s = g.scroll_to_row(9);
        assert!(s > 0.0 && s <= g.max_scroll);
        let chip = g.chip_rect(59, s);
        assert!(chip.top() >= g.grid.top() && chip.bottom() <= g.grid.bottom());
        // 第一行与最后一行贴边不越界
        assert_eq!(g.scroll_to_row(0), 0.0);
        assert_eq!(g.scroll_to_row(g.rows_total - 1), g.max_scroll);
        // 更矮的全屏（480 高、控制条 70）：按可用高度只显示 6 行，且浮窗不顶出屏幕
        let short = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 480.0));
        let gs = ep_panel_geom(short, 410.0, anchor, 100);
        assert!((gs.grid_h - (6.0 * EP_CHIP_H + 5.0 * EP_GAP)).abs() < 0.01);
        assert!(gs.panel.top() >= short.top() + 16.0 - 0.01);
    }

    #[test]
    fn ep_cursor_moves_in_grid_and_clamps() {
        // 24 集 6 列 4 行
        assert_eq!(ep_move_cursor(0, 24, 1, 0, 6), 1);
        assert_eq!(ep_move_cursor(0, 24, 0, 1, 6), 6);
        assert_eq!(ep_move_cursor(0, 24, -1, 0, 6), 0);
        assert_eq!(ep_move_cursor(0, 24, 0, -1, 6), 0);
        assert_eq!(ep_move_cursor(5, 24, 1, 0, 6), 5);
        assert_eq!(ep_move_cursor(23, 24, 1, 0, 6), 23);
        // 末行不满（22 集：最后一行 4 格，索引 18..21）：从上一行第 6 列向下贴到末行末尾
        assert_eq!(ep_move_cursor(17, 22, 0, 1, 6), 21);
        assert_eq!(ep_move_cursor(21, 22, 1, 0, 6), 21);
        assert_eq!(ep_move_cursor(21, 22, -1, 0, 6), 20);
        // 空列表不 panic
        assert_eq!(ep_move_cursor(0, 0, 1, 0, 6), 0);
    }

    #[test]
    fn ep_button_label_shows_progress_and_caps_width() {
        assert_eq!(ep_btn_label(0, 24), "选集 1/24");
        assert_eq!(ep_btn_label(23, 24), "选集 24/24");
        // 越界索引夹住
        assert_eq!(ep_btn_label(99, 2), "选集 2/2");
        // 超过 999 集只显示「选集」，不撑宽按钮
        assert_eq!(ep_btn_label(3, 1200), "选集");
    }

    #[test]
    fn bottom_bar_buttons_follow_new_order() {
        fn kinds(v: &[(PlayerBtn, String, bool)]) -> Vec<PlayerBtn> {
            v.iter().map(|b| b.0).collect()
        }
        // 点播底栏（整行右对齐）：播放/暂停、小窗、全屏、投屏、更多（小窗在全屏左侧，更多永远最右）
        let v = btn_list(PlayerKind::Vod, 1, 0, 24);
        let btns = kinds(&v);
        assert_eq!(
            btns,
            vec![
                PlayerBtn::PlayPause,
                PlayerBtn::Mini,
                PlayerBtn::Fullscreen,
                PlayerBtn::Cast,
                PlayerBtn::More
            ]
        );
        let labels: Vec<&str> = v.iter().map(|b| b.1.as_str()).collect();
        assert_eq!(labels, vec!["", "小窗", "全屏", "投屏", "更多"]);
        // 小窗紧挨全屏左侧；更多永远在最后一个
        let mini_i = btns.iter().position(|b| *b == PlayerBtn::Mini).unwrap();
        let full_i = btns.iter().position(|b| *b == PlayerBtn::Fullscreen).unwrap();
        assert_eq!(full_i, mini_i + 1, "小窗按钮在全屏按钮左边");
        assert_eq!(btns.last(), Some(&PlayerBtn::More), "更多按钮永远在最右侧");
        // 多线路 + 有解析器：主按钮行不变，换线路 / 换解析在「更多」菜单里
        let rich = btn_list(PlayerKind::Vod, 2, 1, 24);
        assert_eq!(kinds(&rich), btns);
        let items = more_menu_items(2, 1, None, None, true, None);
        let order: Vec<(PlayerBtn, &str)> = items.iter().map(|r| (r.btn, r.label)).collect();
        assert_eq!(
            order,
            vec![
                (PlayerBtn::MarkIntro, "片头"),
                (PlayerBtn::MarkOutro, "片尾"),
                (PlayerBtn::Source, "换线路"),
                (PlayerBtn::Reparse, "换解析"),
                (PlayerBtn::AdFilter, "广告过滤"),
                (PlayerBtn::Download, "下载本集")
            ]
        );
        // 单线路、无解析器：菜单仍有片头 / 片尾 / 广告过滤 / 下载本集（片头片尾未设置时无辅助文字，也不强调）
        let only_marks = more_menu_items(1, 0, None, None, true, None);
        let order: Vec<PlayerBtn> = only_marks.iter().map(|r| r.btn).collect();
        assert_eq!(
            order,
            vec![
                PlayerBtn::MarkIntro,
                PlayerBtn::MarkOutro,
                PlayerBtn::AdFilter,
                PlayerBtn::Download
            ]
        );
        assert!(only_marks[..2].iter().all(|r| r.sub.is_none() && !r.sub_active));
        // 下载本集：无任务时右侧为空；有任务时显示状态并强调（v0.3.54）
        assert!(only_marks[3].sub.is_none() && !only_marks[3].sub_active);
        let with_dl = more_menu_items(1, 0, None, None, true, Some("42%"));
        assert_eq!(with_dl[3].sub.as_deref(), Some("42%"));
        assert!(with_dl[3].sub_active);
        // 广告过滤默认开：右侧辅助文字「开」且强调；关闭后显示灰色「关」
        assert_eq!(only_marks[2].sub.as_deref(), Some("开"));
        assert!(only_marks[2].sub_active);
        let off = more_menu_items(1, 0, None, None, false, None);
        assert_eq!(off[2].sub.as_deref(), Some("关"));
        assert!(!off[2].sub_active);
        // 已记录片头 / 片尾偏移：右侧显示 mm:ss 且强调
        let marked = more_menu_items(1, 0, Some(92.5), Some(5.5), true, None);
        assert_eq!(marked[0].sub.as_deref(), Some("01:32"));
        assert!(marked[0].sub_active);
        assert_eq!(marked[1].sub.as_deref(), Some("00:05"));
        assert!(marked[1].sub_active);
        // 直播：上一频道 / 播放 / 下一频道 / 小窗 / 全屏 / 投屏（没有更多、没有片头片尾）
        let live = kinds(&btn_list(PlayerKind::Live, 0, 0, 0));
        assert_eq!(
            live,
            vec![
                PlayerBtn::PrevCh,
                PlayerBtn::PlayPause,
                PlayerBtn::NextCh,
                PlayerBtn::Mini,
                PlayerBtn::Fullscreen,
                PlayerBtn::Cast
            ]
        );
        let lmini = live.iter().position(|b| *b == PlayerBtn::Mini).unwrap();
        let lfull = live.iter().position(|b| *b == PlayerBtn::Fullscreen).unwrap();
        assert_eq!(lfull, lmini + 1, "直播小窗按钮同样在全屏按钮左边");
        assert!(!live.contains(&PlayerBtn::More));
        assert!(!btns.contains(&PlayerBtn::MarkIntro) && !btns.contains(&PlayerBtn::MarkOutro));
    }

    #[test]
    fn ep_chip_sits_next_to_title_and_stays_in_left_block() {
        let sc = screen();
        let bar_top = sc.bottom() - BAR_H_WIN;
        // 无选集入口（单集 / 直播）：剧名可用满左侧信息区，入口为 None
        let (t, chip) = ep_chip_geom(sc, false, bar_top, "选集测试剧", "");
        assert_eq!(t, "选集测试剧");
        assert!(chip.is_none());
        // 多集：入口紧跟剧名右侧；v0.3.30：放大为 30 高强调色胶囊，与剧名中线对齐
        let (t, chip) = ep_chip_geom(sc, false, bar_top, "选集测试剧", "选集 3/60");
        assert_eq!(t, "选集测试剧");
        let chip = chip.unwrap();
        let title_w = theme::text_w(&t, 18.0);
        let title_x = 22.0 + info_btn_r(false) * 2.0 + INFO_TITLE_GAP;
        let (tsize, ty) = title_metrics(false, bar_top);
        assert!((chip.left() - (title_x + title_w + 12.0)).abs() < 0.01);
        assert!((chip.height() - ep_chip_h(false)).abs() < 0.01, "选集入口高度 = 放大后的胶囊高度");
        assert!(chip.height() >= 28.0 && chip.height() > tsize, "入口应比剧名文字更高更明显");
        assert!((chip.center().y - (ty + tsize / 2.0)).abs() < 0.01, "选集入口中线应对齐剧名中线");
        assert!(chip.width() >= 90.0, "胶囊足够宽以便点击: {}", chip.width());
        assert!(chip.right() <= 22.0 + 1280.0 * 0.30 - 8.0 + 0.01);
        // 超长剧名被截断，入口仍完整落在左侧信息区内且不越出屏幕
        let long = "很长很长".repeat(30);
        let (t2, chip2) = ep_chip_geom(sc, false, bar_top, &long, "选集 1/60");
        assert!(t2.ends_with('…'));
        let chip2 = chip2.unwrap();
        assert!(chip2.right() <= 22.0 + 1280.0 * 0.30 - 8.0 + 0.01);
        assert!(chip2.left() >= title_x);
        assert!(chip2.width() >= 80.0);
        // 全屏：入口同样紧邻剧名，全屏高度 26、中线对齐剧名
        let fbar = sc.bottom() - BAR_H_FS;
        let (_, fchip) = ep_chip_geom(sc, true, fbar, "选集测试剧", "选集 3/60");
        let fchip = fchip.unwrap();
        let (fsize, fty) = title_metrics(true, fbar);
        assert!((fchip.center().y - (fty + fsize / 2.0)).abs() < 0.01);
        assert!((fchip.height() - ep_chip_h(true)).abs() < 0.01);
        assert!(fchip.left() >= 24.0 + info_btn_r(true) * 2.0 + INFO_TITLE_GAP);
        // 全屏时锚点仍在屏幕内，浮窗可贴其上方展开
        let g = ep_panel_geom(sc, fbar, fchip, 60);
        assert_eq!(g.panel.bottom(), fbar - 10.0);
        assert!(g.panel.left() >= sc.left() + 16.0 - 0.01);
    }

    #[test]
    fn info_card_carries_source_rows_moved_from_title_area() {
        let full = SourceCtx {
            ep_idx: 2,
            ep_total: 60,
            ep_name: "第03集",
            site_name: "本地测试站",
            via: "直链",
            parse_no: Some(2),
            cast_name: Some("客厅电视"),
            live_ch: 0,
            live_total: 0,
            local_size: 0,
        };
        let rows = info_source_rows(PlayerKind::Vod, &full);
        let labels: Vec<&str> = rows.iter().map(|r| r.0).collect();
        assert_eq!(labels, vec!["剧集", "集名", "站点", "线路", "解析", "投屏"]);
        assert_eq!(rows[0].1, "第 3 / 60 集");
        assert_eq!(rows[1].1, "第03集");
        assert_eq!(rows[2].1, "本地测试站");
        assert_eq!(rows[3].1, "直链");
        assert_eq!(rows[4].1, "解析#2");
        assert_eq!(rows[5].1, "投屏中：客厅电视");
        // 空字段省略；未指定解析器不出「解析」行；未投屏不出「投屏」行
        let bare = SourceCtx {
            ep_idx: 0,
            ep_total: 1,
            ep_name: " ",
            site_name: "",
            via: "",
            parse_no: None,
            cast_name: None,
            live_ch: 0,
            live_total: 0,
            local_size: 0,
        };
        let rows = info_source_rows(PlayerKind::Vod, &bare);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "剧集");
        assert_eq!(rows[0].1, "第 1 / 1 集");
        // 直播：频道位置 + 来源说明；投屏中追加投屏行
        let live = SourceCtx {
            live_ch: 1,
            live_total: 8,
            cast_name: Some("盒子"),
            ..bare
        };
        let rows = info_source_rows(PlayerKind::Live, &live);
        let labels: Vec<&str> = rows.iter().map(|r| r.0).collect();
        assert_eq!(labels, vec!["频道", "来源", "投屏"]);
        assert_eq!(rows[0].1, "第 2 / 8 台");
        assert_eq!(rows[1].1, "频道列表来自当前直播源");
        assert_eq!(rows[2].1, "投屏中：盒子");
    }

    #[test]
    fn intro_and_outro_marks_from_playback_position() {
        // 片头：左键记录四舍五入到 0.1 秒；开头 1 秒内 / 非法 → None（清除归右键，不再靠「在开头点一下」判断）
        assert_eq!(intro_mark_at(0.0), None);
        assert_eq!(intro_mark_at(0.6), None);
        assert_eq!(intro_mark_at(0.94), None);
        assert_eq!(intro_mark_at(0.96), Some(1.0));
        assert_eq!(intro_mark_at(1.0), Some(1.0));
        assert_eq!(intro_mark_at(1.06), Some(1.1));
        assert_eq!(intro_mark_at(-3.0), None);
        assert_eq!(intro_mark_at(f64::NAN), None);
        assert_eq!(intro_mark_at(85.26), Some(85.3));
        assert_eq!(intro_mark_at(92.0), Some(92.0));
        // 片尾：20 秒片在 14.5 秒点「片尾」→ 距结尾 5.5 秒
        assert_eq!(outro_mark_at(14.5, 20.0), Some(5.5));
        assert_eq!(outro_mark_at(10.0, 600.0), Some(590.0));
        assert_eq!(outro_mark_at(19.0, 20.0), Some(1.0));
        // 已在结尾 1 秒内（没有可跳的片尾）→ 无法记录（None）
        assert_eq!(outro_mark_at(19.06, 20.0), None);
        assert_eq!(outro_mark_at(19.5, 20.0), None);
        assert_eq!(outro_mark_at(20.5, 20.0), None);
        assert_eq!(outro_mark_at(20.0, 20.0), None);
        // 总时长未知 / 非法 → None
        assert_eq!(outro_mark_at(10.0, 0.0), None);
        assert_eq!(outro_mark_at(10.0, f64::NAN), None);
        assert_eq!(outro_mark_at(f64::NAN, 20.0), None);
        // v0.3.30：片头 / 片尾移入「更多」菜单，菜单项右侧辅助文字用同一套 mm:ss 格式（见 more_menu_items）
        assert_eq!(more_menu_items(1, 0, Some(92.5), Some(5.5), true, None)[0].sub.as_deref(), Some("01:32"));
        assert_eq!(more_menu_items(1, 0, Some(3725.0), None, true, None)[0].sub.as_deref(), Some("1:02:05"));
        // 滚轮加减偏移值（±1 秒/格，0.1 秒精度，夹在 [1 秒, 时长 - 5 秒]）
        assert_eq!(wheel_adjust_mark(Some(92.5), 1.0, 1200.0), Some(93.5));
        assert_eq!(wheel_adjust_mark(Some(92.5), -1.0, 1200.0), Some(91.5));
        assert_eq!(wheel_adjust_mark(Some(92.5), 2.0, 1200.0), Some(94.5));
        // 未设置 / 无滚动 / 非法值 → 不调整
        assert_eq!(wheel_adjust_mark(None, 1.0, 1200.0), None);
        assert_eq!(wheel_adjust_mark(Some(92.5), 0.0, 1200.0), None);
        assert_eq!(wheel_adjust_mark(Some(f64::NAN), 1.0, 1200.0), None);
        // 下界 1 秒、上界 时长 - 5 秒（超出时贴边，且与当前值相同则无变化）
        assert_eq!(wheel_adjust_mark(Some(1.2), -1.0, 1200.0), Some(1.0));
        assert_eq!(wheel_adjust_mark(Some(1.0), -1.0, 1200.0), None);
        assert_eq!(wheel_adjust_mark(Some(1194.6), 1.0, 1200.0), Some(1195.0));
        assert_eq!(wheel_adjust_mark(Some(1195.0), 1.0, 1200.0), None);
        // 时长未知：上限放宽到 6 小时
        assert_eq!(wheel_adjust_mark(Some(10.0), 1.0, 0.0), Some(11.0));
    }

    #[test]
    fn ctrl_auto_hide_seconds_config() {
        // v0.3.23：默认 10 秒；0 = 永不隐藏；其余按秒换算毫秒
        assert_eq!(CTRL_IDLE_SECS, 10);
        assert_eq!(ctrl_idle_ms(10), Some(10_000));
        assert_eq!(ctrl_idle_ms(5), Some(5_000));
        assert_eq!(ctrl_idle_ms(0), None);
        let d = super::super::NativeData::default();
        assert_eq!(d.ctrl_hide_secs, 10);
    }

    #[test]
    fn ctrl_bar_alpha_and_video_rect_follow_auto_hide_mode() {
        // v0.3.62：显隐模式（ctrl_hide_secs > 0）控制条半透明浮在整屏画面上；
        // 永不隐藏（0）时控制条不透明，画面区底部让出控制条高度（不遮挡画面）
        assert!(ctrl_auto_hide(10));
        assert!(!ctrl_auto_hide(0));
        assert!((ctrl_shown_alpha(10) - 0.8).abs() < 1e-6);
        assert!((ctrl_shown_alpha(5) - 0.8).abs() < 1e-6);
        assert_eq!(ctrl_shown_alpha(0), 1.0);

        let screen = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1280.0, 720.0));
        let auto = player_video_rect(screen, 720.0 - BAR_H_WIN, true);
        assert_eq!(auto, screen);
        let fixed = player_video_rect(screen, 720.0 - BAR_H_WIN, false);
        assert_eq!(fixed.min, screen.min);
        assert_eq!(fixed.right(), 1280.0);
        assert_eq!(fixed.bottom(), 616.0);
        // 全屏同理：底部让出 BAR_H_FS（84）
        let fs = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1440.0, 960.0));
        let fs_fixed = player_video_rect(fs, 960.0 - BAR_H_FS, false);
        assert_eq!(fs_fixed.bottom(), 876.0);
        assert_eq!(player_video_rect(fs, 960.0 - BAR_H_FS, true), fs);
    }

    #[test]
    fn skip_action_skips_intro_only_once_per_episode() {
        // 正常：位置还在片头内 → 跳到片头之后
        assert_eq!(skip_action(0.0, 1200.0, 90.0, false, 0.0, false, true), SkipAct::SeekTo(90.0));
        assert_eq!(skip_action(12.5, 1200.0, 90.0, false, 0.0, false, true), SkipAct::SeekTo(90.0));
        // 已经自动跳过（或用户手动拖回片头）→ 不再重复跳
        assert_eq!(skip_action(5.0, 1200.0, 90.0, true, 0.0, false, true), SkipAct::None);
        // 已在片头之后、且关闭片尾 → 不动作
        assert_eq!(skip_action(200.0, 1200.0, 90.0, false, 0.0, false, true), SkipAct::None);
        // 片头未记录（0）→ 不动作
        assert_eq!(skip_action(0.0, 1200.0, 0.0, false, 0.0, false, true), SkipAct::None);
        // 守卫：总时长不够（跳过片头后剩不到 5 秒正片）→ 不跳，避免短片段被整段跳掉
        assert_eq!(skip_action(0.0, 90.0, 90.0, false, 0.0, false, true), SkipAct::None);
        assert_eq!(skip_action(0.0, 95.0, 90.0, false, 0.0, false, true), SkipAct::None);
        assert_eq!(skip_action(0.0, 96.0, 90.0, false, 0.0, false, true), SkipAct::SeekTo(90.0));
        // 时长未知 / 非法 → 不动作
        assert_eq!(skip_action(0.0, 0.0, 90.0, false, 0.0, false, true), SkipAct::None);
        assert_eq!(skip_action(0.0, f64::NAN, 90.0, false, 0.0, false, true), SkipAct::None);
        assert_eq!(skip_action(-1.0, 1200.0, 90.0, false, 0.0, false, true), SkipAct::None);
    }

    #[test]
    fn skip_action_jumps_outro_only_with_next_episode() {
        // 到「总时长 - 片尾」→ 自动切下一集
        assert_eq!(skip_action(1120.0, 1200.0, 0.0, false, 80.0, false, true), SkipAct::NextEp);
        assert_eq!(skip_action(1199.5, 1200.0, 0.0, false, 80.0, false, true), SkipAct::NextEp);
        // 还没到片尾
        assert_eq!(skip_action(1119.9, 1200.0, 0.0, false, 80.0, false, true), SkipAct::None);
        // 最后一集 / 单集电影（没有下一集）→ 不跳，自然播完
        assert_eq!(skip_action(1150.0, 1200.0, 0.0, false, 80.0, false, false), SkipAct::None);
        // 已触发过 → 不重复
        assert_eq!(skip_action(1150.0, 1200.0, 0.0, false, 80.0, true, true), SkipAct::None);
        // 片尾未记录（0）→ 不动作
        assert_eq!(skip_action(1190.0, 1200.0, 0.0, false, 0.0, false, true), SkipAct::None);
        // 总时长比片尾长不到 5 秒 → 不跳
        assert_eq!(skip_action(50.0, 84.0, 0.0, false, 80.0, false, true), SkipAct::None);
        assert_eq!(skip_action(15.0, 86.0, 0.0, false, 80.0, false, true), SkipAct::NextEp);
    }

    #[test]
    fn skip_action_handles_intro_and_outro_together() {
        // 同一部片同时记录片头 60 秒 + 片尾 80 秒（总长 1200）
        assert_eq!(skip_action(0.0, 1200.0, 60.0, false, 80.0, false, true), SkipAct::SeekTo(60.0));
        assert_eq!(skip_action(60.0, 1200.0, 60.0, true, 80.0, false, true), SkipAct::None);
        assert_eq!(skip_action(1120.0, 1200.0, 60.0, true, 80.0, false, true), SkipAct::NextEp);
        // 片尾区间早于片头结束时也不会误跳片头（片尾条件先判）
        assert_eq!(skip_action(0.0, 100.0, 90.0, false, 40.0, false, true), SkipAct::SeekTo(90.0));
        assert_eq!(skip_action(60.0, 100.0, 90.0, false, 40.0, false, true), SkipAct::NextEp);
        // 按播放位置记录的标记示例：20 秒测试片在 3.2 秒点「片头」、14.6 秒点「片尾」（尾 5.4 秒）
        let intro = intro_mark_at(3.2).unwrap();
        let outro = outro_mark_at(14.6, 20.0).unwrap();
        assert_eq!(skip_action(0.0, 20.0, intro, false, outro, false, true), SkipAct::SeekTo(3.2));
        assert_eq!(skip_action(3.2, 20.0, intro, true, outro, false, true), SkipAct::None);
        assert_eq!(skip_action(14.6, 20.0, intro, true, outro, false, true), SkipAct::NextEp);
    }

    #[test]
    fn cast_intro_start_only_skips_when_inside_intro_and_not_done() {
        // 片头内、时长足够 → 跳过片头（从片头之后起转）
        assert_eq!(cast_intro_start(0.0, 20.0, 3.0, false), Some(3.0));
        assert_eq!(cast_intro_start(1.5, 20.0, 3.0, false), Some(3.0));
        // 已在片头之后 → 不跳
        assert_eq!(cast_intro_start(3.0, 20.0, 3.0, false), None);
        assert_eq!(cast_intro_start(8.0, 20.0, 3.0, false), None);
        // 本集已自动跳过一次 → 不再跳
        assert_eq!(cast_intro_start(0.0, 20.0, 3.0, true), None);
        // 未设片头 / 非法位置 → 不跳
        assert_eq!(cast_intro_start(0.0, 20.0, 0.0, false), None);
        assert_eq!(cast_intro_start(-1.0, 20.0, 3.0, false), None);
        assert_eq!(cast_intro_start(f64::NAN, 20.0, 3.0, false), None);
        // 太短的片子（总时长 ≤ 片头 + 5 秒）不跳；时长未知（投屏换集还没拿到新一集时长）则允许跳
        assert_eq!(cast_intro_start(0.0, 8.0, 3.0, false), None);
        assert_eq!(cast_intro_start(0.0, 0.0, 3.0, false), Some(3.0));
    }

    #[test]
    fn pos_action_classifies_and_rounds_resume_position() {
        // 开头 3 秒内不动原有记录（退出太快不覆盖上次看到的位置）
        assert_eq!(pos_action(0.0, 100.0), PosAct::Skip);
        assert_eq!(pos_action(2.9, 100.0), PosAct::Skip);
        assert_eq!(pos_action(3.0, 100.0), PosAct::Save(3.0));
        // 0.1 秒精度
        assert_eq!(pos_action(12.34, 600.0), PosAct::Save(12.3));
        assert_eq!(pos_action(12.36, 600.0), PosAct::Save(12.4));
        // 结尾 3 秒内视为看完：清掉记录，下次从头播
        assert_eq!(pos_action(96.9, 100.0), PosAct::Save(96.9));
        assert_eq!(pos_action(97.0, 100.0), PosAct::Clear);
        assert_eq!(pos_action(100.0, 100.0), PosAct::Clear);
        // 时长未知时仍可记录位置
        assert_eq!(pos_action(30.0, 0.0), PosAct::Save(30.0));
        // 非法位置 / 时长 - 异常值
        assert_eq!(pos_action(-1.0, 100.0), PosAct::Skip);
        assert_eq!(pos_action(f64::NAN, 100.0), PosAct::Skip);
        assert_eq!(pos_action(f64::INFINITY, 100.0), PosAct::Skip);
        assert_eq!(pos_action(30.0, f64::NAN), PosAct::Save(30.0));
    }

    #[test]
    fn info_rows_format_codecs_resolution_and_bitrates() {
        let info = MediaInfo {
            video_codec: "H264 / AVC / MPEG-4 AVC".into(),
            video_format: "h264".into(),
            audio_codec: "AAC (LC)".into(),
            width: 1280,
            height: 720,
            fps: 25.0,
            hwdec: "d3d11va".into(),
            video_bitrate: 1_500_000.0,
            audio_bitrate: 128_000.0,
            sample_rate: 48000,
            channels: 2,
        };
        let rows = info_tech_rows(&info, false);
        let get = |k: &str| rows.iter().find(|(l, _)| *l == k).map(|(_, v)| v.clone());
        assert_eq!(get("视频编码").as_deref(), Some("H264 / AVC / MPEG-4 AVC"));
        assert_eq!(get("画面").as_deref(), Some("1280 × 720 · 25 fps"));
        assert_eq!(get("音频编码").as_deref(), Some("AAC (LC) · 48 kHz · 2 声道"));
        assert_eq!(get("解码方式").as_deref(), Some("硬件解码（d3d11va）"));
        assert_eq!(get("码率").as_deref(), Some("视频 1.50 Mbps · 音频 128 kbps"));
        // 软解 / 小数帧率 / 音频采样率非整 kHz
        let soft = MediaInfo {
            video_codec: "H265".into(),
            video_format: "hevc".into(),
            audio_codec: "AAC".into(),
            width: 0,
            height: 0,
            fps: 23.976,
            hwdec: "no".into(),
            video_bitrate: 0.0,
            audio_bitrate: 96_000.0,
            sample_rate: 44100,
            channels: 1,
        };
        let rows = info_tech_rows(&soft, false);
        let get = |k: &str| rows.iter().find(|(l, _)| *l == k).map(|(_, v)| v.clone());
        assert_eq!(get("视频编码").as_deref(), Some("H265（hevc）"));
        assert_eq!(get("画面").as_deref(), Some("23.98 fps"));
        assert_eq!(get("音频编码").as_deref(), Some("AAC · 44100 Hz · 1 声道"));
        assert_eq!(get("解码方式").as_deref(), Some("软件解码"));
        assert_eq!(get("码率").as_deref(), Some("音频 96 kbps"));
        // 还没拿到任何信息：技术行全空；投屏中只给一行状态说明
        assert!(info_tech_rows(&MediaInfo::default(), false).is_empty());
        let cast_rows = info_tech_rows(&info, true);
        assert_eq!(cast_rows.len(), 1);
        assert_eq!(cast_rows[0].0, "状态");
        // 单位格式化边界
        assert_eq!(fmt_bitrate(450.0), "1 kbps");
        assert_eq!(fmt_bitrate(2_400_000.0), "2.40 Mbps");
        assert_eq!(fmt_fps(30.0), "30 fps");
        assert_eq!(fmt_fps(29.97), "29.97 fps");
        assert_eq!(fmt_fps(0.0), "");
    }

    #[test]
    fn info_url_wraps_and_card_stays_on_screen() {
        assert_eq!(wrap_chars("", 10, 3), vec![String::new()]);
        assert_eq!(
            wrap_chars("abcdefghijklmnopqrstuvwxyz", 8, 5),
            vec!["abcdefgh", "ijklmnop", "qrstuvwx", "yz"]
        );
        // 超过最大行数：末行截断并加省略号
        assert_eq!(
            wrap_chars("abcdefghijklmnopqrstuvwxyz", 8, 3),
            vec!["abcdefgh", "ijklmnop", "qrstuvw…"]
        );
        // 卡片高度：2 行技术信息 + 1 行地址 = 62 + 40 + 6 + 16.5 + 12
        let h = info_card_height(2, &[1]);
        assert!((h - 136.5).abs() < 0.01);
        let sc = screen();
        // v0.3.23：「i」圆圈移到最左侧（剧名左边），卡片改为左对齐到圆圈上方；
        // v0.3.24：圆圈缩小到与剧名文字等高（直径 = 字号），中心对齐文字中线
        let (tsize, ty) = title_metrics(false, 628.0);
        let r0 = info_btn_r(false);
        assert!((r0 * 2.0 - tsize).abs() < 0.01, "窗口模式圆圈直径应等于剧名字号");
        let anchor = info_btn_center(sc, false, 628.0);
        assert_eq!(anchor, Pos2::new(22.0 + r0, ty + r0));
        let rect = info_card_rect(sc, anchor, 628.0, h, false);
        // 卡片左缘对齐「i」圆圈左缘（窗口模式内边距 22）
        assert_eq!(rect.left(), sc.left() + 22.0);
        assert_eq!(rect.bottom(), 628.0 - 12.0);
        assert!((rect.width() - 480.0).abs() < 0.01);
        assert!(rect.top() >= sc.top() + 12.0);
        // 全屏：圆圈同样在左侧、与剧名文字等高对齐；卡片贴屏幕顶部而不越界
        let (fsize, fty) = title_metrics(true, 650.0);
        let r1 = info_btn_r(true);
        assert!((r1 * 2.0 - fsize).abs() < 0.01, "全屏圆圈直径应等于剧名字号");
        let fa = info_btn_center(sc, true, 650.0);
        assert_eq!(fa, Pos2::new(24.0 + r1, fty + r1));
        let fr = info_card_rect(sc, fa, 650.0, 700.0, true);
        assert_eq!(fr.top(), sc.top() + 12.0);
        assert!(fr.right() <= sc.right() - 12.0 + 0.01 && fr.left() >= sc.left() + 12.0 - 0.01);
        // 窄屏：卡片宽度夹在屏幕内
        let narrow = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 300.0));
        let nr = info_card_rect(narrow, Pos2::new(380.0, 260.0), 250.0, 140.0, false);
        assert!(nr.width() <= 400.0 - 32.0 + 0.01);
        assert!(nr.left() >= 12.0 - 0.01 && nr.right() <= narrow.right() - 12.0 + 0.01);
    }

    #[test]
    fn info_url_rows_lists_source_and_cast_relay_addresses() {
        // 本机播放（或普通投屏，无中继）：只有播放地址
        let rows = info_url_rows("http://cdn.example.com/a.mp4", "http://cdn.example.com/a.mp4", None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "播放地址");
        assert_eq!(rows[0].1, "http://cdn.example.com/a.mp4");
        assert_eq!(rows[0].2, 3);
        // 解析后与原始地址不同：追加「原始地址」（最多 2 行）
        let rows = info_url_rows("http://cdn.example.com/a.mp4", "http://site.example.com/play?id=1", None);
        let labels: Vec<&str> = rows.iter().map(|r| r.0).collect();
        assert_eq!(labels, vec!["播放地址", "原始地址"]);
        assert_eq!(rows[1].1, "http://site.example.com/play?id=1");
        assert_eq!(rows[1].2, 2);
        // 老设备兼容投屏中继运行：在播放地址与原始地址之间加「转码地址」（下发给电视的中继地址）
        let relay = "http://192.168.1.20:54321/cast/7e06ec17e6661fa9.ts";
        let rows = info_url_rows("http://cdn.example.com/a.mp4", "http://site.example.com/play?id=1", Some(relay));
        let labels: Vec<&str> = rows.iter().map(|r| r.0).collect();
        assert_eq!(labels, vec!["播放地址", "转码地址", "原始地址"]);
        assert_eq!(rows[1].1, relay);
        assert_eq!(rows[1].2, 2);
        // 中继地址为空 / 全空白：不出现「转码地址」行；首尾空白会被去掉
        let rows = info_url_rows("http://cdn/a.mp4", "http://cdn/a.mp4", Some("   "));
        assert_eq!(rows.len(), 1);
        let rows = info_url_rows("http://cdn/a.mp4", "http://cdn/a.mp4", Some("  http://10.0.0.2:8080/cast/t.ts  "));
        assert_eq!(rows[1].0, "转码地址");
        assert_eq!(rows[1].1, "http://10.0.0.2:8080/cast/t.ts");
        // 还没解析出地址：播放地址给占位说明；只有原始地址时用原始地址
        let rows = info_url_rows("", "", None);
        assert_eq!(rows[0].1, "（尚未解析出播放地址）");
        let rows = info_url_rows("  ", "http://raw/x.m3u8", None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, "http://raw/x.m3u8");
    }

    #[test]
    fn info_circle_sits_left_of_title_and_clear_of_buttons() {
        let sc = screen();
        for &(fs, bar_h) in &[(false, BAR_H_WIN), (true, BAR_H_FS)] {
            let bar_top = sc.bottom() - bar_h;
            let list = btn_list(PlayerKind::Vod, 2, 1, 60);
            let rects = layout_player_buttons(sc, fs, bar_top, &list);
            let center = info_btn_center(sc, fs, bar_top);
            let r = info_btn_r(fs);
            let info_rect = Rect::from_center_size(center, Vec2::splat(r * 2.0));
            assert!(info_rect.top() >= bar_top && info_rect.bottom() <= sc.bottom());
            // 圆圈在左侧信息块内：左缘贴控制条内边距，右缘不越出剧名起点
            let left_pad = if fs { 24.0 } else { 22.0 };
            assert!((info_rect.left() - (sc.left() + left_pad)).abs() < 0.01);
            assert!(info_rect.right() <= sc.left() + left_pad + r * 2.0 + INFO_TITLE_GAP);
            // 不与右侧按钮重叠（按钮区从左侧信息块右缘开始，全部在圆圈右边）
            for r in &rects {
                assert!(r.left() >= info_rect.right(), "fs={} r={:?} info={:?}", fs, r, info_rect);
            }
            // v0.3.24：圆圈与剧名文字等高（直径 = 字号），纵向中心对齐文字中线（em 盒中心）
            let (tsize, ty) = title_metrics(fs, bar_top);
            assert!((r * 2.0 - tsize).abs() < 0.01, "fs={} 直径 {} 应等于字号 {}", fs, r * 2.0, tsize);
            assert!((info_rect.top() - ty).abs() < 0.01, "fs={} 圆圈顶应与文字盒顶对齐", fs);
            assert!((info_rect.bottom() - (ty + tsize)).abs() < 0.01, "fs={} 圆圈底应与文字盒底对齐", fs);
            assert!((center.y - (ty + tsize / 2.0)).abs() < 0.01);
        }
    }

    #[test]
    fn progress_bar_sits_above_control_buttons_and_spans_full_width() {
        // v0.3.30：进度条拉满整行宽度（左右内边距一致），时间显示在进度条左下方；按钮行在下方且不越出控制条
        for &(fs, bar_h) in &[(false, BAR_H_WIN), (true, BAR_H_FS)] {
            let sc = screen();
            let bar_top = sc.bottom() - bar_h;
            let cy = progress_bar_cy(bar_top);
            let pad = if fs { 24.0 } else { 22.0 };
            let track = progress_track_rect(sc, fs, bar_top);
            assert!((track.left() - (sc.left() + pad)).abs() < 0.01, "fs={}", fs);
            assert!((track.right() - (sc.right() - pad)).abs() < 0.01, "进度条应占满整行宽度");
            assert!((track.center().y - cy).abs() < 0.01);
            let tpos = progress_time_pos(sc, fs, bar_top);
            assert!((tpos.x - track.left()).abs() < 0.01, "时间标签左对齐进度条左缘");
            assert!(tpos.y > cy + 5.0, "时间标签在进度条下方: {}", tpos.y - cy);
            assert!(tpos.y < sc.bottom(), "时间标签在控制条内");
            let bh = if fs { 34.0 } else { 42.0 };
            let row_cy = if fs { bar_top + BAR_ROW_FS } else { bar_top + BAR_ROW_WIN };
            let btn_top = row_cy - bh / 2.0;
            assert!(cy < btn_top, "fs={} progress={} btn_top={}", fs, cy, btn_top);
            // 时间行（字高约 13）不与按钮行重叠，按钮行不越出控制条
            assert!(tpos.y + 6.5 <= btn_top + 0.01, "fs={} time_bottom={} btn_top={}", fs, tpos.y + 6.5, btn_top);
            assert!(row_cy + bh / 2.0 <= sc.bottom() + 0.01);
            assert!(row_cy - bh / 2.0 >= bar_top);
        }
    }

    #[test]
    fn speed_label_sits_right_below_progress_bar_on_time_row() {
        // v0.3.48：下载速率在进度条右下方，右对齐轨道右缘，与时间标签同一行，同样不碰按钮行
        for &(fs, bar_h) in &[(false, BAR_H_WIN), (true, BAR_H_FS)] {
            let sc = screen();
            let bar_top = sc.bottom() - bar_h;
            let track = progress_track_rect(sc, fs, bar_top);
            let tpos = progress_time_pos(sc, fs, bar_top);
            let spos = progress_speed_pos(sc, fs, bar_top);
            assert!((spos.x - track.right()).abs() < 0.01, "fs={} 速率标签右对齐进度条右缘", fs);
            assert!((spos.y - tpos.y).abs() < 0.01, "fs={} 速率与时间同一行", fs);
            assert!(spos.y > track.center().y && spos.y < sc.bottom());
            let bh = if fs { 34.0 } else { 42.0 };
            let row_cy = if fs { bar_top + BAR_ROW_FS } else { bar_top + BAR_ROW_WIN };
            let btn_top = row_cy - bh / 2.0;
            assert!(spos.y + 6.5 <= btn_top + 0.01, "fs={} 速率行不与按钮行重叠", fs);
            // 常规窗口宽度下时间标签与速率标签左右分开不重叠（时间约 130px、速率约 90px）
            assert!(track.width() >= 280.0, "fs={} 轨道宽 {}", fs, track.width());
        }
    }

    #[test]
    fn speed_label_is_friendly_and_context_aware() {
        let http = "https://example.com/a.m3u8";
        // 正常播放：带 ↓ 前缀 + 友好单位（B/s / KB/s / MB/s / GB/s，自适应）
        assert_eq!(
            speed_label(PlayStatus::Playing, false, false, http, true, 6_100_000.0).as_deref(),
            Some("↓ 6.1 MB/s")
        );
        assert_eq!(
            speed_label(PlayStatus::Playing, false, false, http, true, 1_250.0).as_deref(),
            Some("↓ 1.2 KB/s")
        );
        assert_eq!(
            speed_label(PlayStatus::Playing, false, false, http, true, 512_000.0).as_deref(),
            Some("↓ 512 KB/s")
        );
        assert_eq!(
            speed_label(PlayStatus::Playing, false, false, http, true, 1_250_000_000.0).as_deref(),
            Some("↓ 1.25 GB/s")
        );
        // 空闲 / 极小值 / 非法值：统一显示 0 KB/s
        assert_eq!(
            speed_label(PlayStatus::Playing, false, false, http, true, 0.0).as_deref(),
            Some("↓ 0 KB/s")
        );
        assert_eq!(
            speed_label(PlayStatus::Playing, false, false, http, true, 60.0).as_deref(),
            Some("↓ 0 KB/s")
        );
        assert_eq!(
            speed_label(PlayStatus::Playing, false, false, http, true, f64::NAN).as_deref(),
            Some("↓ 0 KB/s")
        );
        // 量不到速率不显示
        assert_eq!(speed_label(PlayStatus::Playing, false, false, http, false, 6_100_000.0), None);
        // 未起播不显示
        for st in [PlayStatus::Resolving, PlayStatus::Starting, PlayStatus::Failed] {
            assert_eq!(speed_label(st, false, false, http, true, 6_100_000.0), None, "{:?}", st);
        }
        // 本地文件没有下载速率
        assert_eq!(speed_label(PlayStatus::Playing, false, false, r"D:\movie.mp4", true, 6_100_000.0), None);
        assert_eq!(speed_label(PlayStatus::Playing, false, false, "file:///C:/a.mp4", true, 6_100_000.0), None);
        // 投屏直连（无本机中继）不显示；老设备兼容中继显示本机转出速率
        assert_eq!(speed_label(PlayStatus::Playing, true, false, http, true, 6_100_000.0), None);
        assert_eq!(
            speed_label(PlayStatus::Playing, true, true, "", true, 2_500_000.0).as_deref(),
            Some("↓ 2.5 MB/s")
        );
    }

    #[test]
    fn rate_tracker_averages_window_and_measures_totals() {
        // 初始未知
        let mut rt = RateTracker::default();
        assert!(!rt.known() && rt.bps() == 0.0);
        let t0 = Instant::now();
        // 第一个样本直接采用（立刻有读数）
        rt.sample(1_000_000.0, t0);
        assert!(rt.known());
        assert!((rt.bps() - 1_000_000.0).abs() < 1e-6);
        // 1 秒刷新周期内样本变化不改变界面读数（每秒只刷一次，数字不跳动）
        rt.sample(0.0, t0 + Duration::from_millis(300));
        rt.sample(0.0, t0 + Duration::from_millis(600));
        rt.sample(0.0, t0 + Duration::from_millis(900));
        assert!((rt.bps() - 1_000_000.0).abs() < 1e-6, "1 秒内不刷新: {}", rt.bps());
        // 到达刷新周期（+1.1 秒）才更新：窗口滑过 0.1~0.3 秒那段有速率的时段 → 明显下降但非 0
        rt.sample(0.0, t0 + Duration::from_millis(1100));
        assert!(rt.bps() < 1_000_000.0 && rt.bps() > 100_000.0, "bps={}", rt.bps());
        let after_first = rt.bps();
        rt.sample(0.0, t0 + Duration::from_millis(1400));
        assert!((rt.bps() - after_first).abs() < 1e-6, "刷新周期内再次保持不变");
        // 持续 0 样本：窗口内不再有速率后刷新为 0（不出现负值 / 长尾假速率）
        let mut t = t0 + Duration::from_millis(1400);
        for _ in 0..8 {
            t += Duration::from_millis(300);
            rt.sample(0.0, t);
        }
        assert_eq!(rt.bps(), 0.0, "停读约 1 秒窗口滑过后应归零");
        // 非法样本按 0 处理
        rt.sample(f64::NAN, t + Duration::from_millis(1200));
        assert_eq!(rt.bps(), 0.0);
        // 累计量：首次只记基线；第二次按增量 ÷ 时间差得到速率
        let mut cum = RateTracker::default();
        cum.sample_total(0.0, t0);
        assert!(cum.known() && cum.bps() == 0.0);
        cum.sample_total(2_000_000.0, t0 + Duration::from_secs(1));
        assert!((cum.bps() - 2_000_000.0).abs() < 1e-3, "bps={}", cum.bps());
        // 停止增长：刷新周期内读数保持，约 1 秒窗口滑过后归零
        cum.sample_total(2_000_000.0, t0 + Duration::from_millis(1200));
        cum.sample_total(2_000_000.0, t0 + Duration::from_millis(1500));
        assert!((cum.bps() - 2_000_000.0).abs() < 1e-3, "刷新周期内保持: {}", cum.bps());
        for i in 2..8 {
            cum.sample_total(2_000_000.0, t0 + Duration::from_millis(1800 + i * 300));
        }
        assert_eq!(cum.bps(), 0.0);
        // 累计量回退（新会话 / 重新转码）：清零重算、立即生效
        cum.sample_total(100.0, t0 + Duration::from_millis(4200));
        assert_eq!(cum.bps(), 0.0);
        // 间隔过短（< 50ms）忽略，不产生尖峰
        cum.sample_total(1_000_000.0, t0 + Duration::from_millis(4220));
        assert_eq!(cum.bps(), 0.0);
    }

    #[test]
    fn control_buttons_align_to_right_edge() {
        // v0.3.30：右侧按钮行整体右对齐——最后一个按钮右缘贴控制条右内边距
        for &(fs, bar_h) in &[(false, BAR_H_WIN), (true, BAR_H_FS)] {
            let sc = screen();
            let bar_top = sc.bottom() - bar_h;
            let right_pad = if fs { 22.0 } else { 16.0 };
            let left_pad = if fs { 24.0 } else { 22.0 };
            let left_w = if fs {
                (sc.width() * 0.24).clamp(170.0, 320.0)
            } else {
                (sc.width() * 0.30).clamp(240.0, 400.0)
            };
            let area_left = sc.left() + left_pad + left_w;
            let bh = if fs { 34.0 } else { 42.0 };
            let row_cy = if fs { bar_top + BAR_ROW_FS } else { bar_top + BAR_ROW_WIN };
            for kind in [PlayerKind::Vod, PlayerKind::Live] {
                let list = btn_list(kind, 2, 1, 24);
                let rects = layout_player_buttons(sc, fs, bar_top, &list);
                assert_eq!(rects.len(), list.len());
                let last = rects.last().unwrap();
                assert!(
                    (last.right() - (sc.right() - right_pad)).abs() < 0.01,
                    "fs={} {:?} 最后一个按钮应贴右侧内边距: right={} expect={}",
                    fs,
                    kind,
                    last.right(),
                    sc.right() - right_pad
                );
                for w in rects.windows(2) {
                    assert!(w[0].right() <= w[1].left() + 0.01, "按钮从左到右排列且不重叠");
                }
                for r in &rects {
                    assert!(r.left() >= area_left - 0.01);
                    assert!((r.height() - bh).abs() < 0.01);
                    assert!((r.center().y - row_cy).abs() < 0.01);
                }
            }
        }
    }

    #[test]
    fn time_bubble_follows_hover_and_drag_position_inside_window() {
        // 进度条时间气泡（v0.3.5 需求，v0.3.23 误删后恢复；v0.3.30 改为独立分层浮窗、浮在视频之上）：
        // 64×24 小浮层，中心在预览位置上方
        let track = Rect::from_min_max(Pos2::new(22.0, 643.0), Pos2::new(1126.0, 647.0));
        let cy = 645.0_f32;
        let b = progress_bubble_rect(track, cy, 400.0);
        assert_eq!(b.size(), Vec2::new(64.0, 24.0));
        assert_eq!(b.center().x, 400.0, "跟随悬停 / 拖动位置");
        assert_eq!(b.center().y, cy - 25.0, "在进度条上方 25px（仍在控制条内）");
        assert!(b.top() > cy - 44.0 && b.bottom() < cy, "气泡不超出控制条按钮行上沿");
        // 靠两端时夹在轨道内缩 32px 以内，不画到屏幕外
        assert_eq!(progress_bubble_rect(track, cy, 0.0).center().x, track.left() + 32.0);
        assert_eq!(progress_bubble_rect(track, cy, 5000.0).center().x, track.right() - 32.0);
        assert_eq!(progress_bubble_rect(track, cy, 0.0).left(), track.left());
        assert_eq!(progress_bubble_rect(track, cy, 5000.0).right(), track.right());
        // 轨道极窄时居中，不 panic
        let narrow = Rect::from_min_max(Pos2::new(10.0, 0.0), Pos2::new(50.0, 4.0));
        assert_eq!(progress_bubble_rect(narrow, 2.0, 100.0).center().x, 30.0);
        // 中点随预览位置连续变化（悬停不同位置 → 不同时间点气泡位置）
        let mid = (track.left() + track.right()) / 2.0;
        assert!((progress_bubble_rect(track, cy, mid).center().x - mid).abs() < 0.01);
    }

    #[test]
    fn time_bubble_uses_overlay_window_with_accent_border() {
        // v0.3.30：时间气泡改由独立分层浮窗绘制（鼠标穿透，浮在视频子窗口之上，不被播放画面遮挡）
        let r = Rect::from_min_size(Pos2::new(100.0, 600.0), Vec2::new(64.0, 24.0));
        let ops = time_bubble_ops(r, "01:23");
        assert_eq!(ops.len(), 2);
        match &ops[0] {
            crate::win::OverlayOp::RoundRect { rect, fill, stroke, radius } => {
                assert_eq!(*rect, [0.0, 0.0, 64.0, 24.0]);
                assert_eq!(*radius, 6.0);
                assert_eq!(*fill, Some((34, 42, 60)));
                assert_eq!(*stroke, Some(((255, 198, 64), 1.0)));
            }
            _ => panic!("first op should be RoundRect"),
        }
        match &ops[1] {
            crate::win::OverlayOp::Text { text, align, size, rgb, .. } => {
                assert_eq!(text, "01:23");
                assert_eq!(*align, 1);
                assert!((*size - 12.5).abs() < 0.01);
                assert_eq!(*rgb, (234, 238, 246));
            }
            _ => panic!("second op should be Text"),
        }
    }

    #[test]
    fn video_click_toggles_pause_only_on_press_inside_picture() {
        let video = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1280.0, 628.0));
        let inside = Some(Pos2::new(640.0, 300.0));
        let bar = Some(Pos2::new(640.0, 680.0));
        // 按下沿 + 画面内 + 正在本机播放 → 切换
        assert!(video_click_toggles(true, false, true, false, inside, video));
        // 不是按下沿（按住 / 抬起）不触发
        assert!(!video_click_toggles(true, true, true, false, inside, video));
        assert!(!video_click_toggles(false, true, true, false, inside, video));
        assert!(!video_click_toggles(false, false, true, false, inside, video));
        // 点在画面外（底部控制条 / 光标未知）不触发
        assert!(!video_click_toggles(true, false, true, false, bar, video));
        assert!(!video_click_toggles(true, false, true, false, None, video));
        // 投屏中 / 未起播（解析中、失败）/ 面板浮窗卡片打开时不触发
        assert!(!video_click_toggles(true, false, false, false, inside, video));
        assert!(!video_click_toggles(true, false, true, true, inside, video));
        // 控制条隐藏时画面占满整屏（含底部原控制条区域）
        let full = Rect::from_min_max(Pos2::ZERO, Pos2::new(1280.0, 720.0));
        assert!(video_click_toggles(true, false, true, false, bar, full));
    }

    #[test]
    fn ctrl_bar_ops_draw_bar_title_chip_buttons_and_progress() {
        use crate::win::OverlayOp;
        let pal = theme::PLAYER_PAL;
        let rgb = |c: Color32| (c.r(), c.g(), c.b());
        let sc = screen();
        let bar_top = sc.bottom() - BAR_H_WIN;
        let bar = Rect::from_min_max(Pos2::new(sc.left(), bar_top), sc.max);
        let (tsize, ty) = title_metrics(false, bar_top);
        let chip = ep_chip_geom(sc, false, bar_top, "测试剧", "选集 3/24").1.expect("chip");
        let btns = vec![
            (PlayerBtn::PlayPause, "暂停".to_string(), true),
            (PlayerBtn::More, "更多".to_string(), false),
        ];
        let rects = layout_player_buttons(sc, false, bar_top, &btns);
        let mut paint = CtrlBarPaint {
            bar,
            fullscreen: false,
            title: "测试剧",
            title_size: tsize,
            title_y: ty,
            info_center: info_btn_center(sc, false, bar_top),
            info_r: info_btn_r(false),
            info_hover: false,
            ep_chip: Some(chip),
            ep_label: "选集 3/24",
            ep_hot: false,
            btns: &btns,
            btn_rects: &rects,
            btn_focus: true,
            btn_idx: 1,
            more_open: false,
            casting: false,
            cursor: None,
            time: 30.0,
            dur: 120.0,
            buf_end: 60.0,
            seek_frac: None,
            over_progress: false,
            can_seek: true,
            time_label: "00:30 / 02:00",
            speed_label: Some("↓ 6.1 MB/s"),
            };
        let ops = ctrl_bar_ops(&paint);
        // 背景条 + 顶线
        match &ops[0] {
            OverlayOp::RoundRect { rect, fill, .. } => {
                assert_eq!(*rect, [0.0, 0.0, sc.width(), BAR_H_WIN]);
                assert_eq!(*fill, Some((7, 9, 15)));
            }
            _ => panic!("first op should be bar background"),
        }
        match &ops[1] {
            OverlayOp::Line { x0, y0, x1, y1, width, rgb: c } => {
                assert_eq!((*x0, *y0, *y1, *width), (0.0, 0.0, 0.0, 1.0));
                assert_eq!(*x1, sc.width());
                assert_eq!(*c, rgb(pal.line));
            }
            _ => panic!("second op should be bar top line"),
        }
        // 文字：剧名、选集胶囊、按钮、时间、速率
        let texts: Vec<&str> = ops
            .iter()
            .filter_map(|o| match o {
                OverlayOp::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        for want in ["测试剧", "选集 3/24", "暂停", "更多", "00:30 / 02:00", "↓ 6.1 MB/s"] {
            assert!(texts.contains(&want), "missing text {want}");
        }
        // 主按钮（未获焦点）实心强调色、不画焦点环；次按钮获焦点：卡片高亮底 + 混合描边 + 焦点环
        let rel = |r: Rect| [r.left() - bar.left(), r.top() - bar.top(), r.width(), r.height()];
        assert!(ops.contains(&OverlayOp::RoundRect {
            rect: rel(rects[0]),
            radius: theme::R_BTN,
            fill: Some(rgb(pal.accent)),
            stroke: None,
        }));
        assert!(ops.contains(&OverlayOp::RoundRect {
            rect: rel(rects[1]),
            radius: theme::R_BTN,
            fill: Some(rgb(pal.card_hi)),
            stroke: Some((rgb(theme::mix(pal.line, pal.accent, 0.5)), 1.0)),
        }));
        // 次按钮键盘焦点外圈（expand 1，2px 强调色环）
        let r1 = rects[1];
        assert!(ops.contains(&OverlayOp::RoundRect {
            rect: [r1.left() - 1.0, r1.top() - bar.top() - 1.0, r1.width() + 2.0, r1.height() + 2.0],
            radius: theme::R_BTN + 1.0,
            fill: None,
            stroke: Some((rgb(pal.accent), 2.0)),
        }));
        // 选集胶囊未高亮：accent_deep 底 + accent 描边
        assert!(ops.contains(&OverlayOp::RoundRect {
            rect: rel(chip),
            radius: chip.height() / 2.0,
            fill: Some(rgb(pal.accent_deep)),
            stroke: Some((rgb(pal.accent), 1.3)),
        }));
        // 进度条：轨道 / 缓冲（30/120 已播、60/120 已缓冲 → 半个轨道宽）/ 已播条 / 拖柄
        let track = progress_track_rect(sc, false, bar_top);
        let tw = track.width();
        let has_round = |want_w: f32, want_r: f32| {
            ops.iter().any(|o| match o {
                OverlayOp::RoundRect { rect, radius, .. } => {
                    (rect[2] - want_w).abs() < 0.05 && (rect[3] - 4.0).abs() < 0.05 && (*radius - want_r).abs() < 0.05
                }
                _ => false,
            })
        };
        assert!(has_round(tw, 2.0));
        assert!(has_round(tw * 0.5, 2.0));
        assert!(has_round(tw * 0.25, 2.0));
        // 悬停进度条：进度条加粗到 6，拖柄放大到 7.5
        paint.over_progress = true;
        let ops2 = ctrl_bar_ops(&paint);
        assert!(ops2.iter().any(|o| match o {
            OverlayOp::RoundRect { rect, radius, .. } => (rect[3] - 6.0).abs() < 0.05 && (rect[2] - tw).abs() < 0.05 && (*radius - 3.0).abs() < 0.05,
            _ => false,
        }));
        assert!(ops2.iter().any(|o| match o {
            OverlayOp::RoundRect { rect, radius, .. } => (rect[2] - 15.0).abs() < 0.05 && (rect[3] - 15.0).abs() < 0.05 && (*radius - 7.5).abs() < 0.05,
            _ => false,
        }));
    }

    #[test]
    fn ctrl_bar_hit_checks_buttons_chip_then_progress() {
        let sc = screen();
        let bar_top = sc.bottom() - BAR_H_WIN;
        let chip = ep_chip_geom(sc, false, bar_top, "剧", "选集 1/2").1.expect("chip");
        let btns = vec![
            (PlayerBtn::PlayPause, "暂停".to_string(), true),
            (PlayerBtn::More, "更多".to_string(), false),
        ];
        let rects = layout_player_buttons(sc, false, bar_top, &btns);
        let track = progress_track_rect(sc, false, bar_top);
        let hit = progress_hit_rect(track, bar_top);
        // 按钮优先
        assert_eq!(ctrl_bar_hit(rects[0].center(), &rects, Some(chip), Some(hit), track), Some(CtrlHit::Btn(0)));
        assert_eq!(ctrl_bar_hit(rects[1].center(), &rects, Some(chip), Some(hit), track), Some(CtrlHit::Btn(1)));
        // 选集胶囊
        assert_eq!(ctrl_bar_hit(chip.center(), &rects, Some(chip), Some(hit), track), Some(CtrlHit::EpChip));
        // 进度条命中区：中点 0.5，超出两端夹到 0 / 1
        let at = |x: f32| ctrl_bar_hit(Pos2::new(x, bar_top + 15.0), &rects, Some(chip), Some(hit), track);
        match at(track.center().x) {
            Some(CtrlHit::Progress(f)) => assert!((f - 0.5).abs() < 0.01, "f={f}"),
            other => panic!("expected progress, got {other:?}"),
        }
        match at(track.left() - 8.0) {
            Some(CtrlHit::Progress(f)) => assert_eq!(f, 0.0),
            other => panic!("expected progress 0, got {other:?}"),
        }
        match at(track.right() + 8.0) {
            Some(CtrlHit::Progress(f)) => assert_eq!(f, 1.0),
            other => panic!("expected progress 1, got {other:?}"),
        }
        // 不可跳转时命中区不生效；空白处不命中
        assert_eq!(ctrl_bar_hit(Pos2::new(track.center().x, bar_top + 15.0), &rects, Some(chip), None, track), None);
        assert_eq!(ctrl_bar_hit(Pos2::new(4.0, bar_top + 60.0), &rects, Some(chip), Some(hit), track), None);
    }

    #[test]
    fn pause_badge_only_when_local_playback_is_paused_and_clear() {
        // 本机播放中暂停 → 显示
        assert!(pause_badge_wanted(PlayStatus::Playing, true, false, false));
        // 正在播放 / 未起播 / 失败 → 不显示
        assert!(!pause_badge_wanted(PlayStatus::Playing, false, false, false));
        assert!(!pause_badge_wanted(PlayStatus::Starting, true, false, false));
        assert!(!pause_badge_wanted(PlayStatus::Failed, true, false, false));
        // 投屏中（电视控制）→ 不显示；有投屏面板 / 选集浮窗 / 信息卡片盖着 → 不显示
        assert!(!pause_badge_wanted(PlayStatus::Playing, true, true, false));
        assert!(!pause_badge_wanted(PlayStatus::Playing, true, false, true));
    }

    #[test]
    fn ep_panel_quick_buttons_move_to_footer_next_to_bar() {
        let sc = screen();
        let bar_top = sc.bottom() - 92.0;
        let anchor = Rect::from_min_size(Pos2::new(320.0, bar_top + 23.0), Vec2::new(90.0, 28.0));
        let g = ep_panel_geom(sc, bar_top, anchor, 60);
        // 底部预留 EP_FOOT_H：网格底与面板底之间正好一栏
        assert!((g.panel.bottom() - g.grid.bottom() - EP_FOOT_H).abs() < 0.01);
        let (prev, next) = ep_quick_rects(g.panel);
        // 按钮在面板底部左侧，紧邻面板下沿（面板下沿离控制条上的选集入口只有 10px）
        assert!((prev.left() - (g.panel.left() + EP_PAD)).abs() < 0.01);
        assert!((next.left() - (prev.right() + 8.0)).abs() < 0.01);
        assert!(prev.bottom() <= g.panel.bottom() - 4.0);
        assert!(prev.top() >= g.grid.bottom());
        assert!((prev.top() + prev.bottom()) / 2.0 > g.grid.center().y);
        assert_eq!(prev.size(), Vec2::new(80.0, 30.0));
        // 面板被夹到屏幕左边界时按钮仍完整在面板内
        let g2 = ep_panel_geom(sc, bar_top, Rect::from_min_size(Pos2::new(10.0, bar_top), Vec2::new(40.0, 28.0)), 60);
        let (p2, n2) = ep_quick_rects(g2.panel);
        assert!(p2.left() >= g2.panel.left() && n2.right() <= g2.panel.right());
    }

    #[test]
    fn info_card_ops_layout_matches_overlay_window() {
        let sc = screen();
        let card = info_card_rect(sc, Pos2::new(1000.0, 600.0), 628.0, 200.0, false);
        let tech = vec![("线路", "第1条".to_string()), ("编码", "h264".to_string())];
        let urls = vec![(
            "原始地址",
            vec!["https://a.example/1.m3u8".to_string(), "https://a.example/2.m3u8".to_string()],
        )];
        let ops = info_card_ops(card, "测试剧", &tech, &urls, &crate::gui::theme::PLAYER_PAL);
        // 标题 + 副标题 + 2 行技术信息（标签 + 值）+ 地址标签 + 2 行地址 = 9 条（分隔线由浮窗自绘）
        assert_eq!(ops.len(), 9);
        assert_eq!(ops[0].text, "视频信息");
        assert_eq!((ops[0].x, ops[0].y), (INFO_PAD, 12.0));
        assert_eq!(ops[1].text, "测试剧");
        assert_eq!(ops[1].y, 35.0);
        // 技术行：标签与值同一行，值在标签右侧 62px 起、行距 20
        assert_eq!((ops[2].text.as_str(), ops[2].y), ("线路", INFO_HEAD_H));
        assert_eq!(ops[3].text, "第1条");
        assert_eq!(ops[3].x, INFO_PAD + INFO_LABEL_W);
        assert!((ops[3].y - (INFO_HEAD_H - 0.5)).abs() < 0.01);
        assert_eq!((ops[4].text.as_str(), ops[4].y), ("编码", INFO_HEAD_H + INFO_ROW_H));
        assert_eq!(ops[5].text, "h264");
        // 地址块：与上方空 6px，标签不换行、地址行等宽逐行 16.5px
        assert_eq!(ops[6].text, "原始地址");
        assert!(!ops[6].mono);
        assert_eq!(ops[6].y, INFO_HEAD_H + 2.0 * INFO_ROW_H + 6.0 + 1.0);
        let y0 = INFO_HEAD_H + 2.0 * INFO_ROW_H + 6.0;
        assert!(ops[7].mono && ops[7].text.contains("a.example"));
        assert!((ops[7].y - y0).abs() < 0.01);
        assert!((ops[8].y - ops[7].y - INFO_URL_LINE_H).abs() < 0.01);
        // 所有文字都在卡片左右内边距之内（浮窗按 w 截断）
        for op in &ops {
            assert!(op.x >= INFO_PAD - 0.01);
            assert!(op.x + op.w <= card.width() - INFO_PAD + 0.01);
        }
    }

    #[test]
    fn relay_overlay_shows_precache_progress_and_throttled_hint() {
        use crate::castrelay::{Mode, Status};
        let base = Status {
            mode: Some(Mode::Transcode),
            start_ms: 0,
            out_ms: 120_000,
            dur_ms: 2_700_000,
            precache_ms: 1_800_000,
            cached_ms: 300_000,
            throttled: true,
            live: false,
            ..Default::default()
        };
        // 未连电视且已缓到上限：显示「已预缓 05:00 / 30:00」，提示等待电视连接
        let s = relay_overlay_text(&base);
        assert!(s.contains("本机转码 02:00 / 45:00"), "s={}", s);
        assert!(s.contains("已预缓 05:00 / 30:00"), "s={}", s);
        assert!(s.contains("已预缓到上限，等待电视连接"), "s={}", s);
        // 电视已连接但暂时读得慢（达到上限）：提示已预缓到上限
        let client = Status { client: true, ..base.clone() };
        let s = relay_overlay_text(&client);
        assert!(s.contains("电视已连接，已预缓到上限"), "s={}", s);
        // 电视正常边播边转：不留「已预缓到上限」
        let normal = Status { client: true, throttled: false, sent: 500, produced: 1000, ..base.clone() };
        let s = relay_overlay_text(&normal);
        assert!(s.contains("电视已连接，边转边播"), "s={}", s);
        assert!(!s.contains("已预缓到上限"), "s={}", s);
        // 关闭提前缓存（precache_ms = 0）：不显示已预缓
        let off = Status { precache_ms: 0, cached_ms: 0, ..base.clone() };
        let s = relay_overlay_text(&off);
        assert!(!s.contains("已预缓"), "s={}", s);
        // 直播不显示提前缓存进度
        let live = Status { live: true, precache_ms: 1_800_000, cached_ms: 10_000, ..base };
        assert_eq!(relay_cache_text(&live), "");
    }

    #[test]
    fn buffer_progress_appears_only_ahead_of_playback_and_clamps() {
        // v0.3.25：进度条浅色缓冲条的比例 = 已缓冲末尾 / 总时长；只在超出播放位置时返回
        assert_eq!(buffer_frac(4.0, 10.0, 20.0), Some(0.5));
        assert_eq!(buffer_frac(0.0, 20.0, 20.0), Some(1.0));
        // 已缓冲末尾超出总时长 → 夹到 100%
        assert_eq!(buffer_frac(2.0, 40.0, 20.0), Some(1.0));
        // 已缓冲不超过播放位置（或仅多出不到 0.1%）→ 不画
        assert_eq!(buffer_frac(5.0, 5.0, 20.0), None);
        assert_eq!(buffer_frac(5.0, 4.0, 20.0), None);
        assert_eq!(buffer_frac(5.0, 5.01, 20.0), None);
        // 时长未知 / 非法 / 负值 → 不画
        assert_eq!(buffer_frac(5.0, 10.0, 0.0), None);
        assert_eq!(buffer_frac(5.0, 10.0, f64::NAN), None);
        assert_eq!(buffer_frac(f64::NAN, 10.0, 20.0), None);
        assert_eq!(buffer_frac(5.0, f64::INFINITY, 20.0), None);
        // 直播（总时长 0）不画
        assert_eq!(buffer_frac(10.0, 100.0, 0.0), None);
    }
    #[test]
    fn more_menu_sits_above_more_button_hits_rows_and_lists_items() {
        let sc = screen();
        let bar_top = sc.bottom() - BAR_H_WIN;
        let anchor = Rect::from_min_size(Pos2::new(1180.0, bar_top + 47.0), Vec2::new(68.0, 42.0));
        let items = more_menu_items(2, 1, Some(92.5), None, true, Some("42%"));
        assert_eq!(items.len(), 6);
        let panel = more_menu_geom(sc, bar_top, anchor, items.len());
        // 面板浮在控制条上方 10px，右缘对齐「更多」按钮右缘
        assert_eq!(panel.bottom(), bar_top - 10.0);
        assert_eq!(panel.right(), anchor.right());
        assert_eq!(panel.width(), MORE_MENU_W);
        assert_eq!(panel.height(), MORE_PAD * 2.0 + 6.0 * MORE_ROW_H);
        // 行命中：第 1 行中点 → Some(1)，卡片内边距处 / 外部 → None
        let r0 = more_menu_row_rect(panel, 0);
        let r1 = more_menu_row_rect(panel, 1);
        assert!(r0.bottom() <= r1.top());
        assert_eq!(more_menu_row_at(panel, 6, r0.center()), Some(0));
        assert_eq!(more_menu_row_at(panel, 6, r1.center()), Some(1));
        assert_eq!(more_menu_row_at(panel, 6, Pos2::new(panel.left() + 1.0, panel.top() + 1.0)), None);
        assert_eq!(more_menu_row_at(panel, 6, Pos2::new(10.0, 10.0)), None);
        // 贴近屏幕右缘时面板被夹回屏幕内
        let edge = Rect::from_min_size(Pos2::new(1260.0, bar_top + 47.0), Vec2::new(60.0, 42.0));
        let p2 = more_menu_geom(sc, bar_top, edge, 5);
        assert!(p2.right() <= sc.right() - 8.0 + 0.01);
        assert!(p2.left() >= sc.left() + 8.0 - 0.01);
        // 绘制指令：底卡 + 每行文案 + 片头 / 片尾 / 广告过滤 / 下载本集右侧辅助文字（换线路 / 换解析无）
        let ops = more_menu_ops(panel, &items, None);
        assert_eq!(ops.len(), 1 + 6 + 4);
        let ops_h = more_menu_ops(panel, &items, Some(3));
        assert_eq!(ops_h.len(), 1 + 6 + 4 + 1);
        let texts: Vec<(String, u8)> = ops
            .iter()
            .filter_map(|o| match o {
                crate::win::OverlayOp::Text { text, align, .. } => Some((text.clone(), *align)),
                _ => None,
            })
            .collect();
        let labels: Vec<&str> = texts.iter().filter(|t| t.1 == 0).map(|t| t.0.as_str()).collect();
        assert_eq!(labels, vec!["片头", "片尾", "换线路", "换解析", "广告过滤", "下载本集"]);
        let subs: Vec<&str> = texts.iter().filter(|t| t.1 == 2).map(|t| t.0.as_str()).collect();
        // 片头已记录 → 01:32（强调色）；片尾未记录 → 未设置（灰字）；广告过滤开启 → 开；下载中 → 42%
        assert_eq!(subs, vec!["01:32", "未设置", "开", "42%"]);
        let sub_colors: Vec<(u8, u8, u8)> = ops
            .iter()
            .filter_map(|o| match o {
                crate::win::OverlayOp::Text { align: 2, rgb, .. } => Some(*rgb),
                _ => None,
            })
            .collect();
        assert_eq!(
            sub_colors,
            vec![
                (255, 226, 156),
                (140, 150, 170),
                (255, 226, 156),
                (255, 226, 156)
            ]
        );
        // 无下载任务时：下载本集行不画右侧文字
        let nd_items = more_menu_items(2, 1, Some(92.5), None, true, None);
        let nd_ops = more_menu_ops(panel, &nd_items, None);
        assert_eq!(nd_ops.len(), 1 + 6 + 3);
        // 广告过滤关闭时：显示灰色「关」
        let off_items = more_menu_items(2, 1, Some(92.5), None, false, None);
        let off_ops = more_menu_ops(panel, &off_items, None);
        let off_subs: Vec<(String, (u8, u8, u8))> = off_ops
            .iter()
            .filter_map(|o| match o {
                crate::win::OverlayOp::Text { align: 2, text, rgb, .. } => Some((text.clone(), *rgb)),
                _ => None,
            })
            .collect();
        assert_eq!(off_subs[2], ("关".to_string(), (140, 150, 170)));
        // 没有可用项：只显示占位提示
        let empty = more_menu_ops(panel, &[], None);
        assert_eq!(empty.len(), 2);
        assert!(matches!(&empty[1], crate::win::OverlayOp::Text { text, .. } if text.contains("暂无")));
    }

    #[test]
    fn info_card_copy_buttons_align_with_address_blocks() {
        let sc = screen();
        let card = info_card_rect(sc, Pos2::new(1000.0, 600.0), 628.0, 240.0, false);
        let tech_rows = 2usize;
        // 播放地址（可复制，2 行）+ 转码地址（可复制，1 行）+ 原始地址（占位不可复制，1 行）
        let blocks = [
            ("播放地址", "http://cdn.example.com/a.m3u8", 2usize),
            ("转码地址", "http://192.168.1.20:54321/cast/abc.ts", 1usize),
            ("原始地址", "", 1usize),
        ];
        let btns = info_card_copy_btns(card, tech_rows, &blocks);
        assert_eq!(btns.len(), 2);
        assert_eq!(btns[0].label, "播放地址");
        assert_eq!(btns[1].label, "转码地址");
        let y0 = INFO_HEAD_H + tech_rows as f32 * INFO_ROW_H + 6.0;
        // 按钮在卡片内容右缘内侧（右缘 = 卡片宽 - 内边距），与第一行地址垂直居中
        for (i, b) in btns.iter().enumerate() {
            assert_eq!(b.w, INFO_COPY_BTN);
            assert_eq!(b.h, INFO_COPY_BTN);
            assert!((b.x + b.w - (card.width() - INFO_PAD)).abs() < 0.01);
            assert_eq!(b.url, blocks[i].1);
            assert!(b.x > INFO_PAD + INFO_LABEL_W);
        }
        assert!((btns[0].y - (y0 + (INFO_URL_LINE_H - INFO_COPY_BTN) / 2.0)).abs() < 0.01);
        // 第二块从第一块 2 行之后开始，按钮不重叠
        let y1 = y0 + 2.0 * INFO_URL_LINE_H;
        assert!((btns[1].y - (y1 + (INFO_URL_LINE_H - INFO_COPY_BTN) / 2.0)).abs() < 0.01);
        assert!(btns[1].y > btns[0].y + INFO_URL_LINE_H);
        // 卡片文字给复制按钮留了空间：地址文字宽度不超过按钮左缘 - 间距余量
        let urls = vec![("播放地址", vec!["http://cdn.example.com/a.m3u8".to_string()])];
        let ops = info_card_ops(card, "测试剧", &[], &urls, &crate::gui::theme::PLAYER_PAL);
        let url_text = ops.iter().find(|o| o.mono).expect("url text");
        assert!(url_text.x + url_text.w <= btns[0].x - INFO_COPY_GAP + 0.01);
        // 没有技术行时不加 6px 间隔
        let b0 = info_card_copy_btns(card, 0, &[("播放地址", "http://x/1.m3u8", 1usize)]);
        assert_eq!(b0.len(), 1);
        assert!((b0[0].y - (INFO_HEAD_H + (INFO_URL_LINE_H - INFO_COPY_BTN) / 2.0)).abs() < 0.01);
    }

    #[test]
    fn more_row_help_explains_menu_rows_and_tip_sits_left_of_menu() {
        let sc = screen();
        let bar_top = sc.bottom() - BAR_H_WIN;
        let anchor = Rect::from_min_size(Pos2::new(1180.0, bar_top + 47.0), Vec2::new(68.0, 42.0));
        let panel = more_menu_geom(sc, bar_top, anchor, 5);
        // 五行都有说明；菜单外按钮没有
        let intro = more_row_help(PlayerBtn::MarkIntro).unwrap().join("\n");
        assert!(intro.contains("左键") && intro.contains("片头") && intro.contains("跳过"));
        assert!(intro.contains("右键") && intro.contains("清除"));
        assert!(intro.contains("滚轮"));
        let outro = more_row_help(PlayerBtn::MarkOutro).unwrap().join("\n");
        assert!(outro.contains("左键") && outro.contains("片尾") && outro.contains("切下一集"));
        assert!(outro.contains("右键") && outro.contains("清除"));
        let src = more_row_help(PlayerBtn::Source).unwrap().join("\n");
        assert!(src.contains("线路") && (src.contains("卡顿") || src.contains("打不开")));
        let reparse = more_row_help(PlayerBtn::Reparse).unwrap().join("\n");
        assert!(reparse.contains("解析") && reparse.contains("失败"));
        let adf = more_row_help(PlayerBtn::AdFilter).unwrap().join("\n");
        assert!(adf.contains("广告") && adf.contains("默认开启") && adf.contains("下一次"));
        let dlh = more_row_help(PlayerBtn::Download).unwrap().join("\n");
        assert!(dlh.contains("下载") && dlh.contains("广告过滤") && dlh.contains("不中断"));
        assert!(more_row_help(PlayerBtn::PlayPause).is_none());
        assert!(more_row_help(PlayerBtn::Fullscreen).is_none());
        // 说明浮窗在菜单左侧、与悬停行中心对齐、整块在屏幕内
        for i in [0usize, 1, 2, 3, 4] {
            let row = more_menu_row_rect(panel, i);
            let btn = [
                PlayerBtn::MarkIntro,
                PlayerBtn::MarkOutro,
                PlayerBtn::Source,
                PlayerBtn::Reparse,
                PlayerBtn::AdFilter,
            ][i];
            let lines = more_row_help(btn).unwrap();
            let tr = more_tip_geom(sc, panel, row, lines);
            assert!(tr.right() <= panel.left() - 8.0 + 0.01, "tip {:?} panel {:?}", tr, panel);
            assert!(tr.left() >= sc.left() + 8.0 - 0.01);
            assert!(tr.top() >= sc.top() + 8.0 - 0.01 && tr.bottom() <= sc.bottom() - 8.0 + 0.01);
            assert!((tr.center().y - row.center().y).abs() < 0.01);
            assert!(tr.width() >= 150.0 && tr.width() <= 360.0);
            assert!(tr.height() >= MORE_TIP_PAD * 2.0 + lines.len() as f32 * MORE_TIP_LINE_H - 0.01);
            // 绘制指令：底卡 + 每行一条文字
            let ops = more_tip_ops(tr, lines);
            assert_eq!(ops.len(), 1 + lines.len());
            assert!(matches!(&ops[0], crate::win::OverlayOp::RoundRect { .. }));
            for (j, op) in ops[1..].iter().enumerate() {
                match op {
                    crate::win::OverlayOp::Text { rect, size, align, text, .. } => {
                        assert_eq!(*size, MORE_TIP_FONT);
                        assert_eq!(*align, 0);
                        assert_eq!(text, lines[j]);
                        assert!((rect[1] - (MORE_TIP_PAD + j as f32 * MORE_TIP_LINE_H)).abs() < 0.01);
                    }
                    _ => panic!("tip op should be text"),
                }
            }
        }
    }

    #[test]
    fn toast_duration_scales_with_text_length_and_clamps() {
        assert_eq!(toast_duration_ms(""), 2200);
        // 3 个字：2200 + 180 = 2380ms
        assert_eq!(toast_duration_ms("已复制"), 2380);
        // 20 个字：2200 + 1200 = 3400ms
        assert_eq!(toast_duration_ms(&"字".repeat(20)), 3400);
        // 超长夹在 5 秒
        assert_eq!(toast_duration_ms(&"字".repeat(80)), 5000);
    }

    #[test]
    fn toast_wraps_long_text_and_caps_at_three_lines() {
        // 短句单行：圆角卡片高 = 上下 9*2 + 行高 20
        let (lines, w, h) = toast_layout("已复制播放地址", toast_max_w(1280.0, true));
        assert_eq!(lines.len(), 1);
        assert_eq!(h, 38.0);
        assert!(w >= 96.0 && w <= 560.0);
        // 最大宽度按场景：播放画面 min(560, 宽-64)，页面 min(520, 宽-48)
        assert_eq!(toast_max_w(1280.0, true), 560.0);
        assert_eq!(toast_max_w(1280.0, false), 520.0);
        assert_eq!(toast_max_w(500.0, true), 436.0);
        assert_eq!(toast_max_w(500.0, false), 452.0);
        // 长句折成多行：宽不超过最大宽度，最多 3 行，末行以省略号结尾，高度随行数增加
        let long = "已切换到 MPV 引擎：未找到 libmpv-2.dll（自动下载为预留功能，暂未实现；请先手动放到 rustbox.exe 同目录）".repeat(3);
        let (lines, w, h) = toast_layout(&long, 560.0);
        assert_eq!(lines.len(), 3);
        assert!(w <= 560.0);
        assert!(h > 38.0, "多行高度随行数变化: {}", h);
        assert!(lines[2].ends_with('…'), "截断时末行以省略号结尾: {:?}", lines);
        // 两行文本的高度 = 18 + 2*20
        let two = "一".repeat(50);
        let (l2, w2, h2) = toast_layout(&two, 560.0);
        assert_eq!(l2.len(), 2);
        assert!(w2 <= 560.0);
        assert_eq!(h2, 58.0);
        // 显式换行也折行，但同样最多 3 行
        let multi = "第一行\n第二行\n第三行\n第四行";
        let (lm, _, _) = toast_layout(multi, 560.0);
        assert_eq!(lm.len(), 3);
        assert!(lm[2].ends_with('…'));
    }

    #[test]
    fn toast_sits_top_centered_in_player_and_below_topbar_on_pages() {
        let sc = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
        // 播放窗口模式：客户区（画面）顶部下方 16px，水平居中
        let win = toast_rect(sc, 200.0, 38.0, true, false);
        assert_eq!(win.top(), 16.0);
        assert_eq!(win.center().x, 640.0);
        // 全屏：顶部下方 18px
        let fs = toast_rect(sc, 200.0, 38.0, true, true);
        assert_eq!(fs.top(), 18.0);
        assert_eq!(fs.center().x, 640.0);
        // 非播放页面：顶栏（58px）下方 12px
        let page = toast_rect(sc, 200.0, 38.0, false, false);
        assert_eq!(page.top(), theme::TOP_H + 12.0);
        assert_eq!(page.center().x, 640.0);
        // 不遮挡底部控制条（窗口控制条高 104、全屏 84 起于底部）
        assert!(win.bottom() < 720.0 - 104.0);
        assert!(fs.bottom() < 720.0 - 84.0);
    }

    #[test]
    fn toast_anim_fades_slides_in_and_fades_out() {
        let total = 3000u64;
        let (a0, dy0) = toast_anim(0, total);
        assert_eq!(a0, 0.0);
        assert_eq!(dy0, -TOAST_SLIDE);
        let (amid, dym) = toast_anim(60, total);
        assert!((amid - 0.5).abs() < 0.02);
        assert!(dym < 0.0 && dym > -TOAST_SLIDE);
        let (a1, dy1) = toast_anim(TOAST_FADE_MS, total);
        assert!((a1 - 1.0).abs() < 0.001);
        assert_eq!(dy1, 0.0);
        // 中段保持全不透明
        let (asteady, dyst) = toast_anim(1500, total);
        assert_eq!(asteady, 1.0);
        assert_eq!(dyst, 0.0);
        // 退场 120ms 淡出
        let (aout, _) = toast_anim(total - 60, total);
        assert!((aout - 0.5).abs() < 0.02);
        let (aend, _) = toast_anim(total, total);
        assert_eq!(aend, 0.0);
    }

    #[test]
    fn toast_ops_uses_soft_card_with_status_dot_and_lines() {
        let (lines, w, h) = toast_layout("已投屏到 客厅电视", 560.0);
        let ops = toast_ops(&lines, w, h);
        assert_eq!(ops.len(), 2 + lines.len());
        match &ops[0] {
            crate::win::OverlayOp::RoundRect { rect, radius, fill, stroke } => {
                assert_eq!(*rect, [0.0, 0.0, w, h]);
                assert_eq!(*radius, 12.0);
                assert_eq!(*fill, Some((18, 22, 33)));
                assert_eq!(*stroke, Some(((69, 78, 95), 1.0)));
            }
            _ => panic!("first op should be RoundRect"),
        }
        // 左侧 7px 状态圆点（圆角矩形半径 = 一半 → 圆）
        match &ops[1] {
            crate::win::OverlayOp::RoundRect { rect, radius, fill, stroke } => {
                assert_eq!(*rect, [16.0, (h - 7.0) / 2.0, 7.0, 7.0]);
                assert_eq!(*radius, 3.5);
                assert_eq!(*fill, Some((255, 198, 64)));
                assert_eq!(*stroke, None);
            }
            _ => panic!("second op should be dot"),
        }
        // 文字：14px、亮色、左中对齐，位于圆点右侧
        match &ops[2] {
            crate::win::OverlayOp::Text { rect, text, size, rgb, align } => {
                assert_eq!(text, &lines[0]);
                assert_eq!(*size, 14.0);
                assert_eq!(*rgb, (234, 238, 246));
                assert_eq!(*align, 0);
                assert_eq!(rect[0], 16.0 + 7.0 + 9.0);
                assert_eq!(rect[1], (h - 20.0) / 2.0);
                assert_eq!(rect[2], w - rect[0] - 16.0);
                assert_eq!(rect[3], 20.0);
            }
            _ => panic!("third op should be Text"),
        }
    }

    #[test]
    fn mini_card_geom_sits_bottom_right_with_16x9_video() {
        // 1280×720：宽 400、视频 400×225、底部条 34，距右 / 下各 16px
        let sc = screen();
        let (card, video, foot) = mini_card_geom(sc);
        assert_eq!(card.width(), 400.0);
        assert_eq!(card.height(), 225.0 + 34.0);
        assert_eq!(card.right(), sc.right() - 16.0);
        assert_eq!(card.bottom(), sc.bottom() - 16.0);
        assert_eq!(video, Rect::from_min_size(card.min, Vec2::new(400.0, 225.0)));
        assert_eq!(foot.top(), video.bottom());
        assert_eq!(foot.bottom(), card.bottom());
        assert_eq!(foot.left(), card.left());
        // 窄窗口：宽缩到 屏宽 − 32，仍是 16:9 并留在屏内
        let narrow = Rect::from_min_size(Pos2::ZERO, Vec2::new(360.0, 640.0));
        let (c, v, f) = mini_card_geom(narrow);
        assert_eq!(c.width(), 360.0 - 32.0);
        assert!((v.height() - (c.width() * 9.0 / 16.0).round()).abs() < 0.01);
        assert_eq!(c.right(), narrow.right() - 16.0);
        assert_eq!(c.bottom(), narrow.bottom() - 16.0);
        assert!(c.left() >= narrow.left() && c.top() >= narrow.top());
        assert_eq!(f.bottom(), c.bottom());
    }

    #[test]
    fn mini_footer_buttons_sit_inside_and_leave_room_for_title() {
        let sc = screen();
        let (card, _video, foot) = mini_card_geom(sc);
        let (pause_b, full_b, close_b) = mini_foot_buttons(foot);
        // 三个按钮同一行、同在底部条内、互不重叠，靠右排列距右 10
        assert!(pause_b.right() < full_b.left() && full_b.right() < close_b.left());
        assert_eq!(close_b.right(), foot.right() - 10.0);
        for b in [pause_b, full_b, close_b] {
            assert!(b.left() >= foot.left() && b.right() <= foot.right());
            assert!(b.top() >= foot.top() && b.bottom() <= foot.bottom());
            assert_eq!(b.size(), Vec2::new(46.0, 26.0));
            assert_eq!(b.center().y, foot.center().y);
        }
        // 标题区从左侧 12 起、到最左按钮前留 8px，至少 40 宽
        let tw = mini_title_max_w(foot, pause_b);
        assert_eq!(tw, pause_b.left() - foot.left() - 20.0);
        assert!(tw > 150.0);
        assert!(foot.left() + 12.0 + tw + 8.0 <= pause_b.left() + 0.01);
        assert!(card.contains(foot.min) && card.contains(foot.center()));
        assert!((foot.right() - card.right()).abs() < 0.01 && (foot.bottom() - card.bottom()).abs() < 0.01);
        // 极窄时标题区不小于 40（防止压到按钮）
        let tiny_foot = Rect::from_min_size(Pos2::ZERO, Vec2::new(228.0, 34.0));
        let tiny_btn = Rect::from_min_size(Pos2::new(50.0, 4.0), Vec2::new(46.0, 26.0));
        assert_eq!(mini_title_max_w(tiny_foot, tiny_btn), 40.0);
    }

    #[test]
    fn cast_panel_metrics_single_action_row_and_one_status_line() {
        // v0.3.39 方案 A：动作栏 = 列表下方 14px、高 36；状态行在动作栏下方 10px；卡片高不随缺 ffmpeg 变化
        let (h0, list0, btn0, hint0) = cast_panel_metrics(0);
        assert_eq!(list0, 78.0);
        assert_eq!(btn0, 78.0 + 44.0 + 14.0);
        assert_eq!(hint0, btn0 + 36.0 + 10.0);
        assert_eq!(h0, 166.0 + 44.0);
        // 12px 状态行在卡片内、离底至少 12px
        assert!(hint0 + 16.0 <= h0 - 12.0);
        // 3 行 / 超过 6 行：按 min(rows, 6) × 44 增高，动作栏与状态行跟随下移
        let (h3, l3, b3, s3) = cast_panel_metrics(3);
        assert_eq!(
            (h3, l3, b3, s3),
            (166.0 + 132.0, 78.0, 78.0 + 132.0 + 14.0, 78.0 + 132.0 + 14.0 + 46.0)
        );
        let (h9, ..) = cast_panel_metrics(9);
        assert_eq!(h9, 166.0 + 6.0 * 44.0);
        // 旧版 201 + list_h（独立的兼容开关行 + 两行错误提示）并入动作栏后，面板矮 35px
        assert_eq!(h3, 201.0 + 132.0 - 35.0);
    }

    #[test]
    fn cast_row_status_shows_connecting_text_then_casting_pill() {
        // 选中并连接中：只显示纯文字「连接中…」，不用胶囊
        assert_eq!(cast_row_status(true, false, true), Some(("连接中…", false)));
        // 连上（已投屏）：显示胶囊「投屏中」
        assert_eq!(cast_row_status(true, true, false), Some(("投屏中", true)));
        // 已投屏时若又在忙（换集 / 重连下发中）：仍算已连接，保持胶囊
        assert_eq!(cast_row_status(true, true, true), Some(("投屏中", true)));
        // 已投屏行即使不在当前选中（例如重新打开面板后按最近排序）：仍显示胶囊
        assert_eq!(cast_row_status(false, true, false), Some(("投屏中", true)));
        // 选中但未在连接（例如上次连接失败留在选中态）：高亮仍在，但右侧无内容
        assert_eq!(cast_row_status(true, false, false), None);
        // 只是别的行在连接：未选中的行不显示任何右侧内容
        assert_eq!(cast_row_status(false, false, true), None);
        assert_eq!(cast_row_status(false, false, false), None);
    }

    #[test]
    fn cast_action_row_packs_buttons_from_right_edge() {
        // v0.3.40：兼容芯片固定左侧；「重新搜索」「断开投屏」都靠右，按实际显示的按钮从右往左排
        let card = Rect::from_min_size(Pos2::new(357.0, 189.0), Vec2::new(566.0, 342.0));
        let by = 457.0;
        // 空闲（无断开按钮）：只有重新搜索，占最右位（right − 20 − 104）
        let (chip, scan, dc) = cast_action_row(card, by, false);
        assert_eq!(chip, Rect::from_min_size(Pos2::new(377.0, by), Vec2::new(122.0, 36.0)));
        assert!(dc.is_none());
        assert_eq!(
            scan,
            Rect::from_min_size(Pos2::new(card.right() - 20.0 - 104.0, by), Vec2::new(104.0, 36.0))
        );
        assert_eq!(scan.right(), 923.0 - 20.0);
        // 投屏中：断开投屏最右，重新搜索在它左侧间隔 10（两者均贴动作栏同一行）
        let (chip2, scan2, dc2) = cast_action_row(card, by, true);
        let dc2 = dc2.expect("disconnect shown while casting");
        assert_eq!(chip2, chip);
        assert_eq!(dc2.right(), card.right() - 20.0);
        assert_eq!(dc2.size(), Vec2::new(104.0, 36.0));
        assert_eq!(dc2.top(), by);
        assert_eq!(scan2.right(), dc2.left() - 10.0);
        assert_eq!(scan2.size(), Vec2::new(104.0, 36.0));
        assert_eq!(scan2.top(), by);
        // 芯片与右侧按钮组不重叠，中间留白
        assert!(chip.right() + 40.0 < scan2.left());
    }

    #[test]
    fn cast_hint_is_one_short_line_with_three_states() {
        let (def, t0) = cast_hint(false, false);
        assert_eq!(def, "同一局域网 · 电视需能直接访问片源");
        assert_eq!(t0, CastHintTone::Faint);
        let (on, t1) = cast_hint(true, false);
        assert!(on.contains("本机转码中继") && on.contains("防火墙"));
        assert_eq!(t1, CastHintTone::Dim);
        let (warn, t2) = cast_hint(true, true);
        assert!(warn.contains("缺少转码组件 ffmpeg.exe"));
        assert_eq!(t2, CastHintTone::Warn);
        // 缺 ffmpeg 但未开兼容：仍是默认提示（开关置灰由芯片负责）
        assert_eq!(cast_hint(false, true), (def, t0));
        // 三种状态都是单行短句（≤ 52 字；中英混排在 12px 下仍远小于可用宽 518）
        for (s, _) in [cast_hint(false, false), cast_hint(true, false), cast_hint(true, true)] {
            assert!(s.chars().count() <= 52, "{s}");
            assert!(!s.contains('\n'));
        }
    }

    #[test]
    fn cast_hint_row_keeps_text_clear_of_inline_download_button() {
        // v0.3.41：缺 ffmpeg 时状态行右侧内联「下载 / 重试 / 取消」按钮靠卡片右缘（right − 20），
        // 与动作栏「重新搜索 / 断开投屏」同一基准线；无按钮时文字占满（宽 − 48）
        let card = Rect::from_min_size(Pos2::new(357.0, 189.0), Vec2::new(566.0, 342.0));
        // 真实面板里状态行顶距卡片底 28（cast_panel_metrics：h − hint_y = 28）
        let hy = card.bottom() - 28.0;
        let (w0, b0) = cast_hint_row(card, hy, false);
        assert_eq!(w0, 566.0 - 48.0);
        assert!(b0.is_none());
        let (w1, b1) = cast_hint_row(card, hy, true);
        let b = b1.expect("inline button shown");
        assert_eq!(b.right(), card.right() - 20.0);
        assert_eq!(b.size(), Vec2::new(84.0, 28.0));
        // 文字区在按钮左侧 10px 处截止，不压住按钮
        assert_eq!(w1, b.left() - 10.0 - (card.left() + 24.0));
        assert!(w1 > 300.0);
        // 12px 状态文案 + 下方 3px 进度条（hint_y+19..+22）都在卡片内，底部留白 ≥ 6
        assert!(b.bottom() <= card.bottom() - 8.0);
        assert!(hy + 22.0 <= card.bottom() - 6.0);
    }

    #[test]
    fn cast_card_geometry_matches_design_rows_and_alignment() {
        // v0.3.43：控制卡 452 宽（内容列 388 = 452 − 32×2）；有音量 342 高 / 无音量 216 高
        assert_eq!(cast_card_height(false), 216.0);
        assert_eq!(cast_card_height(true), 342.0);
        let card = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(CAST_CARD_W, cast_card_height(true)));
        let g = cast_card_geom(card, true);
        let left = card.left() + 32.0;
        let right = card.right() - 32.0;
        assert_eq!(right - left, 388.0);
        // 行自上而下：标题 32 / 播放组 80 / 进度条 150 / 时间 166 / 分隔线 212 / 音量标签 236 / 音量组 264
        assert_eq!(g.title, Pos2::new(left, card.top() + 32.0));
        assert_eq!(g.badge.right(), right);
        assert_eq!(g.badge.top(), card.top() + 32.0);
        assert_eq!(g.play_row[0].top(), card.top() + 80.0);
        assert_eq!(g.play_row[0].height(), 46.0);
        // 三格宽 118 / 124 / 118、间隔 14，整行左右对齐到内容列
        assert_eq!(g.play_row[0].left(), left);
        assert_eq!(g.play_row[2].right(), right);
        assert!((g.play_row[0].width() - 118.0).abs() < 0.01);
        assert!((g.play_row[1].width() - 124.0).abs() < 0.01);
        assert!((g.play_row[2].width() - 118.0).abs() < 0.01);
        assert!((g.play_row[1].left() - g.play_row[0].right() - 14.0).abs() < 0.01);
        assert!((g.play_row[2].left() - g.play_row[1].right() - 14.0).abs() < 0.01);
        // 进度条通栏、时间行通栏
        assert_eq!(g.bar.left(), left);
        assert_eq!(g.bar.right(), right);
        assert_eq!(g.bar.top(), card.top() + 150.0);
        assert_eq!(g.bar.height(), 6.0);
        assert_eq!(g.time_row.left(), left);
        assert_eq!(g.time_row.right(), right);
        assert_eq!(g.time_row.top(), card.top() + 166.0);
        // 分隔线在时间行下 28；音量标签行 + 音量按钮行与播放组同列同宽
        assert_eq!(g.sep_y, card.top() + 212.0);
        let vl = g.vol_label.unwrap();
        assert_eq!(vl.left(), left);
        assert_eq!(vl.right(), right);
        assert_eq!(vl.top(), card.top() + 236.0);
        let vr = g.vol_row.unwrap();
        for i in 0..3 {
            assert_eq!(vr[i], g.play_row[i].translate(Vec2::new(0.0, 184.0)));
        }
        assert_eq!(vr[0].bottom() + 32.0, card.bottom());
        // 进度条命中区覆盖轨道且不小于轨道
        assert!(g.bar_hit.contains(g.bar.left_top()) && g.bar_hit.contains(g.bar.right_bottom()));
        // 无音量：不画分隔线、音量行整体消失，卡片到时间行下 32 收底
        let card0 = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(CAST_CARD_W, cast_card_height(false)));
        let g0 = cast_card_geom(card0, false);
        assert!(g0.vol_label.is_none() && g0.vol_row.is_none());
        assert_eq!(g0.time_row.bottom() + 32.0, card0.bottom());
    }

    #[test]
    fn cast_card_sits_in_right_half_of_video_area() {
        // 1280×720 画面区：卡片落在右半区正中（x 中心 = 960），垂直居中
        let video = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
        let card = cast_card_rect(video, true);
        assert_eq!(card.width(), CAST_CARD_W);
        assert_eq!(card.height(), 342.0);
        assert!((card.center().x - 960.0).abs() < 0.01);
        assert!((card.center().y - 360.0).abs() < 0.01);
        assert!(card.left() > video.center().x);
        assert!(card.right() < video.right());
        // 窄窗口（900 宽）：卡片收窄但仍在右半区内
        let video_n = Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 600.0));
        let card_n = cast_card_rect(video_n, false);
        assert!(card_n.width() < CAST_CARD_W && card_n.width() >= 320.0);
        assert!(card_n.left() >= video_n.center().x);
        assert!(card_n.right() <= video_n.right());
        assert_eq!(card_n.height(), 216.0);
    }

    #[test]
    fn cast_badge_and_play_labels_cover_tv_states() {
        assert_eq!(cast_badge_label("PLAYING"), "播放中");
        assert_eq!(cast_badge_label("PAUSED_PLAYBACK"), "已暂停");
        assert_eq!(cast_badge_label("PAUSED_RECORDING"), "已暂停");
        assert_eq!(cast_badge_label("STOPPED"), "已停止");
        assert_eq!(cast_badge_label("TRANSITIONING"), "缓冲中");
        assert_eq!(cast_badge_label("NO_MEDIA_PRESENT"), "无媒体");
        // 未知 / 空状态按「投屏中」显示
        assert_eq!(cast_badge_label(""), "投屏中");
        assert_eq!(cast_badge_label("WEIRD"), "投屏中");
        let pal = theme::DARK_PAL;
        assert_eq!(cast_badge_color("PLAYING", &pal), pal.ok);
        assert_eq!(cast_badge_color("PAUSED_PLAYBACK", &pal), pal.accent_soft);
        assert_eq!(cast_badge_color("STOPPED", &pal), pal.warn);
        // 主按钮：暂停中 → 继续；停止 → 播放；播放中 / 未知 → 暂停
        assert_eq!(cast_play_btn_label("PAUSED_PLAYBACK"), "继续");
        assert_eq!(cast_play_btn_label("PAUSED_RECORDING"), "继续");
        assert_eq!(cast_play_btn_label("STOPPED"), "播放");
        assert_eq!(cast_play_btn_label("NO_MEDIA_PRESENT"), "播放");
        assert_eq!(cast_play_btn_label("PLAYING"), "暂停");
        assert_eq!(cast_play_btn_label(""), "暂停");
    }

    #[test]
    fn cast_volume_buttons_step_one_percent_and_clamp() {
        assert_eq!(CAST_VOL_STEP, 1);
        assert_eq!(cast_vol_step(50, 1), 51);
        assert_eq!(cast_vol_step(50, -1), 49);
        assert_eq!(cast_vol_step(0, 1), 1);
        assert_eq!(cast_vol_step(0, -1), 0);
        assert_eq!(cast_vol_step(100, -1), 99);
        assert_eq!(cast_vol_step(100, 1), 100);
    }

    #[test]
    fn cast_compat_tip_leads_with_plain_language_and_keeps_tech_detail() {
        let tip = cast_compat_tip(false);
        let plain = "旧设备投屏失败才打开这个选项";
        assert!(tip.starts_with(plain), "{tip}");
        assert!(tip.contains("\n\n"));
        assert!(tip.contains("HLS") && tip.contains("防盗链") && tip.contains("防火墙"));
        assert!(!tip.contains("ffmpeg.exe"));
        // 缺组件时追加组件说明
        let tip2 = cast_compat_tip(true);
        assert!(tip2.starts_with(plain));
        assert!(tip2.contains("转码组件 ffmpeg.exe"));
        assert!(tip2.len() > tip.len());
    }

    #[test]
    fn cast_overlay_disconnect_button_sits_below_hint_inside_video() {
        // 普通投屏：提示行 1 行（13.5 * 1.5 = 20.25），按钮在其下 12px、以信息列中线 cx 居中
        let hint_h = 13.5 * 1.5;
        let r = cast_disc_rect(320.0, 307.5 + 44.0 + hint_h);
        assert_eq!(r.width(), CAST_DISC_BTN_W);
        assert_eq!(r.height(), CAST_DISC_BTN_H);
        assert!((r.center().x - 320.0).abs() < 0.01);
        assert!((r.top() - (307.5 + 44.0 + hint_h + CAST_DISC_BTN_GAP)).abs() < 0.01);
        // 按钮里放得下 4 个 15px 汉字 + 两侧留白（与图上 136×42 一致）
        assert!(r.width() >= 4.0 * 15.0 + 30.0);
        // 普通投屏 1 行提示 / 老设备兼容最多 2 行提示（12.5 * 1.5 * 2 = 37.5）：
        // 窗口 1280×720（视频区 y 0..615）、最小窗口 960×600（约 0..495）、全屏 1920×1080（约 0..966）
        // 下按钮都在视频区内、不压提示行、留在左半区（不越过中间分隔线）
        for (vw, vh) in [(1280.0_f32, 615.0_f32), (960.0, 495.0), (1920.0, 966.0)] {
            let cx = vw * 0.25;
            let cy = vh / 2.0;
            for hint_h in [13.5 * 1.5, 12.5 * 1.5 * 2.0] {
                let r = cast_disc_rect(cx, cy + 44.0 + hint_h);
                assert!(r.top() >= cy + 44.0 + hint_h, "{vw}x{vh} 不应压到提示行: {r:?}");
                assert!(r.bottom() <= vh - 24.0, "{vw}x{vh} 按钮越出视频区: {r:?}");
                assert!(r.left() >= 0.0 && r.right() <= vw * 0.5, "按钮应留在左半区: {r:?}");
            }
        }
    }

    #[test]
    fn cast_overlay_hint_points_to_disconnect_button_and_panel_entry() {
        // 左侧已有「断开投屏」按钮后，提示行改说本机续播与面板入口，不再让用户去「投屏中」里找断开
        assert_eq!(CAST_DISC_LABEL, "断开投屏");
        assert!(CAST_HINT_NORMAL.contains("断开后本机接着播"));
        assert!(CAST_HINT_NORMAL.contains("「投屏中」") && CAST_HINT_NORMAL.contains("切换设备"));
        assert!(!CAST_HINT_NORMAL.contains("或断开"));
    }

    #[test]
    fn local_kind_reuses_vod_progress_with_four_buttons_and_source_size() {
        // v0.3.53：本地视频走点播那套进度 / 续播 / 拖动逻辑，但按钮没有「更多」与选集
        assert!(PlayerKind::Vod.is_vod());
        assert!(PlayerKind::Local.is_vod());
        assert!(!PlayerKind::Live.is_vod());
        let btns: Vec<PlayerBtn> = btn_list(PlayerKind::Local, 0, 0, 0)
            .into_iter()
            .map(|b| b.0)
            .collect();
        assert_eq!(
            btns,
            vec![
                PlayerBtn::PlayPause,
                PlayerBtn::Mini,
                PlayerBtn::Fullscreen,
                PlayerBtn::Cast
            ]
        );
        // 信息卡「来源」行：本地文件 · 大小；大小未知（0）只写「本地文件」
        let base = SourceCtx {
            ep_idx: 0,
            ep_total: 0,
            ep_name: "",
            site_name: "",
            via: "",
            parse_no: None,
            cast_name: None,
            live_ch: 0,
            live_total: 0,
            local_size: 5 * 1024 * 1024,
        };
        let rows = info_source_rows(PlayerKind::Local, &base);
        assert_eq!(rows, vec![("来源", "本地文件 · 5.0 MB".to_string())]);
        let rows = info_source_rows(PlayerKind::Local, &SourceCtx { local_size: 0, ..base });
        assert_eq!(rows, vec![("来源", "本地文件".to_string())]);
    }

    #[test]
    fn local_containers_pick_mpv_only_for_non_webview_formats() {
        // WebView2（Chromium）能播的容器：留在 WebView2
        assert!(!local_prefers_mpv("D:\\v\\a.mp4"));
        assert!(!local_prefers_mpv("D:\\v\\A.M4V"));
        assert!(!local_prefers_mpv("D:\\v\\b.mov"));
        assert!(!local_prefers_mpv("D:\\v\\c.webm"));
        // WebView2 播不了的常见本地容器：交给 mpv
        assert!(local_prefers_mpv("D:\\v\\d.mkv"));
        assert!(local_prefers_mpv("D:\\v\\e.avi"));
        assert!(local_prefers_mpv("D:\\v\\f.ts"));
        assert!(local_prefers_mpv("D:\\v\\g.rmvb"));
        assert!(local_prefers_mpv("D:\\v\\noext"));
    }
}
