//! The window the picture goes in: borderless and fullscreen on the MFD's screen, or a normal window on the main
//! monitor for the window preview. It shows a Surface, and passes on keys, clicks and being closed.
//!
//! Waiting for the next frame uses MsgWaitForMultipleObjects, so a key or a click is seen straight away and the app
//! sleeps the rest of the time.
use crate::canvas::Surface;
use crate::util;
use crate::winmon::{self, Monitor};
use std::cell::RefCell;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::INFINITE;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone, PartialEq)]
pub enum WinEvent {
    Quit,
    /// a virtual-key code
    Key(u32),
    /// a left click, in the window's own pixels
    Click(i32, i32),
}

thread_local! {
    /// what happened, and to which window (0 = all of them)
    static EVENTS: RefCell<Vec<(isize, WinEvent)>> = const { RefCell::new(Vec::new()) };
}

const CLASS: &str = "SCMFDWindow";

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let push = |e: WinEvent| EVENTS.with(|v| v.borrow_mut().push((hwnd as isize, e)));
    match msg {
        WM_CLOSE => {
            push(WinEvent::Quit);
            0
        }
        WM_KEYDOWN => {
            push(WinEvent::Key(wp as u32));
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            push(WinEvent::Click(x, y));
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEACTIVATE if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE != 0 => {
            MA_NOACTIVATE as LRESULT
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn register() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        let name = util::wide(CLASS);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: GetModuleHandleW(std::ptr::null()),
            hIcon: LoadIconW(GetModuleHandleW(std::ptr::null()), 1 as _),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: GetStockObject(BLACK_BRUSH) as HBRUSH,
            lpszMenuName: std::ptr::null(),
            lpszClassName: name.as_ptr(),
        };
        RegisterClassW(&wc);
        std::mem::forget(name);
    });
}

pub struct Window {
    pub hwnd: HWND,
    /// the size the picture is drawn at, inside the window
    pub size: (i32, i32),
}

impl Window {
    fn create(title: &str, style: u32, ex: u32, x: i32, y: i32, w: i32, h: i32) -> Option<Window> {
        register();
        let (cls, t) = (util::wide(CLASS), util::wide(title));
        let hwnd = unsafe {
            CreateWindowExW(
                ex,
                cls.as_ptr(),
                t.as_ptr(),
                style,
                x,
                y,
                w,
                h,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            log::error!("couldn't open a window");
            return None;
        }
        let mut win = Window { hwnd, size: (w, h) };
        win.size = win.client_size();
        Some(win)
    }

    /// Borderless, over the whole of the MFD's screen.
    pub fn fullscreen(mon: &Monitor, topmost: bool, no_activate: bool) -> Option<Window> {
        let ex = WS_EX_TOOLWINDOW | if no_activate { WS_EX_NOACTIVATE } else { 0 };
        let mut win = Self::create("SC MFD", WS_POPUP, ex, mon.x, mon.y, mon.w, mon.h)?;
        winmon::style_window(win.hwnd, mon, topmost, no_activate);
        unsafe {
            ShowWindow(win.hwnd, if no_activate { SW_SHOWNOACTIVATE } else { SW_SHOW });
        }
        // the same Window, not a copy: dropping the original would destroy the window it shares
        win.size = (mon.w, mon.h);
        Some(win)
    }

    /// A normal window whose inside is w x h.
    pub fn windowed(title: &str, w: i32, h: i32) -> Option<Window> {
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
        unsafe {
            AdjustWindowRectEx(&mut r, style, 0, 0);
        }
        let win = Self::create(title, style, 0, CW_USEDEFAULT, CW_USEDEFAULT, r.right - r.left, r.bottom - r.top)?;
        unsafe {
            ShowWindow(win.hwnd, SW_SHOW);
        }
        Some(win)
    }

    /// Put a normal window's top-left corner here (screen pixels).
    pub fn place(&self, x: i32, y: i32) {
        unsafe {
            SetWindowPos(self.hwnd, std::ptr::null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    /// The window's own handle, to tell its messages from other windows'.
    pub fn id(&self) -> isize {
        self.hwnd as isize
    }

    /// Follow the MFD's screen to where it is now.
    pub fn move_to(&mut self, mon: &Monitor, topmost: bool, no_activate: bool) {
        winmon::style_window(self.hwnd, mon, topmost, no_activate);
        self.size = (mon.w, mon.h);
    }

    pub fn client_size(&self) -> (i32, i32) {
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe {
            GetClientRect(self.hwnd, &mut r);
        }
        (r.right - r.left, r.bottom - r.top)
    }

    /// Show a picture, scaled to fill the window if it isn't the same size.
    pub fn present(&mut self, surf: &Surface) {
        let (w, h) = self.client_size();
        if w <= 0 || h <= 0 {
            return;
        }
        unsafe {
            let dc = GetDC(self.hwnd);
            if dc.is_null() {
                return;
            }
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = surf.w;
            bi.bmiHeader.biHeight = -surf.h; // top-down
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;
            if (w, h) != (surf.w, surf.h) {
                SetStretchBltMode(dc, HALFTONE);
                SetBrushOrgEx(dc, 0, 0, std::ptr::null_mut());
            }
            StretchDIBits(
                dc,
                0,
                0,
                w,
                h,
                0,
                0,
                surf.w,
                surf.h,
                surf.px.as_ptr() as *const _,
                &bi,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            ReleaseDC(self.hwnd, dc);
            ValidateRect(self.hwnd, std::ptr::null());
        }
    }

    pub fn close(&mut self) {
        if !self.hwnd.is_null() {
            unsafe {
                DestroyWindow(self.hwnd);
            }
            self.hwnd = std::ptr::null_mut();
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.close();
    }
}

/// Handle this thread's window messages, and return what happened to which window (0 = every window).
pub fn pump() -> Vec<(isize, WinEvent)> {
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            if msg.message == WM_QUIT {
                EVENTS.with(|v| v.borrow_mut().push((0, WinEvent::Quit)));
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    EVENTS.with(|v| std::mem::take(&mut *v.borrow_mut()))
}

/// Sleep for up to secs, waking early if a window message arrives.
pub fn wait(secs: f64) {
    if secs <= 0.0 {
        return;
    }
    let ms = (secs * 1000.0).round().min(INFINITE as f64 - 1.0) as u32;
    unsafe {
        MsgWaitForMultipleObjects(0, std::ptr::null(), 0, ms, QS_ALLINPUT);
    }
}

pub const VK_ESC: u32 = 0x1B;
pub const VK_UP: u32 = 0x26;
pub const VK_DOWN: u32 = 0x28;
pub const VK_PLUS: u32 = 0xBB;
pub const VK_MINUS: u32 = 0xBD;
pub const VK_ADD: u32 = 0x6B;
pub const VK_SUBTRACT: u32 = 0x6D;
