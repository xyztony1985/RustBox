//! Win32 小工具：在 egui 主窗口里创建一个用于承载 mpv 画面的子窗口，以及查找主窗口句柄。

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{
    COLORREF, GlobalFree, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen,
    CreateRectRgn, CreateRoundRectRgn, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW,
    EndPaint, FillRect, FrameRgn, GetDC, GetStockObject, InvalidateRect,
    IntersectClipRect, ReleaseDC, RestoreDC, RoundRect, SaveDC, ScreenToClient, SelectObject, SetBkMode,
    SetTextColor, SetWindowRgn, AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO,
    BITMAPINFOHEADER, BLACK_BRUSH, BLENDFUNCTION, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_RIGHT, DT_SINGLELINE, DT_TOP, DT_VCENTER, FF_DONTCARE, NULL_BRUSH, NULL_PEN,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, TRANSPARENT, HDC,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_LBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows, GetClientRect,
    GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, LoadCursorW,
    RegisterClassW, SetCursor, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, UpdateLayeredWindow,
    GWL_STYLE, IDC_ARROW, IDC_HAND, LWA_ALPHA, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
    SWP_NOZORDER,
    SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WM_SETCURSOR, WNDCLASSW, WNDPROC,
    WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TRANSPARENT, WS_POPUP,
};

/// `WM_MOUSELEAVE`（0x02A3）在 windows-sys 的 Win32_UI_Controls 模块里，未启用该特性，这里自定。
const WM_MOUSELEAVE: u32 = 0x02A3;
/// `WM_RBUTTONDOWN`（0x0204）：浮窗鼠标右键（「更多」菜单里清除片头 / 片尾偏移用）
const WM_RBUTTONDOWN: u32 = 0x0204;
/// 剪贴板文本格式 `CF_UNICODETEXT`（14 号常量在 windows-sys 的 Win32_System_Ole 特性里，这里直接写值）
const CF_UNICODETEXT: u32 = 13;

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

/// 把键盘焦点设回指定窗口（WebView2 子窗口被点到后，重新让主窗口接收播放快捷键）。
pub fn focus_window(hwnd: HWND) {
    unsafe {
        SetFocus(hwnd);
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

/// 把 (r, g, b) 转成 Win32 COLORREF（0x00BBGGRR）
fn rgb_ref(c: (u8, u8, u8)) -> COLORREF {
    (c.0 as u32) | ((c.1 as u32) << 8) | ((c.2 as u32) << 16)
}

// ───────────────────────────── 暂停大图标（v0.3.19） ─────────────────────────────
// 暂停时在画面正中显示的大号「播放」浮标（深色半透明圆底 + 浅色圆环 + 白色三角）。
// 画面被 mpv 子窗口盖住，egui 画不到画面上：用一个分层弹窗（WS_EX_LAYERED + UpdateLayeredWindow，
// 真 alpha 透明）浮在视频之上；鼠标穿透（WM_NCHITTEST → HTTRANSPARENT），点击是否生效仍由播放器
// 轮询左键 + 光标位置判定（v0.3.18），所以点这个图标和点画面一样会恢复播放。

const PAUSE_CLASS: &str = "RustBoxPauseBadge";
static PAUSE_HWND: AtomicIsize = AtomicIsize::new(0);
static PAUSE_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);

/// 每帧同步暂停浮标：`show` 为真时把浮标贴到主窗口客户区内 `center`（逻辑像素）处；`diameter` 逻辑直径。
pub fn sync_pause_badge(main: HWND, show: bool, center: (f32, f32), diameter: f32, ppp: f32) {
    unsafe {
        let mut h = PAUSE_HWND.load(Ordering::Relaxed) as HWND;
        if h.is_null() {
            if !show {
                return;
            }
            h = create_pause_badge_window(main);
            if h.is_null() {
                return;
            }
            PAUSE_HWND.store(h as isize, Ordering::Relaxed);
        }
        if !show {
            if IsWindowVisible(h) != 0 {
                ShowWindow(h, SW_HIDE);
            }
            return;
        }
        let mut origin = POINT { x: 0, y: 0 };
        if ClientToScreen(main, &mut origin) == 0 {
            return;
        }
        let ppp = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
        let size = (diameter * ppp).round().max(24.0) as i32;
        let cx = origin.x + (center.0 * ppp).round() as i32;
        let cy = origin.y + (center.1 * ppp).round() as i32;
        let rect = (cx - size / 2, cy - size / 2, size, size);
        let mut last = PAUSE_RECT.lock().unwrap_or_else(|e| e.into_inner());
        let changed = *last != Some(rect);
        if changed {
            *last = Some(rect);
        }
        drop(last);
        if changed {
            render_pause_badge(h, rect);
        }
        if IsWindowVisible(h) == 0 {
            ShowWindow(h, SW_SHOWNOACTIVATE);
        }
    }
}

/// 通知层：播放器已关闭，确保暂停浮标隐藏（并忘掉上次位置）。
pub fn hide_pause_badge() {
    unsafe {
        let h = PAUSE_HWND.load(Ordering::Relaxed) as HWND;
        *PAUSE_RECT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if !h.is_null() && IsWindowVisible(h) != 0 {
            ShowWindow(h, SW_HIDE);
        }
    }
}

unsafe fn create_pause_badge_window(main: HWND) -> HWND {
    let hinst = GetModuleHandleW(std::ptr::null());
    let cls: Vec<u16> = PAUSE_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(pause_badge_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: std::ptr::null_mut(),
        hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: cls.as_ptr(),
    };
    RegisterClassW(&wc);
    CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
        cls.as_ptr(),
        std::ptr::null(),
        WS_POPUP,
        0,
        0,
        10,
        10,
        main,
        std::ptr::null_mut(),
        hinst,
        std::ptr::null(),
    )
}

unsafe extern "system" fn pause_badge_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => -1, // HTTRANSPARENT：浮标不挡鼠标（点击由全局轮询判定）
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            // 内容由 UpdateLayeredWindow 提交，这里只需验证重绘区域
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            if !hdc.is_null() {
                EndPaint(hwnd, &ps);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// 生成并提交浮标像素（预乘 alpha 的 32 位 BGRA，经 UpdateLayeredWindow 整窗提交）。
unsafe fn render_pause_badge(hwnd: HWND, rect: (i32, i32, i32, i32)) {
    let (x, y, w, hh) = rect;
    let ww = w.max(1) as usize;
    let hh_u = hh.max(1) as usize;
    let mut buf: Vec<u32> = vec![0u32; ww * hh_u];
    paint_pause_pixels(&mut buf, ww, hh_u);
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = ww as i32;
    bmi.bmiHeader.biHeight = -(hh_u as i32); // 自顶向下
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let screen_dc = GetDC(std::ptr::null_mut());
    if screen_dc.is_null() {
        return;
    }
    let mem_dc = CreateCompatibleDC(screen_dc);
    if mem_dc.is_null() {
        ReleaseDC(std::ptr::null_mut(), screen_dc);
        return;
    }
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let bmp = CreateDIBSection(
        mem_dc,
        &bmi,
        DIB_RGB_COLORS,
        &mut bits,
        std::ptr::null_mut(),
        0,
    );
    if !bmp.is_null() && !bits.is_null() {
        std::ptr::copy_nonoverlapping(buf.as_ptr(), bits as *mut u32, ww * hh_u);
        let old = SelectObject(mem_dc, bmp);
        let pt_dst = POINT { x, y };
        let size = SIZE { cx: ww as i32, cy: hh_u as i32 };
        let pt_src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            hwnd,
            screen_dc,
            &pt_dst,
            &size,
            mem_dc,
            &pt_src,
            0,
            &blend,
            ULW_ALPHA,
        );
        SelectObject(mem_dc, old);
    }
    if !bmp.is_null() {
        DeleteObject(bmp);
    }
    DeleteDC(mem_dc);
    ReleaseDC(std::ptr::null_mut(), screen_dc);
}

