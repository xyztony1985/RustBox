//! 可选组件下载与校验（v0.3.41）：`ffmpeg.exe`（老设备兼容投屏的本机转码中继）与 `libmpv-2.dll`（MPV 播放引擎）。
//!
//! - 下载源：项目自己的 GitHub Release 固定标签 `components-1`（`ffmpeg.exe.zip` / `libmpv-2.dll.zip`），
//!   清单（版本 / 大小 / SHA-256）直接内置在程序里（与 Release 里的 `manifest.json` 同内容），离线也能显示与校验；
//!   可用环境变量 `RUSTBOX_COMPONENT_MIRROR` 或 `native.json` 的 `component_mirror` 覆盖下载源前缀（镜像）。
//! - 下载过程：后台线程下载到 `<组件目录>/<archive>.part`，边下边算 SHA-256 并汇报进度（可取消）；
//!   摘要一致后解压 zip 到 `.tmp`，再次校验解压后文件的大小与 SHA-256，最后原子改名到组件目录。
//! - 存放位置：优先 `rustbox.exe` 同目录（便携）；目录不可写时改用 `%LOCALAPPDATA%\RustBox\components`。
//!   两处都会被 `castrelay::find_ffmpeg` / `mpv::Mpv::find_dll` 搜索，下载完成立即生效。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

/// 组件包所在的 GitHub Release 固定标签
pub const COMPONENT_TAG: &str = "components-1";
/// 默认下载源前缀（末尾带 `/`）
pub const DEFAULT_BASE: &str = "https://github.com/xyztony1985/RustBox/releases/download/components-1/";

/// 两个可选组件
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CompId {
    Ffmpeg,
    Mpv,
}

impl CompId {
    pub const ALL: [CompId; 2] = [CompId::Ffmpeg, CompId::Mpv];

    pub fn key(self) -> &'static str {
        match self {
            Self::Ffmpeg => "ffmpeg",
            Self::Mpv => "mpv",
        }
    }

    /// 解压后的文件名（同时是 zip 内的条目名）
    pub fn file_name(self) -> &'static str {
        match self {
            Self::Ffmpeg => "ffmpeg.exe",
            Self::Mpv => "libmpv-2.dll",
        }
    }

    /// 组件包（zip）文件名
    pub fn archive(self) -> &'static str {
        match self {
            Self::Ffmpeg => "ffmpeg.exe.zip",
            Self::Mpv => "libmpv-2.dll.zip",
        }
    }

    /// 用途说明（设置页「可选组件」行副标题）
    pub fn purpose(self) -> &'static str {
        match self {
            Self::Ffmpeg => "老设备兼容投屏（本机转码中继）",
            Self::Mpv => "MPV 播放引擎",
        }
    }

    /// 组件包版本（v0.3.41 内置清单固定为 r1）
    pub fn version(self) -> &'static str {
        "r1"
    }

    /// 组件包（zip）字节数
    pub fn archive_size(self) -> u64 {
        match self {
            Self::Ffmpeg => 38_876_033,
            Self::Mpv => 48_015_295,
        }
    }

    /// 组件包（zip）SHA-256（小写十六进制）
    pub fn archive_sha256(self) -> &'static str {
        match self {
            Self::Ffmpeg => "fb9e3d6f29d266e7564baad334c18fd8d7658fd5952cfa2c8d8e45e40a0123dc",
            Self::Mpv => "cfe4ac8df1ff1aa3a68eec0805cfb34e3f4c5a919144c4b429021fb814b80876",
        }
    }

    /// 解压后文件字节数
    pub fn file_size(self) -> u64 {
        match self {
            Self::Ffmpeg => 105_423_872,
            Self::Mpv => 123_267_584,
        }
    }

    /// 解压后文件 SHA-256（小写十六进制）
    pub fn file_sha256(self) -> &'static str {
        match self {
            Self::Ffmpeg => "3256173f3f8bffd7df12227c68adf68025edb1832273a9530688a7bb1ed8edec",
            Self::Mpv => "7d7a5f6a9ddc43db922cc2e3d8b9faab8e3daa5d1031540911dd0c840f506ec8",
        }
    }

    /// 除压缩包内条目外，组件包内是否只有同名文件（供校验用）
    pub fn title(self) -> &'static str {
        self.file_name()
    }
}

/// 下载阶段
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// 正在连接 / 等待响应
    Connecting,
    /// 正在下载组件包
    Downloading,
    /// 校验组件包 SHA-256
    Verifying,
    /// 解压并校验解压后的文件
    Extracting,
    /// 已完成
    Done,
    /// 失败（原因见 `Progress::err`）
    Failed,
    /// 已取消
    Cancelled,
}

impl Phase {
    pub fn active(self) -> bool {
        matches!(
            self,
            Phase::Connecting | Phase::Downloading | Phase::Verifying | Phase::Extracting
        )
    }
}

/// 下载 / 校验进度快照（后台线程写、界面线程读）
#[derive(Clone, Debug)]
pub struct Progress {
    pub phase: Phase,
    pub got: u64,
    pub total: u64,
    /// 下载速度（字节 / 秒）
    pub speed: f64,
    pub err: String,
    /// 完成后落盘路径
    pub dest: Option<PathBuf>,
}

