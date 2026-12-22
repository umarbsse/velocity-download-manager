//! System tray icon (owned by vdmcore so it stays when the UI is closed).

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, OnceLock};

use tokio::sync::watch;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::DataExchange::AddClipboardFormatListener;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_BALLOONUSERCLICK, NIN_SELECT, NOTIFYICONDATAW,
    NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, LoadImageW, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, TrackPopupMenu,
    TranslateMessage, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING, MSG,
    SM_CXSMICON, SM_CYSMICON, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_CONTEXTMENU,
    WM_DESTROY, WM_LBUTTONDBLCLK, WM_NULL, WNDCLASSW,
};

use crate::manager::Manager;

const WM_TRAY: u32 = WM_APP + 1;
const WM_CLIPBOARDUPDATE: u32 = 0x031D;
const ID_OPEN: usize = 1;
const ID_PAUSE_ALL: usize = 2;
const ID_RESUME_ALL: usize = 3;
const ID_EXIT: usize = 4;

struct Ctx {
    manager: Arc<Manager>,
    shutdown: watch::Sender<bool>,
    taskbar_created: u32,
    icon: HICON,
}
// SAFETY: HICON is a process-wide handle usable from any thread.
unsafe impl Send for Ctx {}
unsafe impl Sync for Ctx {}

static CTX: OnceLock<Ctx> = OnceLock::new();
static HWND_TRAY: AtomicIsize = AtomicIsize::new(0);

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_into(dst: &mut [u16], s: &str) {
    let src: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..src.len()].copy_from_slice(&src);
    dst[src.len()] = 0;
}

fn base_nid(hwnd: HWND) -> NOTIFYICONDATAW {
    // SAFETY: NOTIFYICONDATAW is plain data; zero is a valid starting state.
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid
}

fn add_icon(hwnd: HWND) {
    let Some(ctx) = CTX.get() else { return };
    let mut nid = base_nid(hwnd);
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = ctx.icon;
    copy_into(&mut nid.szTip, "Velocity Download Manager");
    // SAFETY: valid NOTIFYICONDATAW for our window.
    unsafe {
        Shell_NotifyIconW(NIM_ADD, &nid);
        nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        Shell_NotifyIconW(NIM_SETVERSION, &nid);
    }
}

/// Unicode text on the clipboard, if any (at most 4 KB is considered).
fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    // SAFETY: clipboard opened/closed in pairs; memory locked only while read.
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 || OpenClipboard(hwnd) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT);
        let mut out = None;
        if !h.is_null() {
            let p = GlobalLock(h as _) as *const u16;
            if !p.is_null() {
                let max = (GlobalSize(h as _) / 2).min(4096);
                let mut n = 0;
                while n < max && *p.add(n) != 0 {
                    n += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                GlobalUnlock(h as _);
            }
        }
        CloseClipboard();
        out
    }
}

/// Show a Windows notification from the tray icon (any thread).
pub fn notify(title: &str, body: &str) {
    let hwnd = HWND_TRAY.load(Ordering::SeqCst) as HWND;
    if hwnd.is_null() {
        return;
    }
    let mut nid = base_nid(hwnd);
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = NIIF_INFO;
    copy_into(&mut nid.szInfoTitle, title);
    copy_into(&mut nid.szInfo, body);
    // SAFETY: modifies our own icon.
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
}

pub fn open_ui() {
    match crate::paths::ui_exe() {
        Some(p) => {
            if let Err(e) = std::process::Command::new(&p).spawn() {
                crate::log!("could not start UI {}: {e}", p.display());
            }
        }
        None => crate::log!("UI executable not found next to vdmcore"),
    }
}