/// 浮标像素（预乘 alpha 的 ARGB，内存里是 BGRA）：深色半透明圆底 + 浅色圆环 + 白色播放三角（朝右）。
fn paint_pause_pixels(buf: &mut [u32], w: usize, h: usize) {
    if w == 0 || h == 0 || buf.len() < w * h {
        return;
    }
    let wf = w as f32;
    let hf = h as f32;
    let cx = wf * 0.5;
    let cy = hf * 0.5;
    let s = wf.min(hf);
    let unit = s / 120.0;
    let r = s * 0.5 - 3.0 * unit; // 圆半径
    let aa = (unit * 0.72).max(0.75);
    let ring_hw = unit * 1.45; // 圆环半宽
    // 播放三角（朝右）：高 0.92r、宽 0.78r，整体略向右偏（视觉居中）
    let th = r * 0.92;
    let tw = r * 0.78;
    let x0 = r * 0.07 - tw * 0.5;
    let (ax, ay) = (x0, -th * 0.5);
    let (bx, by) = (x0 + tw, 0.0);
    let (cx2, cy2) = (x0, th * 0.5);
    let edge_inside = |px: f32, py: f32, ex0: f32, ey0: f32, ex1: f32, ey1: f32| -> f32 {
        let (dx, dy) = (ex1 - ex0, ey1 - ey0);
        let len = (dx * dx + dy * dy).sqrt().max(1e-4);
        (dx * (py - ey0) - dy * (px - ex0)) / len
    };
    for py in 0..h {
        let dy = py as f32 + 0.5 - cy;
        for px in 0..w {
            let dx = px as f32 + 0.5 - cx;
            let d = (dx * dx + dy * dy).sqrt();
            let cov_circle = ((r - d) / aa + 0.5).clamp(0.0, 1.0);
            let cov_ring = ((ring_hw + aa - (d - r).abs()) / (2.0 * aa)).clamp(0.0, 1.0);
            let inside = edge_inside(dx, dy, ax, ay, bx, by)
                .min(edge_inside(dx, dy, bx, by, cx2, cy2))
                .min(edge_inside(dx, dy, cx2, cy2, ax, ay));
            let cov_tri = (inside / aa + 0.5).clamp(0.0, 1.0);
            let mut pr = 0.0_f32;
            let mut pg = 0.0_f32;
            let mut pb = 0.0_f32;
            let mut pa = 0.0_f32;
            // 圆底：深色半透明
            let a = cov_circle * 0.62;
            if a > 0.0 {
                pr = 8.0 * a;
                pg = 10.0 * a;
                pb = 17.0 * a;
                pa = a;
            }
            // 圆环：浅色，约 0.9 不透明
            let ar = cov_ring * 0.9;
            if ar > 0.0 {
                pr = 234.0 * ar + pr * (1.0 - ar);
                pg = 239.0 * ar + pg * (1.0 - ar);
                pb = 249.0 * ar + pb * (1.0 - ar);
                pa = ar + pa * (1.0 - ar);
            }
            // 三角：白色
            let at = cov_tri;
            if at > 0.0 {
                pr = 250.0 * at + pr * (1.0 - at);
                pg = 252.0 * at + pg * (1.0 - at);
                pb = 255.0 * at + pb * (1.0 - at);
                pa = at + pa * (1.0 - at);
            }
            let ai = (pa * 255.0).round().clamp(0.0, 255.0) as u32;
            if ai == 0 {
                continue;
            }
            // pr / pg / pb 已是「颜色 × 透明度」（0..255 量程）的预乘值，直接作为字节值
            let ri = pr.round().clamp(0.0, 255.0) as u32;
            let gi = pg.round().clamp(0.0, 255.0) as u32;
            let bi = pb.round().clamp(0.0, 255.0) as u32;
            buf[py * w + px] = (ai << 24) | (ri << 16) | (gi << 8) | bi;
        }
    }
}

// ───────────────────────────── 视频信息卡片浮窗（v0.3.21） ─────────────────────────────
// 鼠标悬停底栏「i」圆圈时在控制条上方显示的视频信息卡片。此前卡片画在 egui 里，靠临时隐藏 mpv
// 子窗口才不被视频盖住，导致悬停时整块视频黑屏；现在改为独立的无激活弹窗（owner = 主窗口、
// 鼠标穿透），直接浮在视频之上：视频保持可见、继续播放。
// 内容由 player.rs 的 `info_card_ops` 按 egui 同一套布局 / 截断规则算好，这里用 GDI 逐行绘制。

const CARD_CLASS: &str = "RustBoxInfoCard";
const CARD_BG: (u8, u8, u8) = (18, 22, 33);
const CARD_BORDER: (u8, u8, u8) = (54, 64, 86);
const CARD_LINE: (u8, u8, u8) = (36, 43, 60);
const CARD_RADIUS: f32 = 12.0;
/// 头部（标题 + 副标题）下方分隔线的 y（逻辑像素，与卡片布局一致）。
const CARD_LINE_Y: f32 = 56.0;
/// 卡片左右内边距（逻辑像素，与 player.rs `INFO_PAD` 一致）。
const CARD_PAD: f32 = 16.0;
static CARD_HWND: AtomicIsize = AtomicIsize::new(0);
static CARD_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);

/// 卡片里的一行文字（逻辑坐标相对卡片左上角；`w` 为可用宽度，超出时末尾省略号截断）。
#[derive(Clone, Debug, PartialEq)]
pub struct InfoCardText {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub text: String,
    pub size: f32,
    pub mono: bool,
    pub rgb: (u8, u8, u8),
}

/// 信息卡片里的地址「复制」按钮（逻辑坐标相对卡片左上角；`url` 为点击后写入剪贴板的完整地址）。
#[derive(Clone, Debug, PartialEq)]
pub struct InfoCopyBtn {
    /// 地址类别（「播放地址」/「转码地址」/「原始地址」），复制成功提示用
    pub label: &'static str,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub url: String,
}

#[derive(Clone)]
struct CardState {
    ppp: f32,
    w_px: i32,
    h_px: i32,
    items: Vec<InfoCardText>,
    copies: Vec<InfoCopyBtn>,
}

static CARD_STATE: Mutex<Option<CardState>> = Mutex::new(None);
/// 当前鼠标悬停的复制按钮索引（-1 = 无）
static CARD_HOVER: AtomicIsize = AtomicIsize::new(-1);
/// 主窗口 egui 上下文：点击复制后请求重绘，让播放器及时弹出 toast
static CARD_CTX: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);
/// 复制按钮点击后的提示文案队列（由播放器每帧取走并 toast）
static CARD_TOAST: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// 复制按钮命中判定（纯函数，`x/y` 为浮窗客户区物理像素坐标）。
fn info_copy_hit(copies: &[InfoCopyBtn], ppp: f32, x: f32, y: f32) -> Option<usize> {
    let ppp = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
    copies.iter().position(|b| {
        let (bx, by, bw, bh) = (b.x * ppp, b.y * ppp, b.w * ppp, b.h * ppp);
        x >= bx && x <= bx + bw && y >= by && y <= by + bh
    })
}

/// 指针下的复制按钮（读取卡片状态里的按钮矩形与缩放换）；返回 (索引, 按钮)。
fn card_copy_at_client(x_px: f32, y_px: f32) -> Option<(usize, InfoCopyBtn)> {
    let st = CARD_STATE.lock().unwrap_or_else(|e| e.into_inner());
    let s = st.as_ref()?;
    let i = info_copy_hit(&s.copies, s.ppp, x_px, y_px)?;
    s.copies.get(i).cloned().map(|b| (i, b))
}

