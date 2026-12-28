//! WebView2 播放引擎（v0.3.22）。
//!
//! 为了分发时可以不带 120MB 的 `libmpv-2.dll`：系统装了 WebView2 Runtime 时默认用内嵌
//! WebView2 播放（加载本机 `http://127.0.0.1:<随机端口>/wv` 播放页，页面内 `<video>` + hls.js），
//! 否则回退到 libmpv。播放页 → Rust 走本机 `POST /api/wv/event`（页面 `fetch` 发 JSON 事件，
//! 由 `server::set_webview_sink` 转回 gui 消息循环），Rust → 页面走 `evaluate_script` 调
//! `window.__rb.cmd`；视频流统一走已有的 `/api/proxy`（补 Referer / UA、重写 m3u8、绕开 CORS）。
//!
//! 注意：不用 wry 的 `with_ipc_handler`——GNU 工具链 + wry 0.58 下它在 `build_as_child` 里会
//! 一直阻塞（`AddScriptToExecuteOnDocumentCreated` 等不到完成回调），实测挂死主线程。
//!
//! 引擎偏好保存在 `native.json` 的 `engine` 字段（`auto` / `webview2` / `mpv`）。

use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use crate::server::AppState;

// ───────────────────────────── 引擎偏好 ─────────────────────────────

/// 实际使用的播放引擎
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Engine {
    WebView2,
    Mpv,
}

/// 用户选择的播放引擎偏好（`native.json` 的 `engine`）
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum EnginePref {
    /// 自动：检测到 WebView2 Runtime 就用 WebView2，否则回退 MPV
    #[default]
    Auto,
    /// 指定 WebView2（未安装时若 libmpv 可用仍回退 MPV，避免无法播放）
    WebView2,
    /// 指定 MPV（需要 `libmpv-2.dll`；缺 DLL 时可在设置页「可选组件」按需下载）
    Mpv,
}

impl EnginePref {
    pub const ALL: [EnginePref; 3] = [EnginePref::Auto, EnginePref::WebView2, EnginePref::Mpv];

    pub fn as_str(self) -> &'static str {
        match self {
            EnginePref::Auto => "auto",
            EnginePref::WebView2 => "webview2",
            EnginePref::Mpv => "mpv",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "webview2" | "webview" | "wv2" => EnginePref::WebView2,
            "mpv" | "libmpv" => EnginePref::Mpv,
            _ => EnginePref::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            EnginePref::Auto => "自动",
            EnginePref::WebView2 => "WebView2",
            EnginePref::Mpv => "MPV",
        }
    }
}

/// 按偏好与组件可用情况决定实际引擎（纯函数，便于单测）。
/// - 自动：WebView2 可用 → WebView2；否则 MPV 可用 → MPV；都没有 → 报错说明。
/// - 显式 WebView2：WebView2 可用 → WebView2；否则 MPV 可用 → 回退 MPV；都没有 → 报错。
/// - 显式 MPV：MPV 可用 → MPV；否则报错（提示缺少 libmpv-2.dll，可在设置页「可选组件」下载）。
pub fn resolve_engine(pref: EnginePref, webview_ok: bool, mpv_ok: bool) -> Result<Engine, String> {
    match pref {
        EnginePref::Auto => {
            if webview_ok {
                Ok(Engine::WebView2)
            } else if mpv_ok {
                Ok(Engine::Mpv)
            } else {
                Err("未检测到可用的播放引擎：系统缺少 WebView2 Runtime，也未找到 libmpv-2.dll。请在设置里检查播放引擎，或安装 WebView2 Runtime / 把 libmpv-2.dll 放到 rustbox.exe 同目录。".to_string())
            }
        }
        EnginePref::WebView2 => {
            if webview_ok {
                Ok(Engine::WebView2)
            } else if mpv_ok {
                Ok(Engine::Mpv)
            } else {
                Err("未检测到 WebView2 Runtime：请安装 Microsoft Edge WebView2 Runtime，或在设置里把播放引擎切换为 MPV。".to_string())
            }
        }
        EnginePref::Mpv => {
            if mpv_ok {
                Ok(Engine::Mpv)
            } else {
                Err("未找到 libmpv-2.dll：请在设置页「可选组件」里下载，或把它放到 rustbox.exe 同目录后重试。".to_string())
            }
        }
    }
}

