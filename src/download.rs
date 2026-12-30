//! 点播视频下载（v0.3.54）：任务模型 + 后台下载引擎（直链 / HLS）+ 持久化。
//!
//! 设计要点：
//! - 与 GUI 解耦：`DownloadManager` 是应用级后台管理器（tokio 任务），GUI 只通过 snapshot / 控制方法驱动界面；
//!   退出播放界面、切页面都不影响已开始的下载。
//! - 下载目录与数据目录并行（`<数据目录的上级>/downloads`，数据目录是相对路径时为 `downloads`）。
//! - 任务表落在 `<数据目录>/downloads.json`（状态变化立即写 + 进度节流写，先写 .tmp 再替换）。
//! - 直链：HTTP 流式写 `.part`，`Range` 断点续传；HLS：抓 m3u8（可应用广告过滤）→ 最高码率变体 → 分片并发 4
//!   落盘（按分片序号续传）→ KEY / MAP 本地化 → ffmpeg 本地合并成 mp4（无 ffmpeg 时明文 TS 直接拼 .ts）。
//! - 重启后：上次未完成的任务变为「已暂停（等待空闲自动继续）」，等程序空闲（未在播放 / 投屏）一段时间或用户
//!   手动点继续 / 重试时再恢复，避免和播放抢资源。

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use serde::{Deserialize, Serialize};

/// 同时下载的任务数上限（其余排队）
pub const MAX_ACTIVE: usize = 2;
/// 单个 HLS 任务的分片并发数
pub const HLS_CONCURRENCY: usize = 4;
/// 进度落盘节流
const SAVE_EVERY: Duration = Duration::from_secs(2);
/// 重启后 / 播放结束后，程序空闲（未在播放、未投屏）多少秒才自动继续上次没下完的任务
pub const IDLE_AUTO_RESUME_SECS: u64 = 20;
/// 默认下载目录名（与数据目录并行）
pub const DOWNLOADS_DIR_NAME: &str = "downloads";
/// 下载临时目录（放在下载目录下的隐藏目录，本地页扫描会跳过 `.` 开头的目录）
pub const WORK_DIR_NAME: &str = ".dl_tmp";

const CTRL_NONE: u8 = 0;
const CTRL_PAUSE: u8 = 1;
const CTRL_CANCEL: u8 = 2;

// ───────────────────────────── 数据模型 ─────────────────────────────

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DlKind {
    /// 直链文件（mp4 / flv / mkv / ts …）
    Direct,
    /// HLS（m3u8）
    Hls,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DlState {
    Queued,
    Running,
    Paused,
    Merging,
    Done,
    Failed,
}

/// 一个下载任务（持久化到 downloads.json）。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Task {
    pub id: u64,
    /// 片名
    pub title: String,
    /// 集标签（多集剧为「第N集」，单集为空）
    #[serde(default)]
    pub ep_label: String,
    #[serde(default)]
    pub ep_idx: usize,
    #[serde(default)]
    pub ep_total: usize,
    /// 解析后的真实播放地址
    pub url: String,
    /// 剧集来源地址（与 ep_idx 组成去重键）
    #[serde(default)]
    pub raw_url: String,
    #[serde(default)]
    pub ua: String,
    #[serde(default)]
    pub referer: String,
    pub kind: DlKind,
    pub state: DlState,
    /// 重启后等待「空闲自动继续」（用户手动暂停的为 false）
    #[serde(default)]
    pub auto_resume: bool,
    /// 直链：总字节数（0 = 未知）与已下字节数；HLS：已下字节数仅用于显示
    #[serde(default)]
    pub total_bytes: u64,
    #[serde(default)]
    pub done_bytes: u64,
    /// HLS：总时长 / 已完成分片时长（毫秒），用于按分片进度算百分比
    #[serde(default)]
    pub total_ms: i64,
    #[serde(default)]
    pub done_ms: i64,
    /// 最终文件相对下载目录的路径（如 `剧名\剧名 第1集.mp4`）
    pub file_rel: String,
    #[serde(default)]
    pub error: String,
    /// 建任务时的广告过滤开关快照（HLS 下载据此跳过广告分片）
    #[serde(default)]
    pub ad_filter: bool,
    #[serde(default)]
    pub created_at: u64,
}

impl Task {
    pub fn display_name(&self) -> String {
        if self.ep_label.trim().is_empty() {
            self.title.clone()
        } else {
            format!("{} {}", self.title, self.ep_label)
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self.state, DlState::Queued | DlState::Running | DlState::Merging)
    }

    /// 百分比（0..=100）：直链按字节、HLS 按分片时长；总量未知返回 None
    pub fn percent(&self) -> Option<u8> {
        if self.state == DlState::Done {
            return Some(100);
        }
        match self.kind {
            DlKind::Direct => {
                if self.total_bytes > 0 {
                    Some(((self.done_bytes.min(self.total_bytes) * 100) / self.total_bytes) as u8)
                } else {
                    None
                }
            }
            DlKind::Hls => {
                if self.total_ms > 0 {
                    Some(((self.done_ms.clamp(0, self.total_ms) * 100) / self.total_ms) as u8)
                } else {
                    None
                }
            }
        }
    }

    /// 进度条填充比例（0..=1）
    pub fn fraction(&self) -> f32 {
        if self.state == DlState::Done {
            return 1.0;
        }
        let f = match self.kind {
            DlKind::Direct => {
                if self.total_bytes > 0 {
                    self.done_bytes as f32 / self.total_bytes as f32
                } else {
                    0.0
                }
            }
            DlKind::Hls => {
                if self.total_ms > 0 {
                    self.done_ms as f32 / self.total_ms as f32
                } else {
                    0.0
                }
            }
        };
        f.clamp(0.0, 1.0)
    }
}

/// GUI 快照：任务 + 实时速度
#[derive(Clone, Debug)]
pub struct TaskView {
    pub task: Task,
    pub speed_bps: u64,
}

/// 建任务参数
#[derive(Clone, Debug)]
pub struct DlSpec {
    pub title: String,
    pub ep_label: String,
    pub ep_idx: usize,
    pub ep_total: usize,
    pub url: String,
    pub raw_url: String,
    pub ua: String,
    pub referer: String,
    pub ad_filter: bool,
}

/// 播放器「更多」菜单 / 去重查询用的任务摘要
#[derive(Clone, Debug, PartialEq)]
pub struct DlHint {
    pub id: u64,
    pub state: DlState,
    pub pct: Option<u8>,
    pub auto_resume: bool,
}

impl DlHint {
    /// 菜单项右侧的简短状态文字
    pub fn label(&self) -> String {
        match self.state {
            DlState::Running | DlState::Merging => self
                .pct
                .map(|p| format!("{}%", p))
                .unwrap_or_else(|| "下载中".to_string()),
            DlState::Queued => "排队中".to_string(),
            DlState::Paused => "已暂停".to_string(),
            DlState::Failed => "失败".to_string(),
            DlState::Done => "已完成".to_string(),
        }
    }
}

pub enum AddOutcome {
    Created(Task),
    Existing(Task),
}

// ───────────────────────────── 纯逻辑辅助（便于单测） ─────────────────────────────

/// 下载目录：与数据目录并行。
/// `data` → `downloads`；`D:\RustBox\data` → `D:\RustBox\downloads`。
pub fn downloads_dir(data_dir: &Path) -> PathBuf {
    match data_dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.join(DOWNLOADS_DIR_NAME),
        _ => PathBuf::from(DOWNLOADS_DIR_NAME),
    }
}

/// 把（可能相对的）路径按当前工作目录补成绝对路径（v0.3.55）。
/// 相对路径的下载目录会传给带 `current_dir` 的外部进程（ffmpeg），
/// 子进程会按自己的新工作目录解析相对输出路径导致找不到文件，所以下载目录与任务表一律用绝对路径。
pub fn abs_path(p: &Path) -> PathBuf {
    if p.is_absolute() {
        return p.to_path_buf();
    }
    match std::env::current_dir() {
        Ok(cwd) => cwd.join(p),
        Err(_) => p.to_path_buf(),
    }
}

/// 清理文件名里的 Windows 非法字符（`<>:"/\|?*` 与控制字符），折叠空白、去尾部点 / 空格，限长 60 字符。
pub fn sanitize_name(s: &str) -> String {
    let mut out = String::new();
    let mut n = 0usize;
    for ch in s.trim().chars() {
        let bad = ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*');
        out.push(if bad { ' ' } else { ch });
        if !bad && !ch.is_whitespace() {
            n += 1;
            if n >= 60 {
                break;
            }
        }
    }
    let t: String = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = t.trim_end_matches(['.', ' ']).trim().to_string();
    if t.is_empty() {
        "未命名".to_string()
    } else {
        t
    }
}

/// 最终文件相对路径：多集剧 `剧名\剧名 第N集.ext`；单集电影 `片名.ext`。
pub fn final_rel(title: &str, ep_idx: usize, ep_total: usize, ext: &str) -> String {
    let base = sanitize_name(title);
    if ep_total > 1 {
        format!("{}\\{} 第{}集.{}", base, base, ep_idx + 1, ext)
    } else {
        format!("{}.{}", base, ext)
    }
}