/// 把文本写入系统剪贴板（Unicode 文本；短暂重试几次避开其它程序占用剪贴板）。
pub fn copy_to_clipboard(text: &str) -> bool {
    unsafe {
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(12));
        }
        if !opened {
            return false;
        }
        let mut done = false;
        if EmptyClipboard() != 0 {
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = wide.len() * std::mem::size_of::<u16>();
            let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if !hmem.is_null() {
                let ptr = GlobalLock(hmem) as *mut u16;
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                    GlobalUnlock(hmem);
                    if SetClipboardData(CF_UNICODETEXT, hmem) != std::ptr::null_mut() {
                        // 所有权已交给系统，不能再 GlobalFree
                        done = true;
                    } else {
                        GlobalFree(hmem);
                    }
                } else {
                    GlobalFree(hmem);
                }
            }
        }
        CloseClipboard();
        done
    }
}

/// 取走一条信息卡片复制按钮产生的提示文案（播放器每帧调用，弹 toast）。
pub fn take_info_copy_toast() -> Option<String> {
    let mut q = CARD_TOAST.lock().unwrap_or_else(|e| e.into_inner());
    if q.is_empty() {
        None
    } else {
        Some(q.remove(0))
    }
}

/// 把卡片在主窗口客户区内的逻辑矩形换算成屏幕物理像素矩形（纯函数便于测试）。
fn info_card_screen_rect(origin: (i32, i32), rect: (f32, f32, f32, f32), ppp: f32) -> (i32, i32, i32, i32) {
    let ppp = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
    (
        origin.0 + (rect.0 * ppp).round() as i32,
        origin.1 + (rect.1 * ppp).round() as i32,
        (rect.2 * ppp).round().max(1.0) as i32,
        (rect.3 * ppp).round().max(1.0) as i32,
    )
}

/// 每帧同步视频信息卡片浮窗：`rect` = 卡片在主窗口客户区内的逻辑矩形 (x, y, w, h)，
/// `items` = 卡片文字（逻辑坐标相对卡片左上角）。`show = false` 时隐藏并忘掉位置。
/// 内容 / 位置未变化时不做重绘（每帧只做几次比较）。
pub fn sync_info_card(
    main: HWND,
    show: bool,
    rect: (f32, f32, f32, f32),
    ppp: f32,
    ctx: &eframe::egui::Context,
    items: Vec<InfoCardText>,
    copies: Vec<InfoCopyBtn>,
) {
    unsafe {
        let mut h = CARD_HWND.load(Ordering::Relaxed) as HWND;
        if h.is_null() {
            if !show {
                return;
            }
            h = create_info_card_window(main);
            if h.is_null() {
                return;
            }
            CARD_HWND.store(h as isize, Ordering::Relaxed);
        }
        if !show {
            if IsWindowVisible(h) != 0 {
                ShowWindow(h, SW_HIDE);
            }
            *CARD_RECT.lock().unwrap_or_else(|e| e.into_inner()) = None;
            CARD_HOVER.store(-1, Ordering::Relaxed);
            return;
        }
        {
            let mut c = CARD_CTX.lock().unwrap_or_else(|e| e.into_inner());
            if c.is_none() {
                *c = Some(ctx.clone());
            }
        }
        let mut origin = POINT { x: 0, y: 0 };
        if ClientToScreen(main, &mut origin) == 0 {
            return;
        }
        let prect = info_card_screen_rect((origin.x, origin.y), rect, ppp);
        let rect_changed = {
            let mut last = CARD_RECT.lock().unwrap_or_else(|e| e.into_inner());
            let c = *last != Some(prect);
            *last = Some(prect);
            c
        };
        let ppp_n = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
        let content_changed = {
            let mut st = CARD_STATE.lock().unwrap_or_else(|e| e.into_inner());
            let c = match st.as_ref() {
                Some(s) => {
                    s.ppp != ppp_n
                        || s.w_px != prect.2
                        || s.h_px != prect.3
                        || s.items != items
                        || s.copies != copies
                }
                None => true,
            };
            if c {
                let hover = CARD_HOVER.load(Ordering::Relaxed);
                if hover >= copies.len() as isize {
                    CARD_HOVER.store(-1, Ordering::Relaxed);
                }
                *st = Some(CardState {
                    ppp: ppp_n,
                    w_px: prect.2,
                    h_px: prect.3,
                    items,
                    copies,
                });
            }
            c
        };
        if rect_changed {
            let r = ((CARD_RADIUS * ppp_n).round() as i32).max(2);
            let rgn = CreateRoundRectRgn(0, 0, prect.2 + 1, prect.3 + 1, r * 2, r * 2);
            if !rgn.is_null() {
                SetWindowRgn(h, rgn, 1);
            }
            SetWindowPos(
                h,
                std::ptr::null_mut(),
                prect.0,
                prect.1,
                prect.2,
                prect.3,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            );
        }
        if content_changed || rect_changed {
            InvalidateRect(h, std::ptr::null(), 0);
        }
        if IsWindowVisible(h) == 0 {
            ShowWindow(h, SW_SHOWNOACTIVATE);
            InvalidateRect(h, std::ptr::null(), 0);
        }
    }
}

/// 播放器关闭 / 离开播放界面时收起信息卡片浮窗。
pub fn hide_info_card() {
    unsafe {
        let h = CARD_HWND.load(Ordering::Relaxed) as HWND;
        *CARD_RECT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        CARD_HOVER.store(-1, Ordering::Relaxed);
        CARD_TOAST.lock().unwrap_or_else(|e| e.into_inner()).clear();
        if !h.is_null() && IsWindowVisible(h) != 0 {
            ShowWindow(h, SW_HIDE);
        }
    }
}

unsafe fn create_info_card_window(main: HWND) -> HWND {
    let hinst = GetModuleHandleW(std::ptr::null());
    let cls: Vec<u16> = CARD_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(info_card_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: std::ptr::null_mut(),
        hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: cls.as_ptr(),
    };
    RegisterClassW(&wc);
    // v0.3.31：不再整窗 WS_EX_TRANSPARENT，改为在 WM_NCHITTEST 里对非复制图标区域返回
    // HTTRANSPARENT（鼠标穿透照旧），只有地址旁的复制图标接收点击
    CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        cls.as_ptr(),
        std::ptr::null(),
        WS_POPUP,
        0,
        0,
        10,
        10,
        main, // owner：永远压在视频子窗口之上、随主窗口最小化隐藏、不进 Alt-Tab
        std::ptr::null_mut(),
        hinst,
        std::ptr::null(),
    )
}

/// 把 WM_NCHITTEST 的屏幕坐标换成客户区坐标并命中复制按钮。
fn card_nchittest_copy(hwnd: HWND, lp: LPARAM) -> Option<(usize, InfoCopyBtn)> {
    unsafe {
        let mut pt = POINT {
            x: (lp & 0xFFFF) as i16 as i32,
            y: ((lp >> 16) & 0xFFFF) as i16 as i32,
        };
        if ScreenToClient(hwnd, &mut pt) == 0 {
            return None;
        }
        card_copy_at_client(pt.x as f32, pt.y as f32)
    }
}

