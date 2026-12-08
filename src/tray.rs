//! Icon by the Windows clock (the system tray), with a right-click menu.
//!
//! It runs on its own thread. The app gives it the menu with show(), and collects what you chose with poll(), so
//! nothing here touches the rest of the app. notify() shows a Windows notification; clicking it opens the editor. It
//! also passes on things from Windows: "resume" (the PC woke up), "display-change", "exit" (Windows asked the app to
//! close) and "session-end" (Windows is shutting down or you're signing out).
use crate::util;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_APP_TRAY: u32 = 0x8001;
const WM_APP_UPDATE: u32 = 0x8002;
const WM_APP_QUIT: u32 = 0x8003;
const WM_APP_NOTIFY: u32 = 0x8004;
const NIN_BALLOONUSERCLICK: u32 = 0x405;
const RETRY_MS: u32 = 3000;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Item {
    pub text: String,
    pub command: String,
    pub checked: bool,
    pub enabled: bool,
    pub default: bool,
    pub items: Vec<Item>,
}

impl Item {
    pub fn new(text: impl Into<String>, command: &str) -> Item {
        Item { text: text.into(), command: command.into(), enabled: true, ..Default::default() }
    }
    pub fn disabled(text: impl Into<String>) -> Item {
        Item { text: text.into(), enabled: false, ..Default::default() }
    }
    pub fn separator() -> Item {
        Item::default()
    }
    pub fn bold(mut self) -> Item {
        self.default = true;
        self
    }
    fn is_separator(&self) -> bool {
        self.text.is_empty() && self.items.is_empty()
    }
}

/// A little MFD: frame, side buttons and a screen (green when lit, dark grey when off). BGRA, top row first.
pub fn icon_pixels(size: i32, lit: bool) -> Vec<u8> {
    let frame = [70u8, 82, 74, 255];
    let glass = if lit { [34, 150, 62, 255] } else { [28, 32, 30, 255] };
    let edge = if lit { [90, 255, 120, 255] } else { [120, 128, 122, 255] };
    let unit = size as f64 / 16.0;
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (u, v) = ((x as f64 + 0.5) / unit, (y as f64 + 0.5) / unit);
            let c = if !((1.0..=15.0).contains(&u) && (1.0..=15.0).contains(&v))
                || (u - 1.0).min(15.0 - u) + (v - 1.0).min(15.0 - v) < 1.5
            {
                [0, 0, 0, 0]
            } else if (4.0..=12.0).contains(&u) && (4.0..=12.0).contains(&v) {
                if (u - 4.0).min(12.0 - u).min(v - 4.0).min(12.0 - v) < 1.0 {
                    edge
                } else {
                    glass
                }
            } else if (u < 4.0 || u > 12.0)
                && ((4.0..6.0).contains(&v) || (7.0..9.0).contains(&v) || (10.0..12.0).contains(&v))
                && ((1.8..=3.2).contains(&u) || (12.8..=14.2).contains(&u))
            {
                edge
            } else {
                frame
            };
            out.extend_from_slice(&[c[2], c[1], c[0], c[3]]);
        }
    }
    out
}

struct Shared {
    tip: String,
    items: Vec<Item>,
    lit: bool,
    notices: Vec<(String, String)>,
    shown: usize,
    commands: Option<Sender<String>>,
    added: bool,
    taskbar_created: u32,
    icons: [isize; 2],
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
static END: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());

pub struct Tray {
    title: String,
    rx: Option<Receiver<String>>,
    hwnd: Arc<Mutex<isize>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> Option<R> {
    SHARED.lock().ok()?.as_mut().map(f)
}

fn copy_wide(dst: &mut [u16], text: &str) {
    let w: Vec<u16> = text.encode_utf16().take(dst.len() - 1).collect();
    dst[..w.len()].copy_from_slice(&w);
    dst[w.len()] = 0;
}

impl Tray {
    pub fn new(title: &str) -> Tray {
        Tray { title: title.into(), rx: None, hwnd: Arc::new(Mutex::new(0)), thread: None }
    }

    pub fn start(&mut self) {
        if self.thread.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.rx = Some(rx);
        *SHARED.lock().unwrap() = Some(Shared {
            tip: self.title.clone(),
            items: vec![],
            lit: true,
            notices: vec![],
            shown: 0,
            commands: Some(tx),
            added: false,
            taskbar_created: 0,
            icons: [0; 2],
        });
        let title = self.title.clone();
        let hwnd = self.hwnd.clone();
        let ready = Arc::new((Mutex::new(false), Condvar::new()));
        let r2 = ready.clone();
        self.thread = std::thread::Builder::new().name("tray".into()).spawn(move || run(&title, hwnd, r2)).ok();
        let (m, c) = &*ready;
        let g = m.lock().unwrap();
        let _ = c.wait_timeout_while(g, std::time::Duration::from_secs(5), |r| !*r);
    }

