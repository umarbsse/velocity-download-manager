//! File checksum computation and verification (MD5, SHA-1, SHA-256).

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::types::{Checksum, ChecksumAlgo};

fn hash_with<D: Digest>(mut r: impl Read) -> io::Result<String> {
    let mut d = D::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        d.update(&buf[..n]);
    }
    Ok(d.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

pub fn hash_file(path: &Path, algo: ChecksumAlgo) -> io::Result<String> {
    let f = File::open(path)?;
    match algo {
        ChecksumAlgo::Md5 => hash_with::<Md5>(f),
        ChecksumAlgo::Sha1 => hash_with::<Sha1>(f),
        ChecksumAlgo::Sha256 => hash_with::<Sha256>(f),
    }
}

impl Checksum {
    /// Parse `algo:hex` or bare hex (algorithm inferred from length).
    pub fn parse(s: &str) -> Option<Checksum> {
        let s = s.trim();
        let (algo, hex) = match s.split_once(':') {
            Some((a, h)) => {
                let algo = match a.trim().to_ascii_lowercase().replace('-', "").as_str() {
                    "md5" => ChecksumAlgo::Md5,
                    "sha1" => ChecksumAlgo::Sha1,
                    "sha256" => ChecksumAlgo::Sha256,
                    _ => return None,
                };
                (algo, h.trim())
            }
            None => {
                let algo = match s.len() {
                    32 => ChecksumAlgo::Md5,
                    40 => ChecksumAlgo::Sha1,
                    64 => ChecksumAlgo::Sha256,
                    _ => return None,
                };
                (algo, s)
            }
        };
        let expected_len = match algo {
            ChecksumAlgo::Md5 => 32,
            ChecksumAlgo::Sha1 => 40,
            ChecksumAlgo::Sha256 => 64,
        };
        if hex.len() != expected_len || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(Checksum {
            algo,
            hex: hex.to_ascii_lowercase(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vectors() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("abc");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(
            hash_file(&p, ChecksumAlgo::Md5).unwrap(),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(
            hash_file(&p, ChecksumAlgo::Sha1).unwrap(),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hash_file(&p, ChecksumAlgo::Sha256).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn parse_forms() {
        let sha = "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD";
        let c = Checksum::parse(sha).unwrap();
        assert_eq!(c.algo, ChecksumAlgo::Sha256);
        assert_eq!(c.hex, sha.to_ascii_lowercase());
        assert_eq!(
            Checksum::parse("md5:900150983cd24fb0d6963f7d28e17f72")
                .unwrap()
                .algo,
            ChecksumAlgo::Md5
        );
        assert_eq!(
            Checksum::parse("SHA-1:a9993e364706816aba3e25717850c26c9cd0d89d")
                .unwrap()
                .algo,
            ChecksumAlgo::Sha1
        );
        assert!(Checksum::parse("md5:abc").is_none());
        assert!(Checksum::parse("sha256:zz").is_none());
        assert!(Checksum::parse("crc32:00000000").is_none());
    }
}