unsafe extern "system" fn info_card_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_info_card(hwnd);
            0
        }
        // 默认鼠标穿透（HTTRANSPARENT，悬停判定靠主窗口轮询光标）；只有地址旁的复制图标可点
        WM_NCHITTEST => {
            let hit = card_nchittest_copy(hwnd, lp);
            let hv = hit.as_ref().map(|(i, _)| *i as isize).unwrap_or(-1);
            if CARD_HOVER.swap(hv, Ordering::Relaxed) != hv {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            if hit.is_some() {
                1 // HTCLIENT
            } else {
                -1 // HTTRANSPARENT
            }
        }
        WM_SETCURSOR => {
            if (lp & 0xFFFF) as u32 == 1 {
                SetCursor(LoadCursorW(std::ptr::null_mut(), IDC_HAND));
                1
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        WM_LBUTTONDOWN => {
            let cx = (lp & 0xFFFF) as i16 as f32;
            let cy = ((lp >> 16) & 0xFFFF) as i16 as f32;
            if let Some((_, btn)) = card_copy_at_client(cx, cy) {
                let text = if copy_to_clipboard(&btn.url) {
                    format!("已复制{}到剪贴板", btn.label)
                } else {
                    "复制失败：系统剪贴板暂不可用，请稍后再试".to_string()
                };
                CARD_TOAST.lock().unwrap_or_else(|e| e.into_inner()).push(text);
                if let Some(ctx) = CARD_CTX.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                    ctx.request_repaint();
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn make_card_font(fpx: i32, mono: bool) -> windows_sys::Win32::Graphics::Gdi::HFONT {
    let face: Vec<u16> = if mono { "Consolas" } else { "Microsoft YaHei UI" }
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    CreateFontW(
        -fpx.max(8),
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        OUT_DEFAULT_PRECIS as u32,
        CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32,
        (DEFAULT_PITCH as u32) | (FF_DONTCARE as u32),
        face.as_ptr(),
    )
}

/// 画信息卡片里的地址复制图标（20×20 逻辑按钮：两张叠放的圆角小方框；悬停时强调色底 + 亮色图标）。
unsafe fn paint_info_copy_icon(hdc: HDC, ppp: f32, b: &InfoCopyBtn, hovered: bool) {
    let x = (b.x * ppp).round();
    let y = (b.y * ppp).round();
    let w = (b.w * ppp).round();
    let h = (b.h * ppp).round();
    let bg: (u8, u8, u8) = if hovered { (92, 68, 18) } else { CARD_BG };
    if hovered {
        let brush = CreateSolidBrush(rgb_ref(bg));
        let old_b = SelectObject(hdc, brush);
        let old_p = SelectObject(hdc, GetStockObject(NULL_PEN));
        let r = ((5.0 * ppp).round() as i32).max(2);
        RoundRect(hdc, x as i32, y as i32, (x + w) as i32, (y + h) as i32, r * 2, r * 2);
        SelectObject(hdc, old_p);
        SelectObject(hdc, old_b);
        DeleteObject(brush);
    }
    let col: (u8, u8, u8) = if hovered { (255, 226, 156) } else { (142, 154, 175) };
    let pen_w = ((1.4 * ppp).round() as i32).max(1);
    let pen = CreatePen(PS_SOLID, pen_w, rgb_ref(col));
    let fill = CreateSolidBrush(rgb_ref(bg));
    let old_p = SelectObject(hdc, pen);
    let old_b = SelectObject(hdc, fill);
    let r = ((2.0 * ppp).round() as i32).max(2);
    // 后面一张（左上），前面一张（右下）：前面的填充盖住后面被压住的部分
    RoundRect(
        hdc,
        (x + 3.5 * ppp) as i32,
        (y + 3.5 * ppp) as i32,
        (x + 12.5 * ppp) as i32,
        (y + 12.5 * ppp) as i32,
        r * 2,
        r * 2,
    );
    RoundRect(
        hdc,
        (x + 7.5 * ppp) as i32,
        (y + 7.5 * ppp) as i32,
        (x + 16.5 * ppp) as i32,
        (y + 16.5 * ppp) as i32,
        r * 2,
        r * 2,
    );
    SelectObject(hdc, old_b);
    SelectObject(hdc, old_p);
    DeleteObject(pen);
    DeleteObject(fill);
}

unsafe fn paint_info_card(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_null() {
        return;
    }
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let bg = CreateSolidBrush(rgb_ref(CARD_BG));
    FillRect(hdc, &rc, bg);
    DeleteObject(bg);
    let state = CARD_STATE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(st) = state {
        let ppp = if st.ppp.is_finite() && st.ppp >= 1.0 { st.ppp } else { 1.0 };
        let lw = (ppp.round() as i32).max(1);
        // 描边：沿客户区四边走一圈（圆角由窗口区域裁出，与悬停提示窗一致）
        let border = CreateSolidBrush(rgb_ref(CARD_BORDER));
        let rgn = CreateRectRgn(0, 0, rc.right, rc.bottom);
        FrameRgn(hdc, rgn, border, lw, lw);
        DeleteObject(rgn);
        DeleteObject(border);
        // 头部分隔线
        let ly = (CARD_LINE_Y * ppp).round() as i32;
        let lx0 = (CARD_PAD * ppp).round() as i32;
        let lx1 = (rc.right - lx0).max(lx0);
        let mut line = RECT {
            left: lx0,
            top: ly,
            right: lx1,
            bottom: ly + lw,
        };
        let lb = CreateSolidBrush(rgb_ref(CARD_LINE));
        FillRect(hdc, &line, lb);
        DeleteObject(lb);
        SetBkMode(hdc, TRANSPARENT as i32);
        for it in &st.items {
            let fpx = ((it.size * ppp).round() as i32).max(8);
            let font = make_card_font(fpx, it.mono);
            if font.is_null() {
                continue;
            }
            let old = SelectObject(hdc, font);
            SetTextColor(hdc, rgb_ref(it.rgb));
            let mut trc = RECT {
                left: (it.x * ppp).round() as i32,
                top: (it.y * ppp).round() as i32,
                right: ((it.x + it.w) * ppp).round() as i32,
                bottom: ((it.y + it.size * 1.9) * ppp).round() as i32,
            };
            let text: Vec<u16> = it.text.encode_utf16().collect();
            DrawTextW(
                hdc,
                text.as_ptr(),
                text.len() as i32,
                &mut trc,
                DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            SelectObject(hdc, old);
            DeleteObject(font);
        }
        let hover = CARD_HOVER.load(Ordering::Relaxed);
        for (i, b) in st.copies.iter().enumerate() {
            paint_info_copy_icon(hdc, ppp, b, hover == i as isize);
        }
    }
    EndPaint(hwnd, &ps);
}

// ───────────────────────────── 播放器通用浮窗（v0.3.23） ─────────────────────────────
// 选集浮窗、片头片尾悬停提示都要浮在视频子窗口之上（mpv / WebView2 子窗口会盖住 egui 画布），
// 又不能像以前那样把视频藏起来（一藏就黑屏）：改为独立弹窗（owner = 主窗口），用 GDI 按指令列表绘制。
// - 选集浮窗需要点击 / 滚轮 / 悬停交互：窗口自身收消息，转成 `EpEvent` 队列，由播放器每帧取走；
// - 片头片尾提示只负责显示：鼠标穿透（WS_EX_TRANSPARENT），悬停判定仍由主窗口 egui 完成。

/// 浮窗绘制指令（逻辑坐标，相对浮窗左上角）。
#[derive(Clone, Debug, PartialEq)]
pub enum OverlayOp {
    /// 圆角矩形：`rect` = [x, y, w, h]；`radius` 圆角半径；`fill` 填充色；`stroke` 描边（颜色 + 线宽）
    RoundRect {
        rect: [f32; 4],
        radius: f32,
        fill: Option<(u8, u8, u8)>,
        stroke: Option<((u8, u8, u8), f32)>,
    },
    /// 细线（水平 / 垂直分隔线）
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width: f32,
        rgb: (u8, u8, u8),
    },
    /// 单行文字：在 `rect` = [x, y, w, h] 内绘制；`align`：0 左中 1 居中 2 右中 3 左顶；超出宽度末尾省略
    Text {
        rect: [f32; 4],
        text: String,
        size: f32,
        rgb: (u8, u8, u8),
        align: u8,
    },
    /// 开始裁剪（与当前裁剪区相交），直到配对的 `ClipEnd`
    Clip { rect: [f32; 4] },
    ClipEnd,
}

impl OverlayOp {
    /// 圆角矩形简写：填充 + 可选描边
    pub fn rect(
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: (u8, u8, u8),
        stroke: Option<((u8, u8, u8), f32)>,
    ) -> OverlayOp {
        OverlayOp::RoundRect {
            rect: [x, y, w, h],
            radius,
            fill: Some(fill),
            stroke,
        }
    }
}

/// 选集浮窗事件（坐标是逻辑像素、相对浮窗左上角；滚轮是格数，正数向上）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EpEvent {
    Click(f32, f32),
    RClick(f32, f32),
    Wheel(f32),
    Leave,
}

#[derive(Clone)]
struct OverlayState {
    ppp: f32,
    w_px: i32,
    h_px: i32,
    ops: Vec<OverlayOp>,
}

struct OverlaySlot {
    class: &'static str,
    radius: f32,
    /// 创建浮窗时的扩展样式（可交互浮窗：TOOLWINDOW|NOACTIVATE；时间气泡另加 TRANSPARENT 鼠标穿透）
    ex: u32,
    hwnd: &'static AtomicIsize,
    rect: &'static Mutex<Option<(i32, i32, i32, i32)>>,
    state: &'static Mutex<Option<OverlayState>>,
    events: &'static Mutex<Vec<EpEvent>>,
    ctx: &'static Mutex<Option<eframe::egui::Context>>,
}

static EP_HWND: AtomicIsize = AtomicIsize::new(0);
static EP_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);
static EP_STATE: Mutex<Option<OverlayState>> = Mutex::new(None);
static EP_EVENTS: Mutex<Vec<EpEvent>> = Mutex::new(Vec::new());
static EP_CTX: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);

static MENU_HWND: AtomicIsize = AtomicIsize::new(0);
static MENU_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);
static MENU_STATE: Mutex<Option<OverlayState>> = Mutex::new(None);
static MENU_EVENTS: Mutex<Vec<EpEvent>> = Mutex::new(Vec::new());
static MENU_CTX: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);

