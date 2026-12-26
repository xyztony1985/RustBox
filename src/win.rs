//! Win32 小工具：在 egui 主窗口里创建一个用于承载 mpv 画面的子窗口，以及查找主窗口句柄。

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{
    COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows_sys::Win32::Graphics::Dwm::DwmGetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen,
    CreateRectRgn, CreateRoundRectRgn, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW,
    EndPaint, FillRect, FrameRgn, GetDC, GetStockObject, GetTextExtentPoint32W, InvalidateRect,
    IntersectClipRect, ReleaseDC, RestoreDC, RoundRect, SaveDC, SelectObject, SetBkMode,
    SetTextColor, SetWindowRgn, StretchDIBits, AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO,
    BITMAPINFOHEADER, BLACK_BRUSH, BLENDFUNCTION, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_RIGHT, DT_SINGLELINE, DT_TOP, DT_VCENTER, FF_DONTCARE, NULL_BRUSH, NULL_PEN,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT, HDC,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_LBUTTON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows,
    GetClientRect, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, IsZoomed, LoadCursorW, RegisterClassW, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, UpdateLayeredWindow, GWLP_WNDPROC, GWL_STYLE, IDC_ARROW, IDC_HAND,
    MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_MOUSEACTIVATE, WM_MOVE, WM_NCHITTEST, WM_PAINT, WM_SHOWWINDOW,
    WM_SIZE, WM_WINDOWPOSCHANGED, WNDCLASSW, WNDPROC, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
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

// ───────────────────────────── 标题栏图标按钮（v0.3.18） ─────────────────────────────
// 播放界面的「投屏」「全屏」按钮以图标形式放进 Windows 原生标题栏：
// 在标题栏位置覆盖一个不激活的弹出窗口（owner = 主窗口），只画这两个图标按钮；
// 点击后通过原子变量 + egui 重绘请求通知主界面处理。
// 为什么不用子窗口：Win32 子窗口会被裁剪在父窗口客户区内，画不到非客户区（标题栏）上。

pub const TITLE_ACT_NONE: u8 = 0;
pub const TITLE_ACT_CAST: u8 = 1;
pub const TITLE_ACT_FULLSCREEN: u8 = 2;

/// 全屏播放时「鼠标移到顶部才显示」的自绘标题栏高度（逻辑像素，与 player.rs 共用）。
pub const FS_TOP_H: f32 = 48.0;
/// 全屏标题栏里每个图标按钮的宽度（逻辑像素；v0.3.20 从 48 放大到 56，图标更醒目）。
pub const FS_ICON_BTN: f32 = 56.0;
/// 图标字形占按钮格高度的比例（v0.3.20 从 0.46 放大到 0.68，窗口标题栏与全屏顶栏共用）。
const TITLE_ICON_SCALE: f32 = 0.68;

/// 图标字形的像素边长：按所在条高换算，至少 8px（纯函数便于测试）。
fn title_icon_px(bar_h: i32) -> i32 {
    ((bar_h.max(1) as f32) * TITLE_ICON_SCALE).round().max(8.0) as i32
}
/// 全屏标题栏图标距窗口右边缘的间距（逻辑像素）。
pub const FS_ICON_MARGIN: f32 = 12.0;

static TITLE_ACTION: AtomicU8 = AtomicU8::new(TITLE_ACT_NONE);
static TITLE_HWND: AtomicIsize = AtomicIsize::new(0);
static TITLE_CAST_ON: AtomicBool = AtomicBool::new(false);
static TITLE_FS: AtomicBool = AtomicBool::new(false);
static TITLE_PPP: AtomicU32 = AtomicU32::new(0);
static TITLE_HOVER: AtomicI32 = AtomicI32::new(-1);
static TITLE_BTN_W: AtomicI32 = AtomicI32::new(0);
static TITLE_PREV_PROC: AtomicIsize = AtomicIsize::new(0);
static TITLE_MAIN: AtomicIsize = AtomicIsize::new(0);
static TITLE_LAST_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);
static TITLE_CTX: OnceLock<eframe::egui::Context> = OnceLock::new();

