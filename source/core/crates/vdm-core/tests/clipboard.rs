//! Reading the Windows clipboard, in a window station of the test's own: the
//! user's clipboard is neither read nor changed.

use std::ptr::null;
use vdm_core::clipboard::{links, read};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::StationsAndDesktops::{
    CreateDesktopW, CreateWindowStationW, SetProcessWindowStation, SetThreadDesktop,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HWND_MESSAGE};

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn wide_bytes(s: &str) -> Vec<u8> {
    w(s).iter().flat_map(|c| c.to_le_bytes()).collect()
}

#[test]
fn copied_text_and_web_links_are_read() {
    // SAFETY: documented call sequence; every pointer lives through its call.
    let hwnd = unsafe {
        const ALL: u32 = 0x37F; // WINSTA_ALL_ACCESS
        const DESKTOP: u32 = 0x1FF;
        let station = CreateWindowStationW(null(), 0, ALL, null());
        assert!(!station.is_null(), "no window station");
        assert_ne!(SetProcessWindowStation(station), 0);
        let desk = CreateDesktopW(w("vdmtest").as_ptr(), null(), null(), 0, DESKTOP, null());
        assert!(!desk.is_null(), "no desktop");
        assert_ne!(SetThreadDesktop(desk), 0);
        let (class, name) = (w("STATIC"), w(""));
        CreateWindowExW(
            0,
            class.as_ptr(),
            name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            null(),
        )
    };
    assert!(!hwnd.is_null(), "no window");
    let copy = |items: &[(&str, Vec<u8>)]| unsafe {
        assert_ne!(OpenClipboard(hwnd), 0);
        assert_ne!(EmptyClipboard(), 0);
        for (name, bytes) in items {
            let f = if name.is_empty() {
                13
            } else {
                RegisterClipboardFormatW(w(name).as_ptr())
            };
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            let p = GlobalLock(h) as *mut u8;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            GlobalUnlock(h);
            assert!(!SetClipboardData(f, h as _).is_null());
        }
        CloseClipboard();
    };
    let zip = |e: &str| e == "zip";

    assert_eq!(read(), None, "empty clipboard");
    copy(&[("", wide_bytes("https://a.test/ü.zip"))]);
    let c = read().unwrap();
    assert_eq!(c.text, "https://a.test/ü.zip");
    assert_eq!(links(&c, &zip), ["https://a.test/ü.zip"]);

    // As Word and browsers copy a link: its label, and the address as HTML.
    let html = "Version:0.9\r\nStartHTML:0\r\n<html><a href=\"https://out.test/no.zip\">\
        <!--StartFragment--><a href=\"https://a.test/x.zip\">Get it</a><!--EndFragment--></html>\0";
    copy(&[
        ("", wide_bytes("Get it")),
        ("HTML Format", html.as_bytes().to_vec()),
    ]);
    assert_eq!(links(&read().unwrap(), &zip), ["https://a.test/x.zip"]);

    copy(&[
        ("", wide_bytes("https://a.test/x.zip")),
        ("ExcludeClipboardContentFromMonitorProcessing", vec![0; 4]),
    ]);
    assert_eq!(read(), None, "marked as private");
}
