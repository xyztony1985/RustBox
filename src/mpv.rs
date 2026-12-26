//! libmpv 动态绑定：运行时加载 `libmpv-2.dll`，不参与编译期链接。
//!
//! 这样 exe 本身不依赖任何 mpv 的导入库，缺少 dll 时也能正常启动界面并给出提示。

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::PathBuf;

/// `MPV_FORMAT_*`
const FMT_FLAG: c_int = 3;
const FMT_INT64: c_int = 4;
const FMT_DOUBLE: c_int = 5;

/// `MPV_EVENT_*`
const EV_SHUTDOWN: c_int = 1;
const EV_END_FILE: c_int = 7;
const EV_FILE_LOADED: c_int = 8;

/// `MPV_END_FILE_REASON_*`
pub const REASON_EOF: i32 = 0;
pub const REASON_ERROR: i32 = 4;

#[repr(C)]
struct RawEvent {
    event_id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct RawEndFile {
    reason: c_int,
    error: c_int,
}

#[derive(Debug, Clone)]
pub enum MpvEvent {
    FileLoaded,
    EndFile {
        reason: i32,
        error: i32,
        error_text: String,
    },
    Shutdown,
}

#[derive(Clone, Copy)]
struct Lib {
    create: unsafe extern "system" fn() -> *mut c_void,
    set_option_string: unsafe extern "system" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    set_option: unsafe extern "system" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    initialize: unsafe extern "system" fn(*mut c_void) -> c_int,
    terminate_destroy: unsafe extern "system" fn(*mut c_void),
    command: unsafe extern "system" fn(*mut c_void, *const *const c_char) -> c_int,
    set_property_string: unsafe extern "system" fn(*mut c_void, *const c_char, *const c_char) -> c_int,
    get_property_string: unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_char,
    get_property: unsafe extern "system" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int,
    free: unsafe extern "system" fn(*mut c_void),
    wait_event: unsafe extern "system" fn(*mut c_void, f64) -> *const RawEvent,
    request_log_messages: unsafe extern "system" fn(*mut c_void, *const c_char) -> c_int,
    error_string: unsafe extern "system" fn(c_int) -> *const c_char,
}

impl Lib {
    unsafe fn load(path: &str) -> Result<Lib, String> {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let module = LoadLibraryW(wide.as_ptr());
        if module.is_null() {
            return Err(format!("无法加载 {}", path));
        }
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let name = concat!($name, "\0");
                let raw = GetProcAddress(module, name.as_ptr() as *const u8);
                // FARPROC 在不同 windows-sys 版本里可能是 Option<fn> 或裸指针，统一按 8 字节指针中转
                let p: *const () = std::mem::transmute_copy(&raw);
                if p.is_null() {
                    return Err(format!("{} 缺少符号 {}", path, $name));
                }
                std::mem::transmute::<*const (), $ty>(p)
            }};
        }
        Ok(Lib {
            create: sym!("mpv_create", unsafe extern "system" fn() -> *mut c_void),
            set_option_string: sym!(
                "mpv_set_option_string",
                unsafe extern "system" fn(*mut c_void, *const c_char, *const c_char) -> c_int
            ),
            set_option: sym!(
                "mpv_set_option",
                unsafe extern "system" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int
            ),
            initialize: sym!("mpv_initialize", unsafe extern "system" fn(*mut c_void) -> c_int),
            terminate_destroy: sym!("mpv_terminate_destroy", unsafe extern "system" fn(*mut c_void)),
            command: sym!(
                "mpv_command",
                unsafe extern "system" fn(*mut c_void, *const *const c_char) -> c_int
            ),
            set_property_string: sym!(
                "mpv_set_property_string",
                unsafe extern "system" fn(*mut c_void, *const c_char, *const c_char) -> c_int
            ),
            get_property_string: sym!(
                "mpv_get_property_string",
                unsafe extern "system" fn(*mut c_void, *const c_char) -> *mut c_char
            ),
            get_property: sym!(
                "mpv_get_property",
                unsafe extern "system" fn(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int
            ),
            free: sym!("mpv_free", unsafe extern "system" fn(*mut c_void)),
            wait_event: sym!(
                "mpv_wait_event",
                unsafe extern "system" fn(*mut c_void, f64) -> *const RawEvent
            ),
            request_log_messages: sym!(
                "mpv_request_log_messages",
                unsafe extern "system" fn(*mut c_void, *const c_char) -> c_int
            ),
            error_string: sym!(
                "mpv_error_string",
                unsafe extern "system" fn(c_int) -> *const c_char
            ),
        })
    }
}