/// 主界面处理标题栏图标点击：取出并清空待处理动作（`TITLE_ACT_*`）。
pub fn take_title_action() -> u8 {
    TITLE_ACTION.swap(TITLE_ACT_NONE, Ordering::SeqCst)
}

/// 每帧同步标题栏图标：`visible`（播放界面；窗口模式恒显示，全屏模式仅顶部标题栏显示时显示）、
/// `cast_active`（投屏中图标高亮）、`fullscreen`（全屏模式：图标贴右上角、全屏图标画成「退出全屏」）。
pub fn sync_title_icons(
    main: HWND,
    ctx: &eframe::egui::Context,
    visible: bool,
    cast_active: bool,
    fullscreen: bool,
) {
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
        let fs_changed = TITLE_FS.swap(fullscreen, Ordering::Relaxed) != fullscreen;
        TITLE_PPP.store(ctx.pixels_per_point().to_bits(), Ordering::Relaxed);
        let cast_changed = TITLE_CAST_ON.swap(cast_active, Ordering::Relaxed) != cast_active;
        if fs_changed || cast_changed {
            // 状态变了：图标造型 / 高亮要重画，悬停提示的文案也可能变，先收起提示等鼠标重新悬停
            TITLE_HOVER.store(-1, Ordering::Relaxed);
            InvalidateRect(h, std::ptr::null(), 0);
            title_tooltip_hide();
        }
        if visible {
            if fs_changed || IsWindowVisible(h) == 0 {
                // 重新显示 / 切换模式：按当前窗口位置重新摆一次
                *TITLE_LAST_RECT.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
            reposition_title_icons(main);
            if IsWindowVisible(h) == 0 {
                ShowWindow(h, SW_SHOWNOACTIVATE);
                InvalidateRect(h, std::ptr::null(), 0);
            }
        } else if IsWindowVisible(h) != 0 || TITLE_TIP_HWND.load(Ordering::Relaxed) != 0 {
            if IsWindowVisible(h) != 0 {
                ShowWindow(h, SW_HIDE);
            }
            TITLE_HOVER.store(-1, Ordering::Relaxed);
            title_tooltip_hide();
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
    TITLE_MAIN.store(main as isize, Ordering::Relaxed);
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

/// 全屏模式下图标窗口的位置与大小（纯计算，便于测试）：贴屏幕右上角、占满自绘顶栏的高度。
/// 宽 = 2 个图标格，高 = 顶栏高（`FS_TOP_H` 逻辑像素换算成物理像素）。
fn fs_icon_rect(left: i32, top: i32, right: i32, ppp: f32) -> Option<(i32, i32, i32, i32)> {
    let ppp = ppp.max(1.0);
    let btn_h = (FS_TOP_H * ppp).round().max(24.0) as i32;
    let btn_w = (FS_ICON_BTN * ppp).round().max(24.0) as i32;
    let margin = (FS_ICON_MARGIN * ppp).round() as i32;
    let total = btn_w * 2;
    if right - left < total + margin * 2 {
        return None;
    }
    Some((right - margin - total, top, total, btn_h))
}

/// 计算窗口模式标题栏图标窗口位置（纯函数，便于测试）：贴系统「最小化」按钮左侧。
/// 系统标题栏三个按钮每个宽约为标题栏高的 1.4375 倍（Win10/11：32 高 ↔ 46 宽，随 DPI 等比缩放）。
/// v0.3.23：最大化时窗口外框会比显示器工作区多出一圈不可见缩放边框，`DwmGetWindowAttribute`
/// 的可见边界也因此凸出屏幕；直接用会把图标右推、压住系统三键，所以最大化时以显示器工作区为边界。
pub(crate) fn title_icons_rect_for(
    vis_left: i32,
    vis_top: i32,
    vis_right: i32,
    client_top: i32,
    maximized: bool,
    work: Option<(i32, i32, i32, i32)>,
) -> Option<(i32, i32, i32, i32)> {
    let (left, top, right) = if maximized {
        let w = work?;
        (w.0, w.1, w.2)
    } else {
        (vis_left, vis_top, vis_right)
    };
    let cap_h = (client_top - top).max(20);
    let sys_btn_w = ((cap_h as f32) * 1.4375).round() as i32;
    let btn_w = ((cap_h as f32) * 1.5).round().max(24.0) as i32; // v0.3.20：格子从 1.25 倍加宽到 1.5 倍
    let total = btn_w * 2;
    let margin = ((cap_h as f32) * 0.156).round() as i32; // 与最小化按钮间留一点空隙
    let x = right - sys_btn_w * 3 - total - margin;
    if x < left + 8 {
        return None; // 窗口太窄，放不下就不显示，避免盖住标题文字
    }
    Some((x, top, total, cap_h))
}

/// 计算标题栏图标窗口的位置与大小（物理像素）：
/// 窗口模式贴在系统「最小化」按钮左侧；全屏模式贴屏幕右上角（配合自绘顶栏，v0.3.19）。
unsafe fn title_overlay_rect(main: HWND) -> Option<(i32, i32, i32, i32)> {
    let mut wr: RECT = std::mem::zeroed();
    if GetWindowRect(main, &mut wr) == 0 {
        return None;
    }
    if TITLE_FS.load(Ordering::Relaxed) {
        let ppp = f32::from_bits(TITLE_PPP.load(Ordering::Relaxed));
        let ppp = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
        return fs_icon_rect(wr.left, wr.top, wr.right, ppp);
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
    let maximized = IsZoomed(main) != 0;
    let work = if maximized {
        use windows_sys::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        };
        let mon = MonitorFromWindow(main, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            None
        } else {
            Some((mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom))
        }
    } else {
        None
    };
    title_icons_rect_for(vis.left, vis.top, vis.right, pt.y, maximized, work)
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
        title_tooltip_hide();
        return;
    }
    let rect = title_overlay_rect(main);
    {
        let mut last = TITLE_LAST_RECT.lock().unwrap_or_else(|e| e.into_inner());
        if *last == rect {
            return; // 位置没变：不必每帧 SetWindowPos
        }
        *last = rect;
    }
    if let Some((x, y, w, hh)) = rect {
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
        // 悬停提示跟着图标走（拖动窗口时提示跟着挪）
        let hover = TITLE_HOVER.load(Ordering::Relaxed);
        if hover >= 0 {
            let m = TITLE_MAIN.load(Ordering::Relaxed) as HWND;
            if !m.is_null() {
                title_tooltip_show(m, hover);
            }
        }
    } else {
        title_tooltip_hide();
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
                // 悬停提示：鼠标移到哪个图标就显示对应文字（投屏 / 全屏 / 退出全屏）
                let main = TITLE_MAIN.load(Ordering::Relaxed) as HWND;
                if !main.is_null() {
                    if idx >= 0 {
                        title_tooltip_show(main, idx);
                    } else {
                        title_tooltip_hide();
                    }
                }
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
            title_tooltip_hide();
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
    let fs = TITLE_FS.load(Ordering::Relaxed);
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
                    buf[y * w + x] = 0xFF00_0000 | pack_rgb(40, 46, 62);
                }
            }
        }
        let (ir, ig, ib) = if i == 0 && cast_on {
            if hovered {
                (255, 226, 148)
            } else {
                (255, 198, 64) // 投屏中：强调色（与底栏「投屏中」一致）
            }
        } else if hovered {
            (255, 255, 255)
        } else {
            // v0.3.20：普通态提亮（原 204,211,224），在黑底标题栏上更明显
            (228, 233, 242)
        };
        // 全屏模式下第二个图标画成「退出全屏」（四角向内箭头）
        let kind = if i == 1 && fs { 2 } else { i };
        draw_title_icon(&mut buf, w, h, kind, i * bw, bw, (ir, ig, ib));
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

/// 在按钮区域 `[bx, bx+bw) × [0, h)` 中央按覆盖率画图标（0 = 投屏，1 = 全屏，2 = 退出全屏），带抗锯齿。
fn draw_title_icon(buf: &mut [u32], w: usize, h: usize, kind: usize, bx: usize, bw: usize, col: (u8, u8, u8)) {
    let ip = title_icon_px(h as i32);
    let cx = bx as i32 + (bw as i32 - ip) / 2;
    let cy = (h as i32 - ip) / 2;
    let step = 24.0 / ip as f32;
    for j in 0..ip {
        for i in 0..ip {
            let lx = (i as f32 + 0.5) * step;
            let ly = (j as f32 + 0.5) * step;
            let c = match kind {
                0 => cast_cov(lx, ly),
                1 => fullscreen_cov(lx, ly),
                _ => exit_fullscreen_cov(lx, ly),
            };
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

/// 退出全屏图标（24×24 网格，v0.3.19）：四角指向画面中心的箭头（与全屏的向外四角相反）。
fn exit_fullscreen_cov(x: f32, y: f32) -> f32 {
    let aa = 0.40;
    let t = 0.95;
    let mut c = 0.0_f32;
    for &(sx, sy) in &[(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
        // 箭杆：从外角指向中心方向
        let ax = 12.0 + sx * 7.3;
        let ay = 12.0 + sy * 7.3;
        let bx = 12.0 + sx * 2.6;
        let by = 12.0 + sy * 2.6;
        c = c.max(cov_sd(sd_seg(x, y, ax, ay, bx, by), t, aa));
        // 箭头两翼（在 b 点向两侧张开）
        c = c.max(cov_sd(sd_seg(x, y, bx, by, bx + sx * 3.4, by), t, aa));
        c = c.max(cov_sd(sd_seg(x, y, bx, by, bx, by + sy * 3.4), t, aa));
    }
    c
}

// ───────────────────────────── 标题栏图标悬停提示（v0.3.19） ─────────────────────────────
// 鼠标移到投屏 / 全屏图标上时，在图标正下方弹出一个小提示窗（「投屏 (C)」「全屏 (F)」/「退出全屏 (Esc)」）。
// 不能把提示画进 egui 主窗口：图标下面就是 mpv 视频子窗口，egui 画上去会被子窗口盖住。

const TIP_CLASS: &str = "RustBoxTitleTip";
const TIP_BG: (u8, u8, u8) = (34, 39, 52);
const TIP_BORDER: (u8, u8, u8) = (74, 86, 116);
const TIP_TEXT: (u8, u8, u8) = (240, 244, 252);
const TIP_FONT_PX: f32 = 13.0;
static TITLE_TIP_HWND: AtomicIsize = AtomicIsize::new(0);
static TITLE_TIP_IDX: AtomicI32 = AtomicI32::new(-1);

/// 悬停提示文案（纯函数便于测试）：0 = 投屏图标，1 = 全屏图标。`cast_on` 投屏中、`fullscreen` 当前全屏。
pub(crate) fn title_tip_text(idx: i32, cast_on: bool, fullscreen: bool) -> &'static str {
    match idx {
        0 => {
            if cast_on {
                "投屏中 · 点击查看"
            } else {
                "投屏 (C)"
            }
        }
        _ => {
            if fullscreen {
                "退出全屏 (Esc)"
            } else {
                "全屏 (F)"
            }
        }
    }
}

fn title_tooltip_label(idx: i32) -> &'static str {
    title_tip_text(
        idx,
        TITLE_CAST_ON.load(Ordering::Relaxed),
        TITLE_FS.load(Ordering::Relaxed),
    )
}

fn rgb_ref(c: (u8, u8, u8)) -> COLORREF {
    (c.0 as u32) | ((c.1 as u32) << 8) | ((c.2 as u32) << 16)
}

unsafe fn make_tip_font(ppp: f32) -> windows_sys::Win32::Graphics::Gdi::HFONT {
    let fpx = ((TIP_FONT_PX * ppp).round() as i32).max(10);
    let face: Vec<u16> = "Microsoft YaHei UI".encode_utf16().chain(std::iter::once(0)).collect();
    CreateFontW(
        -fpx,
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

unsafe fn title_tip_window(main: HWND) -> HWND {
    let h = TITLE_TIP_HWND.load(Ordering::Relaxed) as HWND;
    if !h.is_null() {
        return h;
    }
    let hinst = GetModuleHandleW(std::ptr::null());
    let cls: Vec<u16> = TIP_CLASS.encode_utf16().chain(std::iter::once(0)).collect();
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(title_tip_proc),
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
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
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
    );
    if hwnd.is_null() {
        return hwnd;
    }
    TITLE_TIP_HWND.store(hwnd as isize, Ordering::Relaxed);
    hwnd
}

unsafe fn title_tooltip_hide() {
    TITLE_TIP_IDX.store(-1, Ordering::Relaxed);
    let h = TITLE_TIP_HWND.load(Ordering::Relaxed) as HWND;
    if !h.is_null() && IsWindowVisible(h) != 0 {
        ShowWindow(h, SW_HIDE);
    }
}

/// 在第 `idx` 个图标正下方弹出（或更新）提示窗：按文字实测宽度定尺寸、按主窗口范围夹住左右。
unsafe fn title_tooltip_show(main: HWND, idx: i32) {
    let ov = TITLE_HWND.load(Ordering::Relaxed) as HWND;
    if ov.is_null() || IsWindowVisible(ov) == 0 {
        return;
    }
    let label = title_tooltip_label(idx);
    TITLE_TIP_IDX.store(idx, Ordering::Relaxed);
    let text: Vec<u16> = label.encode_utf16().collect();
    let ppp = f32::from_bits(TITLE_PPP.load(Ordering::Relaxed));
    let ppp = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
    let font = make_tip_font(ppp);
    let (tw, th) = if !font.is_null() {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let old = SelectObject(dc, font);
        let mut sz = SIZE { cx: 0, cy: 0 };
        GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut sz);
        SelectObject(dc, old);
        DeleteDC(dc);
        (sz.cx, sz.cy)
    } else {
        // 字体创建失败时的兜底估算（中文按 1 个字宽 ≈ 字号，ASCII 按 0.55 字号）
        let w: i32 = label.chars().map(|c| if c.is_ascii() { 7 } else { 13 }).sum();
        (w * ppp.round() as i32, 16)
    };
    if !font.is_null() {
        DeleteObject(font);
    }
    let pad_x = (11.0 * ppp).round() as i32;
    let w = (tw + pad_x * 2).max((54.0 * ppp).round() as i32);
    let h = ((28.0 * ppp).round() as i32).max(th + (8.0 * ppp).round() as i32);
    let mut orc: RECT = std::mem::zeroed();
    if GetWindowRect(ov, &mut orc) == 0 {
        return;
    }
    let bw = TITLE_BTN_W.load(Ordering::Relaxed).max(1);
    let cx = orc.left + idx * bw + bw / 2;
    let gap = (6.0 * ppp).round() as i32;
    let mut mr: RECT = std::mem::zeroed();
    if GetWindowRect(main, &mut mr) == 0 {
        return;
    }
    let min_x = mr.left + (4.0 * ppp).round() as i32;
    let max_x = (mr.right - w - (4.0 * ppp).round() as i32).max(min_x);
    let x = (cx - w / 2).clamp(min_x, max_x);
    let y = orc.bottom + gap;
    let tip = title_tip_window(main);
    if tip.is_null() {
        return;
    }
    let r = ((7.0 * ppp).round() as i32).max(2);
    let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, r * 2, r * 2);
    if !rgn.is_null() {
        SetWindowRgn(tip, rgn, 1);
    }
    SetWindowPos(
        tip,
        std::ptr::null_mut(),
        x,
        y,
        w,
        h,
        SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
    );
    InvalidateRect(tip, std::ptr::null(), 0);
}

unsafe extern "system" fn title_tip_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_title_tip(hwnd);
            0
        }
        WM_NCHITTEST => -1, // HTTRANSPARENT：提示窗不挡鼠标
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn paint_title_tip(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut ps);
    if hdc.is_null() {
        return;
    }
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let bg = CreateSolidBrush(rgb_ref(TIP_BG));
    FillRect(hdc, &rc, bg);
    DeleteObject(bg);
    // 1px 描边（沿窗口圆角区域走一圈）
    let border = CreateSolidBrush(rgb_ref(TIP_BORDER));
    let rgn = CreateRectRgn(0, 0, rc.right, rc.bottom);
    FrameRgn(hdc, rgn, border, 1, 1);
    DeleteObject(rgn);
    DeleteObject(border);
    let idx = TITLE_TIP_IDX.load(Ordering::Relaxed);
    if idx >= 0 {
        let text: Vec<u16> = title_tooltip_label(idx).encode_utf16().collect();
        let ppp = f32::from_bits(TITLE_PPP.load(Ordering::Relaxed));
        let ppp = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
        let font = make_tip_font(ppp);
        let old = if !font.is_null() {
            SelectObject(hdc, font)
        } else {
            std::ptr::null_mut()
        };
        SetBkMode(hdc, TRANSPARENT as i32);
        SetTextColor(hdc, rgb_ref(TIP_TEXT));
        let mut trc = rc;
        DrawTextW(
            hdc,
            text.as_ptr(),
            text.len() as i32,
            &mut trc,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        if !font.is_null() {
            SelectObject(hdc, old);
            DeleteObject(font);
        }
    }
    EndPaint(hwnd, &ps);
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

#[derive(Clone)]
struct CardState {
    ppp: f32,
    w_px: i32,
    h_px: i32,
    items: Vec<InfoCardText>,
}

static CARD_STATE: Mutex<Option<CardState>> = Mutex::new(None);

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
pub fn sync_info_card(main: HWND, show: bool, rect: (f32, f32, f32, f32), ppp: f32, items: Vec<InfoCardText>) {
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
            return;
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
                    s.ppp != ppp_n || s.w_px != prect.2 || s.h_px != prect.3 || s.items != items
                }
                None => true,
            };
            if c {
                *st = Some(CardState {
                    ppp: ppp_n,
                    w_px: prect.2,
                    h_px: prect.3,
                    items,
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
    CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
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

unsafe extern "system" fn info_card_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_info_card(hwnd);
            0
        }
        WM_NCHITTEST => -1, // HTTRANSPARENT：卡片不挡鼠标（悬停判定靠全局光标轮询）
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

const EP_CLASS: &str = "RustBoxEpPanel";
const TIP2_CLASS: &str = "RustBoxPlayerTip";
const EP_RADIUS: f32 = 14.0;
const TIP2_RADIUS: f32 = 10.0;

static EP_HWND: AtomicIsize = AtomicIsize::new(0);
static EP_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);
static EP_STATE: Mutex<Option<OverlayState>> = Mutex::new(None);
static EP_EVENTS: Mutex<Vec<EpEvent>> = Mutex::new(Vec::new());
static EP_CTX: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);

static TIP2_HWND: AtomicIsize = AtomicIsize::new(0);
static TIP2_RECT: Mutex<Option<(i32, i32, i32, i32)>> = Mutex::new(None);
static TIP2_STATE: Mutex<Option<OverlayState>> = Mutex::new(None);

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

fn ep_request_repaint() {
    if let Some(ctx) = EP_CTX.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        ctx.request_repaint();
    }
}