impl Default for Progress {
    fn default() -> Self {
        Self {
            phase: Phase::Connecting,
            got: 0,
            total: 0,
            speed: 0.0,
            err: String::new(),
            dest: None,
        }
    }
}

impl Progress {
    /// 下载进度 0.0～1.0
    pub fn frac(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.got as f64 / self.total as f64).clamp(0.0, 1.0) as f32
        }
    }

    pub fn active(&self) -> bool {
        self.phase.active()
    }
}

/// 一次后台下载任务的句柄（界面持有）
pub struct DownloadHandle {
    pub id: CompId,
    shared: Arc<Mutex<Progress>>,
    cancel: Arc<AtomicBool>,
}

impl DownloadHandle {
    pub fn snapshot(&self) -> Progress {
        self.shared.lock().map(|p| p.clone()).unwrap_or_default()
    }

    /// 请求取消（后台线程在下一块数据处停下并清理临时文件）
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

/// 组件状态变化事件（`CompStore::poll` 返回）
#[derive(Clone, Debug)]
pub enum CompEvent {
    Done(CompId, Option<PathBuf>),
    Failed(CompId, String),
    Cancelled(CompId),
}

/// 设置页 / 投屏面板用的只读行状态
#[derive(Clone, Debug)]
pub struct RowUi {
    pub installed: bool,
    /// 本次会话内校验结果：Some(true) = 与内置组件包一致，Some(false) = 不一致（手动放置的其他版本）
    pub verified: Option<bool>,
    /// 正在下载或刚结束的进度快照（没有任务时为 None）
    pub progress: Option<Progress>,
    /// 最近一次下载失败原因（下次开始下载时清除）
    pub last_err: Option<String>,
}

#[derive(Default)]
struct CompState {
    installed: Option<PathBuf>,
    verified: Option<bool>,
    dl: Option<DownloadHandle>,
    last_err: Option<String>,
}

/// 两个组件的状态容器（挂在 `App.comp`）
#[derive(Default)]
pub struct CompStore {
    ffmpeg: CompState,
    mpv: CompState,
}

impl CompStore {
    /// 启动时调用：检测两个组件当前是否已就绪
    pub fn new() -> Self {
        let mut s = Self::default();
        s.refresh_all();
        s
    }

    fn state(&self, id: CompId) -> &CompState {
        match id {
            CompId::Ffmpeg => &self.ffmpeg,
            CompId::Mpv => &self.mpv,
        }
    }

    fn state_mut(&mut self, id: CompId) -> &mut CompState {
        match id {
            CompId::Ffmpeg => &mut self.ffmpeg,
            CompId::Mpv => &mut self.mpv,
        }
    }

    pub fn refresh_all(&mut self) {
        for id in CompId::ALL {
            self.refresh(id);
        }
    }

    /// 重新查找组件文件（下载完成 / 手动放置后调用）
    pub fn refresh(&mut self, id: CompId) {
        let located = locate(id);
        let st = self.state_mut(id);
        if st.installed != located {
            st.verified = None;
        }
        st.installed = located;
    }

    /// 界面用只读状态
    pub fn row(&self, id: CompId) -> RowUi {
        let st = self.state(id);
        RowUi {
            installed: st.installed.is_some(),
            verified: st.verified,
            progress: st.dl.as_ref().map(|h| h.snapshot()),
            last_err: st.last_err.clone(),
        }
    }

    /// 组件当前所在路径（未安装为 None）
    pub fn path(&self, id: CompId) -> Option<&PathBuf> {
        self.state(id).installed.as_ref()
    }

    pub fn is_downloading(&self, id: CompId) -> bool {
        self.state(id)
            .dl
            .as_ref()
            .map(|h| h.snapshot().active())
            .unwrap_or(false)
    }

    pub fn any_active(&self) -> bool {
        CompId::ALL.iter().any(|&id| self.is_downloading(id))
    }

    /// 开始下载（已在下载中则忽略并返回 false）
    pub fn start(&mut self, id: CompId, mirror: Option<String>) -> bool {
        if self.is_downloading(id) {
            return false;
        }
        let handle = spawn_download(id, mirror);
        let st = self.state_mut(id);
        st.dl = Some(handle);
        st.last_err = None;
        st.verified = None;
        true
    }

    pub fn cancel(&mut self, id: CompId) {
        if let Some(h) = self.state(id).dl.as_ref() {
            h.cancel();
        }
    }

    pub fn set_verified(&mut self, id: CompId, ok: bool) {
        self.state_mut(id).verified = Some(ok);
    }

    /// 清掉最近一次失败提示（关闭面板 / 再次开始下载时）
    pub fn clear_err(&mut self, id: CompId) {
        self.state_mut(id).last_err = None;
    }