static TIME_HWND: AtomicIsize = AtomicIsize::new(0);
static TIME_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);
static TIME_STATE: Mutex<Option<OverlayState>> = Mutex::new(None);
static TIME_EVENTS: Mutex<Vec<EpEvent>> = Mutex::new(Vec::new());
static TIME_CTX: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);

static TIP_HWND: AtomicIsize = AtomicIsize::new(0);
static TIP_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);
static TIP_STATE: Mutex<Option<OverlayState>> = Mutex::new(None);
static TIP_EVENTS: Mutex<Vec<EpEvent>> = Mutex::new(Vec::new());
static TIP_CTX: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);

static TOAST_HWND: AtomicIsize = AtomicIsize::new(0);
static TOAST_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);
static TOAST_STATE: Mutex<Option<OverlayState>> = Mutex::new(None);
static TOAST_EVENTS: Mutex<Vec<EpEvent>> = Mutex::new(Vec::new());
static TOAST_CTX: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);

static CTRL_HWND: AtomicIsize = AtomicIsize::new(0);
static CTRL_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);
static CTRL_STATE: Mutex<Option<OverlayState>> = Mutex::new(None);
static CTRL_EVENTS: Mutex<Vec<EpEvent>> = Mutex::new(Vec::new());
static CTRL_CTX: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);

/// 选集浮窗（可交互、圆角 14）
static EP_SLOT: OverlaySlot = OverlaySlot {
    class: "RustBoxEpPanel",
    radius: 14.0,
    ex: WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
    hwnd: &EP_HWND,
    rect: &EP_RECT,
    state: &EP_STATE,
    events: &EP_EVENTS,
    ctx: &EP_CTX,
};

/// 控制栏「更多」菜单（可交互、圆角 12）
static MENU_SLOT: OverlaySlot = OverlaySlot {
    class: "RustBoxMenuPanel",
    radius: 12.0,
    ex: WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
    hwnd: &MENU_HWND,
    rect: &MENU_RECT,
    state: &MENU_STATE,
    events: &MENU_EVENTS,
    ctx: &MENU_CTX,
};

/// 进度条悬停 / 拖动时间气泡（v0.3.30：鼠标穿透、圆角 6；浮在视频子窗口之上，不被播放画面挡住）
static TIME_SLOT: OverlaySlot = OverlaySlot {
    class: "RustBoxTimeBubble",
    radius: 6.0,
    ex: WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
    hwnd: &TIME_HWND,
    rect: &TIME_RECT,
    state: &TIME_STATE,
    events: &TIME_EVENTS,
    ctx: &TIME_CTX,
};

/// 「更多」菜单某行的悬停说明（v0.3.31：鼠标穿透、圆角 8，浮在视频之上）
static TIP_SLOT: OverlaySlot = OverlaySlot {
    class: "RustBoxMenuTip",
    radius: 8.0,
    ex: WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
    hwnd: &TIP_HWND,
    rect: &TIP_RECT,
    state: &TIP_STATE,
    events: &TIP_EVENTS,
    ctx: &TIP_CTX,
};

/// toast 浮窗（v0.3.32：播放界面的操作反馈；鼠标穿透 + 分层窗口（整窗透明度做淡入淡出），圆角 12）
static TOAST_SLOT: OverlaySlot = OverlaySlot {
    class: "RustBoxToast",
    radius: 12.0,
    ex: WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
    hwnd: &TOAST_HWND,
    rect: &TOAST_RECT,
    state: &TOAST_STATE,
    events: &TOAST_EVENTS,
    ctx: &TOAST_CTX,
};

/// 播放器底部控制条（v0.3.61：独立分层浮窗，浮在恒定铺满的视频子窗口之上，显隐不再改变画面区大小；
/// 分层窗口整窗透明度做淡入淡出；可交互（按钮 / 进度条 / 选集胶囊），直角满宽（radius 0 = 不设窗口区））
static CTRL_SLOT: OverlaySlot = OverlaySlot {
    class: "RustBoxCtrlBar",
    radius: 0.0,
    ex: WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
    hwnd: &CTRL_HWND,
    rect: &CTRL_RECT,
    state: &CTRL_STATE,
    events: &CTRL_EVENTS,
    ctx: &CTRL_CTX,
};

/// 按指令列表绘制浮窗内容（GDI）。
unsafe fn paint_overlay_ops(hdc: HDC, ppp: f32, ops: &[OverlayOp]) {
    let ppp = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
    let pxl = |v: f32| -> i32 { (v * ppp).round() as i32 };
    SetBkMode(hdc, TRANSPARENT as i32);
    for op in ops {
        match op {
            OverlayOp::RoundRect {
                rect,
                radius,
                fill,
                stroke,
            } => {
                let (l, t, r, b) = (pxl(rect[0]), pxl(rect[1]), pxl(rect[0] + rect[2]), pxl(rect[1] + rect[3]));
                if r <= l || b <= t {
                    continue;
                }
                let rad = ((radius * ppp).round() as i32).max(0);
                let (brush, made_brush) = match fill {
                    Some(c) => (CreateSolidBrush(rgb_ref(*c)), true),
                    None => (GetStockObject(NULL_BRUSH), false),
                };
                let (pen, made_pen) = match stroke {
                    Some((c, w)) => (
                        CreatePen(PS_SOLID, ((w * ppp).round() as i32).max(1), rgb_ref(*c)),
                        true,
                    ),
                    None => (GetStockObject(NULL_PEN), false),
                };
                let old_b = SelectObject(hdc, brush);
                let old_p = SelectObject(hdc, pen);
                RoundRect(hdc, l, t, r, b, rad * 2, rad * 2);
                SelectObject(hdc, old_b);
                SelectObject(hdc, old_p);
                if made_brush {
                    DeleteObject(brush);
                }
                if made_pen {
                    DeleteObject(pen);
                }
            }
            OverlayOp::Line {
                x0,
                y0,
                x1,
                y1,
                width,
                rgb,
            } => {
                let brush = CreateSolidBrush(rgb_ref(*rgb));
                let t = ((width * ppp).round() as i32).max(1);
                if (y0 - y1).abs() < 0.01 {
                    let y = pxl(*y0);
                    let mut rr = RECT {
                        left: pxl(*x0),
                        top: y,
                        right: pxl(*x1),
                        bottom: y + t,
                    };
                    FillRect(hdc, &mut rr, brush);
                } else {
                    let x = pxl(*x0);
                    let mut rr = RECT {
                        left: x,
                        top: pxl(*y0),
                        right: x + t,
                        bottom: pxl(*y1),
                    };
                    FillRect(hdc, &mut rr, brush);
                }
                DeleteObject(brush);
            }
            OverlayOp::Text {
                rect,
                text,
                size,
                rgb,
                align,
            } => {
                let fpx = ((size * ppp).round() as i32).max(8);
                let font = make_card_font(fpx, false);
                if font.is_null() {
                    continue;
                }
                let old = SelectObject(hdc, font);
                SetTextColor(hdc, rgb_ref(*rgb));
                let mut trc = RECT {
                    left: pxl(rect[0]),
                    top: pxl(rect[1]),
                    right: pxl(rect[0] + rect[2]),
                    bottom: pxl(rect[1] + rect[3]),
                };
                let base = DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX;
                let flags = match align {
                    0 => DT_LEFT | DT_VCENTER | base,
                    1 => DT_CENTER | DT_VCENTER | base,
                    2 => DT_RIGHT | DT_VCENTER | base,
                    _ => DT_LEFT | DT_TOP | base,
                };
                let wtxt: Vec<u16> = text.encode_utf16().collect();
                DrawTextW(hdc, wtxt.as_ptr(), wtxt.len() as i32, &mut trc, flags);
                SelectObject(hdc, old);
                DeleteObject(font);
            }
            OverlayOp::Clip { rect } => {
                SaveDC(hdc);
                IntersectClipRect(
                    hdc,
                    pxl(rect[0]),
                    pxl(rect[1]),
                    pxl(rect[0] + rect[2]),
                    pxl(rect[1] + rect[3]),
                );
            }
            OverlayOp::ClipEnd => {
                RestoreDC(hdc, -1);
            }
        }
    }
}

