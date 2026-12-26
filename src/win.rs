//! Win32 小工具：在 egui 主窗口里创建一个用于承载 mpv 画面的子窗口，以及查找主窗口句柄。

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU8, Ordering};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmGetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, EndPaint, FillRect, GetStockObject, InvalidateRect, StretchDIBits,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLACK_BRUSH, DIB_RGB_COLORS, PAINTSTRUCT, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_LBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows,
    GetClientRect, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, LoadCursorW, RegisterClassW, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, GWLP_WNDPROC, GWL_STYLE, IDC_ARROW, IDC_HAND, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
    SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOVE, WM_PAINT, WM_SHOWWINDOW, WM_SIZE,
    WM_WINDOWPOSCHANGED, WNDCLASSW, WNDPROC, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

/// `WM_MOUSELEAVE`（0x02A3）在 windows-sys 的 Win32_UI_Controls 模块里，未启用该特性，这里自定。
const WM_MOUSELEAVE: u32 = 0x02A3;

unsafe extern "system" fn child_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                let brush = GetStockObject(BLACK_BRUSH);
                let mut rc = ps.rcPaint;
                FillRect(hdc, &mut rc, brush);
                EndPaint(hwnd, &ps);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// 查找本进程的主窗口（标题非空且可见的顶层窗口）。
pub fn find_main_window() -> Option<HWND> {
    let pid = std::process::id();
    let mut out = (pid, std::ptr::null_mut::<std::ffi::c_void>());
    unsafe {
        EnumWindows(Some(enum_cb), &mut out as *mut _ as LPARAM);
    }
    if out.1.is_null() {
        None
    } else {
        Some(out.1)
    }
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lp: LPARAM) -> i32 {
    let out = &mut *(lp as *mut (u32, HWND));
    let mut wpid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut wpid);
    if wpid == out.0 && IsWindowVisible(hwnd) != 0 {
        let mut buf = [0u16; 128];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), 128);
        if n > 0 {
            out.1 = hwnd;
            return 0;
        }
    }
    1
}

/// 给主窗口加上 WS_CLIPCHILDREN，避免 OpenGL 画面盖住视频子窗口。
pub fn ensure_clip_children(parent: HWND) {
    unsafe {
        let style = GetWindowLongPtrW(parent, GWL_STYLE) as u32;
        if style & WS_CLIPCHILDREN == 0 {
            SetWindowLongPtrW(parent, GWL_STYLE, (style | WS_CLIPCHILDREN) as isize);
        }
    }
}

/// 本进程从 exe 图标资源加载的 (小图标, 大图标) 句柄（只加载一次）。
static WINDOW_ICONS: std::sync::OnceLock<(isize, isize)> = std::sync::OnceLock::new();

/// 从 exe 内嵌的图标资源组（`build.rs` 写入：`RT_GROUP_ICON` id = 1，含 16–256px 共 9 档）
/// 按当前系统图标尺寸取最合适的档位：小图标（标题栏左上角）取 `SM_CXSMICON`、大图标（任务栏 / Alt-Tab）
/// 取 `SM_CXICON`。与资源管理器里 exe 显示的图标完全同源。
fn load_window_icons() -> (isize, isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, LoadImageW, IMAGE_ICON, LR_DEFAULTCOLOR, SM_CXICON, SM_CXSMICON, SM_CYICON,
        SM_CYSMICON,
    };
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        // MAKEINTRESOURCEW(1)：RT_GROUP_ICON 资源 id 1（与 build.rs 生成的资源树一致）
        let res = 1usize as *const u16;
        let small = LoadImageW(
            hinst,
            res,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        ) as isize;
        let big = LoadImageW(
            hinst,
            res,
            IMAGE_ICON,
            GetSystemMetrics(SM_CXICON),
            GetSystemMetrics(SM_CYICON),
            LR_DEFAULTCOLOR,
        ) as isize;
        (small, big)
    }
}