pub struct Mpv {
    lib: Lib,
    handle: *mut c_void,
}

// mpv 的 command / set_property / get_property 都是线程安全的；
// 只有 wait_event 限定在单个线程（由事件线程独占）。
unsafe impl Send for Mpv {}
unsafe impl Sync for Mpv {}

fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).unwrap_or_else(|_| CString::new("").unwrap())
}

impl Mpv {
    /// 在 exe 同目录等位置查找 `libmpv-2.dll`。
    pub fn find_dll() -> Option<PathBuf> {
        let mut cands: Vec<PathBuf> = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                cands.push(dir.join("libmpv-2.dll"));
                cands.push(dir.join("mpv").join("libmpv-2.dll"));
                cands.push(dir.join("bin").join("libmpv-2.dll"));
                cands.push(dir.join("dll").join("libmpv-2.dll"));
            }
        }
        if let Some(p) = cands.iter().find(|p| p.is_file()) {
            return Some(p.clone());
        }
        None
    }

    /// 创建并初始化一个绑定到 `wid`（子窗口句柄）的 mpv 实例。
    pub fn new(wid: isize, ua: &str) -> Result<Mpv, String> {
        let dll = Mpv::find_dll()
            .ok_or_else(|| "未找到 libmpv-2.dll（请放到 tvbox.exe 同目录）".to_string())?;
        let lib = unsafe { Lib::load(&dll.to_string_lossy())? };
        let handle = unsafe { (lib.create)() };
        if handle.is_null() {
            return Err("mpv_create 失败".to_string());
        }
        let mpv = Mpv { lib, handle };
        // 初始化前的选项
        let ua = if ua.trim().is_empty() { crate::util::DEFAULT_UA } else { ua };
        for (k, v) in [
            ("terminal", "no"),
            ("config", "no"),
            ("load-scripts", "no"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("keep-open", "no"),
            ("idle", "yes"),
            ("hwdec", "auto-safe"),
            ("vo", "gpu"),
            ("cache", "yes"),
            ("user-agent", ua),
            ("referrer", ""),
        ("user-data", "RustBox"),
        ("title", "RustBox"),
            ("msg-level", "all=warn"),
            ("sub-auto", "no"),
            ("sid", "no"),
            ("ytdl", "no"),
            ("audio-client-name", "RustBox"),
            ("volume", "100"),
            ("volume-max", "130"),
            ("screenshot-directory", ""),
        ] {
            let (n, v) = (cstr(k), cstr(v));
            unsafe {
                (mpv.lib.set_option_string)(mpv.handle, n.as_ptr(), v.as_ptr());
            }
        }
        // 排障用：设置 TVBOX_MPV_LOG=<文件路径> 可把 mpv 的详细日志写到文件
        if let Ok(p) = std::env::var("TVBOX_MPV_LOG") {
            if !p.trim().is_empty() {
                mpv.set_opt("log-file", p.trim());
                mpv.set_opt("msg-level", "all=v");
            }
        }
        // wid 必须在 initialize 前通过 mpv_set_option 设置
        let wid_val: i64 = wid as i64;
        {
            let n = cstr("wid");
            let mut v = wid_val;
            unsafe {
                (mpv.lib.set_option)(
                    mpv.handle,
                    n.as_ptr(),
                    FMT_INT64,
                    &mut v as *mut i64 as *mut c_void,
                );
            }
        }
        let r = unsafe { (mpv.lib.initialize)(mpv.handle) };
        if r < 0 {
            let msg = format!("mpv 初始化失败: {}", mpv.error_string(r));
            unsafe { (mpv.lib.terminate_destroy)(mpv.handle) };
            return Err(msg);
        }
        let lvl = cstr("warn");
        unsafe {
            (mpv.lib.request_log_messages)(mpv.handle, lvl.as_ptr());
        }
        Ok(mpv)
    }

    pub fn error_string(&self, code: c_int) -> String {
        unsafe {
            let p = (self.lib.error_string)(code);
            if p.is_null() {
                String::new()
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        }
    }

    fn set_opt(&self, k: &str, v: &str) {
        let (k, v) = (cstr(k), cstr(v));
        unsafe {
            (self.lib.set_option_string)(self.handle, k.as_ptr(), v.as_ptr());
        }
    }

    pub fn set_prop(&self, k: &str, v: &str) {
        let (k, v) = (cstr(k), cstr(v));
        unsafe {
            (self.lib.set_property_string)(self.handle, k.as_ptr(), v.as_ptr());
        }
    }

    pub fn get_prop_string(&self, k: &str) -> Option<String> {
        let k = cstr(k);
        unsafe {
            let p = (self.lib.get_property_string)(self.handle, k.as_ptr());
            if p.is_null() {
                return None;
            }
            let s = CStr::from_ptr(p).to_string_lossy().into_owned();
            (self.lib.free)(p as *mut c_void);
            Some(s)
        }
    }

    pub fn get_prop_f64(&self, k: &str) -> Option<f64> {
        let k = cstr(k);
        let mut v: f64 = 0.0;
        let r = unsafe {
            (self.lib.get_property)(
                self.handle,
                k.as_ptr(),
                FMT_DOUBLE,
                &mut v as *mut f64 as *mut c_void,
            )
        };
        if r < 0 {
            None
        } else {
            Some(v)
        }
    }

    /// 读取整数属性（v0.3.14：视频信息面板读取分辨率 / 音频参数等）。
    pub fn get_prop_i64(&self, k: &str) -> Option<i64> {
        let k = cstr(k);
        let mut v: i64 = 0;
        let r = unsafe {
            (self.lib.get_property)(
                self.handle,
                k.as_ptr(),
                FMT_INT64,
                &mut v as *mut i64 as *mut c_void,
            )
        };
        if r < 0 {
            None
        } else {
            Some(v)
        }
    }

    pub fn get_prop_flag(&self, k: &str) -> Option<bool> {
        let k = cstr(k);
        let mut v: c_int = 0;
        let r = unsafe {
            (self.lib.get_property)(
                self.handle,
                k.as_ptr(),
                FMT_FLAG,
                &mut v as *mut c_int as *mut c_void,
            )
        };
        if r < 0 {
            None
        } else {
            Some(v != 0)
        }
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let cs: Vec<CString> = args.iter().map(|s| cstr(s)).collect();
        let mut ptrs: Vec<*const c_char> = cs.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        let r = unsafe { (self.lib.command)(self.handle, ptrs.as_ptr()) };
        if r < 0 {
            Err(self.error_string(r))
        } else {
            Ok(())
        }
    }

    /// 设置本次请求使用的 UA / Referer 后加载地址。
    ///
    /// 注意：不要用 `http-header-fields` 传多行头——mpv 把该选项按逗号分隔解析，
    /// 含 `\r\n` 会被 libcurl 当成非法参数直接报错；mpv 自带 user-agent / referrer 选项。
    pub fn loadfile(&self, url: &str, ua: &str, referer: &str) {
        let ua = if ua.trim().is_empty() { crate::util::DEFAULT_UA } else { ua };
        self.set_prop("user-agent", ua);
        self.set_prop("referrer", referer);
        let _ = self.command(&["loadfile", url, "replace"]);
    }

    pub fn stop(&self) {
        let _ = self.command(&["stop"]);
    }

    /// 仅由事件线程调用。
    fn wait_event(&self, timeout: f64) -> &RawEvent {
        unsafe { &*(self.lib.wait_event)(self.handle, timeout) }
    }

    fn terminate(&self) {
        unsafe { (self.lib.terminate_destroy)(self.handle) };
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        self.terminate();
    }
}

/// 启动 mpv 事件线程，把事件交给回调。
pub fn spawn_event_thread<F>(mpv: std::sync::Arc<Mpv>, on_event: F)
where
    F: Fn(MpvEvent) + Send + 'static,
{
    let _ = std::thread::Builder::new()
        .name("mpv-events".into())
        .spawn(move || loop {
            let ev = mpv.wait_event(0.25);
            match ev.event_id {
                0 => {}
                EV_SHUTDOWN => {
                    on_event(MpvEvent::Shutdown);
                    break;
                }
                EV_FILE_LOADED => {
                    on_event(MpvEvent::FileLoaded);
                }
                EV_END_FILE => {
                    let (reason, error) = if ev.data.is_null() {
                        (0, 0)
                    } else {
                        let e = unsafe { &*(ev.data as *const RawEndFile) };
                        (e.reason, e.error)
                    };
                    let error_text = if error != 0 { mpv.error_string(error) } else { String::new() };
                    on_event(MpvEvent::EndFile {
                        reason,
                        error,
                        error_text,
                    });
                }
                _ => {}
            }
        });
}