/// 判断地址是否是 HLS（m3u8）流：WebView2 播放页据此决定用 hls.js 还是 `<video src>` 直连。
pub fn is_hls_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    let path = u.split(['?', '#']).next().unwrap_or("");
    path.ends_with(".m3u8") || path.contains(".m3u8")
}

// ───────────────────────────── WebView2 检测 ─────────────────────────────

/// WebView2 Runtime 在注册表里的产品键（微软官方固定 GUID）
const WV2_CLIENT_KEY: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";

fn version_ok(v: &str) -> bool {
    let v = v.trim();
    !v.is_empty() && v != "0.0.0.0"
}

/// 检测系统安装的 WebView2 Runtime 版本号（已缓存）。未安装返回 None。
pub fn webview2_version() -> Option<String> {
    static CACHE: OnceLock<Option<String>> = OnceLock::new();
    CACHE.get_or_init(detect_webview2_version).clone()
}

/// 系统是否装有 WebView2 Runtime（检测结果缓存，设置页每帧调用也很快）。
pub fn webview2_installed() -> bool {
    webview2_version().is_some()
}

#[cfg(windows)]
fn detect_webview2_version() -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    let hkcu = format!("Software\\Microsoft\\EdgeUpdate\\Clients\\{}", WV2_CLIENT_KEY);
    let hklm_wow = format!(
        "SOFTWARE\\WOW6432Node\\Microsoft\\EdgeUpdate\\Clients\\{}",
        WV2_CLIENT_KEY
    );
    let hklm = format!("SOFTWARE\\Microsoft\\EdgeUpdate\\Clients\\{}", WV2_CLIENT_KEY);
    for (root, sub) in [
        (HKEY_LOCAL_MACHINE, hklm_wow.as_str()),
        (HKEY_LOCAL_MACHINE, hklm.as_str()),
        (HKEY_CURRENT_USER, hkcu.as_str()),
    ] {
        if let Some(v) = read_reg_sz(root, sub, "pv") {
            if version_ok(&v) {
                return Some(v);
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn detect_webview2_version() -> Option<String> {
    None
}

#[cfg(windows)]
fn read_reg_sz(
    root: windows_sys::Win32::System::Registry::HKEY,
    subkey: &str,
    value: &str,
) -> Option<String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, KEY_READ,
    };

    let sub: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let mut key: HKEY = std::ptr::null_mut();
    let rc = unsafe { RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_READ, &mut key) };
    if rc != 0 {
        return None;
    }
    let name: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let mut ty: u32 = 0;
    let mut size: u32 = 0;
    let rc = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut ty,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if rc != 0 || size == 0 || size > 4096 {
        unsafe { RegCloseKey(key) };
        return None;
    }
    let mut buf = vec![0u16; (size as usize + 1) / 2 + 1];
    let mut sz = size;
    let rc = unsafe {
        RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null(),
            &mut ty,
            buf.as_mut_ptr() as *mut u8,
            &mut sz,
        )
    };
    unsafe { RegCloseKey(key) };
    if rc != 0 {
        return None;
    }
    let n = (sz as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..n]);
    Some(s.trim_matches('\0').trim().to_string())
}

// ───────────────────────────── 本机播放服务 ─────────────────────────────

/// 确保本机 HTTP 服务已启动（原生模式下只给 WebView2 播放页与 /api/proxy 用，绑定 127.0.0.1 随机端口），
/// 返回端口。进程内只启动一次。
pub fn ensure_local_server(rt: &tokio::runtime::Runtime, state: AppState) -> Result<u16, String> {
    ensure_server(
        rt,
        state,
        &LOCAL_PORT,
        &LOCAL_START_LOCK,
        "127.0.0.1:0",
        "本机播放服务启动失败",
    )
}