fn show_menu(hwnd: HWND) {
    let Some(ctx) = CTX.get() else { return };
    // SAFETY: standard popup menu sequence on our window's thread.
    unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(
            menu,
            MF_STRING,
            ID_OPEN,
            w(crate::i18n::t("tray_open")).as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(
            menu,
            MF_STRING,
            ID_PAUSE_ALL,
            w(crate::i18n::t("tray_pause_all")).as_ptr(),
        );
        AppendMenuW(
            menu,
            MF_STRING,
            ID_RESUME_ALL,
            w(crate::i18n::t("tray_resume_all")).as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(
            menu,
            MF_STRING,
            ID_EXIT,
            w(crate::i18n::t("tray_exit")).as_ptr(),
        );
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        match cmd as usize {
            ID_OPEN => open_ui(),
            ID_PAUSE_ALL => {
                let m = ctx.manager.clone();
                std::thread::spawn(move || m.pause_all());
            }
            ID_RESUME_ALL => {
                let m = ctx.manager.clone();
                std::thread::spawn(move || m.resume_all());
            }
            ID_EXIT => {
                let _ = ctx.shutdown.send(true);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if let Some(ctx) = CTX.get() {
        if msg == ctx.taskbar_created && msg != 0 {
            add_icon(hwnd); // Explorer restarted
            return 0;
        }
    }
    match msg {
        WM_TRAY => {
            let event = (lparam as u32) & 0xFFFF;
            match event {
                WM_CONTEXTMENU => show_menu(hwnd),
                NIN_SELECT | WM_LBUTTONDBLCLK | NIN_BALLOONUSERCLICK => open_ui(),
                _ => {}
            }
            0
        }
        WM_CLIPBOARDUPDATE => {
            if let (Some(ctx), Some(text)) = (CTX.get(), read_clipboard_text(hwnd)) {
                let m = ctx.manager.clone();
                std::thread::spawn(move || m.clipboard_text(&text));
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            let nid = base_nid(hwnd);
            Shell_NotifyIconW(NIM_DELETE, &nid);
            HWND_TRAY.store(0, Ordering::SeqCst);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Start the tray thread. Returns once the icon exists (or failed).
pub fn spawn(
    manager: Arc<Manager>,
    shutdown: watch::Sender<bool>,
) -> Option<std::thread::JoinHandle<()>> {
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<bool>();
    let h = std::thread::Builder::new()
        .name("vdm-tray".into())
        .spawn(move || {
            // SAFETY: window creation and message loop on this thread.
            unsafe {
                let hinst = GetModuleHandleW(std::ptr::null());
                let icon = LoadImageW(
                    hinst,
                    1 as _, // MAKEINTRESOURCE(1): icon embedded by build.rs
                    IMAGE_ICON,
                    GetSystemMetrics(SM_CXSMICON),
                    GetSystemMetrics(SM_CYSMICON),
                    LR_DEFAULTCOLOR,
                ) as HICON;
                let _ = CTX.set(Ctx {
                    manager,
                    shutdown,
                    taskbar_created: RegisterWindowMessageW(w("TaskbarCreated").as_ptr()),
                    icon,
                });
                let class = w("VelocityTrayWindow");
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(wndproc),
                    hInstance: hinst,
                    lpszClassName: class.as_ptr(),
                    // SAFETY: remaining fields zero/null are valid.
                    ..std::mem::zeroed()
                };
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    w("Velocity Download Manager").as_ptr(),
                    0,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinst,
                    std::ptr::null(),
                );
                if hwnd.is_null() {
                    let _ = ready_tx.send(false);
                    return;
                }
                HWND_TRAY.store(hwnd as isize, Ordering::SeqCst);
                add_icon(hwnd);
                // Clipboard monitoring (only acted on when enabled in Options).
                AddClipboardFormatListener(hwnd);
                let _ = ready_tx.send(true);
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        })
        .ok()?;
    match ready_rx.recv() {
        Ok(true) => Some(h),
        _ => None,
    }
}

/// Remove the icon and end the tray thread.
pub fn quit() {
    let hwnd = HWND_TRAY.load(Ordering::SeqCst) as HWND;
    if !hwnd.is_null() {
        // SAFETY: posting to our own window.
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
    }
}