unsafe fn paint_overlay_window(hwnd: HWND, state: &Mutex<Option<OverlayState>>) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_null() {
        return;
    }
    let st = state.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(s) = st {
        paint_overlay_ops(hdc, s.ppp, &s.ops);
    }
    EndPaint(hwnd, &ps);
}

unsafe fn overlay_window(main: HWND, class: &str, proc: WNDPROC, ex: u32) -> HWND {
    let hinst = GetModuleHandleW(std::ptr::null());
    let cls: Vec<u16> = class.encode_utf16().chain(std::iter::once(0)).collect();
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: proc,
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: std::ptr::null_mut(),
        hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
        hbrBackground: std::ptr::null_mut(),
        lpszMenuName: std::ptr::null(),
        lpszClassName: cls.as_ptr(),
    };
    RegisterClassW(&wc);
    CreateWindowExW(
        ex,
        cls.as_ptr(),
        std::ptr::null(),
        WS_POPUP,
        0,
        0,
        10,
        10,
        main, // owner：永远压在视频子窗口之上、随主窗口最小化隐藏、不进 Alt-Tab
        std::ptr::null_mut(),
        hinst,
        std::ptr::null(),
    )
}

fn slot_request_repaint(slot: &OverlaySlot) {
    if let Some(ctx) = slot.ctx.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        ctx.request_repaint();
    }
}

unsafe fn lp_xy(slot: &OverlaySlot, lp: LPARAM) -> (f32, f32) {
    let x = (lp & 0xFFFF) as i16 as f32;
    let y = ((lp >> 16) & 0xFFFF) as i16 as f32;
    let ppp = {
        let st = slot.state.lock().unwrap_or_else(|e| e.into_inner());
        st.as_ref().map(|s| s.ppp).unwrap_or(1.0)
    };
    let ppp = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
    (x / ppp, y / ppp)
}

unsafe fn slot_proc(slot: &OverlaySlot, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_overlay_window(hwnd, slot.state);
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = lp_xy(slot, lp);
            slot.events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(EpEvent::Click(x, y));
            slot_request_repaint(slot);
            0
        }
        WM_RBUTTONDOWN => {
            let (x, y) = lp_xy(slot, lp);
            slot.events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(EpEvent::RClick(x, y));
            slot_request_repaint(slot);
            0
        }
        WM_MOUSEWHEEL => {
            let d = ((wp >> 16) as i16) as f32 / 120.0;
            if d != 0.0 {
                slot.events
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push(EpEvent::Wheel(d));
                slot_request_repaint(slot);
            }
            0
        }
        WM_MOUSEMOVE => {
            let mut tme: TRACKMOUSEEVENT = std::mem::zeroed();
            tme.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
            tme.dwFlags = TME_LEAVE;
            tme.hwndTrack = hwnd;
            TrackMouseEvent(&mut tme);
            slot_request_repaint(slot);
            0
        }
        WM_LBUTTONUP => {
            // 松开左键也要让主循环立刻再跑一帧（进度条拖动结束 / 按钮抬起状态更新）
            slot_request_repaint(slot);
            0
        }
        WM_MOUSELEAVE => {
            slot.events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(EpEvent::Leave);
            slot_request_repaint(slot);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn ep_panel_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    slot_proc(&EP_SLOT, hwnd, msg, wp, lp)
}

unsafe extern "system" fn menu_panel_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    slot_proc(&MENU_SLOT, hwnd, msg, wp, lp)
}

unsafe extern "system" fn time_bubble_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    slot_proc(&TIME_SLOT, hwnd, msg, wp, lp)
}

unsafe extern "system" fn menu_tip_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    slot_proc(&TIP_SLOT, hwnd, msg, wp, lp)
}

unsafe extern "system" fn toast_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        return -1; // HTTRANSPARENT：toast 不挡鼠标，点击仍落到视频 / 主窗口
    }
    slot_proc(&TOAST_SLOT, hwnd, msg, wp, lp)
}

unsafe extern "system" fn ctrl_bar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    slot_proc(&CTRL_SLOT, hwnd, msg, wp, lp)
}

fn slot_sync(
    slot: &OverlaySlot,
    proc: WNDPROC,
    main: HWND,
    show: bool,
    rect: (f32, f32, f32, f32),
    ppp: f32,
    ctx: &eframe::egui::Context,
    ops: Vec<OverlayOp>,
) {
    unsafe {
        let mut h = slot.hwnd.load(Ordering::Relaxed) as HWND;
        if h.is_null() {
            if !show {
                return;
            }
            h = overlay_window(main, slot.class, proc, slot.ex);
            if h.is_null() {
                return;
            }
            slot.hwnd.store(h as isize, Ordering::Relaxed);
            *slot.ctx.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx.clone());
        }
        if !show {
            if IsWindowVisible(h) != 0 {
                ShowWindow(h, SW_HIDE);
            }
            *slot.rect.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *slot.state.lock().unwrap_or_else(|e| e.into_inner()) = None;
            slot.events.lock().unwrap_or_else(|e| e.into_inner()).clear();
            return;
        }
        let mut origin = POINT { x: 0, y: 0 };
        if ClientToScreen(main, &mut origin) == 0 {
            return;
        }
        let prect = info_card_screen_rect((origin.x, origin.y), rect, ppp);
        let rect_changed = {
            let mut last = slot.rect.lock().unwrap_or_else(|e| e.into_inner());
            let c = *last != Some(prect);
            *last = Some(prect);
            c
        };
        let ppp_n = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
        let content_changed = {
            let mut st = slot.state.lock().unwrap_or_else(|e| e.into_inner());
            let c = match st.as_ref() {
                Some(s) => s.ppp != ppp_n || s.w_px != prect.2 || s.h_px != prect.3 || s.ops != ops,
                None => true,
            };
            if c {
                *st = Some(OverlayState {
                    ppp: ppp_n,
                    w_px: prect.2,
                    h_px: prect.3,
                    ops,
                });
            }
            c
        };
        if rect_changed {
            // radius <= 0 的浮窗（满宽控制条）保持系统默认的直角窗口区域，不设圆角裁剪区
            if slot.radius > 0.0 {
                let r = ((slot.radius * ppp_n).round() as i32).max(2);
                let rgn = CreateRoundRectRgn(0, 0, prect.2 + 1, prect.3 + 1, r * 2, r * 2);
                if !rgn.is_null() {
                    SetWindowRgn(h, rgn, 1);
                }
            }
            SetWindowPos(
                h,
                std::ptr::null_mut(),
                prect.0,
                prect.1,
                prect.2,
                prect.3,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            );
        }
        if content_changed || rect_changed {
            InvalidateRect(h, std::ptr::null(), 0);
        }
        if IsWindowVisible(h) == 0 {
            ShowWindow(h, SW_SHOWNOACTIVATE);
            InvalidateRect(h, std::ptr::null(), 0);
        }
    }
}