/// 目标路径重名（磁盘上已存在或其它任务已占用）时在扩展名前加 ` (2)`、` (3)`…
pub fn dedupe_rel(dir: &Path, taken_rel: &[String], rel: &str) -> String {
    let taken = |r: &str| dir.join(r).exists() || taken_rel.iter().any(|e| e.eq_ignore_ascii_case(r));
    if !taken(rel) {
        return rel.to_string();
    }
    let (d, f) = match rel.rfind('\\') {
        Some(i) => (&rel[..=i], &rel[i + 1..]),
        None => ("", rel),
    };
    let (stem, ext) = match f.rfind('.') {
        Some(i) => (&f[..i], &f[i..]),
        None => (f, ""),
    };
    for n in 2..10_000u32 {
        let cand = format!("{}{} ({}){}", d, stem, n, ext);
        if !taken(&cand) {
            return cand;
        }
    }
    rel.to_string()
}

/// 把相对路径里的扩展名换成 `ext`（用于 HLS 无 ffmpeg 时 mp4 → ts）
pub fn replace_ext(rel: &str, ext: &str) -> String {
    match rel.rfind('.') {
        Some(i) if !rel[i..].contains('\\') => format!("{}.{}", &rel[..i], ext),
        _ => format!("{}.{}", rel, ext),
    }
}

/// URL 路径是否看起来像 m3u8
pub fn looks_like_m3u8_url(url: &str) -> bool {
    let u = url.split('#').next().unwrap_or(url);
    let path = u.split('?').next().unwrap_or(u).to_ascii_lowercase();
    path.ends_with(".m3u8")
}

/// 去重键：剧集来源地址 + 集号（raw_url 为空时退回播放地址）
pub fn task_key(raw_url: &str, ep_idx: usize, url: &str) -> String {
    let r = if raw_url.trim().is_empty() {
        url.trim()
    } else {
        raw_url.trim()
    };
    format!("{}|{}", r, ep_idx)
}

