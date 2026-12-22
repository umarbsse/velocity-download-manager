//! IPC wire format shared by `vdmcore`, `vdm-nmhost`, and the WPF UI
//! (`ui/Velocity.Core/Ipc/FrameCodec.cs`).
//!
//! A frame is a 4-byte little-endian payload length followed by that many bytes
//! of UTF-8 JSON. Message types are added here as the IPC protocol grows (M2).

use std::io::{self, Read, Write};

pub mod grabber;
pub mod media;
pub mod messages;
pub use grabber::*;
pub use media::*;
pub use messages::*;

/// Largest accepted payload. Must match `FrameCodec.MaxFrameLength` in C#.
pub const MAX_FRAME_LEN: usize = 16 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("frame length {0} exceeds the {MAX_FRAME_LEN}-byte limit")]
    TooLarge(usize),
    #[error("stream ended inside a frame")]
    Truncated,
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Write one frame and flush.
pub fn write_frame<W: Write>(w: &mut W, payload: &[u8]) -> Result<(), FrameError> {
    if payload.len() > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge(payload.len()));
    }
    let len = u32::try_from(payload.len()).map_err(|_| FrameError::TooLarge(payload.len()))?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(payload)?;
    w.flush()?;
    Ok(())
}

/// Read one frame. `Ok(None)` means a clean end of stream before a header.
pub fn read_frame<R: Read>(r: &mut R) -> Result<Option<Vec<u8>>, FrameError> {
    let mut header = [0u8; 4];
    let got = read_fully(r, &mut header)?;
    if got == 0 {
        return Ok(None);
    }
    if got < 4 {
        return Err(FrameError::Truncated);
    }
    let len = u32::from_le_bytes(header) as usize;
    if len > MAX_FRAME_LEN {
        return Err(FrameError::TooLarge(len));
    }
    let mut payload = vec![0u8; len];
    if read_fully(r, &mut payload)? < len {
        return Err(FrameError::Truncated);
    }
    Ok(Some(payload))
}

fn read_fully<R: Read>(r: &mut R, buf: &mut [u8]) -> io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        match r.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const VECTOR_JSON: &str = r#"{"id":1,"type":"ping"}"#;

    fn vector_bytes() -> Vec<u8> {
        let mut v = vec![0x16, 0x00, 0x00, 0x00];
        v.extend_from_slice(VECTOR_JSON.as_bytes());
        v
    }

    /// Must stay byte-identical with `FrameCodecTests` in the C# test project.
    #[test]
    fn shared_test_vector() {
        let mut out = Vec::new();
        write_frame(&mut out, VECTOR_JSON.as_bytes()).unwrap();
        assert_eq!(out, vector_bytes());
        let got = read_frame(&mut Cursor::new(vector_bytes()))
            .unwrap()
            .unwrap();
        assert_eq!(got, VECTOR_JSON.as_bytes());
    }

    #[test]
    fn round_trip_and_clean_eof() {
        let mut buf = Vec::new();
        for p in ["", "{}", "{\"n\":\"résumé 😀\"}"] {
            write_frame(&mut buf, p.as_bytes()).unwrap();
        }
        let mut c = Cursor::new(buf);
        for p in ["", "{}", "{\"n\":\"résumé 😀\"}"] {
            assert_eq!(read_frame(&mut c).unwrap().unwrap(), p.as_bytes());
        }
        assert!(read_frame(&mut c).unwrap().is_none());
    }

    #[test]
    fn rejects_oversized_and_truncated() {
        let r = read_frame(&mut Cursor::new(vec![0x01, 0x00, 0x00, 0x01]));
        assert!(matches!(r, Err(FrameError::TooLarge(_))));
        let r = read_frame(&mut Cursor::new(vec![0x05, 0x00]));
        assert!(matches!(r, Err(FrameError::Truncated)));
        let r = read_frame(&mut Cursor::new(vec![0x05, 0x00, 0x00, 0x00, b'A']));
        assert!(matches!(r, Err(FrameError::Truncated)));
        let big = vec![0u8; MAX_FRAME_LEN + 1];
        assert!(matches!(
            write_frame(&mut Vec::new(), &big),
            Err(FrameError::TooLarge(_))
        ));
    }
}
