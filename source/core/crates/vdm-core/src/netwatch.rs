//! Network change notifications: when an interface comes and goes (Wi-Fi
//! reconnect, VPN up/down, cable plugged in), downloads waiting to retry are
//! woken immediately instead of sleeping out their back-off.

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{HANDLE, NO_ERROR};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    CancelMibChangeNotify2, NotifyIpInterfaceChange, MIB_IPINTERFACE_ROW, MIB_NOTIFICATION_TYPE,
};
use windows_sys::Win32::Networking::WinSock::AF_UNSPEC;

unsafe extern "system" fn on_change(
    _ctx: *const c_void,
    _row: *const MIB_IPINTERFACE_ROW,
    _kind: MIB_NOTIFICATION_TYPE,
) {
    vdm_engine::network_changed();
}

/// Registration that lasts until dropped.
pub struct NetWatch(HANDLE);

// SAFETY: the handle is only used to cancel the registration.
unsafe impl Send for NetWatch {}

impl NetWatch {
    pub fn start() -> Option<NetWatch> {
        let mut h: HANDLE = std::ptr::null_mut();
        // SAFETY: static callback, no context pointer.
        let rc = unsafe {
            NotifyIpInterfaceChange(AF_UNSPEC, Some(on_change), std::ptr::null(), false, &mut h)
        };
        (rc == NO_ERROR).then_some(NetWatch(h))
    }
}

impl Drop for NetWatch {
    fn drop(&mut self) {
        // SAFETY: handle from NotifyIpInterfaceChange.
        unsafe { CancelMibChangeNotify2(self.0) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn registers_and_unregisters() {
        let w = super::NetWatch::start();
        assert!(w.is_some());
    }
}