/// master 播放列表里挑**最高码率**变体（按 BANDWIDTH；不是 master 时返回 None）。
pub fn pick_best_variant(text: &str, base_url: &str) -> Option<String> {
    let mut best: Option<(u64, String)> = None;
    let mut lines = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty());
    while let Some(l) = lines.next() {
        if let Some(rest) = l.strip_prefix("#EXT-X-STREAM-INF:") {
            let bw = rest
                .split(',')
                .find_map(|kv| {
                    let kv = kv.trim();
                    let (k, v) = kv.split_once('=')?;
                    if k.trim().eq_ignore_ascii_case("BANDWIDTH") {
                        v.trim().parse::<u64>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            if let Some(uri) = lines.by_ref().find(|x| !x.starts_with('#')) {
                let abs = crate::castrelay::resolve_url(base_url, uri);
                if best.as_ref().map(|(b, _)| bw > *b).unwrap_or(true) {
                    best = Some((bw, abs));
                }
            }
        }
    }
    best.map(|(_, u)| u)
}

/// 字节速度文案（B/s → KB/s → MB/s）
pub fn fmt_speed(bps: u64) -> String {
    if bps == 0 {
        return String::new();
    }
    const KB: f64 = 1024.0;
    let b = bps as f64;
    if b < KB {
        format!("{} B/s", bps)
    } else if b < KB * KB {
        format!("{:.0} KB/s", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB/s", b / (KB * KB))
    } else {
        format!("{:.2} MB/s", b / (KB * KB * KB))
    }
}

/// 剩余时间文案（「约 5 分钟」）
pub fn fmt_eta(secs: u64) -> String {
    if secs < 60 {
        format!("约 {} 秒", secs.max(1))
    } else if secs < 3600 {
        format!("约 {} 分钟", (secs + 30) / 60)
    } else {
        format!("约 {} 小时 {} 分", secs / 3600, (secs % 3600) / 60)
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn attr_uri(tag: &str) -> Option<String> {
    let i = tag.find("URI=\"")?;
    let rest = &tag[i + 5..];
    let j = rest.find('"')?;
    Some(rest[..j].to_string())
}

fn state_rank(s: DlState) -> u8 {
    match s {
        DlState::Running => 0,
        DlState::Merging => 1,
        DlState::Queued => 2,
        DlState::Paused => 3,
        DlState::Failed => 4,
        DlState::Done => 5,
    }
}

// ───────────────────────────── HLS 下载计划（持久化到任务临时目录） ─────────────────────────────

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct PlanSeg {
    dur_ms: i64,
    url: String,
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Plan {
    total_ms: i64,
    segs: Vec<PlanSeg>,
    /// `#EXT-X-KEY` / `#EXT-X-MAP` 的绝对 URI → 本地文件名
    #[serde(default)]
    keys: Vec<(String, String)>,
    #[serde(default)]
    maps: Vec<(String, String)>,
    #[serde(default)]
    header_tags: Vec<String>,
    /// 全部为明文 TS 分片（无加密 KEY、无 EXT-X-MAP）：没有 ffmpeg 时可直接拼接成 .ts
    #[serde(default)]
    plain: bool,
}

fn scan_tags(tags: &[String], keys: &mut Vec<(String, String)>, maps: &mut Vec<(String, String)>, plain: &mut bool) {
    for t in tags {
        if t.starts_with("#EXT-X-KEY") {
            if t.contains("METHOD=NONE") {
                continue;
            }
            *plain = false;
            if let Some(uri) = attr_uri(t) {
                if !keys.iter().any(|(u, _)| u == &uri) {
                    let n = format!("key_{}.bin", keys.len());
                    keys.push((uri, n));
                }
            }
        } else if t.starts_with("#EXT-X-MAP") {
            *plain = false;
            if let Some(uri) = attr_uri(t) {
                if !maps.iter().any(|(u, _)| u == &uri) {
                    let n = format!("map_{}.mp4", maps.len());
                    maps.push((uri, n));
                }
            }
        }
    }
}

fn tag_has_drm(tags: &[String]) -> bool {
    tags.iter().any(|t| {
        t.starts_with("#EXT-X-KEY")
            && (t.contains("SAMPLE-AES") || (t.contains("KEYFORMAT=") && !t.contains("KEYFORMAT=\"identity\"")))
    })
}

fn rewrite_uri_to_local(tag: &str, plan: &Plan) -> String {
    let Some(i) = tag.find("URI=\"") else {
        return tag.to_string();
    };
    let start = i + 5;
    let Some(j) = tag[start..].find('"') else {
        return tag.to_string();
    };
    let end = start + j;
    let uri = &tag[start..end];
    let loc = plan
        .keys
        .iter()
        .find(|(u, _)| u == uri)
        .map(|(_, n)| n.as_str())
        .or_else(|| plan.maps.iter().find(|(u, _)| u == uri).map(|(_, n)| n.as_str()))
        .unwrap_or(uri);
    format!("{}{}{}", &tag[..start], loc, &tag[end..])
}

/// HLS 分片本地扩展名：TS 分片 `.ts`、fMP4 分片 `.m4s`。
/// ffmpeg 的 HLS 解复用器按扩展名白名单校验分片文件（`.bin` 会被拒绝：
/// `URL ... is not in allowed_segment_extensions`），所以分片不能随便用 `.bin`。
fn seg_ext(plan: &Plan) -> &'static str {
    if plan.maps.is_empty() {
        "ts"
    } else {
        "m4s"
    }
}

/// 分片本地文件名（`seg_00000.ts` / `seg_00000.m4s`）
fn seg_file_name(idx: usize, plan: &Plan) -> String {
    format!("seg_{:05}.{}", idx, seg_ext(plan))
}

/// 生成交给 ffmpeg 的本地播放列表：分片 / 密钥 / init 段全部指向任务临时目录里的本地文件。
pub fn build_local_playlist(plan: &Plan) -> String {
    let mut out = String::from("#EXTM3U\n");
    for tag in &plan.header_tags {
        let t = rewrite_uri_to_local(tag, plan);
        if t.starts_with("#EXT-X-MEDIA-SEQUENCE")
            || t.starts_with("#EXT-X-ENDLIST")
            || t.trim() == "#EXTM3U"
        {
            continue;
        }
        out.push_str(&t);
        out.push('\n');
    }
    for (i, seg) in plan.segs.iter().enumerate() {
        for tag in &seg.tags {
            out.push_str(&rewrite_uri_to_local(tag, plan));
            out.push('\n');
        }
        out.push_str(&seg_file_name(i, plan));
        out.push('\n');
    }
    out.push_str("#EXT-X-ENDLIST\n");
    out
}

// ───────────────────────────── 管理器 ─────────────────────────────

#[derive(Serialize, Deserialize, Default)]
struct Persisted {
    #[serde(default)]
    next_id: u64,
    #[serde(default)]
    tasks: Vec<Task>,
}

struct Rate {
    last_bytes: u64,
    at: Instant,
    speed: u64,
}

struct Inner {
    tasks: Vec<Task>,
    next_id: u64,
    ctrl: HashMap<u64, Arc<AtomicU8>>,
    rates: HashMap<u64, Rate>,
}

struct Shared {
    inner: Mutex<Inner>,
    dir: PathBuf,
    state_path: PathBuf,
    rt: tokio::runtime::Handle,
    http: reqwest::Client,
    last_save: Mutex<Instant>,
    /// 串行化 downloads.json 的「快照 → 写 .tmp → 替换」（v0.3.63）：
    /// 两个任务同时收尾时，后完成的状态不能被先开始但更慢的旧快照覆盖回 Running。
    save_lock: Mutex<()>,
}

/// 应用级下载管理器（克隆代价很低，内部共享）。
#[derive(Clone)]
pub struct DownloadManager {
    sh: Arc<Shared>,
}

impl DownloadManager {
    pub fn new(rt: tokio::runtime::Handle, data_dir: &Path) -> Self {
        let dir = abs_path(&downloads_dir(data_dir));
        let state_path = abs_path(&data_dir.join("downloads.json"));
        let http = reqwest::Client::builder()
            .user_agent(crate::util::DEFAULT_UA)
            .connect_timeout(Duration::from_secs(15))
            .pool_max_idle_per_host(8)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let mut p: Persisted = std::fs::read_to_string(&state_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let max_id = p.tasks.iter().map(|t| t.id).max().unwrap_or(0);
        if p.next_id <= max_id {
            p.next_id = max_id + 1;
        }
        // 上次运行中被打断的任务：先置为「已暂停 · 等待空闲自动继续」（v0.3.54）
        for t in p.tasks.iter_mut() {
            if matches!(t.state, DlState::Queued | DlState::Running | DlState::Merging) {
                t.state = DlState::Paused;
                t.auto_resume = true;
            }
        }
        Self {
            sh: Arc::new(Shared {
                inner: Mutex::new(Inner {
                    tasks: p.tasks,
                    next_id: p.next_id,
                    ctrl: HashMap::new(),
                    rates: HashMap::new(),
                }),
                dir,
                state_path,
                rt,
                http,
                last_save: Mutex::new(Instant::now()),
                save_lock: Mutex::new(()),
            }),
        }
    }

    /// 下载目录（与数据目录并行）
    pub fn dir(&self) -> &Path {
        &self.sh.dir
    }

    pub fn snapshot(&self) -> Vec<TaskView> {
        let mut v: Vec<TaskView> = {
            let g = self.sh.inner.lock().unwrap();
            g.tasks
                .iter()
                .map(|t| TaskView {
                    speed_bps: if t.state == DlState::Running {
                        g.rates.get(&t.id).map(|r| r.speed).unwrap_or(0)
                    } else {
                        0
                    },
                    task: t.clone(),
                })
                .collect()
        };
        v.sort_by(|a, b| {
            state_rank(a.task.state)
                .cmp(&state_rank(b.task.state))
                .then(b.task.id.cmp(&a.task.id))
        });
        v
    }

    /// 进行中（下载中 / 排队 / 合并中）的任务数
    pub fn active_count(&self) -> usize {
        let g = self.sh.inner.lock().unwrap();
        g.tasks.iter().filter(|t| t.is_active()).count()
    }

    pub fn any_active(&self) -> bool {
        let g = self.sh.inner.lock().unwrap();
        g.tasks.iter().any(|t| matches!(t.state, DlState::Running | DlState::Merging))
    }

    /// 是否有「等待空闲自动继续」的重启前任务
    pub fn has_auto_waiting(&self) -> bool {
        let g = self.sh.inner.lock().unwrap();
        g.tasks.iter().any(|t| t.state == DlState::Paused && t.auto_resume)
    }

    /// 某个任务（按剧集来源地址 + 集号）当前状态
    pub fn hint(&self, raw_url: &str, ep_idx: usize, url: &str) -> Option<DlHint> {
        let key = task_key(raw_url, ep_idx, url);
        let g = self.sh.inner.lock().unwrap();
        let t = g
            .tasks
            .iter()
            .rev()
            .find(|t| task_key(&t.raw_url, t.ep_idx, &t.url) == key && t.state != DlState::Done)
            .or_else(|| g.tasks.iter().rev().find(|t| task_key(&t.raw_url, t.ep_idx, &t.url) == key))?;
        Some(DlHint {
            id: t.id,
            state: t.state,
            pct: t.percent(),
            auto_resume: t.auto_resume,
        })
    }

    /// 新建任务（同一条目同一集已存在则不重复建，返回已有任务）
    pub fn add(&self, spec: DlSpec) -> AddOutcome {
        let mut g = self.sh.inner.lock().unwrap();
        let key = task_key(&spec.raw_url, spec.ep_idx, &spec.url);
        if let Some(t) = g
            .tasks
            .iter()
            .rev()
            .find(|t| task_key(&t.raw_url, t.ep_idx, &t.url) == key && t.state != DlState::Done)
            .or_else(|| g.tasks.iter().rev().find(|t| task_key(&t.raw_url, t.ep_idx, &t.url) == key))
        {
            return AddOutcome::Existing(t.clone());
        }
        let id = g.next_id;
        g.next_id += 1;
        let taken: Vec<String> = g.tasks.iter().map(|t| t.file_rel.clone()).collect();
        let rel = dedupe_rel(&self.sh.dir, &taken, &final_rel(&spec.title, spec.ep_idx, spec.ep_total, "mp4"));
        let kind = if looks_like_m3u8_url(&spec.url) {
            DlKind::Hls
        } else {
            DlKind::Direct
        };
        let task = Task {
            id,
            title: spec.title,
            ep_label: spec.ep_label,
            ep_idx: spec.ep_idx,
            ep_total: spec.ep_total,
            url: spec.url,
            raw_url: spec.raw_url,
            ua: spec.ua,
            referer: spec.referer,
            kind,
            state: DlState::Queued,
            auto_resume: false,
            total_bytes: 0,
            done_bytes: 0,
            total_ms: 0,
            done_ms: 0,
            file_rel: rel,
            error: String::new(),
            ad_filter: spec.ad_filter,
            created_at: now_secs(),
        };
        g.tasks.push(task.clone());
        drop(g);
        self.persist();
        self.schedule();
        AddOutcome::Created(task)
    }

    /// 暂停任务（运行中的由下载任务收尾时置为已暂停；排队中的直接置为已暂停）
    pub fn pause(&self, id: u64) {
        {
            let mut g = self.sh.inner.lock().unwrap();
            if let Some(c) = g.ctrl.get(&id) {
                c.store(CTRL_PAUSE, Ordering::SeqCst);
            } else if let Some(t) = g.tasks.iter_mut().find(|t| t.id == id) {
                if t.is_active() {
                    t.state = DlState::Paused;
                    t.auto_resume = false;
                }
            }
        }
        self.persist();
    }

    /// 继续 / 重试任务
    pub fn resume(&self, id: u64) {
        {
            let mut g = self.sh.inner.lock().unwrap();
            let ctrl = g.ctrl.get(&id).cloned();
            if let Some(t) = g.tasks.iter_mut().find(|t| t.id == id) {
                if matches!(t.state, DlState::Paused | DlState::Failed) {
                    t.error.clear();
                    t.auto_resume = false;
                    if let Some(c) = ctrl {
                        c.store(CTRL_NONE, Ordering::SeqCst);
                        t.state = DlState::Running;
                    } else {
                        t.state = DlState::Queued;
                    }
                }
            }
        }
        self.persist();
        self.schedule();
    }

    pub fn pause_all(&self) {
        let ids: Vec<u64> = {
            let g = self.sh.inner.lock().unwrap();
            g.tasks.iter().filter(|t| t.is_active()).map(|t| t.id).collect()
        };
        for id in ids {
            self.pause(id);
        }
    }

    pub fn resume_all(&self) {
        {
            let mut g = self.sh.inner.lock().unwrap();
            for t in g.tasks.iter_mut() {
                if matches!(t.state, DlState::Paused | DlState::Failed) {
                    t.error.clear();
                    t.auto_resume = false;
                    t.state = DlState::Queued;
                }
            }
        }
        self.persist();
        self.schedule();
    }

    /// 程序空闲时自动继续「重启前未完成」的任务（只动 auto_resume 的）
    pub fn auto_resume_waiting(&self) {
        {
            let mut g = self.sh.inner.lock().unwrap();
            for t in g.tasks.iter_mut() {
                if t.state == DlState::Paused && t.auto_resume {
                    t.auto_resume = false;
                    t.state = DlState::Queued;
                }
            }
        }
        self.persist();
        self.schedule();
    }

    /// 清除已完成记录（只清记录，不删磁盘上的视频文件）
    pub fn clear_done(&self) {
        {
            let mut g = self.sh.inner.lock().unwrap();
            g.tasks.retain(|t| t.state != DlState::Done);
        }
        self.persist();
    }

    /// 删除任务：未完成的取消下载并清理临时文件；已完成的只移除记录（视频文件保留）。
    pub fn remove(&self, id: u64) {
        let cleanup_now = {
            let mut g = self.sh.inner.lock().unwrap();
            let Some(pos) = g.tasks.iter().position(|t| t.id == id) else {
                return;
            };
            let t = g.tasks.remove(pos);
            g.rates.remove(&id);
            if let Some(c) = g.ctrl.remove(&id) {
                c.store(CTRL_CANCEL, Ordering::SeqCst);
                None // 下载任务收尾时清临时文件
            } else if t.state != DlState::Done {
                Some(t)
            } else {
                None
            }
        };
        if let Some(t) = cleanup_now {
            self.cleanup_task_files(&t);
        }
        self.persist();
        self.schedule();
    }

    /// 立即落盘一次（应用退出前调用）
    pub fn flush(&self) {
        self.persist();
    }

    pub fn state_path(&self) -> &Path {
        &self.sh.state_path
    }

    fn persist(&self) {
        let _one_writer = self.sh.save_lock.lock().unwrap();
        let (next_id, tasks) = {
            let g = self.sh.inner.lock().unwrap();
            (g.next_id, g.tasks.clone())
        };
        let p = Persisted { next_id, tasks };
        let Ok(s) = serde_json::to_string_pretty(&p) else {
            return;
        };
        if let Some(d) = self.sh.state_path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let tmp = self.sh.state_path.with_extension("json.tmp");
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(&tmp, &self.sh.state_path);
            *self.sh.last_save.lock().unwrap() = Instant::now();
        }
    }

    fn cleanup_task_files(&self, task: &Task) {
        let _ = std::fs::remove_dir_all(self.sh.dir.join(WORK_DIR_NAME).join(task.id.to_string()));
        let dest = self.sh.dir.join(&task.file_rel);
        let _ = std::fs::remove_file(part_path(&dest));
    }

    fn schedule(&self) {
        loop {
            let pick: Option<(Task, Arc<AtomicU8>)> = {
                let mut g = self.sh.inner.lock().unwrap();
                let active = g
                    .tasks
                    .iter()
                    .filter(|t| matches!(t.state, DlState::Running | DlState::Merging))
                    .count();
                if active >= MAX_ACTIVE {
                    None
                } else {
                    let pos = g
                        .tasks
                        .iter()
                        .position(|t| t.state == DlState::Queued && !g.ctrl.contains_key(&t.id));
                    pos.map(|i| {
                        let id = g.tasks[i].id;
                        g.tasks[i].state = DlState::Running;
                        g.tasks[i].error.clear();
                        let c = Arc::new(AtomicU8::new(CTRL_NONE));
                        g.ctrl.insert(id, c.clone());
                        (g.tasks[i].clone(), c)
                    })
                }
            };
            let Some((task, ctrl)) = pick else { break };
            let mgr = self.clone();
            self.sh.rt.spawn(async move {
                run_task(mgr, task, ctrl).await;
            });
        }
    }

    /// 更新进度（字节数 / 总大小 / 分片时长），顺带算速度并按节流写盘
    fn update_progress(
        &self,
        id: u64,
        done_bytes: Option<u64>,
        total_bytes: Option<u64>,
        done_ms: Option<i64>,
        total_ms: Option<i64>,
        force: bool,
    ) {
        {
            let mut g = self.sh.inner.lock().unwrap();
            let inner = &mut *g;
            let Some(t) = inner.tasks.iter_mut().find(|t| t.id == id) else {
                return;
            };
            if let Some(v) = total_bytes {
                t.total_bytes = v;
            }
            if let Some(v) = total_ms {
                t.total_ms = v;
            }
            if let Some(v) = done_ms {
                t.done_ms = v;
            }
            if let Some(v) = done_bytes {
                t.done_bytes = v;
            }
            let bytes = t.done_bytes;
            let now = Instant::now();
            let r = inner.rates.entry(id).or_insert(Rate {
                last_bytes: bytes,
                at: now,
                speed: 0,
            });
            let dt = now.duration_since(r.at).as_secs_f64();
            if dt >= 0.2 {
                let db = bytes.saturating_sub(r.last_bytes);
                let inst = (db as f64 / dt) as u64;
                r.speed = if r.speed == 0 {
                    inst
                } else {
                    (r.speed * 2 + inst) / 3
                };
                r.last_bytes = bytes;
                r.at = now;
            }
        }
        let due = self.sh.last_save.lock().unwrap().elapsed() >= SAVE_EVERY;
        if force || due {
            self.persist();
        }
    }
}

fn part_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_os_string();
    s.push(".part");
    PathBuf::from(s)
}

fn replace_file(src: &Path, dest: &Path) -> std::io::Result<()> {
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p)?;
    }
    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(src, dest)
}

fn apply_headers(rb: reqwest::RequestBuilder, task: &Task) -> reqwest::RequestBuilder {
    let mut rb = rb;
    if !task.ua.trim().is_empty() {
        rb = rb.header(reqwest::header::USER_AGENT, task.ua.trim());
    }
    if !task.referer.trim().is_empty() {
        rb = rb.header(reqwest::header::REFERER, task.referer.trim());
    }
    rb
}

// ───────────────────────────── 下载任务 ─────────────────────────────

enum DlErr {
    Stopped,
    Msg(String),
}

enum RunEnd {
    Done {
        file_rel: String,
        total_bytes: u64,
        total_ms: i64,
        done_ms: i64,
    },
    SwitchHls,
    Stopped,
    Failed(String),
}

async fn run_task(m: DownloadManager, mut task: Task, ctrl: Arc<AtomicU8>) {
    loop {
        if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
            if !settle_stop(&m, &task, &ctrl).await {
                return;
            }
        }
        // 标记为下载中（恢复续传时可能刚从 Queued 回来）
        {
            let mut g = m.sh.inner.lock().unwrap();
            match g.tasks.iter_mut().find(|t| t.id == task.id) {
                Some(t) => t.state = DlState::Running,
                None => return,
            }
        }
        m.persist();
        let end = match task.kind {
            DlKind::Direct => run_direct(&m, &task, &ctrl).await,
            DlKind::Hls => run_hls(&m, &task, &ctrl).await,
        };
        match end {
            RunEnd::Done {
                file_rel,
                total_bytes,
                total_ms,
                done_ms,
            } => {
                {
                    let mut g = m.sh.inner.lock().unwrap();
                    g.ctrl.remove(&task.id);
                    g.rates.remove(&task.id);
                    if let Some(t) = g.tasks.iter_mut().find(|t| t.id == task.id) {
                        t.state = DlState::Done;
                        t.file_rel = file_rel;
                        if total_bytes > 0 {
                            t.done_bytes = total_bytes;
                            t.total_bytes = t.total_bytes.max(total_bytes);
                        }
                        if total_ms > 0 {
                            t.total_ms = total_ms;
                            t.done_ms = done_ms.max(total_ms);
                        }
                        t.error.clear();
                        t.auto_resume = false;
                    }
                }
                m.persist();
                m.schedule();
                return;
            }
            RunEnd::SwitchHls => {
                {
                    let mut g = m.sh.inner.lock().unwrap();
                    if let Some(t) = g.tasks.iter_mut().find(|t| t.id == task.id) {
                        t.kind = DlKind::Hls;
                    }
                }
                task.kind = DlKind::Hls;
                m.persist();
                continue;
            }
            RunEnd::Stopped => {
                if !settle_stop(&m, &task, &ctrl).await {
                    return;
                }
                continue;
            }
            RunEnd::Failed(msg) => {
                if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
                    if !settle_stop(&m, &task, &ctrl).await {
                        return;
                    }
                    continue;
                }
                {
                    let mut g = m.sh.inner.lock().unwrap();
                    g.ctrl.remove(&task.id);
                    g.rates.remove(&task.id);
                    if let Some(t) = g.tasks.iter_mut().find(|t| t.id == task.id) {
                        t.state = DlState::Failed;
                        t.error = msg;
                        t.auto_resume = false;
                    }
                }
                m.persist();
                m.schedule();
                return;
            }
        }
    }
}