fn slot_hide(slot: &OverlaySlot) {
    unsafe {
        let h = slot.hwnd.load(Ordering::Relaxed) as HWND;
        *slot.rect.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *slot.state.lock().unwrap_or_else(|e| e.into_inner()) = None;
        slot.events.lock().unwrap_or_else(|e| e.into_inner()).clear();
        if !h.is_null() && IsWindowVisible(h) != 0 {
            ShowWindow(h, SW_HIDE);
        }
    }
}

fn slot_take_events(slot: &OverlaySlot) -> Vec<EpEvent> {
    std::mem::take(&mut *slot.events.lock().unwrap_or_else(|e| e.into_inner()))
}

/// 每帧同步选集浮窗（独立弹窗，浮在视频之上；视频保持可见，不再为露出浮窗而黑屏）。
/// `rect` = 浮窗在主窗口客户区内的逻辑矩形 (x, y, w, h)；`ops` = 绘制指令（逻辑坐标相对浮窗左上角）。
pub fn sync_ep_panel(
    main: HWND,
    show: bool,
    rect: (f32, f32, f32, f32),
    ppp: f32,
    ctx: &eframe::egui::Context,
    ops: Vec<OverlayOp>,
) {
    slot_sync(&EP_SLOT, Some(ep_panel_proc), main, show, rect, ppp, ctx, ops);
}

/// 每帧同步控制栏「更多」菜单（独立弹窗、接收鼠标点击）。
pub fn sync_menu_panel(
    main: HWND,
    show: bool,
    rect: (f32, f32, f32, f32),
    ppp: f32,
    ctx: &eframe::egui::Context,
    ops: Vec<OverlayOp>,
) {
    slot_sync(&MENU_SLOT, Some(menu_panel_proc), main, show, rect, ppp, ctx, ops);
}

/// 收起选集浮窗（播放器关闭 / 切走时调用）。
pub fn hide_ep_panel() {
    slot_hide(&EP_SLOT);
}

/// 收起「更多」菜单。
pub fn hide_menu_panel() {
    slot_hide(&MENU_SLOT);
}

/// 每帧同步进度条时间气泡（v0.3.30：独立分层浮窗、鼠标穿透，浮在视频之上；不显示时传 `show = false`）。
pub fn sync_time_bubble(
    main: HWND,
    show: bool,
    rect: (f32, f32, f32, f32),
    ppp: f32,
    ctx: &eframe::egui::Context,
    ops: Vec<OverlayOp>,
) {
    slot_sync(&TIME_SLOT, Some(time_bubble_proc), main, show, rect, ppp, ctx, ops);
}

/// 收起进度条时间气泡。
pub fn hide_time_bubble() {
    slot_hide(&TIME_SLOT);
}

/// 每帧同步「更多」菜单行的悬停说明浮窗（v0.3.31：独立分层窗口、鼠标穿透，浮在视频之上）。
pub fn sync_menu_tip(
    main: HWND,
    show: bool,
    rect: (f32, f32, f32, f32),
    ppp: f32,
    ctx: &eframe::egui::Context,
    ops: Vec<OverlayOp>,
) {
    if !show {
        slot_hide(&TIP_SLOT);
        return;
    }
    slot_sync(&TIP_SLOT, Some(menu_tip_proc), main, true, rect, ppp, ctx, ops);
}

/// 收起「更多」菜单行的悬停说明。
pub fn hide_menu_tip() {
    slot_hide(&TIP_SLOT);
}

/// 每帧同步播放界面 toast（v0.3.32：独立分层浮窗、鼠标穿透，浮在画面顶部居中，不压底部控制条；
/// `alpha` 为整窗不透明度 0..=255，用于入场 / 退场淡入淡出）。
pub fn sync_toast(
    main: HWND,
    show: bool,
    rect: (f32, f32, f32, f32),
    ppp: f32,
    ctx: &eframe::egui::Context,
    ops: Vec<OverlayOp>,
    alpha: u8,
) {
    if !show {
        slot_hide(&TOAST_SLOT);
        return;
    }
    slot_sync(&TOAST_SLOT, Some(toast_proc), main, true, rect, ppp, ctx, ops);
    let h = TOAST_HWND.load(Ordering::Relaxed) as HWND;
    if !h.is_null() {
        unsafe {
            SetLayeredWindowAttributes(h, 0, alpha.max(1), LWA_ALPHA);
        }
    }
}

/// 收起 toast 浮窗（播放器关闭 / 离开播放界面时调用）。
pub fn hide_toast() {
    slot_hide(&TOAST_SLOT);
}

/// 每帧同步播放器底部控制条（v0.3.61：独立分层浮窗，浮在视频子窗口之上或占视频下方底部条带；
/// v0.3.62：显隐模式整窗半透明（alpha 目标约 204）、永不隐藏模式不透明（255），
/// `rect` 为主窗口客户区内的逻辑矩形（底部整条），`alpha` 为整窗不透明度 0..=255（淡入淡出）。
pub fn sync_player_bar(
    main: HWND,
    show: bool,
    rect: (f32, f32, f32, f32),
    ppp: f32,
    ctx: &eframe::egui::Context,
    ops: Vec<OverlayOp>,
    alpha: u8,
) {
    if !show {
        slot_hide(&CTRL_SLOT);
        return;
    }
    slot_sync(&CTRL_SLOT, Some(ctrl_bar_proc), main, true, rect, ppp, ctx, ops);
    let h = CTRL_HWND.load(Ordering::Relaxed) as HWND;
    if !h.is_null() {
        unsafe {
            SetLayeredWindowAttributes(h, 0, alpha.max(1), LWA_ALPHA);
        }
    }
}

/// 收起播放器底部控制条（退出播放器 / 进入小窗 / 关闭时调用）。
pub fn hide_player_bar() {
    slot_hide(&CTRL_SLOT);
}

/// 取走控制条浮窗这段时间攒下的鼠标事件（每帧调用一次）。
pub fn take_player_bar_events() -> Vec<EpEvent> {
    slot_take_events(&CTRL_SLOT)
}

/// 取走选集浮窗这段时间攒下的鼠标事件（每帧调用一次）。
pub fn take_ep_events() -> Vec<EpEvent> {
    slot_take_events(&EP_SLOT)
}

/// 取走「更多」菜单这段时间攒下的鼠标事件（每帧调用一次）。
pub fn take_menu_events() -> Vec<EpEvent> {
    slot_take_events(&MENU_SLOT)
}

// ───────────────────────────── 文件 / 文件夹选择对话框（v0.3.53 本地页） ─────────────────────────────

/// 解析 `GetOpenFileNameW` 多选结果缓冲：以 NUL 分隔的若干段，末尾双 NUL。
/// 只有一段时是单个文件的完整路径；多段时首段是目录、其余是文件名，拼回完整路径。
/// （纯函数，便于单测）
pub fn parse_multiselect(buf: &[u16]) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut start = 0usize;
    while start < buf.len() {
        let end = buf[start..]
            .iter()
            .position(|&c| c == 0)
            .map(|i| start + i)
            .unwrap_or(buf.len());
        if end == start {
            break;
        }
        parts.push(String::from_utf16_lossy(&buf[start..end]));
        start = end + 1;
    }
    if parts.is_empty() {
        return Vec::new();
    }
    if parts.len() == 1 {
        return vec![parts[0].clone()];
    }
    let dir = parts[0].trim_end_matches(['\\', '/']).to_string();
    parts[1..]
        .iter()
        .map(|name| format!("{}\\{}", dir, name))
        .collect()
}