/// 保证主窗口的标题栏小图标（左上角）与任务栏大图标始终是 exe 内嵌图标（v0.3.7）。
/// eframe/winit 在窗口创建时按 `ViewportBuilder::with_icon` 设置过一版（256px 缩放的预览图），
/// 且可能在首帧之后再次覆盖 `WM_SETICON`；因此每帧比对 `WM_GETICON` 是否仍是我们的资源句柄，
/// 不一致就重新设回并同步更新窗口类图标。一致时只做一次只读查询，开销可忽略。
pub fn ensure_window_icon(hwnd: HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageW, SetClassLongPtrW, GCLP_HICON, GCLP_HICONSM, ICON_BIG, ICON_SMALL, WM_GETICON,
        WM_SETICON,
    };
    let (small, big) = *WINDOW_ICONS.get_or_init(load_window_icons);
    unsafe {
        if small != 0 {
            let cur = SendMessageW(hwnd, WM_GETICON, ICON_SMALL as usize, 0) as isize;
            if cur != small {
                SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small);
                SetClassLongPtrW(hwnd, GCLP_HICONSM, small);
            }
        }
        if big != 0 {
            let cur = SendMessageW(hwnd, WM_GETICON, ICON_BIG as usize, 0) as isize;
            if cur != big {
                SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, big);
                SetClassLongPtrW(hwnd, GCLP_HICON, big);
            }
        }
    }
}

/// 标题栏主题（v0.3.9）：让 Windows 原生标题栏跟随应用外观——深色主题 / 播放界面（固定暗色）时
/// 标题栏用深色（DWM 沉浸式深色模式 + 自定义标题栏底色 / 文字色 / 边框色），浅色主题用浅色；
/// 普通页面的标题栏底色与应用顶栏（`panel`）相同，视觉上连成一体。
/// 参数：`dark` 是否深色；`caption / text / border` 为 RGB 颜色。缓存上次设置值，状态不变时不重复调 DWM。
pub fn ensure_titlebar(
    hwnd: HWND,
    dark: bool,
    caption: (u8, u8, u8),
    text: (u8, u8, u8),
    border: (u8, u8, u8),
) {
    use std::sync::Mutex;
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    // (dark, caption COLORREF, text COLORREF, border COLORREF)
    static LAST: Mutex<Option<(bool, u32, u32, u32)>> = Mutex::new(None);
    let cref = |c: (u8, u8, u8)| (c.0 as u32) | ((c.1 as u32) << 8) | ((c.2 as u32) << 16);
    let (cap, txt, brd) = (cref(caption), cref(text), cref(border));
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if *last == Some((dark, cap, txt, brd)) {
            return;
        }
        *last = Some((dark, cap, txt, brd));
    }
    // DWM 窗口属性编号（Win10 1809+ 支持沉浸式深色模式；Win11 22H2+ 支持自定义标题栏颜色）
    const ATTR_DARK: u32 = 20; // DWMWA_USE_IMMERSIVE_DARK_MODE
    const ATTR_DARK_OLD: u32 = 19; // Win10 1809–1909 的旧编号
    const ATTR_BORDER: u32 = 34; // DWMWA_BORDER_COLOR
    const ATTR_CAPTION: u32 = 35; // DWMWA_CAPTION_COLOR
    const ATTR_TEXT: u32 = 36; // DWMWA_TEXT_COLOR
    unsafe {
        let flag: i32 = if dark { 1 } else { 0 };
        let hr = DwmSetWindowAttribute(hwnd, ATTR_DARK, &flag as *const i32 as *const _, 4);
        if hr != 0 {
            DwmSetWindowAttribute(hwnd, ATTR_DARK_OLD, &flag as *const i32 as *const _, 4);
        }
        // 三项颜色属性在不支持的旧系统上会返回错误：忽略即可，仍保留上面的深色模式开关
        DwmSetWindowAttribute(hwnd, ATTR_CAPTION, &cap as *const u32 as *const _, 4);
        DwmSetWindowAttribute(hwnd, ATTR_TEXT, &txt as *const u32 as *const _, 4);
        DwmSetWindowAttribute(hwnd, ATTR_BORDER, &brd as *const u32 as *const _, 4);
    }
}

/// 在主窗口内创建一个隐藏的子窗口，作为 mpv 的视频输出目标。
pub fn create_video_child(parent: HWND) -> Option<HWND> {
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let cls: Vec<u16> = "TvboxVideoHost\0".encode_utf16().collect();
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(child_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: (BLACK_BRUSH as usize + 1) as *mut std::ffi::c_void,
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            cls.as_ptr(),
            std::ptr::null(),
            WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
            0,
            0,
            64,
            64,
            parent,
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            None
        } else {
            Some(hwnd)
        }
    }
}

pub fn set_child_rect(hwnd: HWND, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            x,
            y,
            w.max(1),
            h.max(1),
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
        );
    }
}

pub fn show_child(hwnd: HWND, visible: bool) {
    unsafe {
        ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        if visible {
            let _ = InvalidateRect(hwnd, std::ptr::null(), 1);
        }
    }
}