/// 下载循环因暂停 / 取消标志退出后的收尾。返回 true = 期间已被「继续」（接着跑），false = 已停止。
async fn settle_stop(m: &DownloadManager, task: &Task, ctrl: &Arc<AtomicU8>) -> bool {
    let mut cleanup = false;
    let mut resume = false;
    {
        let mut g = m.sh.inner.lock().unwrap();
        let flag = ctrl.load(Ordering::SeqCst);
        let present = g.tasks.iter().any(|t| t.id == task.id);
        if !present || flag == CTRL_CANCEL {
            g.ctrl.remove(&task.id);
            g.rates.remove(&task.id);
            cleanup = true;
        } else if flag == CTRL_NONE {
            if let Some(t) = g.tasks.iter_mut().find(|t| t.id == task.id) {
                t.state = DlState::Running;
            }
            resume = true;
        } else {
            if let Some(t) = g.tasks.iter_mut().find(|t| t.id == task.id) {
                t.state = DlState::Paused;
                t.auto_resume = false;
            }
            g.ctrl.remove(&task.id);
            g.rates.remove(&task.id);
        }
    }
    if cleanup {
        m.cleanup_task_files(task);
        return false;
    }
    if resume {
        return true;
    }
    m.persist();
    m.schedule();
    false
}