/// 弹出系统「打开文件」对话框，选择本机视频文件（可多选）。取消返回空表。
/// `initial_dir` 非空时作为对话框起始目录。
pub fn pick_video_files(owner: Option<isize>, initial_dir: Option<&str>) -> Vec<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST,
        OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let filter: Vec<u16> = "视频文件\0*.mp4;*.m4v;*.mkv;*.avi;*.mov;*.wmv;*.flv;*.webm;*.ts;*.m2ts;*.mts;*.mpg;*.mpeg;*.rmvb;*.rm;*.3gp;*.vob;*.ogv;*.asf;*.f4v;*.divx\0所有文件\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = "选择本地视频\0".encode_utf16().collect();
    let init: Vec<u16> = match initial_dir {
        Some(s) if !s.trim().is_empty() => s.encode_utf16().chain(std::iter::once(0)).collect(),
        _ => Vec::new(),
    };
    let mut buf = vec![0u16; 32768];
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner.unwrap_or(0) as HWND;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    if !init.is_empty() {
        ofn.lpstrInitialDir = init.as_ptr();
    }
    ofn.Flags = OFN_ALLOWMULTISELECT
        | OFN_EXPLORER
        | OFN_FILEMUSTEXIST
        | OFN_NOCHANGEDIR
        | OFN_HIDEREADONLY
        | OFN_PATHMUSTEXIST;
    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        return Vec::new();
    }
    parse_multiselect(&buf)
}

/// 弹出系统「浏览文件夹」对话框，选择一个文件夹。取消返回 None。
pub fn pick_folder(owner: Option<isize>, title: &str) -> Option<String> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{
        SHBrowseForFolderW, SHGetPathFromIDListW, BIF_EDITBOX, BIF_NEWDIALOGSTYLE,
        BIF_RETURNONLYFSDIRS, BROWSEINFOW,
    };
    let t: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let mut display = [0u16; 260];
    let bi = BROWSEINFOW {
        hwndOwner: owner.unwrap_or(0) as HWND,
        pidlRoot: std::ptr::null_mut(),
        pszDisplayName: display.as_mut_ptr(),
        lpszTitle: t.as_ptr(),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
        lpfn: None,
        lParam: 0,
        iImage: 0,
    };
    let pidl = unsafe { SHBrowseForFolderW(&bi) };
    if pidl.is_null() {
        return None;
    }
    let mut path = [0u16; 260];
    let ok = unsafe { SHGetPathFromIDListW(pidl, path.as_mut_ptr()) };
    unsafe { CoTaskMemFree(pidl as *const core::ffi::c_void) };
    if ok == 0 {
        return None;
    }
    let end = path.iter().position(|&c| c == 0).unwrap_or(path.len());
    let s = String::from_utf16_lossy(&path[..end]);
    let s = s.trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_multiselect_single_and_multiple() {
        let u = |s: &str| {
            let mut v: Vec<u16> = s.encode_utf16().collect();
            v.push(0);
            v
        };
        // 单个文件：整段就是完整路径
        let mut b = u(r"D:\Movies\流浪地球2.mp4");
        b.push(0);
        assert_eq!(parse_multiselect(&b), vec![r"D:\Movies\流浪地球2.mp4"]);
        // 多选：首段目录 + 若干文件名，末尾双 NUL
        let mut b = u(r"D:\Movies");
        b.extend(u("a.mp4"));
        b.extend(u("b.mkv"));
        b.push(0);
        assert_eq!(
            parse_multiselect(&b),
            vec![r"D:\Movies\a.mp4", r"D:\Movies\b.mkv"]
        );
        // 目录末尾带分隔符不会出现双反斜杠
        let mut b = u(r"D:\Movies\");
        b.extend(u("a.mp4"));
        b.push(0);
        assert_eq!(parse_multiselect(&b), vec![r"D:\Movies\a.mp4"]);
        // 空缓冲
        assert!(parse_multiselect(&[0, 0]).is_empty());
        assert!(parse_multiselect(&[]).is_empty());
    }

    #[test]
    fn info_copy_hit_matches_scaled_button_rect() {
        let btn = |label: &'static str, x: f32, y: f32, url: &str| InfoCopyBtn {
            label,
            x,
            y,
            w: 20.0,
            h: 20.0,
            url: url.to_string(),
        };
        let copies = vec![btn("播放地址", 430.0, 100.0, "http://a/1.m3u8"), btn("转码地址", 430.0, 120.0, "http://b/2.ts")];
        // 100% 缩放：命中按钮内部、边界算命中，按钮外不命中
        assert_eq!(info_copy_hit(&copies, 1.0, 440.0, 110.0), Some(0));
        assert_eq!(info_copy_hit(&copies, 1.0, 430.0, 120.0), Some(0));
        assert_eq!(info_copy_hit(&copies, 1.0, 450.0, 140.0), Some(1));
        assert_eq!(info_copy_hit(&copies, 1.0, 429.0, 110.0), None);
        assert_eq!(info_copy_hit(&copies, 1.0, 440.0, 119.0), Some(0));
        // 200% 缩放：坐标与尺寸都按 2 倍换算
        assert_eq!(info_copy_hit(&copies, 2.0, 880.0, 220.0), Some(0));
        assert_eq!(info_copy_hit(&copies, 2.0, 880.0, 260.0), Some(1));
        assert_eq!(info_copy_hit(&copies, 2.0, 440.0, 110.0), None);
        // 空列表 / 非法缩放
        assert_eq!(info_copy_hit(&[], 2.0, 10.0, 10.0), None);
        assert_eq!(info_copy_hit(&copies, 0.0, 440.0, 110.0), Some(0));
    }

    #[test]
    fn info_card_rect_scales_with_dpi_into_screen_pixels() {
        // 100% 缩放：逻辑矩形按客户区原点偏移到屏幕坐标
        assert_eq!(
            info_card_screen_rect((40, 30), (784.0, 356.0, 480.0, 250.0), 1.0),
            (824, 386, 480, 250)
        );
        // 200% 缩放：位置与尺寸都乘 2
        assert_eq!(
            info_card_screen_rect((40, 30), (784.0, 356.0, 480.0, 250.0), 2.0),
            (40 + 1568, 30 + 712, 960, 500)
        );
        // 非法 ppp 退回 1.0；宽高至少 1px
        assert_eq!(info_card_screen_rect((0, 0), (0.0, 0.0, 0.0, 0.0), 0.0), (0, 0, 1, 1));
    }

    #[test]
    fn pause_badge_pixels_are_transparent_outside_and_bright_in_center() {
        let (w, h) = (240usize, 240usize);
        let mut buf = vec![0u32; w * h];
        paint_pause_pixels(&mut buf, w, h);
        // 四角全透明（不会以黑角盖住画面）
        assert_eq!(buf[0], 0);
        assert_eq!(buf[w - 1], 0);
        assert_eq!(buf[(h - 1) * w], 0);
        // 圆心处落在白色播放三角里：alpha 高、颜色接近白色
        let c = buf[(h / 2) * w + w / 2];
        let a = (c >> 24) & 0xFF;
        let r = (c >> 16) & 0xFF;
        let g = (c >> 8) & 0xFF;
        let b = c & 0xFF;
        assert!(a >= 200, "center alpha {a}");
        assert!(r >= 200 && g >= 200 && b >= 200, "center rgb {r},{g},{b}");
        // 圆内但三角左侧（如圆心左侧 0.35r 处）：应为深色半透明圆底（alpha 明显低于三角，颜色偏暗）
        let lx = (w as f32 * 0.5 - 90.0) as usize;
        let dark = buf[(h / 2) * w + lx];
        let da = (dark >> 24) & 0xFF;
        assert!(da > 40 && da < 200, "disk alpha {da}");
        assert!(dark & 0xFF < 60, "disk colour should be dark");
    }
}