    /// 每帧调用：下载线程结束（完成 / 失败 / 取消）时收尾并返回事件
    pub fn poll(&mut self) -> Vec<CompEvent> {
        let mut out = Vec::new();
        for id in CompId::ALL {
            let phase = self.state(id).dl.as_ref().map(|h| h.snapshot().phase);
            match phase {
                Some(Phase::Done) => {
                    let dest = self.state(id).dl.as_ref().and_then(|h| h.snapshot().dest);
                    self.state_mut(id).dl = None;
                    self.refresh(id);
                    let st = self.state_mut(id);
                    st.verified = Some(true);
                    st.last_err = None;
                    out.push(CompEvent::Done(id, dest));
                }
                Some(Phase::Failed) => {
                    let err = self
                        .state(id)
                        .dl
                        .as_ref()
                        .map(|h| h.snapshot().err)
                        .unwrap_or_default();
                    self.state_mut(id).dl = None;
                    self.state_mut(id).last_err = Some(err.clone());
                    out.push(CompEvent::Failed(id, err));
                }
                Some(Phase::Cancelled) => {
                    self.state_mut(id).dl = None;
                    out.push(CompEvent::Cancelled(id));
                }
                _ => {}
            }
        }
        out
    }

    /// 仅测试用：挂一个不走网络的「慢速下载」假任务——写入 `.part`、进入 `Downloading` 阶段，
    /// 直到 `cancel` 置位才清理 `.part` 并变成 `Cancelled`（用于在 CI 等无法稳定访问回环 HTTP 的环境里
    /// 确定性地验证 `cancel` → `poll` → 临时文件清理的状态机；真实网络下载线程的取消由
    /// `run_download` 的读循环负责，并由真窗口回归 `drive_v341.py` 覆盖）。
    #[cfg(test)]
    pub(crate) fn start_fake_slow_download(&mut self, id: CompId) -> bool {
        if self.is_downloading(id) {
            return false;
        }
        let dir = install_dir().to_path_buf();
        let _ = std::fs::create_dir_all(&dir);
        let part = dir.join(format!("{}.part", id.archive()));
        let shared = Arc::new(Mutex::new(Progress {
            phase: Phase::Connecting,
            got: 0,
            total: 1_000,
            speed: 0.0,
            err: String::new(),
            dest: None,
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let (s2, c2, part2) = (shared.clone(), cancel.clone(), part.clone());
        let _ = std::thread::Builder::new()
            .name("rb-comp-fake".into())
            .spawn(move || {
                let _ = std::fs::write(&part2, vec![7u8; 4096]);
                set_progress(&s2, |p| {
                    p.phase = Phase::Downloading;
                    p.got = 100;
                });
                for _ in 0..600 {
                    if c2.load(Ordering::Relaxed) {
                        let _ = std::fs::remove_file(&part2);
                        set_progress(&s2, |p| {
                            p.phase = Phase::Cancelled;
                            p.speed = 0.0;
                        });
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                let _ = std::fs::remove_file(&part2);
                set_progress(&s2, |p| {
                    p.phase = Phase::Failed;
                    p.err = "fake download timed out".to_string();
                });
            });
        let st = self.state_mut(id);
        st.dl = Some(DownloadHandle { id, shared, cancel });
        st.last_err = None;
        st.verified = None;
        true
    }
}

// ───────────────────────────── 路径与下载源 ─────────────────────────────

static INSTALL_DIR: OnceLock<PathBuf> = OnceLock::new();

/// 组件目录：优先 `rustbox.exe` 同目录（可写时）；不可写则 `%LOCALAPPDATA%\RustBox\components`
pub fn install_dir() -> &'static Path {
    INSTALL_DIR.get_or_init(|| {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(d) = exe.parent() {
                if dir_writable(d) {
                    return d.to_path_buf();
                }
            }
        }
        local_fallback_dir().unwrap_or_else(|| std::env::temp_dir().join("RustBox").join("components"))
    })
}

/// 回落目录 `%LOCALAPPDATA%\RustBox\components`（非 Windows / 无环境变量时为 None）
pub fn local_fallback_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .filter(|s| !s.is_empty())
        .map(|b| PathBuf::from(b).join("RustBox").join("components"))
}

/// 组件查找目录（组件目录优先，其次回落目录）：供 `find_ffmpeg` / `Mpv::find_dll` 追加搜索
pub fn extra_search_dirs() -> Vec<PathBuf> {
    let mut v = vec![install_dir().to_path_buf()];
    if let Some(l) = local_fallback_dir() {
        if !v.contains(&l) {
            v.push(l);
        }
    }
    v
}

fn dir_writable(dir: &Path) -> bool {
    let probe = dir.join(".rustbox_write_test");
    match std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// 找已安装组件：ffmpeg 走 `castrelay::find_ffmpeg`（含环境变量 / PATH），mpv 走 `Mpv::find_dll`
pub fn locate(id: CompId) -> Option<PathBuf> {
    match id {
        CompId::Ffmpeg => crate::castrelay::find_ffmpeg(),
        CompId::Mpv => crate::mpv::Mpv::find_dll(),
    }
}

fn normalize_base(base: &str) -> String {
    let b = base.trim().trim_end_matches('/');
    format!("{}/", b)
}

/// 解析下载源前缀：环境变量 `RUSTBOX_COMPONENT_MIRROR` → `native.json` 的 `component_mirror` → 默认 GitHub Release
pub fn resolve_base(mirror: Option<&str>) -> String {
    if let Ok(env) = std::env::var("RUSTBOX_COMPONENT_MIRROR") {
        if !env.trim().is_empty() {
            return normalize_base(&env);
        }
    }
    if let Some(m) = mirror {
        if !m.trim().is_empty() {
            return normalize_base(m);
        }
    }
    DEFAULT_BASE.to_string()
}

/// 某组件的完整下载地址
pub fn archive_url(id: CompId, mirror: Option<&str>) -> String {
    format!("{}{}", resolve_base(mirror), id.archive())
}

/// 当前下载源显示名（设置页脚注用）
pub fn mirror_label(mirror: Option<&str>) -> String {
    let base = resolve_base(mirror);
    if base == DEFAULT_BASE {
        "GitHub Release".to_string()
    } else {
        base.trim_end_matches('/').to_string()
    }
}

// ───────────────────────────── 显示文本（纯函数） ─────────────────────────────

/// 十进制约 MB / GB 文本（组件大小、进度用）：`38_876_033` → `38.9 MB`
pub fn fmt_mb(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        format!("{:.2} GB", bytes as f64 / 1_000_000_000.0)
    } else {
        format!("{:.1} MB", bytes as f64 / 1_000_000.0)
    }
}

/// 约数（组件副标题用）：`105_423_872` → `105 MB`
pub fn approx_mb(bytes: u64) -> String {
    format!("{:.0} MB", bytes as f64 / 1_000_000.0)
}

/// 速度文本（v0.3.48 起播放界面右下角下载速率复用）：`6_100_000` → `6.1 MB/s`，`512_000` → `512 KB/s`，
/// `1_250` → `1.3 KB/s`，`900` → `900 B/s`；0 / 非法 → `0 KB/s`。按 1000 进制，小数值只在 1~10 KB/s 时保留一位。
pub fn fmt_speed(bps: f64) -> String {
    if !bps.is_finite() || bps <= 0.0 {
        "0 KB/s".to_string()
    } else if bps >= 1_000_000_000.0 {
        format!("{:.2} GB/s", bps / 1_000_000_000.0)
    } else if bps >= 1_000_000.0 {
        format!("{:.1} MB/s", bps / 1_000_000.0)
    } else if bps >= 10_000.0 {
        format!("{:.0} KB/s", bps / 1_000.0)
    } else if bps >= 1_000.0 {
        format!("{:.1} KB/s", bps / 1_000.0)
    } else {
        format!("{:.0} B/s", bps.max(1.0))
    }
}

/// 设置页组件行右下角的状态文字（未安装 / 下载中 / 校验中 / 解压中 / 失败 / 已就绪）
pub fn row_status_text(id: CompId, ui: &RowUi) -> String {
    if let Some(p) = &ui.progress {
        if p.active() {
            return match p.phase {
                Phase::Connecting => "连接中…".to_string(),
                Phase::Downloading => format!(
                    "{:.0}% · {} / {} · {}",
                    p.frac() * 100.0,
                    fmt_mb(p.got),
                    fmt_mb(p.total),
                    fmt_speed(p.speed)
                ),
                Phase::Verifying => "校验中…".to_string(),
                Phase::Extracting => "解压并校验中…".to_string(),
                _ => String::new(),
            };
        }
    }
    if ui.installed {
        return match ui.verified {
            Some(true) => format!("已就绪 · {}", id.version()),
            Some(false) => "已就绪（手动放置的版本）".to_string(),
            None => "已就绪".to_string(),
        };
    }
    match &ui.last_err {
        Some(e) => format!("失败：{}", e),
        None => "未安装".to_string(),
    }
}

/// 投屏面板底部缺 ffmpeg 时的短状态文字（`dl` 为进行中的下载进度或失败信息）
pub fn cast_missing_hint(id: CompId, dl: Option<&Progress>, last_err: Option<&str>) -> (String, bool) {
    if let Some(p) = dl {
        if p.active() {
            return (
                match p.phase {
                    Phase::Connecting => format!("正在连接下载 {}…", id.title()),
                    Phase::Downloading => format!(
                        "正在下载 {} {:.0}% · {}",
                        id.title(),
                        p.frac() * 100.0,
                        fmt_speed(p.speed)
                    ),
                    Phase::Verifying => format!("正在校验 {}…", id.title()),
                    Phase::Extracting => format!("正在解压 {}…", id.title()),
                    _ => String::new(),
                },
                true,
            );
        }
    }
    let base = format!("缺少转码组件 {}（约 {}）", id.file_name(), approx_mb(id.file_size()));
    match last_err {
        Some(e) => (format!("{}：{}", base, e), false),
        None => (base, false),
    }
}

// ───────────────────────────── 下载与校验 ─────────────────────────────

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut s, "{:02x}", b);
    }
    s
}