/// 确保局域网 HTTP 服务已启动（v0.3.53：本地视频投屏直连，绑定 0.0.0.0 随机端口），返回端口。
/// 与 `ensure_local_server` 共用同一套路由（含 `/local/{token}` 文件流），进程内只启动一次。
pub fn ensure_lan_server(rt: &tokio::runtime::Runtime, state: AppState) -> Result<u16, String> {
    ensure_server(
        rt,
        state,
        &LAN_PORT,
        &LAN_START_LOCK,
        "0.0.0.0:0",
        "局域网文件服务启动失败",
    )
}

static LOCAL_PORT: OnceLock<Mutex<Option<u16>>> = OnceLock::new();
static LOCAL_START_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static LAN_PORT: OnceLock<Mutex<Option<u16>>> = OnceLock::new();
static LAN_START_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn ensure_server(
    rt: &tokio::runtime::Runtime,
    state: AppState,
    cell: &'static OnceLock<Mutex<Option<u16>>>,
    start_lock: &'static OnceLock<Mutex<()>>,
    bind: &'static str,
    err_prefix: &'static str,
) -> Result<u16, String> {
    let cell = cell.get_or_init(|| Mutex::new(None));
    if let Some(p) = *cell.lock().unwrap_or_else(|e| e.into_inner()) {
        return Ok(p);
    }
    let _guard = start_lock
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(p) = *cell.lock().unwrap_or_else(|e| e.into_inner()) {
        return Ok(p);
    }
    let port = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind(bind)
            .await
            .map_err(|e| format!("{}：{}", err_prefix, e))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("{}：{}", err_prefix, e))?
            .port();
        let app = crate::server::app_router(state);
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Ok::<u16, String>(port)
    })?;
    *cell.lock().unwrap_or_else(|e| e.into_inner()) = Some(port);
    Ok(port)
}

/// WebView2 加载地址换算：http(s) 流走本机 /api/proxy（补 UA / Referer、重写 m3u8）；
/// 本机文件服务地址（`http://127.0.0.1:<本机端口>/...`，如 `/local/<token>`）与本地路径原样加载（v0.3.53）。
fn map_load_url(url: &str, port: u16, ua: &str, referer: &str) -> String {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return url.to_string();
    }
    let local_prefix = format!("http://127.0.0.1:{}", port);
    if url.starts_with(&local_prefix) {
        return url.to_string();
    }
    let p = crate::proxy::build_proxy_url(url, Some(referer), Some(ua));
    format!("http://127.0.0.1:{}{}", port, p)
}

// ───────────────────────────── WebView2 实例 ─────────────────────────────

#[cfg(windows)]
mod imp {
    use std::num::NonZeroIsize;

    use raw_window_handle::{
        HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
    };

    /// 把一个裸 HWND 包装成 `HasWindowHandle`，供 wry 的 `build_as_child` 使用。
    pub struct ParentWindow(pub isize);

    impl HasWindowHandle for ParentWindow {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let Some(nz) = NonZeroIsize::new(self.0) else {
                return Err(HandleError::Unavailable);
            };
            let raw = RawWindowHandle::Win32(Win32WindowHandle::new(nz));
            Ok(unsafe { WindowHandle::borrow_raw(raw) })
        }
    }
}

/// 内嵌的 WebView2 播放器：承载一个指向本机播放页的子窗口。
pub struct WebEngine {
    view: wry::WebView,
    port: u16,
    /// 播放页是否已加载完成（可以接收命令）
    ready: bool,
    /// 页面就绪前排队的命令（按顺序在 ready 后补发）
    queue: Vec<Value>,
    visible: bool,
}