// ───────────────────────────── 直链下载 ─────────────────────────────

enum DirectOnce {
    Done(u64),
    SwitchHls,
}

async fn run_direct(m: &DownloadManager, task: &Task, ctrl: &Arc<AtomicU8>) -> RunEnd {
    let dest = m.sh.dir.join(&task.file_rel);
    if let Some(par) = dest.parent() {
        let _ = std::fs::create_dir_all(par);
    }
    let part = part_path(&dest);
    let mut attempts = 0u32;
    loop {
        if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
            return RunEnd::Stopped;
        }
        match direct_once(m, task, ctrl, &part).await {
            Ok(DirectOnce::Done(total)) => {
                if let Err(e) = replace_file(&part, &dest) {
                    return RunEnd::Failed(format!("写入文件失败：{}", e));
                }
                return RunEnd::Done {
                    file_rel: task.file_rel.clone(),
                    total_bytes: total,
                    total_ms: 0,
                    done_ms: 0,
                };
            }
            Ok(DirectOnce::SwitchHls) => return RunEnd::SwitchHls,
            Err(DlErr::Stopped) => return RunEnd::Stopped,
            Err(DlErr::Msg(msg)) => {
                if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
                    return RunEnd::Stopped;
                }
                attempts += 1;
                if attempts > 3 {
                    return RunEnd::Failed(msg);
                }
                tokio::time::sleep(Duration::from_secs(1 << (attempts - 1))).await;
            }
        }
    }
}

async fn direct_once(
    m: &DownloadManager,
    task: &Task,
    ctrl: &Arc<AtomicU8>,
    part: &Path,
) -> Result<DirectOnce, DlErr> {
    let existing = std::fs::metadata(part).map(|x| x.len()).unwrap_or(0);
    let mut rb = apply_headers(m.sh.http.get(&task.url), task);
    if existing > 0 {
        rb = rb.header(reqwest::header::RANGE, format!("bytes={}-", existing));
    }
    let mut resp = tokio::time::timeout(Duration::from_secs(30), rb.send())
        .await
        .map_err(|_| DlErr::Msg("连接超时".to_string()))?
        .map_err(|e| DlErr::Msg(format!("网络错误：{}", e)))?;
    let status = resp.status();
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ct.contains("mpegurl") {
        return Ok(DirectOnce::SwitchHls);
    }
    if status.as_u16() == 416 && existing > 0 {
        // 服务端认为范围越界：本地 .part 已是完整文件
        return Ok(DirectOnce::Done(existing));
    }
    if !status.is_success() && status.as_u16() != 206 {
        return Err(DlErr::Msg(format!(
            "服务器返回 HTTP {}（{}）",
            status.as_u16(),
            crate::util::short(&task.url, 60)
        )));
    }
    let append = existing > 0 && status.as_u16() == 206;
    let total = if append {
        resp.headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.rsplit('/').next())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0)
    } else {
        resp.content_length().unwrap_or(0)
    };
    let mut done = if append { existing } else { 0 };
    let mut f = if append {
        std::fs::OpenOptions::new().append(true).open(part)
    } else {
        std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(part)
    }
    .map_err(|e| DlErr::Msg(format!("无法写入文件：{}", e)))?;
    m.update_progress(task.id, Some(done), Some(total), None, None, true);
    let mut first = true;
    let mut last_report = Instant::now();
    loop {
        if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
            let _ = f.flush();
            return Err(DlErr::Stopped);
        }
        let chunk = tokio::time::timeout(Duration::from_secs(30), resp.chunk())
            .await
            .map_err(|_| DlErr::Msg("读取数据超时".to_string()))?;
        let Some(chunk) = chunk.map_err(|e| DlErr::Msg(format!("下载中断：{}", e)))? else {
            break;
        };
        if chunk.is_empty() {
            continue;
        }
        if first && !append {
            first = false;
            if chunk.starts_with(b"#EXTM3U") {
                drop(f);
                let _ = std::fs::remove_file(part);
                return Ok(DirectOnce::SwitchHls);
            }
        }
        f.write_all(&chunk)
            .map_err(|e| DlErr::Msg(format!("写入失败：{}", e)))?;
        done += chunk.len() as u64;
        if last_report.elapsed() >= Duration::from_millis(250) {
            m.update_progress(task.id, Some(done), Some(total), None, None, false);
            last_report = Instant::now();
        }
    }
    let _ = f.flush();
    drop(f);
    if total > 0 && done < total {
        return Err(DlErr::Msg(format!(
            "连接提前断开（已下载 {} / {} 字节）",
            done, total
        )));
    }
    Ok(DirectOnce::Done(done))
}

// ───────────────────────────── HLS 下载 ─────────────────────────────

fn load_plan(work: &Path) -> Option<Plan> {
    let s = std::fs::read_to_string(work.join("plan.json")).ok()?;
    serde_json::from_str(&s).ok()
}

fn save_plan(work: &Path, plan: &Plan) -> std::io::Result<()> {
    let s = serde_json::to_string(plan).map_err(std::io::Error::other)?;
    std::fs::write(work.join("plan.json"), s)
}

async fn fetch_text(
    m: &DownloadManager,
    task: &Task,
    ctrl: &Arc<AtomicU8>,
    url: &str,
) -> Result<(String, String), DlErr> {
    let mut last_err = String::new();
    for attempt in 0..3u32 {
        if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
            return Err(DlErr::Stopped);
        }
        let rb = apply_headers(m.sh.http.get(url), task);
        let res = tokio::time::timeout(Duration::from_secs(20), async {
            let resp = rb.send().await.map_err(|e| e.to_string())?;
            let st = resp.status();
            if !st.is_success() {
                return Err(format!("播放列表请求失败 HTTP {}", st.as_u16()));
            }
            let final_url = resp.url().to_string();
            let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
            Ok((String::from_utf8_lossy(&bytes).to_string(), final_url))
        })
        .await;
        match res {
            Ok(Ok(v)) => return Ok(v),
            Ok(Err(e)) => last_err = e,
            Err(_) => last_err = "播放列表请求超时".to_string(),
        }
        tokio::time::sleep(Duration::from_millis(500 * (attempt as u64 + 1))).await;
    }
    Err(DlErr::Msg(format!("获取播放列表失败：{}", last_err)))
}

async fn fetch_bytes(
    m: &DownloadManager,
    task: &Task,
    ctrl: &Arc<AtomicU8>,
    url: &str,
) -> Result<Vec<u8>, DlErr> {
    let mut last_err = String::new();
    for attempt in 0..3u32 {
        if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
            return Err(DlErr::Stopped);
        }
        let rb = apply_headers(m.sh.http.get(url), task);
        let res = tokio::time::timeout(Duration::from_secs(30), async {
            let resp = rb.send().await.map_err(|e| e.to_string())?;
            if !resp.status().is_success() {
                return Err(format!("HTTP {}", resp.status().as_u16()));
            }
            resp.bytes().await.map_err(|e| e.to_string())
        })
        .await;
        match res {
            Ok(Ok(b)) if !b.is_empty() => return Ok(b.to_vec()),
            Ok(Ok(_)) => last_err = "内容为空".to_string(),
            Ok(Err(e)) => last_err = e,
            Err(_) => last_err = "请求超时".to_string(),
        }
        tokio::time::sleep(Duration::from_millis(500 * (attempt as u64 + 1))).await;
    }
    Err(DlErr::Msg(format!("资源下载失败（{}）：{}", last_err, crate::util::short(url, 60))))
}

async fn fetch_plan(m: &DownloadManager, task: &Task, ctrl: &Arc<AtomicU8>) -> Result<Plan, DlErr> {
    let (mut text, mut base) = fetch_text(m, task, ctrl, &task.url).await?;
    if text.contains("#EXT-X-STREAM-INF") {
        let Some(v) = pick_best_variant(&text, &base) else {
            return Err(DlErr::Msg("无法解析清晰度列表（master m3u8）".to_string()));
        };
        let (t2, b2) = fetch_text(m, task, ctrl, &v).await?;
        text = t2;
        base = b2;
    }
    if task.ad_filter {
        // 沿用「广告过滤」开关：与在线播放一致地剔除插播广告分片（v0.3.54）
        let (clean, rep) = crate::adfilter::filter_m3u8(&text);
        if rep.removed > 0 {
            text = clean;
        }
    }
    let Some(pl) = crate::castrelay::parse_hls_media(&text, &base) else {
        return Err(DlErr::Msg("不是有效的 m3u8 播放列表（未找到分片）".to_string()));
    };
    if !pl.is_vod() {
        return Err(DlErr::Msg("直播或未结束的播放列表暂不支持下载".to_string()));
    }
    if pl.segments.is_empty() {
        return Err(DlErr::Msg("播放列表中没有可下载的分片".to_string()));
    }
    if tag_has_drm(&pl.header_tags) || pl.seg_tags.iter().any(|t| tag_has_drm(t)) {
        return Err(DlErr::Msg("该片源使用 DRM 加密（SAMPLE-AES 等），无法下载".to_string()));
    }
    let mut plan = Plan {
        total_ms: pl.total_ms,
        plain: true,
        header_tags: pl.header_tags.clone(),
        ..Default::default()
    };
    scan_tags(&pl.header_tags, &mut plan.keys, &mut plan.maps, &mut plan.plain);
    for (seg, tags) in pl.segments.iter().zip(pl.seg_tags.iter()) {
        scan_tags(tags, &mut plan.keys, &mut plan.maps, &mut plan.plain);
        plan.segs.push(PlanSeg {
            dur_ms: seg.dur_ms,
            url: seg.url.clone(),
            tags: tags.clone(),
        });
    }
    Ok(plan)
}

