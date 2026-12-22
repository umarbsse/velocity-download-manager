//! Sounds for download events (Options → Sounds): WAV files the user picked.

use std::path::Path;

use vdm_proto::SoundEvent;
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};

/// Play the event's file in the background; does nothing when the event is
/// off or its file is gone.
pub fn play(e: &SoundEvent) {
    let file = e.file.trim();
    if !e.enabled || !Path::new(file).is_absolute() || !Path::new(file).is_file() {
        return;
    }
    let w: Vec<u16> = file.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: NUL-terminated path, copied by the call; no module handle.
    unsafe {
        PlaySoundW(
            w.as_ptr(),
            std::ptr::null_mut(),
            SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
        )
    };
}