impl WebEngine {
    /// 创建 WebView2 子窗口并加载本机播放页（初始隐藏）。
    pub fn create(
        rt: &tokio::runtime::Runtime,
        state: AppState,
        parent_hwnd: isize,
        data_dir: &Path,
    ) -> Result<WebEngine, String> {
        if parent_hwnd == 0 {
            return Err("主窗口尚未就绪，请稍后重试".to_string());
        }
        tracing::info!("webview: 启动本机播放服务…");
        let port = ensure_local_server(rt, state)?;
        let url = format!("http://127.0.0.1:{}/wv", port);
        tracing::info!("webview: 创建 WebView2 子窗口 url={}", url);
        let user_dir = data_dir.join("webview2");
        let _ = std::fs::create_dir_all(&user_dir);

        let mut ctx = wry::WebContext::new(Some(user_dir));
        let parent = imp::ParentWindow(parent_hwnd);
        let devtools = std::env::var_os("RUSTBOX_WV_DEVTOOLS").is_some();
        let view = wry::WebViewBuilder::new_with_web_context(&mut ctx)
            .with_url(&url)
            .with_background_color((0, 0, 0, 255))
            .with_visible(false)
            .with_focused(false)
            .with_autoplay(true)
            .with_devtools(devtools)
            .build_as_child(&parent)
            .map_err(|e| format!("WebView2 初始化失败：{}", e))?;
        tracing::info!("webview: 子窗口创建完成");

        // 避免容器窗口抢走键盘焦点（播放快捷键仍由主窗口的 egui 处理）
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, WS_EX_NOACTIVATE,
            };
            use wry::WebViewExtWindows;
            let hwnd = view.hwnd().0 as isize as windows_sys::Win32::Foundation::HWND;
            unsafe {
                let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex | WS_EX_NOACTIVATE as u32) as isize);
            }
        }

        Ok(WebEngine {
            view,
            port,
            ready: false,
            queue: Vec::new(),
            visible: false,
        })
    }

    /// 播放页就绪：补发排队命令。
    pub fn on_ready(&mut self) {
        if self.ready {
            return;
        }
        tracing::info!("webview: 播放页就绪，补发 {} 条命令", self.queue.len());
        self.ready = true;
        for c in std::mem::take(&mut self.queue) {
            self.eval(&c);
        }
    }

    fn eval(&self, cmd: &Value) {
        let js = format!("window.__rb && window.__rb.cmd({});", cmd);
        tracing::debug!("webview: eval {}", js);
        if let Err(e) = self.view.evaluate_script(&js) {
            tracing::debug!("webview evaluate_script 失败: {}", e);
        }
    }

    /// 发送一条命令给播放页（页面未就绪时先排队）。
    pub fn send(&mut self, cmd: Value) {
        if self.ready {
            self.eval(&cmd);
        } else if self.queue.len() < 128 {
            self.queue.push(cmd);
        }
    }

    /// 加载片源：地址走本机 `/api/proxy`（补 UA / Referer、重写 m3u8），按扩展名区分 HLS / 直链；
    /// 本机文件服务地址（`/local/<token>`）与本地路径原样加载（v0.3.53）。
    pub fn load(&mut self, url: &str, ua: &str, referer: &str, volume: f64) {
        let url = url.trim();
        let target = map_load_url(url, self.port, ua, referer);
        self.send(json!({
            "c": "load",
            "url": target,
            "hls": is_hls_url(url),
            "vol": volume,
        }));
    }

    pub fn play(&mut self) {
        self.send(json!({ "c": "play" }));
    }

    pub fn pause(&mut self) {
        self.send(json!({ "c": "pause" }));
    }

    pub fn seek(&mut self, sec: f64) {
        if sec.is_finite() && sec >= 0.0 {
            self.send(json!({ "c": "seek", "t": sec }));
        }
    }

    pub fn stop(&mut self) {
        self.queue.clear();
        self.send(json!({ "c": "stop" }));
    }

    /// 同步视频区位置与大小（逻辑坐标，相对主窗口客户区左上角）。
    pub fn set_bounds(&self, x: f32, y: f32, w: f32, h: f32) {
        let rect = wry::Rect {
            position: wry::dpi::LogicalPosition::new(x, y).into(),
            size: wry::dpi::LogicalSize::new(w.max(1.0), h.max(1.0)).into(),
        };
        if let Err(e) = self.view.set_bounds(rect) {
            tracing::debug!("webview set_bounds 失败: {}", e);
        }
    }

    /// 显示 / 隐藏播放画面（投屏、面板打开时隐藏）。
    pub fn set_visible(&mut self, visible: bool) {
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        tracing::debug!("webview: set_visible({})", visible);
        if let Err(e) = self.view.set_visible(visible) {
            tracing::debug!("webview set_visible 失败: {}", e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_pref_roundtrip() {
        assert_eq!(EnginePref::parse(""), EnginePref::Auto);
        assert_eq!(EnginePref::parse("AUTO"), EnginePref::Auto);
        assert_eq!(EnginePref::parse("webview2"), EnginePref::WebView2);
        assert_eq!(EnginePref::parse(" mpv "), EnginePref::Mpv);
        for p in EnginePref::ALL {
            assert_eq!(EnginePref::parse(p.as_str()), p);
        }
    }

    #[test]
    fn auto_prefers_webview2_then_mpv() {
        assert_eq!(resolve_engine(EnginePref::Auto, true, true), Ok(Engine::WebView2));
        assert_eq!(resolve_engine(EnginePref::Auto, true, false), Ok(Engine::WebView2));
        assert_eq!(resolve_engine(EnginePref::Auto, false, true), Ok(Engine::Mpv));
        let e = resolve_engine(EnginePref::Auto, false, false).unwrap_err();
        assert!(e.contains("WebView2") && e.contains("libmpv-2.dll"), "{}", e);
    }

    #[test]
    fn explicit_webview2_falls_back_to_mpv_when_missing() {
        assert_eq!(resolve_engine(EnginePref::WebView2, true, false), Ok(Engine::WebView2));
        assert_eq!(resolve_engine(EnginePref::WebView2, false, true), Ok(Engine::Mpv));
        let e = resolve_engine(EnginePref::WebView2, false, false).unwrap_err();
        assert!(e.contains("WebView2 Runtime"), "{}", e);
    }

    #[test]
    fn explicit_mpv_requires_dll() {
        assert_eq!(resolve_engine(EnginePref::Mpv, true, true), Ok(Engine::Mpv));
        let e = resolve_engine(EnginePref::Mpv, true, false).unwrap_err();
        assert!(e.contains("libmpv-2.dll"), "{}", e);
    }

    #[test]
    fn hls_url_detection() {
        assert!(is_hls_url("https://cdn.example.com/a/b/index.m3u8"));
        assert!(is_hls_url("https://cdn.example.com/a/b/index.M3U8?token=1"));
        assert!(is_hls_url("http://x.com/live/play.m3u8#frag"));
        assert!(!is_hls_url("https://cdn.example.com/v/video.mp4"));
        assert!(!is_hls_url("https://cdn.example.com/v/video.mp4?name=m3u8.txt"));
    }

    #[test]
    fn map_load_url_keeps_local_media_and_proxies_remote() {
        // 本机文件服务地址原样放行（v0.3.53 本地视频）
        let local = "http://127.0.0.1:45678/local/abcd1234";
        assert_eq!(map_load_url(local, 45678, "", ""), local);
        // 本地路径原样
        assert_eq!(map_load_url(r"D:\Movies\a.mp4", 45678, "", ""), r"D:\Movies\a.mp4");
        // 远端 http(s) 仍包 /api/proxy
        let out = map_load_url("https://cdn.example.com/v/a.m3u8", 45678, "UA", "https://ref");
        assert!(out.starts_with("http://127.0.0.1:45678/api/proxy"), "{}", out);
    }

    #[test]
    fn webview2_version_string_validation() {
        assert!(version_ok("120.0.2210.144"));
        assert!(!version_ok(""));
        assert!(!version_ok("0.0.0.0"));
        assert!(!version_ok("   "));
    }
}