async fn download_seg(
    m: &DownloadManager,
    task: &Task,
    ctrl: &Arc<AtomicU8>,
    work: &Path,
    ext: &str,
    idx: usize,
    seg: &PlanSeg,
    done_ms: &Arc<AtomicI64>,
    done_bytes: &Arc<AtomicU64>,
) -> Result<(), DlErr> {
    if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
        return Err(DlErr::Stopped);
    }
    let path = work.join(format!("seg_{:05}.{}", idx, ext));
    let tmp = work.join(format!("seg_{:05}.tmp", idx));
    let mut last = String::new();
    for attempt in 0..3u32 {
        if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
            return Err(DlErr::Stopped);
        }
        let rb = apply_headers(m.sh.http.get(&seg.url), task);
        let res = tokio::time::timeout(Duration::from_secs(60), async {
            let resp = rb.send().await.map_err(|e| e.to_string())?;
            if !resp.status().is_success() {
                return Err(format!("HTTP {}", resp.status().as_u16()));
            }
            resp.bytes().await.map_err(|e| e.to_string())
        })
        .await;
        match res {
            Ok(Ok(bytes)) if !bytes.is_empty() => {
                std::fs::write(&tmp, &bytes).map_err(|e| DlErr::Msg(format!("写入分片失败：{}", e)))?;
                std::fs::rename(&tmp, &path).map_err(|e| DlErr::Msg(format!("写入分片失败：{}", e)))?;
                let dms = done_ms.fetch_add(seg.dur_ms, Ordering::SeqCst) + seg.dur_ms;
                let db = done_bytes.fetch_add(bytes.len() as u64, Ordering::SeqCst) + bytes.len() as u64;
                m.update_progress(task.id, Some(db), None, Some(dms), None, false);
                return Ok(());
            }
            Ok(Ok(_)) => last = "分片内容为空".to_string(),
            Ok(Err(e)) => last = e,
            Err(_) => last = "分片下载超时".to_string(),
        }
        tokio::time::sleep(Duration::from_millis(400 * (attempt as u64 + 1))).await;
    }
    Err(DlErr::Msg(format!("第 {} 个分片下载失败：{}", idx + 1, last)))
}

async fn run_hls(m: &DownloadManager, task: &Task, ctrl: &Arc<AtomicU8>) -> RunEnd {
    let work = m.sh.dir.join(WORK_DIR_NAME).join(task.id.to_string());
    if let Err(e) = std::fs::create_dir_all(&work) {
        return RunEnd::Failed(format!("无法创建临时目录：{}", e));
    }
    // 1) 计划：已有则复用（暂停 / 重启续传，不重新请求播放列表）；否则抓取并解析
    let plan = match load_plan(&work) {
        Some(p) if !p.segs.is_empty() => p,
        _ => match fetch_plan(m, task, ctrl).await {
            Ok(p) => {
                if let Err(e) = save_plan(&work, &p) {
                    return RunEnd::Failed(format!("写入下载计划失败：{}", e));
                }
                p
            }
            Err(DlErr::Stopped) => return RunEnd::Stopped,
            Err(DlErr::Msg(e)) => return RunEnd::Failed(e),
        },
    };
    // 2) 密钥 / init 段（AES-128 KEY、fMP4 MAP）
    for (uri, name) in plan.keys.iter().chain(plan.maps.iter()) {
        let p = work.join(name);
        if std::fs::metadata(&p).map(|x| x.len() > 0).unwrap_or(false) {
            continue;
        }
        match fetch_bytes(m, task, ctrl, uri).await {
            Ok(bytes) => {
                if let Err(e) = std::fs::write(&p, &bytes) {
                    return RunEnd::Failed(format!("写入密钥 / 初始化段失败：{}", e));
                }
            }
            Err(DlErr::Stopped) => return RunEnd::Stopped,
            Err(DlErr::Msg(e)) => return RunEnd::Failed(format!("下载密钥 / 初始化段失败：{}", e)),
        }
    }
    // 3) 分片（已落盘的跳过 → 断点续传）
    let ext = seg_ext(&plan);
    let seg_path = |i: usize| work.join(format!("seg_{:05}.{}", i, ext));
    let mut pending: Vec<usize> = Vec::new();
    let mut done_ms0 = 0i64;
    let mut bytes0 = 0u64;
    for (i, seg) in plan.segs.iter().enumerate() {
        let len = std::fs::metadata(seg_path(i)).map(|x| x.len()).unwrap_or(0);
        if len > 0 {
            done_ms0 += seg.dur_ms;
            bytes0 += len;
        } else {
            pending.push(i);
        }
    }
    m.update_progress(task.id, Some(bytes0), None, Some(done_ms0), Some(plan.total_ms), true);
    if !pending.is_empty() {
        let done_ms = Arc::new(AtomicI64::new(done_ms0));
        let done_bytes = Arc::new(AtomicU64::new(bytes0));
        let plan_arc = Arc::new(plan.clone());
        let work2 = work.clone();
        let mut stream = futures::stream::iter(pending.into_iter().map(|i| {
            let m = m.clone();
            let task = task.clone();
            let ctrl = ctrl.clone();
            let plan = plan_arc.clone();
            let work = work2.clone();
            let done_ms = done_ms.clone();
            let done_bytes = done_bytes.clone();
            async move {
                let seg = &plan.segs[i];
                let ext = seg_ext(&plan);
                download_seg(&m, &task, &ctrl, &work, ext, i, seg, &done_ms, &done_bytes).await
            }
        }))
        .buffer_unordered(HLS_CONCURRENCY);
        while let Some(r) = stream.next().await {
            match r {
                Ok(()) => {}
                Err(DlErr::Stopped) => return RunEnd::Stopped,
                Err(DlErr::Msg(e)) => return RunEnd::Failed(e),
            }
        }
    }
    if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
        return RunEnd::Stopped;
    }
    // 4) 合并
    {
        let mut g = m.sh.inner.lock().unwrap();
        if let Some(t) = g.tasks.iter_mut().find(|t| t.id == task.id) {
            if t.state == DlState::Running {
                t.state = DlState::Merging;
            }
        }
    }
    m.persist();
    let end = finalize_hls(m, task, ctrl, &work, &plan).await;
    if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
        return RunEnd::Stopped;
    }
    end
}