unsafe fn lp_xy(hwnd: HWND, lp: LPARAM) -> (f32, f32) {
    let x = (lp & 0xFFFF) as i16 as f32;
    let y = ((lp >> 16) & 0xFFFF) as i16 as f32;
    let ppp = {
        let st = EP_STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.as_ref().map(|s| s.ppp).unwrap_or(1.0)
    };
    let ppp = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
    let _ = hwnd;
    (x / ppp, y / ppp)
}

unsafe extern "system" fn ep_panel_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_overlay_window(hwnd, &EP_STATE);
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = lp_xy(hwnd, lp);
            EP_EVENTS.lock().unwrap_or_else(|e| e.into_inner()).push(EpEvent::Click(x, y));
            ep_request_repaint();
            0
        }
        WM_MOUSEWHEEL => {
            let d = ((wp >> 16) as i16) as f32 / 120.0;
            if d != 0.0 {
                EP_EVENTS.lock().unwrap_or_else(|e| e.into_inner()).push(EpEvent::Wheel(d));
                ep_request_repaint();
            }
            0
        }
        WM_MOUSEMOVE => {
            let mut tme: TRACKMOUSEEVENT = std::mem::zeroed();
            tme.cbSize = std::mem::size_of::<TRACKMOUSEEVENT>() as u32;
            tme.dwFlags = TME_LEAVE;
            tme.hwndTrack = hwnd;
            TrackMouseEvent(&mut tme);
            ep_request_repaint();
            0
        }
        WM_MOUSELEAVE => {
            EP_EVENTS.lock().unwrap_or_else(|e| e.into_inner()).push(EpEvent::Leave);
            ep_request_repaint();
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn player_tip_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => -1, // HTTRANSPARENT：提示窗不挡鼠标
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint_overlay_window(hwnd, &TIP2_STATE);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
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
    unsafe {
        let mut h = EP_HWND.load(Ordering::Relaxed) as HWND;
        if h.is_null() {
            if !show {
                return;
            }
            h = overlay_window(main, EP_CLASS, Some(ep_panel_proc), WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE);
            if h.is_null() {
                return;
            }
            EP_HWND.store(h as isize, Ordering::Relaxed);
            *EP_CTX.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx.clone());
        }
        if !show {
            if IsWindowVisible(h) != 0 {
                ShowWindow(h, SW_HIDE);
            }
            *EP_RECT.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *EP_STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            EP_EVENTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
            return;
        }
        let mut origin = POINT { x: 0, y: 0 };
        if ClientToScreen(main, &mut origin) == 0 {
            return;
        }
        let prect = info_card_screen_rect((origin.x, origin.y), rect, ppp);
        let rect_changed = {
            let mut last = EP_RECT.lock().unwrap_or_else(|e| e.into_inner());
            let c = *last != Some(prect);
            *last = Some(prect);
            c
        };
        let ppp_n = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
        let content_changed = {
            let mut st = EP_STATE.lock().unwrap_or_else(|e| e.into_inner());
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
            let r = ((EP_RADIUS * ppp_n).round() as i32).max(2);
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

/// 收起选集浮窗（播放器关闭 / 切走时调用）。
pub fn hide_ep_panel() {
    unsafe {
        let h = EP_HWND.load(Ordering::Relaxed) as HWND;
        *EP_RECT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *EP_STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        EP_EVENTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
        if !h.is_null() && IsWindowVisible(h) != 0 {
            ShowWindow(h, SW_HIDE);
        }
    }
}

/// 取走选集浮窗这段时间攒下的鼠标事件（每帧调用一次）。
pub fn take_ep_events() -> Vec<EpEvent> {
    std::mem::take(&mut *EP_EVENTS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// 每帧同步片头片尾悬停提示（独立弹窗、鼠标穿透）：`rect` 为客户区内逻辑矩形，`ops` 为绘制指令。
pub fn sync_mark_tip(main: HWND, show: bool, rect: (f32, f32, f32, f32), ppp: f32, ops: Vec<OverlayOp>) {
    unsafe {
        let mut h = TIP2_HWND.load(Ordering::Relaxed) as HWND;
        if h.is_null() {
            if !show {
                return;
            }
            h = overlay_window(
                main,
                TIP2_CLASS,
                Some(player_tip_proc),
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            );
            if h.is_null() {
                return;
            }
            TIP2_HWND.store(h as isize, Ordering::Relaxed);
        }
        if !show {
            if IsWindowVisible(h) != 0 {
                ShowWindow(h, SW_HIDE);
            }
            *TIP2_RECT.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *TIP2_STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return;
        }
        let mut origin = POINT { x: 0, y: 0 };
        if ClientToScreen(main, &mut origin) == 0 {
            return;
        }
        let prect = info_card_screen_rect((origin.x, origin.y), rect, ppp);
        let rect_changed = {
            let mut last = TIP2_RECT.lock().unwrap_or_else(|e| e.into_inner());
            let c = *last != Some(prect);
            *last = Some(prect);
            c
        };
        let ppp_n = if ppp.is_finite() && ppp >= 1.0 { ppp } else { 1.0 };
        let content_changed = {
            let mut st = TIP2_STATE.lock().unwrap_or_else(|e| e.into_inner());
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
            let r = ((TIP2_RADIUS * ppp_n).round() as i32).max(2);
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

/// 收起片头片尾悬停提示。
pub fn hide_mark_tip() {
    unsafe {
        let h = TIP2_HWND.load(Ordering::Relaxed) as HWND;
        *TIP2_RECT.lock().unwrap_or_else(|e| e.into_inner()) = None;
        *TIP2_STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        if !h.is_null() && IsWindowVisible(h) != 0 {
            ShowWindow(h, SW_HIDE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn title_tip_texts_cover_cast_and_fullscreen_states() {
        assert_eq!(title_tip_text(0, false, false), "投屏 (C)");
        assert_eq!(title_tip_text(0, true, false), "投屏中 · 点击查看");
        assert_eq!(title_tip_text(0, false, true), "投屏 (C)");
        assert_eq!(title_tip_text(1, false, false), "全屏 (F)");
        assert_eq!(title_tip_text(1, false, true), "退出全屏 (Esc)");
        assert_eq!(title_tip_text(1, true, true), "退出全屏 (Esc)");
    }

    #[test]
    fn fs_icon_rect_sits_at_top_right_and_hides_when_too_narrow() {
        // 100% 缩放、1920 宽：每格 56（v0.3.20 放大）、间距 12 → 贴右上角
        let r = fs_icon_rect(0, 0, 1920, 1.0).unwrap();
        assert_eq!(r, (1920 - 12 - 112, 0, 112, 48));
        // 200% 缩放（ppp=2）：尺寸按比例放大，高 = 顶栏高 48 逻辑像素
        let r2 = fs_icon_rect(0, 0, 2560, 2.0).unwrap();
        assert_eq!(r2, (2560 - 24 - 224, 0, 224, 96));
        assert_eq!(r2.3, (FS_TOP_H * 2.0) as i32);
        // 窗口比图标区还窄：不显示
        assert!(fs_icon_rect(0, 0, 100, 1.0).is_none());
    }

    #[test]
    fn title_icon_glyph_is_large_enough_in_title_bar() {
        // v0.3.20：字形占条高 68%，在 58px 物理标题栏（200% 缩放）里约 39px，比原来的 0.46（约 27px）明显更大
        assert_eq!(title_icon_px(58), 39);
        assert_eq!(title_icon_px(48), 33);
        assert!(title_icon_px(58) >= 36);
        assert_eq!(FS_ICON_BTN, 56.0);
    }

    #[test]
    fn title_icons_rect_stays_left_of_system_buttons_when_maximized() {
        // 200% 缩放：标题栏高 58 物理像素，系统按钮宽 ~83 物理像素
        // 非最大化：直接按可见边界算，图标贴最小化按钮左侧
        let r = title_icons_rect_for(100, 40, 2660, 98, false, Some((0, 0, 2560, 1400))).unwrap();
        // cap_h = 98 - 40 = 58；btn_w = 87；total = 174；sys_btn_w = 83；margin = 9
        assert_eq!(r, (2660 - 83 * 3 - 174 - 9, 40, 174, 58));
        // 最大化：窗口外框（可见边界）比显示器工作区多出一圈不可见缩放边框（右 2640 > 2560、顶 32 < 0 的情况）
        // 旧算法按 vis.right=2640 会把图标右推 ~100px 压住系统三键；现在按工作区右缘 2560 定位
        let m = title_icons_rect_for(72, -8, 2640, 58, true, Some((0, 0, 2560, 1400))).unwrap();
        assert_eq!(m, (2560 - 83 * 3 - 174 - 9, 0, 174, 58));
        assert_eq!(m.2, r.2);
        assert!(m.0 < title_icons_rect_for(72, -8, 2640, 58, false, None).unwrap().0);
        // 最大化拿不到工作区矩形 → 不显示（避免压住系统按钮）
        assert!(title_icons_rect_for(0, 0, 1920, 32, true, None).is_none());
        // 窗口太窄放不下 → 不显示
        assert!(title_icons_rect_for(0, 0, 200, 32, false, None).is_none());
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