fn io_msg(e: &std::io::Error) -> String {
    e.to_string().chars().take(120).collect()
}

fn short_err(s: &str) -> String {
    let t: String = s.chars().take(120).collect();
    t.replace('\n', " ")
}

enum DlErr {
    Cancelled,
    Failed(String),
}

struct SpeedSample {
    last_t: Instant,
    last_got: u64,
    speed: f64,
}

impl SpeedSample {
    fn new() -> Self {
        Self {
            last_t: Instant::now(),
            last_got: 0,
            speed: 0.0,
        }
    }
}

fn set_progress(progress: &Arc<Mutex<Progress>>, f: impl FnOnce(&mut Progress)) {
    if let Ok(mut p) = progress.lock() {
        f(&mut p);
    }
}

fn spawn_download(id: CompId, mirror: Option<String>) -> DownloadHandle {
    let shared = Arc::new(Mutex::new(Progress {
        phase: Phase::Connecting,
        got: 0,
        total: id.archive_size(),
        speed: 0.0,
        err: String::new(),
        dest: None,
    }));
    let cancel = Arc::new(AtomicBool::new(false));
    let s2 = shared.clone();
    let c2 = cancel.clone();
    let _ = std::thread::Builder::new()
        .name(format!("rb-comp-{}", id.key()))
        .spawn(move || {
            let res = run_download(id, mirror.as_deref(), &s2, &c2);
            if let Ok(mut st) = s2.lock() {
                match res {
                    Ok(path) => {
                        st.phase = Phase::Done;
                        st.got = st.total.max(st.got);
                        st.speed = 0.0;
                        st.dest = Some(path);
                        st.err.clear();
                    }
                    Err(DlErr::Cancelled) => {
                        st.phase = Phase::Cancelled;
                        st.speed = 0.0;
                    }
                    Err(DlErr::Failed(e)) => {
                        st.phase = Phase::Failed;
                        st.speed = 0.0;
                        st.err = e;
                    }
                }
            }
        });
    DownloadHandle {
        id,
        shared,
        cancel,
    }
}