async fn finalize_hls(
    m: &DownloadManager,
    task: &Task,
    ctrl: &Arc<AtomicU8>,
    work: &Path,
    plan: &Plan,
) -> RunEnd {
    let ff = crate::castrelay::find_ffmpeg();
    if let Some(ff) = ff {
        let pl_path = work.join("index.m3u8");
        if let Err(e) = std::fs::write(&pl_path, build_local_playlist(plan)) {
            return RunEnd::Failed(format!("写入本地播放列表失败：{}", e));
        }
        let out = work.join("out.part");
        let _ = std::fs::remove_file(&out);
        let w2 = work.to_path_buf();
        // 子进程工作目录已切到任务临时目录：输入 / 输出都传相对文件名，
        // 避免绝对路径（尤其含中文或较长时）被 ffmpeg 按错误基准解析（v0.3.55）。
        let res = tokio::task::spawn_blocking(move || {
            std::process::Command::new(&ff)
                .args([
                    "-y",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-allowed_extensions",
                    "ALL",
                    "-i",
                    "index.m3u8",
                    "-c",
                    "copy",
                    "-movflags",
                    "+faststart",
                    "-f",
                    "mp4",
                    "out.part",
                ])
                .current_dir(&w2)
                .output()
        })
        .await;
        if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
            return RunEnd::Stopped;
        }
        match res {
            Ok(Ok(o)) if o.status.success() => {
                let size = std::fs::metadata(&out).map(|x| x.len()).unwrap_or(0);
                if size == 0 {
                    return RunEnd::Failed("合并失败：ffmpeg 输出为空".to_string());
                }
                let dest = m.sh.dir.join(&task.file_rel);
                if let Err(e) = replace_file(&out, &dest) {
                    return RunEnd::Failed(format!("写入最终文件失败：{}", e));
                }
                let _ = std::fs::remove_dir_all(work);
                return RunEnd::Done {
                    file_rel: task.file_rel.clone(),
                    total_bytes: size,
                    total_ms: plan.total_ms,
                    done_ms: plan.total_ms,
                };
            }
            Ok(Ok(o)) => {
                let err = String::from_utf8_lossy(&o.stderr);
                let tail: String = err.trim().chars().rev().take(160).collect::<String>().chars().rev().collect();
                return RunEnd::Failed(format!("合并失败（ffmpeg）：{}", if tail.is_empty() { "未知错误".into() } else { tail }));
            }
            Ok(Err(e)) => return RunEnd::Failed(format!("无法启动 ffmpeg：{}", e)),
            Err(e) => return RunEnd::Failed(format!("合并任务异常：{}", e)),
        }
    }
    // 没有 ffmpeg：只有明文 TS 分片能直接拼接（本地播放走 mpv）
    if !plan.plain {
        return RunEnd::Failed(
            "分片需要 ffmpeg 合并（加密或 fMP4 流）：请在「设置 → 可选组件」安装 ffmpeg 后点「重试」".to_string(),
        );
    }
    let out = work.join("out.ts");
    {
        let mut f = match std::fs::File::create(&out) {
            Ok(f) => f,
            Err(e) => return RunEnd::Failed(format!("无法创建临时文件：{}", e)),
        };
        for i in 0..plan.segs.len() {
            if ctrl.load(Ordering::SeqCst) != CTRL_NONE {
                return RunEnd::Stopped;
            }
            let p = work.join(seg_file_name(i, plan));
            let mut src = match std::fs::File::open(&p) {
                Ok(f) => f,
                Err(e) => return RunEnd::Failed(format!("读取分片 {} 失败：{}", i + 1, e)),
            };
            if let Err(e) = std::io::copy(&mut src, &mut f) {
                return RunEnd::Failed(format!("合并分片失败：{}", e));
            }
        }
        let _ = f.flush();
    }
    let size = std::fs::metadata(&out).map(|x| x.len()).unwrap_or(0);
    if size == 0 {
        return RunEnd::Failed("合并失败：输出为空".to_string());
    }
    let new_rel = replace_ext(&task.file_rel, "ts");
    let dest = m.sh.dir.join(&new_rel);
    if let Err(e) = replace_file(&out, &dest) {
        return RunEnd::Failed(format!("写入最终文件失败：{}", e));
    }
    let _ = std::fs::remove_dir_all(work);
    RunEnd::Done {
        file_rel: new_rel,
        total_bytes: size,
        total_ms: plan.total_ms,
        done_ms: plan.total_ms,
    }
}