    fn post(&self, msg: u32) {
        let h = *self.hwnd.lock().unwrap();
        if h != 0 {
            unsafe { PostMessageW(h as HWND, msg, 0, 0) };
        }
    }

    /// Set the tooltip, the menu and whether the icon is lit.
    pub fn show(&self, tip: &str, items: Vec<Item>, lit: bool) {
        let tip: String = tip.chars().take(127).collect();
        let redraw = with(|s| {
            if s.tip == tip && s.items == items && s.lit == lit {
                return false;
            }
            let redraw = s.tip != tip || s.lit != lit;
            s.tip = tip;
            s.items = items;
            s.lit = lit;
            redraw
        })
        .unwrap_or(false);
        if redraw {
            self.post(WM_APP_UPDATE);
        }
    }

    /// A Windows notification from the tray icon. Clicking it opens the editor.
    pub fn notify(&self, title: &str, text: &str) {
        with(|s| s.notices.push((title.chars().take(63).collect(), text.chars().take(255).collect())));
        self.post(WM_APP_NOTIFY);
    }

    /// The commands chosen since the last call.
    pub fn poll(&self) -> Vec<String> {
        self.rx.as_ref().map(|r| r.try_iter().collect()).unwrap_or_default()
    }

    pub fn close(&mut self) {
        {
            let (m, c) = &END;
            *m.lock().unwrap() = true;
            c.notify_all();
        }
        self.post(WM_APP_QUIT);
        if let Some(t) = self.thread.take() {
            let deadline = util::mono() + 2.0;
            while !t.is_finished() && util::mono() < deadline {
                util::sleep(0.02);
            }
        }
    }
}

fn send(cmd: &str) {
    with(|s| {
        if let Some(tx) = &s.commands {
            let _ = tx.send(cmd.to_string());
        }
    });
}

unsafe fn icon(lit: bool) -> HICON {
    let i = lit as usize;
    if let Some(h) = with(|s| s.icons[i]) {
        if h != 0 {
            return h as HICON;
        }
    }
    let size = match GetSystemMetrics(SM_CXSMICON) {
        0 => 16,
        n => n,
    };
    let mask = vec![0u8; (((size + 15) / 16) * 2 * size) as usize];
    let px = icon_pixels(size, lit);
    let h = CreateIcon(GetModuleHandleW(std::ptr::null()), size, size, 1, 32, mask.as_ptr(), px.as_ptr());
    with(|s| s.icons[i] = h as isize);
    h
}

unsafe fn notify_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = std::mem::zeroed();
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d
}

unsafe fn update_icon(hwnd: HWND, add: bool) {
    let Some((tip, lit, added)) = with(|s| (s.tip.clone(), s.lit, s.added)) else { return };
    let mut d = notify_data(hwnd);
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    d.uCallbackMessage = WM_APP_TRAY;
    d.hIcon = icon(lit);
    copy_wide(&mut d.szTip, &tip);
    if add || !added {
        let ok = Shell_NotifyIconW(NIM_ADD, &d) != 0;
        with(|s| s.added = ok);
        if ok {
            KillTimer(hwnd, 1);
            log::info!("tray icon ready");
            show_notices(hwnd);
        } else {
            SetTimer(hwnd, 1, RETRY_MS, None);
        }
    } else {
        Shell_NotifyIconW(NIM_MODIFY, &d);
    }
}

/// The newest notification that hasn't been shown yet: older ones would only be covered by it.
unsafe fn show_notices(hwnd: HWND) {
    let Some(waiting) = with(|s| {
        let w = s.notices[s.shown..].last().cloned();
        s.shown = s.notices.len();
        w
    }) else {
        return;
    };
    let Some((title, text)) = waiting else { return };
    let mut d = notify_data(hwnd);
    d.uFlags = NIF_INFO;
    copy_wide(&mut d.szInfo, &text);
    copy_wide(&mut d.szInfoTitle, &title);
    d.dwInfoFlags = NIIF_INFO;
    if Shell_NotifyIconW(NIM_MODIFY, &d) == 0 {
        log::warn!("the notification couldn't be shown: {title}");
    }
}