fn cleanup(part: &Path, tmp: &Path) {
    let _ = std::fs::remove_file(part);
    let _ = std::fs::remove_file(tmp);
}

fn run_download(
    id: CompId,
    mirror: Option<&str>,
    progress: &Arc<Mutex<Progress>>,
    cancel: &Arc<AtomicBool>,
) -> Result<PathBuf, DlErr> {
    let dir = install_dir().to_path_buf();
    std::fs::create_dir_all(&dir)
        .map_err(|e| DlErr::Failed(format!("无法创建组件目录：{}", io_msg(&e))))?;
    let part = dir.join(format!("{}.part", id.archive()));
    let tmp = dir.join(format!("{}.tmp", id.file_name()));
    let url = archive_url(id, mirror);

    let mut cb = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30 * 60))
        .user_agent(crate::util::DEFAULT_UA);
    // 单元测试下载到本机临时 HTTP 服务：禁用任何系统 / 环境代理，避免 CI 主机代理把 127.0.0.1 也劫走
    #[cfg(test)]
    {
        cb = cb.no_proxy();
    }
    let client = cb
        .build()
        .map_err(|e| DlErr::Failed(format!("网络组件初始化失败：{}", short_err(&e.to_string()))))?;

    set_progress(progress, |p| {
        p.phase = Phase::Connecting;
        p.got = 0;
        p.total = id.archive_size();
        p.speed = 0.0;
        p.err.clear();
        p.dest = None;
    });

    let mut resp = client.get(&url).send().map_err(|e| {
        if e.is_timeout() || e.is_connect() {
            DlErr::Failed(
                "连接超时，请检查网络；可在 native.json 配置 component_mirror 换下载源".to_string(),
            )
        } else {
            // 带上错误链（如 connection refused / 代理握手失败 / 证书错误），一条文案就能定位原因
            let mut msg = e.to_string();
            let mut cur = std::error::Error::source(&e);
            while let Some(c) = cur {
                msg.push_str(" <- ");
                msg.push_str(&c.to_string());
                cur = c.source();
            }
            let clipped: String = msg.chars().take(160).collect();
            DlErr::Failed(format!("网络错误：{}", clipped))
        }
    })?;
    let status = resp.status();
    if !status.is_success() {
        return Err(DlErr::Failed(format!(
            "下载地址不可用（HTTP {}）",
            status.as_u16()
        )));
    }
    let total = resp
        .content_length()
        .filter(|n| *n > 0)
        .unwrap_or_else(|| id.archive_size());

    let file = std::fs::File::create(&part)
        .map_err(|e| DlErr::Failed(format!("无法写入组件目录（请检查磁盘空间与权限）：{}", io_msg(&e))))?;
    let mut w = std::io::BufWriter::with_capacity(256 * 1024, file);
    let mut buf = vec![0u8; 64 * 1024];
    let mut hasher = Sha256::new();
    let mut got: u64 = 0;
    let mut sample = SpeedSample::new();
    set_progress(progress, |p| {
        p.phase = Phase::Downloading;
        p.got = 0;
        p.total = total;
        p.speed = 0.0;
    });
    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(w);
            cleanup(&part, &tmp);
            return Err(DlErr::Cancelled);
        }
        let n = match resp.read(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                cleanup(&part, &tmp);
                return Err(DlErr::Failed(format!("下载中断：{}", short_err(&e.to_string()))));
            }
        };
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        if let Err(e) = w.write_all(&buf[..n]) {
            cleanup(&part, &tmp);
            return Err(DlErr::Failed(format!(
                "写入失败（磁盘空间不足？）：{}",
                io_msg(&e)
            )));
        }
        got += n as u64;
        let now = Instant::now();
        let dt = now.duration_since(sample.last_t).as_secs_f64();
        if dt >= 0.12 {
            sample.speed = (got.saturating_sub(sample.last_got)) as f64 / dt;
            sample.last_t = now;
            sample.last_got = got;
        }
        set_progress(progress, |p| {
            p.phase = Phase::Downloading;
            p.got = got;
            p.total = total;
            p.speed = sample.speed;
        });
    }
    if let Err(e) = w.flush() {
        drop(w);
        cleanup(&part, &tmp);
        return Err(DlErr::Failed(format!("写入失败：{}", io_msg(&e))));
    }
    drop(w);
    if cancel.load(Ordering::Relaxed) {
        cleanup(&part, &tmp);
        return Err(DlErr::Cancelled);
    }

    // 1) 校验组件包（zip）SHA-256
    set_progress(progress, |p| {
        p.phase = Phase::Verifying;
        p.got = p.total.max(got);
        p.speed = 0.0;
    });
    let zip_ok = hex(&hasher.finalize()) == id.archive_sha256();
    if !zip_ok {
        cleanup(&part, &tmp);
        return Err(DlErr::Failed(
            "文件校验失败（SHA-256 不一致），已删除临时文件；请重试或换下载源".to_string(),
        ));
    }

    // 2) 解压并校验文件
    set_progress(progress, |p| p.phase = Phase::Extracting);
    let res = extract_entry(&part, id, &tmp, cancel);
    if !res {
        cleanup(&part, &tmp);
        if cancel.load(Ordering::Relaxed) {
            return Err(DlErr::Cancelled);
        }
        return Err(DlErr::Failed(format!(
            "组件文件校验失败（解压后的 {} 与内置清单不一致）",
            id.file_name()
        )));
    }
    if cancel.load(Ordering::Relaxed) {
        cleanup(&part, &tmp);
        return Err(DlErr::Cancelled);
    }
    let final_path = dir.join(id.file_name());
    if let Err(e) = std::fs::rename(&tmp, &final_path) {
        cleanup(&part, &tmp);
        return Err(DlErr::Failed(format!(
            "无法写入 {}（文件可能正被占用，请关闭正在使用它的播放后重试）：{}",
            id.file_name(),
            io_msg(&e)
        )));
    }
    let _ = std::fs::remove_file(&part);
    Ok(final_path)
}

