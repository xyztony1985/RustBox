//! Win32 小工具：在 egui 主窗口里创建一个用于承载 mpv 画面的子窗口，以及查找主窗口句柄。

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, FillRect, InvalidateRect, GetStockObject, BLACK_BRUSH, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows, GetWindowLongPtrW,
    GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, LoadCursorW, RegisterClassW,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_STYLE, IDC_ARROW, SWP_NOACTIVATE,
    SWP_NOOWNERZORDER, SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, WNDCLASSW, WM_ERASEBKGND,
    WM_PAINT, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
};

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