pub fn destroy_child(hwnd: HWND) {
    unsafe {
        DestroyWindow(hwnd);
    }
}

/// 取鼠标光标在指定窗口客户区里的物理像素坐标（相对客户区左上角）。
/// 全屏播放时鼠标可能停在 mpv 子窗口上，父窗口收不到移动消息，因此直接轮询光标位置来判断“有没有动”。
pub fn client_cursor_pos(hwnd: HWND) -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut pt) == 0 {
            return None;
        }
        if ScreenToClient(hwnd, &mut pt) == 0 {
            return None;
        }
        Some((pt.x, pt.y))
    }
}

/// 窗口完全落在所有显示器之外时（上次在副屏 / 高分辨率屏，这次显示器被拔掉或分辨率变了），
/// 把窗口挪回主显示器工作区中央（v0.3.15）。窗口仍压在任何一块显示器上时不动它。返回是否挪动了窗口。
pub fn ensure_on_screen(hwnd: HWND) -> bool {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONULL,
        MONITOR_DEFAULTTOPRIMARY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, SWP_NOSIZE};
    unsafe {
        let mut rc: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut rc) == 0 {
            return false;
        }
        if !MonitorFromRect(&rc, MONITOR_DEFAULTTONULL).is_null() {
            return false; // 仍可见（至少有一部分在某块显示器上）
        }
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if mon.is_null() {
            return false;
        }
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return false;
        }
        let wa = mi.rcWork;
        let (w, h) = (rc.right - rc.left, rc.bottom - rc.top);
        let x = wa.left + ((wa.right - wa.left - w) / 2).max(0);
        let y = wa.top + ((wa.bottom - wa.top - h) / 2).max(0);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        ) != 0
    }
}

/// 鼠标左键状态（v0.3.18：播放画面点击暂停 / 播放）：返回 (当前是否按下, 自上次调用以来是否按下过)。
/// 画面区被 mpv 子窗口盖住，主窗口收不到点击事件，只能轮询系统按键状态。
/// 低位 `pressed` 用于捕获两次轮询之间「按下又松开」的快速点击。
pub fn left_button_state() -> (bool, bool) {
    unsafe {
        let s = GetAsyncKeyState(VK_LBUTTON as i32);
        ((s as u16 & 0x8000) != 0, (s as u16 & 0x0001) != 0)
    }
}

// ───────────────────────────── 标题栏图标按钮（v0.3.18） ─────────────────────────────
// 播放界面的「投屏」「全屏」按钮以图标形式放进 Windows 原生标题栏：
// 在标题栏位置覆盖一个不激活的弹出窗口（owner = 主窗口），只画这两个图标按钮；
// 点击后通过原子变量 + egui 重绘请求通知主界面处理。
// 为什么不用子窗口：Win32 子窗口会被裁剪在父窗口客户区内，画不到非客户区（标题栏）上。

pub const TITLE_ACT_NONE: u8 = 0;
pub const TITLE_ACT_CAST: u8 = 1;
pub const TITLE_ACT_FULLSCREEN: u8 = 2;

static TITLE_ACTION: AtomicU8 = AtomicU8::new(TITLE_ACT_NONE);
static TITLE_HWND: AtomicIsize = AtomicIsize::new(0);
static TITLE_CAST_ON: AtomicBool = AtomicBool::new(false);
static TITLE_HOVER: AtomicI32 = AtomicI32::new(-1);
static TITLE_BTN_W: AtomicI32 = AtomicI32::new(0);
static TITLE_PREV_PROC: AtomicIsize = AtomicIsize::new(0);
static TITLE_CTX: OnceLock<eframe::egui::Context> = OnceLock::new();

/// 主界面处理标题栏图标点击：取出并清空待处理动作（`TITLE_ACT_*`）。
pub fn take_title_action() -> u8 {
    TITLE_ACTION.swap(TITLE_ACT_NONE, Ordering::SeqCst)
}