/// 从组件包解压条目到 `out` 并校验大小 / SHA-256；成功返回 true（失败原因由调用方统一给出）
fn extract_entry(archive: &Path, id: CompId, out: &Path, cancel: &Arc<AtomicBool>) -> bool {
    let file = match std::fs::File::open(archive) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut za = match zip::ZipArchive::new(file) {
        Ok(z) => z,
        Err(_) => return false,
    };
    let mut entry = match za.by_name(id.file_name()) {
        Ok(e) => e,
        Err(_) => return false,
    };
    let out_file = match std::fs::File::create(out) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut w = std::io::BufWriter::with_capacity(256 * 1024, out_file);
    let mut h = Sha256::new();
    let mut size: u64 = 0;
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        let n = match entry.read(&mut buf) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        if w.write_all(&buf[..n]).is_err() {
            return false;
        }
        size += n as u64;
    }
    if w.flush().is_err() {
        return false;
    }
    drop(w);
    drop(entry);
    size == id.file_size() && hex(&h.finalize()) == id.file_sha256()
}

/// 校验已安装组件文件是否与内置组件包一致（后台线程调用；返回 Ok(true/false) 或错误文案）
pub fn verify_installed(id: CompId) -> Result<bool, String> {
    let path = locate(id).ok_or_else(|| format!("未找到 {}", id.file_name()))?;
    let mut f =
        std::fs::File::open(&path).map_err(|e| format!("无法读取 {}：{}", path.display(), io_msg(&e)))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| io_msg(&e))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()) == id.file_sha256())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn component_specs_are_pinned_and_consistent() {
        for id in CompId::ALL {
            assert!(id.archive().ends_with(".zip"));
            assert!(id.archive_sha256().len() == 64 && id.file_sha256().len() == 64);
            assert!(id.archive_size() > 1_000_000 && id.archive_size() < id.file_size());
            assert!(id.file_size() > 50_000_000);
            // 清单里的大小与哈希为固定值（r1）：防止误改
            assert_eq!(id.version(), "r1");
        }
        assert_eq!(CompId::Ffmpeg.file_name(), "ffmpeg.exe");
        assert_eq!(CompId::Mpv.file_name(), "libmpv-2.dll");
        assert_eq!(CompId::Ffmpeg.archive_size(), 38_876_033);
        assert_eq!(CompId::Mpv.file_size(), 123_267_584);
    }

    #[test]
    fn urls_default_to_release_tag_and_follow_mirror() {
        // 无环境变量、无镜像：默认 GitHub Release 固定标签
        if std::env::var_os("RUSTBOX_COMPONENT_MIRROR").is_none() {
            assert_eq!(resolve_base(None), DEFAULT_BASE);
        }
        let u = archive_url(CompId::Ffmpeg, None);
        assert_eq!(
            u,
            "https://github.com/xyztony1985/RustBox/releases/download/components-1/ffmpeg.exe.zip"
        );
        assert!(archive_url(CompId::Mpv, None).ends_with("/libmpv-2.dll.zip"));
        // native.json 的 component_mirror：末尾有无斜杠都行，后面直接拼包名
        assert_eq!(
            archive_url(CompId::Mpv, Some("https://mirror.example.com/rb")),
            "https://mirror.example.com/rb/libmpv-2.dll.zip"
        );
        assert_eq!(
            archive_url(CompId::Ffmpeg, Some("  https://m.example/x/  ")),
            "https://m.example/x/ffmpeg.exe.zip"
        );
        assert_eq!(mirror_label(None), "GitHub Release");
        assert_eq!(mirror_label(Some("https://m.example/x/")), "https://m.example/x");
        // 空串 / 纯空白视为未配置
        assert_eq!(resolve_base(Some("   ")), DEFAULT_BASE);
    }

    #[test]
    fn size_speed_and_progress_text_are_human_readable() {
        assert_eq!(fmt_mb(38_876_033), "38.9 MB");
        assert_eq!(fmt_mb(105_423_872), "105.4 MB");
        assert_eq!(fmt_mb(1_500_000_000), "1.50 GB");
        assert_eq!(approx_mb(105_423_872), "105 MB");
        assert_eq!(approx_mb(123_267_584), "123 MB");
        assert_eq!(fmt_speed(6_100_000.0), "6.1 MB/s");
        assert_eq!(fmt_speed(512_000.0), "512 KB/s");
        assert_eq!(fmt_speed(0.0), "0 KB/s");
        // v0.3.48：友好化分段——1 GB/s / 10 MB 级保留一位、1~10 KB/s 一位小数、低于 1 KB/s 用 B/s
        assert_eq!(fmt_speed(1_250_000_000.0), "1.25 GB/s");
        assert_eq!(fmt_speed(12_340_000.0), "12.3 MB/s");
        assert_eq!(fmt_speed(12_340.0), "12 KB/s");
        assert_eq!(fmt_speed(1_250.0), "1.2 KB/s");
        assert_eq!(fmt_speed(900.0), "900 B/s");
        assert_eq!(fmt_speed(0.2), "1 B/s");
        assert_eq!(fmt_speed(f64::NAN), "0 KB/s");
        assert_eq!(fmt_speed(-5.0), "0 KB/s");
        let p = Progress {
            phase: Phase::Downloading,
            got: 16_000_000,
            total: 38_876_033,
            speed: 6_100_000.0,
            err: String::new(),
            dest: None,
        };
        assert!((p.frac() - 0.4116).abs() < 0.002);
        let ui = RowUi {
            installed: false,
            verified: None,
            progress: Some(p.clone()),
            last_err: None,
        };
        let t = row_status_text(CompId::Ffmpeg, &ui);
        assert!(t.starts_with("41% · 16.0 MB / 38.9 MB · 6.1 MB/s"), "{t}");
        // 连接中 / 校验中 / 解压中 / 完成态
        let mut q = p.clone();
        q.phase = Phase::Connecting;
        let ui_q = RowUi { progress: Some(q), ..ui.clone() };
        assert_eq!(row_status_text(CompId::Ffmpeg, &ui_q), "连接中…");
        let mut q2 = p.clone();
        q2.phase = Phase::Verifying;
        let ui_q2 = RowUi { progress: Some(q2), ..ui.clone() };
        assert_eq!(row_status_text(CompId::Ffmpeg, &ui_q2), "校验中…");
        let mut q3 = p.clone();
        q3.phase = Phase::Extracting;
        let ui_q3 = RowUi { progress: Some(q3), ..ui.clone() };
        assert_eq!(row_status_text(CompId::Ffmpeg, &ui_q3), "解压并校验中…");
        // 已安装三态
        let base = RowUi { installed: true, verified: None, progress: None, last_err: None };
        assert_eq!(row_status_text(CompId::Ffmpeg, &base), "已就绪");
        assert_eq!(
            row_status_text(CompId::Ffmpeg, &RowUi { verified: Some(true), ..base.clone() }),
            "已就绪 · r1"
        );
        assert_eq!(
            row_status_text(CompId::Mpv, &RowUi { verified: Some(false), ..base.clone() }),
            "已就绪（手动放置的版本）"
        );
        // 未安装：普通 / 失败
        let miss = RowUi { installed: false, verified: None, progress: None, last_err: None };
        assert_eq!(row_status_text(CompId::Mpv, &miss), "未安装");
        let fail = RowUi { last_err: Some("下载地址不可用（HTTP 404）".into()), ..miss };
        assert_eq!(row_status_text(CompId::Mpv, &fail), "失败：下载地址不可用（HTTP 404）");
    }

    #[test]
    fn cast_missing_hint_covers_download_states() {
        let (h, active) = cast_missing_hint(CompId::Ffmpeg, None, None);
        assert_eq!(h, "缺少转码组件 ffmpeg.exe（约 105 MB）");
        assert!(!active);
        let (h2, _) = cast_missing_hint(CompId::Ffmpeg, None, Some("HTTP 404"));
        assert!(h2.contains("缺少转码组件 ffmpeg.exe") && h2.contains("HTTP 404"), "{h2}");
        let mut p = Progress {
            phase: Phase::Downloading,
            got: 16_000_000,
            total: 38_876_033,
            speed: 6_100_000.0,
            err: String::new(),
            dest: None,
        };
        let (h3, active3) = cast_missing_hint(CompId::Ffmpeg, Some(&p), None);
        assert!(active3);
        assert_eq!(h3, "正在下载 ffmpeg.exe 41% · 6.1 MB/s");
        p.phase = Phase::Connecting;
        assert_eq!(cast_missing_hint(CompId::Ffmpeg, Some(&p), None).0, "正在连接下载 ffmpeg.exe…");
        p.phase = Phase::Verifying;
        assert_eq!(cast_missing_hint(CompId::Ffmpeg, Some(&p), None).0, "正在校验 ffmpeg.exe…");
        p.phase = Phase::Extracting;
        assert_eq!(cast_missing_hint(CompId::Ffmpeg, Some(&p), None).0, "正在解压 ffmpeg.exe…");
    }

    #[test]
    fn extract_entry_reads_zip_and_checks_cancel() {
        // 用一个临时 zip 验证解压路径（条目名 / 读取 / 取消）
        let dir = std::env::temp_dir().join(format!("rb_comp_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let zpath = dir.join("t.zip");
        {
            let f = std::fs::File::create(&zpath).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opt = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("sample.bin", opt).unwrap();
            zw.write_all(b"hello rustbox component").unwrap();
            zw.finish().unwrap();
        }
        // 用一个假的 id 无法命中固定清单；这里只验证 extract_entry 对不存在条目 / 非法文件返回 false
        let out = dir.join("out.bin");
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(!extract_entry(&zpath, CompId::Ffmpeg, &out, &cancel));
        assert!(!extract_entry(&dir.join("missing.zip"), CompId::Ffmpeg, &out, &cancel));
        // 取消标记已置位：直接失败
        cancel.store(true, Ordering::Relaxed);
        assert!(!extract_entry(&zpath, CompId::Mpv, &out, &cancel));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn store_reports_failed_download_and_clears_error_on_retry() {
        // 不支持的协议：请求立刻失败，poll 返回 Failed 事件并记录原因
        // 注意：测试不碰进程级环境变量（并行跑会互相干扰），直接通过 mirror 参数传入
        let mut s = CompStore::default();
        assert!(s.start(CompId::Mpv, Some("ftp://127.0.0.1/".to_string())));
        // 进行中再次 start 被忽略
        assert!(!s.start(CompId::Mpv, Some("ftp://127.0.0.1/".to_string())));
        let mut events = Vec::new();
        for _ in 0..100 {
            events = s.poll();
            if !events.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            matches!(events.first(), Some(CompEvent::Failed(CompId::Mpv, e)) if !e.is_empty()),
            "{:?}",
            events
        );
        assert!(!s.is_downloading(CompId::Mpv));
        assert!(s.row(CompId::Mpv).last_err.is_some());
        // 再次开始下载会清掉上次失败原因
        assert!(s.start(CompId::Mpv, Some("ftp://127.0.0.1/".to_string())));
        assert!(s.row(CompId::Mpv).last_err.is_none());
        for _ in 0..100 {
            if !s.poll().is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn store_cancels_active_download_and_cleans_temp() {
        // 不走真实网络（GitHub windows runner 上 reqwest → 环回 HTTP 偶发 hyper "unexpected message"）：
        // 用假慢速任务验证 CompStore 的取消 → Cancelled 事件 → 临时文件清理 / 状态复位状态机。
        let mut s = CompStore::default();
        let part = install_dir().join(format!("{}.part", CompId::Ffmpeg.archive()));
        let _ = std::fs::remove_file(&part);
        assert!(s.start_fake_slow_download(CompId::Ffmpeg));
        // 等到进入下载阶段且临时文件已出现
        let mut mid = false;
        for _ in 0..200 {
            if let Some(p) = s.row(CompId::Ffmpeg).progress {
                if p.phase == Phase::Downloading && part.exists() {
                    mid = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(mid, "fake download never reached Downloading with .part on disk");
        assert!(s.is_downloading(CompId::Ffmpeg));
        // 下载中再次 start 被忽略
        assert!(!s.start_fake_slow_download(CompId::Ffmpeg));
        s.cancel(CompId::Ffmpeg);
        let mut events = Vec::new();
        for _ in 0..100 {
            events = s.poll();
            if !events.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(
            matches!(events.first(), Some(CompEvent::Cancelled(CompId::Ffmpeg))),
            "{:?}",
            events
        );
        assert!(!s.is_downloading(CompId::Ffmpeg));
        assert!(s.row(CompId::Ffmpeg).last_err.is_none());
        assert!(s.row(CompId::Ffmpeg).progress.is_none());
        // 临时文件已清理
        assert!(!part.exists(), "temp part file left behind: {}", part.display());
    }
}