// ───────────────────────────── 单测 ─────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downloads_dir_is_sibling_of_data_dir() {
        assert_eq!(downloads_dir(Path::new("data")), PathBuf::from("downloads"));
        assert_eq!(downloads_dir(Path::new("D:\\RustBox\\data")), PathBuf::from("D:\\RustBox\\downloads"));
        assert_eq!(downloads_dir(Path::new("/opt/rb/data")), PathBuf::from("/opt/rb/downloads"));
    }

    #[test]
    fn abs_path_keeps_absolute_and_resolves_relative() {
        let abs = std::env::temp_dir().join("rb_dl_abs_test");
        assert_eq!(abs_path(&abs), abs);
        let rel = abs_path(Path::new("data"));
        assert!(rel.is_absolute());
        assert!(rel.ends_with("data"));
        assert_eq!(rel, std::env::current_dir().unwrap().join("data"));
    }

    #[test]
    fn manager_downloads_dir_is_absolute_for_relative_data_dir() {
        // 默认 `--data-dir data` 是相对路径：下载目录必须补成绝对路径，否则 ffmpeg 在
        // current_dir(任务临时目录) 下会按新目录解析相对输出路径而合并失败（v0.3.55 回归）
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let cwd = std::env::current_dir().unwrap();
        let mgr = {
            let _g = rt.enter();
            DownloadManager::new(tokio::runtime::Handle::current(), Path::new("data"))
        };
        assert!(mgr.dir().is_absolute(), "dir={:?}", mgr.dir());
        assert_eq!(mgr.dir(), cwd.join(DOWNLOADS_DIR_NAME));
        assert_eq!(mgr.state_path(), cwd.join("data").join("downloads.json"));
    }

    #[test]
    fn sanitize_name_strips_illegal_chars_and_limits() {
        assert_eq!(sanitize_name("流浪地球2：2023"), "流浪地球2：2023");
        assert_eq!(sanitize_name(r#"a/b\c:d*e?f"g<h>i|j"#), "a b c d e f g h i j");
        assert_eq!(sanitize_name("  ...  "), "未命名");
        assert_eq!(sanitize_name("name. . ."), "name");
        let long = "很".repeat(120);
        assert!(sanitize_name(&long).chars().count() <= 60);
    }

    #[test]
    fn final_rel_names_by_title_and_episode() {
        assert_eq!(final_rel("流浪地球2", 0, 1, "mp4"), "流浪地球2.mp4");
        assert_eq!(final_rel("流浪地球2", 0, 120, "mp4"), "流浪地球2\\流浪地球2 第1集.mp4");
        assert_eq!(final_rel("三体", 7, 30, "mp4"), "三体\\三体 第8集.mp4");
        assert_eq!(final_rel("a/b", 1, 3, "ts"), "a b\\a b 第2集.ts");
    }

    #[test]
    fn dedupe_rel_appends_counter_when_taken_or_on_disk() {
        let dir = std::env::temp_dir().join(format!("rustbox_dl_dedupe_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("剧")).unwrap();
        std::fs::write(dir.join("剧").join("剧 第1集.mp4"), b"x").unwrap();
        let rel = "剧\\剧 第1集.mp4";
        assert_eq!(dedupe_rel(&dir, &[], rel), "剧\\剧 第1集 (2).mp4");
        assert_eq!(
            dedupe_rel(&dir, &["剧\\剧 第1集 (2).mp4".to_string()], rel),
            "剧\\剧 第1集 (3).mp4"
        );
        assert_eq!(dedupe_rel(&dir, &[], "新的.mp4"), "新的.mp4");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replace_ext_keeps_folder() {
        assert_eq!(replace_ext("剧\\剧 第1集.mp4", "ts"), "剧\\剧 第1集.ts");
        assert_eq!(replace_ext("电影.mp4", "ts"), "电影.ts");
    }

    #[test]
    fn m3u8_url_detection() {
        assert!(looks_like_m3u8_url("https://cdn.x/a/index.m3u8"));
        assert!(looks_like_m3u8_url("https://cdn.x/a/index.M3U8?token=1"));
        assert!(!looks_like_m3u8_url("https://cdn.x/a/video.mp4?x=1.m3u8"));
    }

    #[test]
    fn pick_best_variant_prefers_highest_bandwidth() {
        let master = "#EXTM3U\n\
            #EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360\nlow/index.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=4200000,RESOLUTION=1920x1080\nhigh/index.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=1500000,RESOLUTION=1280x720\nmid/index.m3u8\n";
        assert_eq!(
            pick_best_variant(master, "https://cdn.x/v/master.m3u8").as_deref(),
            Some("https://cdn.x/v/high/index.m3u8")
        );
        assert_eq!(pick_best_variant("#EXTM3U\n#EXTINF:4,\na.ts\n", "https://cdn.x/"), None);
    }

    #[test]
    fn local_playlist_maps_segments_keys_and_maps() {
        let plan = Plan {
            total_ms: 8000,
            plain: false,
            header_tags: vec![
                "#EXTM3U".into(),
                "#EXT-X-VERSION:7".into(),
                "#EXT-X-MEDIA-SEQUENCE:12".into(),
                "#EXT-X-KEY:METHOD=AES-128,URI=\"https://cdn.x/k0.bin\"".into(),
                "#EXT-X-MAP:URI=\"https://cdn.x/init.mp4\"".into(),
            ],
            keys: vec![("https://cdn.x/k0.bin".into(), "key_0.bin".into())],
            maps: vec![("https://cdn.x/init.mp4".into(), "map_0.mp4".into())],
            segs: vec![
                PlanSeg {
                    dur_ms: 4000,
                    url: "https://cdn.x/s0.m4s".into(),
                    tags: vec!["#EXTINF:4.0,".into()],
                },
                PlanSeg {
                    dur_ms: 4000,
                    url: "https://cdn.x/s1.m4s".into(),
                    tags: vec!["#EXTINF:4.0,".into(), "#EXT-X-KEY:METHOD=NONE".into()],
                },
            ],
        };
        let text = build_local_playlist(&plan);
        assert!(text.starts_with("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-KEY:METHOD=AES-128,URI=\"key_0.bin\"\n#EXT-X-MAP:URI=\"map_0.mp4\"\n"), "{}", text);
        assert!(!text.contains("#EXT-X-MEDIA-SEQUENCE"), "{}", text);
        // 播放列表头里的 #EXTM3U 不再重复输出（否则 ffmpeg 无法解析本地 m3u8）
        assert_eq!(text.matches("#EXTM3U").count(), 1, "{}", text);
        // fMP4（有 EXT-X-MAP）分片用 .m4s（ffmpeg HLS 解复用器只认白名单扩展名）
        assert!(text.contains("#EXTINF:4.0,\nseg_00000.m4s\n#EXTINF:4.0,\n#EXT-X-KEY:METHOD=NONE\nseg_00001.m4s\n#EXT-X-ENDLIST\n"), "{}", text);
        assert!(!text.contains("https://cdn.x"), "{}", text);
        // 纯 TS 分片（无 EXT-X-MAP）用 .ts
        let ts_plan = Plan { maps: Vec::new(), ..plan };
        assert_eq!(seg_file_name(0, &ts_plan), "seg_00000.ts");
        assert_eq!(seg_file_name(12, &ts_plan), "seg_00012.ts");
    }

    #[test]
    fn scan_tags_marks_plain_and_drm() {
        let mut keys = Vec::new();
        let mut maps = Vec::new();
        let mut plain = true;
        scan_tags(
            &[
                "#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"".to_string(),
                "#EXT-X-MAP:URI=\"init.mp4\"".to_string(),
            ],
            &mut keys,
            &mut maps,
            &mut plain,
        );
        assert!(!plain);
        assert_eq!(keys, vec![("key.bin".to_string(), "key_0.bin".to_string())]);
        assert_eq!(maps, vec![("init.mp4".to_string(), "map_0.mp4".to_string())]);
        let mut plain2 = true;
        scan_tags(&["#EXT-X-KEY:METHOD=NONE".to_string()], &mut keys, &mut maps, &mut plain2);
        assert!(plain2);
        assert!(tag_has_drm(&["#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://x\"".to_string()]));
        assert!(!tag_has_drm(&["#EXT-X-KEY:METHOD=AES-128,URI=\"k.bin\"".to_string()]));
    }

    #[test]
    fn percent_fraction_and_hint_label() {
        let mut t = Task {
            id: 1,
            title: "剧".into(),
            ep_label: "第1集".into(),
            ep_idx: 0,
            ep_total: 2,
            url: "https://x/a.mp4".into(),
            raw_url: "https://x/page".into(),
            ua: String::new(),
            referer: String::new(),
            kind: DlKind::Direct,
            state: DlState::Running,
            auto_resume: false,
            total_bytes: 1000,
            done_bytes: 420,
            total_ms: 0,
            done_ms: 0,
            file_rel: "剧\\剧 第1集.mp4".into(),
            error: String::new(),
            ad_filter: true,
            created_at: 0,
        };
        assert_eq!(t.percent(), Some(42));
        assert!((t.fraction() - 0.42).abs() < 1e-6);
        assert_eq!(t.display_name(), "剧 第1集");
        t.kind = DlKind::Hls;
        t.total_ms = 10000;
        t.done_ms = 2500;
        assert_eq!(t.percent(), Some(25));
        t.state = DlState::Done;
        assert_eq!(t.percent(), Some(100));
        let h = DlHint { id: 1, state: DlState::Running, pct: Some(42), auto_resume: false };
        assert_eq!(h.label(), "42%");
        assert_eq!(
            DlHint { id: 1, state: DlState::Paused, pct: None, auto_resume: true }.label(),
            "已暂停"
        );
        assert_eq!(task_key("", 3, " https://x/a "), "https://x/a|3");
    }

    #[test]
    fn speed_and_eta_formatting() {
        assert_eq!(fmt_speed(0), "");
        assert_eq!(fmt_speed(900), "900 B/s");
        assert_eq!(fmt_speed(2048), "2 KB/s");
        assert_eq!(fmt_speed(4_825_958), "4.6 MB/s");
        assert_eq!(fmt_eta(12), "约 12 秒");
        assert_eq!(fmt_eta(290), "约 5 分钟");
        assert_eq!(fmt_eta(3900), "约 1 小时 5 分");
    }

    /// 极简 HTTP 文件服务（测试直链下载用）：任何 GET 都返回固定字节
    async fn spawn_file_server(body: Vec<u8>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body = Arc::new(body);
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else { break };
                let body = body.clone();
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = [0u8; 2048];
                    let mut got = Vec::new();
                    loop {
                        match s.read(&mut buf).await {
                            Ok(0) => break,
                            Ok(n) => {
                                got.extend_from_slice(&buf[..n]);
                                if got.windows(4).any(|w| w == b"\r\n\r\n") {
                                    break;
                                }
                            }
                            Err(_) => return,
                        }
                    }
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = s.write_all(head.as_bytes()).await;
                    let _ = s.write_all(&body).await;
                    let _ = s.shutdown().await;
                });
            }
        });
        format!("http://{}", addr)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn direct_download_writes_file_and_marks_done() {
        let body: Vec<u8> = (0..150_000u32).map(|i| (i % 251) as u8).collect();
        let base = spawn_file_server(body.clone()).await;
        let tmp = std::env::temp_dir().join(format!("rustbox_dl_e2e_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let data_dir = tmp.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let mgr = DownloadManager::new(tokio::runtime::Handle::current(), &data_dir);
        assert_eq!(mgr.dir(), tmp.join("downloads"));
        let out = mgr.add(DlSpec {
            title: "测试影片".into(),
            ep_label: String::new(),
            ep_idx: 0,
            ep_total: 1,
            url: format!("{}/video.mp4", base),
            raw_url: "https://example.test/detail/1".into(),
            ua: "TestUA/1.0".into(),
            referer: String::new(),
            ad_filter: true,
        });
        let id = match out {
            AddOutcome::Created(t) => t.id,
            AddOutcome::Existing(t) => panic!("unexpected existing {}", t.id),
        };
        // 同一条目同一集再点一次：不重复建任务
        match mgr.add(DlSpec {
            title: "测试影片".into(),
            ep_label: String::new(),
            ep_idx: 0,
            ep_total: 1,
            url: format!("{}/video.mp4", base),
            raw_url: "https://example.test/detail/1".into(),
            ua: String::new(),
            referer: String::new(),
            ad_filter: true,
        }) {
            AddOutcome::Existing(t) => assert_eq!(t.id, id),
            AddOutcome::Created(_) => panic!("duplicate task created"),
        }
        let mut done = false;
        for _ in 0..200 {
            let snap = mgr.snapshot();
            if let Some(v) = snap.iter().find(|v| v.task.id == id) {
                if v.task.state == DlState::Done {
                    done = true;
                    break;
                }
                if v.task.state == DlState::Failed {
                    panic!("download failed: {}", v.task.error);
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(done, "download did not finish in time");
        let file = tmp.join("downloads").join("测试影片.mp4");
        assert_eq!(std::fs::read(&file).unwrap(), body);
        let snap = mgr.snapshot();
        let t = &snap[0].task;
        assert_eq!(t.file_rel, "测试影片.mp4");
        assert_eq!(t.total_bytes as usize, body.len());
        assert_eq!(t.done_bytes as usize, body.len());
        // 持久化文件已写入
        let saved = std::fs::read_to_string(data_dir.join("downloads.json")).unwrap();
        assert!(saved.contains("测试影片.mp4"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn interrupted_tasks_become_auto_waiting_paused_on_restart() {
        let tmp = std::env::temp_dir().join(format!("rustbox_dl_restart_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let data_dir = tmp.join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let task = |id: u64, st: DlState, auto_resume: bool| Task {
            id,
            title: format!("剧{}", id),
            ep_label: "第1集".into(),
            ep_idx: 0,
            ep_total: 2,
            url: "http://127.0.0.1:1/a.mp4".into(),
            raw_url: format!("https://x/{}", id),
            ua: String::new(),
            referer: String::new(),
            kind: DlKind::Direct,
            state: st,
            auto_resume,
            total_bytes: 100,
            done_bytes: 40,
            total_ms: 0,
            done_ms: 0,
            file_rel: format!("剧{}\\剧{} 第1集.mp4", id, id),
            error: String::new(),
            ad_filter: false,
            created_at: 0,
        };
        let saved = Persisted {
            next_id: 9,
            tasks: vec![
                task(1, DlState::Running, false),
                task(2, DlState::Queued, false),
                task(3, DlState::Paused, false),
                task(4, DlState::Done, false),
                task(5, DlState::Failed, false),
            ],
        };
        std::fs::write(data_dir.join("downloads.json"), serde_json::to_string(&saved).unwrap()).unwrap();
        let mgr = DownloadManager::new(tokio::runtime::Handle::current(), &data_dir);
        let snap = mgr.snapshot();
        let get = |id: u64| snap.iter().find(|v| v.task.id == id).unwrap().task.clone();
        // 运行中 / 排队中 → 已暂停 + 等待空闲自动继续
        assert_eq!(get(1).state, DlState::Paused);
        assert!(get(1).auto_resume);
        assert_eq!(get(2).state, DlState::Paused);
        assert!(get(2).auto_resume);
        // 用户手动暂停的保持原样（不会被自动继续）
        assert_eq!(get(3).state, DlState::Paused);
        assert!(!get(3).auto_resume);
        assert_eq!(get(4).state, DlState::Done);
        assert_eq!(get(5).state, DlState::Failed);
        assert!(mgr.has_auto_waiting());
        assert!(!mgr.any_active());
        let mut g = mgr.sh.inner.lock().unwrap();
        assert_eq!(g.next_id, 9);
        g.tasks.clear();
        drop(g);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