/// 每帧同步标题栏图标：`visible`（播放界面且非全屏）、`cast_active`（投屏中图标高亮）。
pub fn sync_title_icons(main: HWND, ctx: &eframe::egui::Context, visible: bool, cast_active: bool) {
    let _ = TITLE_CTX.set(ctx.clone());
    unsafe {
        let mut h = TITLE_HWND.load(Ordering::Relaxed) as HWND;
        if h.is_null() {
            if !visible {
                return;
            }
            h = create_title_icons_window(main);
            if h.is_null() {
                return;
            }
            TITLE_HWND.store(h as isize, Ordering::Relaxed);
        }
        if TITLE_CAST_ON.swap(cast_active, Ordering::Relaxed) != cast_active {
            InvalidateRect(h, std::ptr::null(), 0);
        }
        if visible {
            reposition_title_icons(main);
            if IsWindowVisible(h) == 0 {
                ShowWindow(h, SW_SHOWNOACTIVATE);
                InvalidateRect(h, std::ptr::null(), 0);
            }
        } else if IsWindowVisible(h) != 0 {
            ShowWindow(h, SW_HIDE);
            TITLE_HOVER.store(-1, Ordering::Relaxed);
        }
    }
}

const TITLE_CLASS: &str = "RustBoxTitleIcons";

unsafe fn create_title_icons_window(main: HWND) -> HWND {
    let hinst = GetModuleHandleW(std::ptr::null());
    let cls: Vec<u16> = TITLE_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
    // 注册窗口类（已注册时返回 0，忽略即可）
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(title_icons_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: std::ptr::null_mut(),
        hCursor: LoadCursorW(std::ptr::null_mut(), IDC_HAND),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: cls.as_ptr(),
    };
    RegisterClassW(&wc);
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        cls.as_ptr(),
        std::ptr::null(),
        WS_POPUP | WS_CLIPSIBLINGS,
        0,
        0,
        10,
        10,
        main, // owner：永远压在 owner 之上、随 owner 最小化隐藏、不进 Alt-Tab
        std::ptr::null_mut(),
        hinst,
        std::ptr::null(),
    );
    if hwnd.is_null() {
        return std::ptr::null_mut();
    }
    // 挂主窗口子类化：主窗口移动 / 缩放时同步挪动图标窗口（拖动过程中跟手）
    if TITLE_PREV_PROC.load(Ordering::Relaxed) == 0 {
        let prev = SetWindowLongPtrW(main, GWLP_WNDPROC, main_title_hook as usize as isize);
        if prev != 0 {
            TITLE_PREV_PROC.store(prev, Ordering::Relaxed);
        }
    }
    hwnd
}

/// 主窗口子类化回调：只旁路监听位置 / 尺寸变化来挪图标窗口，其余一律转发原窗口过程。
unsafe extern "system" fn main_title_hook(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let prev = TITLE_PREV_PROC.load(Ordering::Relaxed);
    let prev_proc: WNDPROC = std::mem::transmute(prev);
    let r = CallWindowProcW(prev_proc, hwnd, msg, wp, lp);
    match msg {
        WM_WINDOWPOSCHANGED | WM_MOVE | WM_SIZE | WM_SHOWWINDOW => {
            if TITLE_HWND.load(Ordering::Relaxed) != 0
                && TITLE_PREV_PROC.load(Ordering::Relaxed) != 0
            {
                reposition_title_icons(hwnd);
            }
        }
        _ => {}
    }
    r
}

/// 计算标题栏图标窗口的位置与大小（物理像素）：贴在系统「最小化」按钮左侧。
/// 系统标题栏三个按钮每个宽约为标题栏高的 1.4375 倍（Win10/11：32 高 ↔ 46 宽，随 DPI 等比缩放）。
unsafe fn title_overlay_rect(main: HWND) -> Option<(i32, i32, i32, i32)> {
    let mut wr: RECT = std::mem::zeroed();
    if GetWindowRect(main, &mut wr) == 0 {
        return None;
    }
    // 可见边界（去掉 Win10/11 不可见的缩放边框），拿不到则退回 GetWindowRect
    let mut vis = wr;
    const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
    let hr = DwmGetWindowAttribute(
        main,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        &mut vis as *mut RECT as *mut std::ffi::c_void,
        std::mem::size_of::<RECT>() as u32,
    );
    if hr != 0 {
        vis = wr;
    }
    let mut pt = POINT { x: 0, y: 0 };
    if ClientToScreen(main, &mut pt) == 0 {
        return None;
    }
    // 标题栏高 = 客户区上沿 - 窗口可见上沿
    let cap_h = (pt.y - vis.top).max(20);
    let sys_btn_w = ((cap_h as f32) * 1.4375).round() as i32;
    let btn_w = ((cap_h as f32) * 1.25).round().max(24.0) as i32;
    let total = btn_w * 2;
    let margin = ((cap_h as f32) * 0.156).round() as i32; // 与最小化按钮间留一点空隙
    let x = vis.right - sys_btn_w * 3 - total - margin;
    if x < vis.left + 8 {
        return None; // 窗口太窄，放不下就不显示，避免盖住标题文字
    }
    Some((x, vis.top, total, cap_h))
}