unsafe fn build_menu(items: &[Item], commands: &mut Vec<String>) -> HMENU {
    let menu = CreatePopupMenu();
    for item in items {
        if item.is_separator() {
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            continue;
        }
        let text = util::wide(&item.text.replace('&', "&&"));
        let flags = if item.checked { MF_CHECKED } else { 0 } | if item.enabled { 0 } else { MF_GRAYED };
        if !item.items.is_empty() {
            let sub = build_menu(&item.items, commands);
            AppendMenuW(menu, flags | MF_POPUP, sub as usize, text.as_ptr());
            continue;
        }
        commands.push(item.command.clone());
        AppendMenuW(menu, flags, commands.len(), text.as_ptr());
        if item.default {
            SetMenuDefaultItem(menu, commands.len() as u32, 0);
        }
    }
    menu
}

unsafe fn open_menu(hwnd: HWND) {
    let items = with(|s| s.items.clone()).unwrap_or_default();
    let mut commands = Vec::new();
    let menu = build_menu(&items, &mut commands);
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd); // otherwise the menu won't close when you click away
    let chosen = TrackPopupMenu(menu, 0x20 | 0x02 | 0x80 | 0x100, pt.x, pt.y, 0, hwnd, std::ptr::null());
    PostMessageW(hwnd, 0, 0, 0);
    DestroyMenu(menu);
    if chosen > 0 && (chosen as usize) <= commands.len() && !commands[chosen as usize - 1].is_empty() {
        send(&commands[chosen as usize - 1]);
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar = with(|s| s.taskbar_created).unwrap_or(0);
    match msg {
        WM_APP_TRAY => {
            let ev = (lparam & 0xFFFF) as u32;
            if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP {
                open_menu(hwnd);
            } else if ev == NIN_BALLOONUSERCLICK {
                send("editor");
            }
            0
        }
        WM_APP_NOTIFY => {
            if with(|s| s.added).unwrap_or(false) {
                show_notices(hwnd);
            }
            0
        }
        WM_APP_UPDATE => {
            update_icon(hwnd, false);
            0
        }
        WM_TIMER => {
            if !with(|s| s.added).unwrap_or(true) {
                update_icon(hwnd, true);
            }
            0
        }
        WM_POWERBROADCAST => {
            if wparam == 0x07 || wparam == 0x12 {
                send("resume");
            }
            1
        }
        WM_DISPLAYCHANGE => {
            send("display-change");
            0
        }
        WM_DEVICECHANGE => {
            // DBT_DEVNODES_CHANGED, sent to every top-level window: a device came or went
            if wparam == 0x0007 {
                crate::hid::devices_changed();
            }
            1
        }
        WM_CLOSE => {
            send("exit"); // a restart asks nicely first
            0
        }
        WM_QUERYENDSESSION => 1,
        WM_ENDSESSION => {
            if wparam != 0 {
                send("session-end");
                // Windows may stop the app as soon as this returns
                let (m, c) = &END;
                let g = m.lock().unwrap();
                let _ = c.wait_timeout_while(g, std::time::Duration::from_secs(3), |done| !*done);
            }
            0
        }
        WM_APP_QUIT => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            let d = notify_data(hwnd);
            Shell_NotifyIconW(NIM_DELETE, &d);
            PostQuitMessage(0);
            0
        }
        m if m == taskbar && taskbar != 0 => {
            with(|s| s.added = false);
            update_icon(hwnd, true);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn run(title: &str, hwnd_out: Arc<Mutex<isize>>, ready: Arc<(Mutex<bool>, Condvar)>) {
    let done = || {
        let (m, c) = &*ready;
        *m.lock().unwrap() = true;
        c.notify_all();
    };
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = util::wide("SCMFDTray");
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(proc);
        wc.hInstance = instance;
        wc.lpszClassName = class.as_ptr();
        if RegisterClassW(&wc) == 0 {
            log::error!("the tray icon couldn't start (RegisterClass failed)");
            done();
            return;
        }
        let tc = util::wide("TaskbarCreated");
        let taskbar = RegisterWindowMessageW(tc.as_ptr());
        with(|s| s.taskbar_created = taskbar);
        // an ordinary hidden window: message-only windows don't hear about the taskbar restarting, the PC waking up
        // or Windows shutting down
        let t = util::wide(title);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            t.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            log::error!("the tray icon couldn't start (CreateWindow failed)");
            done();
            return;
        }
        *hwnd_out.lock().unwrap() = hwnd as isize;
        // from now on this window hears devices come and go, so looking for a missing one can wait for that
        crate::hid::devices_changed();
        update_icon(hwnd, true);
        done();
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        *hwnd_out.lock().unwrap() = 0;
        if let Some(icons) = with(|s| s.icons) {
            for h in icons {
                if h != 0 {
                    DestroyIcon(h as HICON);
                }
            }
        }
    }
}