unsafe fn reposition_title_icons(main: HWND) {
    let h = TITLE_HWND.load(Ordering::Relaxed) as HWND;
    if h.is_null() {
        return;
    }
    if IsWindowVisible(h) == 0 {
        return;
    }
    if IsIconic(main) != 0 {
        ShowWindow(h, SW_HIDE);
        return;
    }
    if let Some((x, y, w, hh)) = title_overlay_rect(main) {
        TITLE_BTN_W.store((w / 2).max(1), Ordering::Relaxed);
        SetWindowPos(
            h,
            std::ptr::null_mut(),
            x,
            y,
            w,
            hh,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
        );
    }
}

unsafe extern "system" fn title_icons_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_title_icons(hwnd);
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let bw = TITLE_BTN_W.load(Ordering::Relaxed).max(1);
            let idx = (x / bw).clamp(0, 1);
            if TITLE_HOVER.swap(idx, Ordering::Relaxed) != idx {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            let mut tme: TRACKMOUSEEVENT = std::mem::zeroed();
            tme.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
            tme.dwFlags = TME_LEAVE;
            tme.hwndTrack = hwnd;
            TrackMouseEvent(&mut tme);
            0
        }
        WM_MOUSELEAVE => {
            if TITLE_HOVER.swap(-1, Ordering::Relaxed) != -1 {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => 0,
        WM_LBUTTONUP => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let bw = TITLE_BTN_W.load(Ordering::Relaxed).max(1);
            if x >= 0 && x < bw * 2 {
                let act = if x / bw == 0 { TITLE_ACT_CAST } else { TITLE_ACT_FULLSCREEN };
                TITLE_ACTION.store(act, Ordering::SeqCst);
                if let Some(ctx) = TITLE_CTX.get() {
                    ctx.request_repaint();
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn pack_rgb(r: u8, g: u8, b: u8) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

fn blend_px(dst: u32, sr: u8, sg: u8, sb: u8, a: f32) -> u32 {
    let a = a.clamp(0.0, 1.0);
    let dr = ((dst >> 16) & 0xFF) as f32;
    let dg = ((dst >> 8) & 0xFF) as f32;
    let db = (dst & 0xFF) as f32;
    let r = (dr + (sr as f32 - dr) * a).round().clamp(0.0, 255.0) as u32;
    let g = (dg + (sg as f32 - dg) * a).round().clamp(0.0, 255.0) as u32;
    let b = (db + (sb as f32 - db) * a).round().clamp(0.0, 255.0) as u32;
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

unsafe fn paint_title_icons(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_null() {
        return;
    }
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let w = rc.right.max(1) as usize;
    let h = rc.bottom.max(1) as usize;
    let bw = TITLE_BTN_W.load(Ordering::Relaxed).max(1) as usize;
    let cast_on = TITLE_CAST_ON.load(Ordering::Relaxed);
    let hover = TITLE_HOVER.load(Ordering::Relaxed);
    // 标题栏底色纯黑（播放界面标题栏固定黑色），非悬停时与标题栏融为一体
    let mut buf: Vec<u32> = vec![0xFF00_0000; w * h];
    for i in 0..2 {
        let hovered = hover == i as i32;
        if hovered {
            let x0 = (i * bw).min(w);
            let x1 = ((i + 1) * bw).min(w);
            for y in 0..h {
                for x in x0..x1 {
                    buf[y * w + x] = 0xFF00_0000 | pack_rgb(32, 35, 46);
                }
            }
        }
        let (ir, ig, ib) = if i == 0 && cast_on {
            if hovered {
                (255, 220, 130)
            } else {
                (255, 198, 64) // 投屏中：强调色（与底栏「投屏中」一致）
            }
        } else if hovered {
            (244, 247, 252)
        } else {
            (204, 211, 224)
        };
        draw_title_icon(&mut buf, w, h, i, i * bw, bw, (ir, ig, ib));
    }
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = w as i32;
    bmi.bmiHeader.biHeight = -(h as i32); // 自顶向下
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    StretchDIBits(
        hdc,
        0,
        0,
        w as i32,
        h as i32,
        0,
        0,
        w as i32,
        h as i32,
        buf.as_ptr() as *const std::ffi::c_void,
        &bmi,
        DIB_RGB_COLORS,
        SRCCOPY,
    );
    EndPaint(hwnd, &ps);
}

/// 在按钮区域 `[bx, bx+bw) × [0, h)` 中央按覆盖率画图标（0 = 投屏，1 = 全屏），带抗锯齿。
fn draw_title_icon(buf: &mut [u32], w: usize, h: usize, kind: usize, bx: usize, bw: usize, col: (u8, u8, u8)) {
    let ip = ((h as f32) * 0.46).round().max(8.0) as i32;
    let cx = bx as i32 + (bw as i32 - ip) / 2;
    let cy = (h as i32 - ip) / 2;
    let step = 24.0 / ip as f32;
    for j in 0..ip {
        for i in 0..ip {
            let lx = (i as f32 + 0.5) * step;
            let ly = (j as f32 + 0.5) * step;
            let c = if kind == 0 { cast_cov(lx, ly) } else { fullscreen_cov(lx, ly) };
            if c <= 0.004 {
                continue;
            }
            let x = cx + i;
            let y = cy + j;
            if x < 0 || y < 0 || x as usize >= w || y as usize >= h {
                continue;
            }
            let idx = y as usize * w + x as usize;
            buf[idx] = blend_px(buf[idx], col.0, col.1, col.2, c);
        }
    }
}

/// 有向距离 → 覆盖率（边缘 2×aa 宽度内平滑过渡）。
fn cov_sd(d: f32, half_t: f32, aa: f32) -> f32 {
    ((half_t + aa - d) / (2.0 * aa)).clamp(0.0, 1.0)
}

fn sd_rrect(x: f32, y: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (x - cx).abs() - (hx - r);
    let qy = (y - cy).abs() - (hy - r);
    (qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0)).sqrt() + qx.max(qy).min(0.0) - r
}

fn sd_seg(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (pax, pay) = (x - ax, y - ay);
    let (bax, bay) = (bx - ax, by - ay);
    let h = ((pax * bax + pay * bay) / (bax * bax + bay * bay).max(1e-6)).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

/// 圆心 (cx,cy)、半径 r、从正上方到正右方的四分之一圆弧的距离（屏幕坐标 y 向下）。
fn sd_arc_q(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> f32 {
    let dx = x - cx;
    let dy = y - cy;
    if dx >= 0.0 && dy <= 0.0 {
        ((dx * dx + dy * dy).sqrt() - r).abs()
    } else {
        let d1 = ((x - cx).powi(2) + (y - (cy - r)).powi(2)).sqrt();
        let d2 = ((x - (cx + r)).powi(2) + (y - cy).powi(2)).sqrt();
        d1.min(d2)
    }
}

/// 投屏图标（24×24 网格）：屏幕框 + 左下角圆点 + 两条信号弧（与界面里 theme::icon_cast 同造型）。
fn cast_cov(x: f32, y: f32) -> f32 {
    let aa = 0.40;
    let d_rect = sd_rrect(x, y, 12.0, 10.4, 9.6, 6.9, 2.0).abs() - 0.85;
    let c_rect = cov_sd(d_rect, 0.0, aa);
    let (dx, dy) = (6.8_f32, 19.2_f32);
    let d_dot = ((x - dx).powi(2) + (y - dy).powi(2)).sqrt() - 1.7;
    let c_dot = cov_sd(d_dot, 0.0, aa);
    let c_arc1 = cov_sd(sd_arc_q(x, y, dx, dy, 6.2), 0.75, aa);
    let c_arc2 = cov_sd(sd_arc_q(x, y, dx, dy, 11.0), 0.75, aa);
    c_rect.max(c_dot).max(c_arc1).max(c_arc2)
}

/// 全屏图标（24×24 网格）：四个角的内向折线。
fn fullscreen_cov(x: f32, y: f32) -> f32 {
    let aa = 0.40;
    let t = 0.95;
    let mut c = 0.0_f32;
    for &(cx, cy, sx, sy) in &[
        (4.5_f32, 4.5_f32, 1.0_f32, 1.0_f32),
        (19.5_f32, 4.5_f32, -1.0_f32, 1.0_f32),
        (4.5_f32, 19.5_f32, 1.0_f32, -1.0_f32),
        (19.5_f32, 19.5_f32, -1.0_f32, -1.0_f32),
    ] {
        let d_h = sd_seg(x, y, cx, cy, cx + sx * 6.0, cy);
        let d_v = sd_seg(x, y, cx, cy, cx, cy + sy * 6.0);
        c = c.max(cov_sd(d_h, t, aa)).max(cov_sd(d_v, t, aa));
    }
    c
}
