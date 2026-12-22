//! Signed update manifests.
//!
//! A release server publishes one small JSON file, the *envelope*:
//!
//! ```json
//! { "format": "vdm-update-1",
//!   "payload": "<base64 of the manifest JSON>",
//!   "signatures": [ { "key_id": "<16 hex>", "sig": "<base64 Ed25519 signature>" } ] }
//! ```
//!
//! The signature covers `"vdm-update-1\n"` followed by the exact payload bytes,
//! so the manifest is verified before it is parsed. A manifest is accepted only
//! when a trusted public key signed it, it names this product and channel, it
//! has not expired, it is not older than a manifest accepted before (no
//! rollback to an old release with known bugs), and its installer entry is
//! well formed (HTTPS address, SHA-256, size). The downloaded installer must
//! then match that size and SHA-256 before it may be started.
//!
//! The private key never ships with the application: `vdm update-keygen`
//! creates one for the release owner, and builds trust the public key given in
//! `VDM_UPDATE_PUBKEY` at compile time. A build without a key cannot check for
//! updates at all.

use std::io::Read;
use std::path::Path;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use ed25519_dalek::{Signature, Signer};
pub use ed25519_dalek::{SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const FORMAT: &str = "vdm-update-1";
pub const PRODUCT: &str = "velocity";
/// Largest envelope accepted from the server.
pub const MAX_ENVELOPE: usize = 256 * 1024;
/// Largest installer accepted.
pub const MAX_INSTALLER: u64 = 1 << 30;
/// Clock tolerance for `published_at` in the future.
const SKEW_SECS: i64 = 24 * 3600;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum UpdateError {
    #[error("the update information is larger than {MAX_ENVELOPE} bytes")]
    TooLarge,
    #[error("the update information is not valid: {0}")]
    Malformed(String),
    #[error("unknown update format {0:?}")]
    UnknownFormat(String),
    #[error("the update information is not signed with a trusted key")]
    NotSigned,
    #[error("the update signature is not valid")]
    BadSignature,
    #[error("the update is for another product ({0})")]
    WrongProduct(String),
    #[error("the update is for the {0} channel")]
    WrongChannel(String),
    #[error("the update information expired; the server may be serving old data")]
    Expired,
    #[error("the update information is older than information seen before")]
    Rollback,
    #[error("the update installer entry is not valid: {0}")]
    BadInstaller(String),
    #[error("the downloaded installer does not match the signed size or SHA-256")]
    Mismatch,
    #[error("invalid key: {0}")]
    BadKey(String),
    #[error("{0}")]
    Io(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub format: String,
    pub payload: String,
    pub signatures: Vec<EnvelopeSignature>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvelopeSignature {
    pub key_id: String,
    pub sig: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub product: String,
    /// `stable` (only channel so far).
    pub channel: String,
    /// `MAJOR.MINOR.PATCH`, optionally `-prerelease`.
    pub version: String,
    /// Unix seconds.
    pub published_at: i64,
    /// Unix seconds; clients refuse the manifest afterwards.
    pub expires_at: i64,
    /// Release notes (plain text).
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub notes_url: Option<String>,
    pub installer: Installer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installer {
    pub url: String,
    /// Lower-case hex.
    pub sha256: String,
    pub size: u64,
    /// `x64` or `arm64`.
    pub arch: String,
}

/// What the client checks besides the signature.
#[derive(Debug, Clone)]
pub struct Checks<'a> {
    pub now: i64,
    pub channel: &'a str,
    pub current_version: &'a str,
    pub arch: &'a str,
    /// `published_at` of the newest manifest accepted before (0 = none).
    pub min_published: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub manifest: Manifest,
    /// The manifest's version is newer than the running one.
    pub newer: bool,
}

/// Bytes covered by a signature.
pub fn signing_input(payload: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(FORMAT.len() + 1 + payload.len());
    v.extend_from_slice(FORMAT.as_bytes());
    v.push(b'\n');
    v.extend_from_slice(payload);
    v
}

/// First 8 bytes of SHA-256 of the public key, as hex.
pub fn key_id(key: &VerifyingKey) -> String {
    hex(&Sha256::digest(key.as_bytes())[..8])
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex32(s: &str) -> Result<[u8; 32], UpdateError> {
    let s = s.trim();
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(UpdateError::BadKey("expected 64 hex digits".into()));
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16)
            .map_err(|e| UpdateError::BadKey(e.to_string()))?;
    }
    Ok(out)
}

pub fn public_key_from_hex(s: &str) -> Result<VerifyingKey, UpdateError> {
    VerifyingKey::from_bytes(&unhex32(s)?).map_err(|e| UpdateError::BadKey(e.to_string()))
}

/// Comma- or space-separated public keys; invalid entries are an error.
pub fn public_keys_from_list(s: &str) -> Result<Vec<VerifyingKey>, UpdateError> {
    s.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .map(public_key_from_hex)
        .collect()
}

/// A signing key from its 32-byte seed in hex (the key file's content).
pub fn signing_key_from_hex(s: &str) -> Result<SigningKey, UpdateError> {
    Ok(SigningKey::from_bytes(&unhex32(s)?))
}

pub fn signing_key_from_seed(seed: [u8; 32]) -> SigningKey {
    SigningKey::from_bytes(&seed)
}

pub fn signing_key_to_hex(k: &SigningKey) -> String {
    hex(&k.to_bytes())
}

pub fn public_key_hex(k: &VerifyingKey) -> String {
    hex(k.as_bytes())
}

/// Validate a manifest (as the client will) and sign it.
pub fn sign(manifest: &Manifest, key: &SigningKey) -> Result<Envelope, UpdateError> {
    check_installer(&manifest.installer)?;
    Version::parse(&manifest.version)
        .ok_or_else(|| UpdateError::Malformed(format!("version {:?}", manifest.version)))?;
    let payload =
        serde_json::to_vec_pretty(manifest).map_err(|e| UpdateError::Malformed(e.to_string()))?;
    let sig = key.sign(&signing_input(&payload));
    Ok(Envelope {
        format: FORMAT.into(),
        payload: B64.encode(&payload),
        signatures: vec![EnvelopeSignature {
            key_id: key_id(&key.verifying_key()),
            sig: B64.encode(sig.to_bytes()),
        }],
    })
}

/// Verify an envelope downloaded from the update server.
pub fn verify(
    bytes: &[u8],
    keys: &[VerifyingKey],
    checks: &Checks<'_>,
) -> Result<Verified, UpdateError> {
    if bytes.len() > MAX_ENVELOPE {
        return Err(UpdateError::TooLarge);
    }
    let env: Envelope =
        serde_json::from_slice(bytes).map_err(|e| UpdateError::Malformed(e.to_string()))?;
    if env.format != FORMAT {
        return Err(UpdateError::UnknownFormat(truncate(&env.format)));
    }
    let payload = B64
        .decode(env.payload.as_bytes())
        .map_err(|e| UpdateError::Malformed(format!("payload: {e}")))?;
    let input = signing_input(&payload);
    let mut trusted_seen = false;
    let mut ok = false;
    for s in env.signatures.iter().take(8) {
        let Some(key) = keys.iter().find(|k| key_id(k) == s.key_id) else {
            continue;
        };
        trusted_seen = true;
        let Ok(raw) = B64.decode(s.sig.as_bytes()) else {
            continue;
        };
        let Ok(arr) = <[u8; 64]>::try_from(raw.as_slice()) else {
            continue;
        };
        if key
            .verify_strict(&input, &Signature::from_bytes(&arr))
            .is_ok()
        {
            ok = true;
            break;
        }
    }
    if !ok {
        return Err(if trusted_seen {
            UpdateError::BadSignature
        } else {
            UpdateError::NotSigned
        });
    }
    // Only now is the payload trusted enough to parse.
    let m: Manifest =
        serde_json::from_slice(&payload).map_err(|e| UpdateError::Malformed(e.to_string()))?;
    if m.product != PRODUCT {
        return Err(UpdateError::WrongProduct(truncate(&m.product)));
    }
    if m.channel != checks.channel {
        return Err(UpdateError::WrongChannel(truncate(&m.channel)));
    }
    if m.expires_at <= checks.now || m.published_at > checks.now + SKEW_SECS {
        return Err(UpdateError::Expired);
    }
    if m.published_at < checks.min_published {
        return Err(UpdateError::Rollback);
    }
    check_installer(&m.installer)?;
    if m.installer.arch != checks.arch {
        return Err(UpdateError::BadInstaller(format!(
            "built for {}",
            truncate(&m.installer.arch)
        )));
    }
    let new = Version::parse(&m.version)
        .ok_or_else(|| UpdateError::Malformed(format!("version {:?}", truncate(&m.version))))?;
    let newer = match Version::parse(checks.current_version) {
        Some(cur) => new > cur,
        None => false,
    };
    Ok(Verified { manifest: m, newer })
}

fn truncate(s: &str) -> String {
    s.chars().take(64).collect()
}

/// HTTPS, or plain HTTP to this computer only (local test servers).
pub fn allowed_url(u: &str) -> bool {
    match url::Url::parse(u) {
        Ok(p) => match p.scheme() {
            "https" => p.host().is_some(),
            "http" => matches!(
                p.host(),
                Some(url::Host::Domain("localhost"))
                    | Some(url::Host::Ipv4(std::net::Ipv4Addr::LOCALHOST))
                    | Some(url::Host::Ipv6(std::net::Ipv6Addr::LOCALHOST))
            ),
            _ => false,
        },
        Err(_) => false,
    }
}

fn check_installer(i: &Installer) -> Result<(), UpdateError> {
    if !allowed_url(&i.url) {
        return Err(UpdateError::BadInstaller("address must use HTTPS".into()));
    }
    if i.sha256.len() != 64
        || !i
            .sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(UpdateError::BadInstaller(
            "SHA-256 must be 64 lower-case hex digits".into(),
        ));
    }
    if i.size == 0 || i.size > MAX_INSTALLER {
        return Err(UpdateError::BadInstaller("size out of range".into()));
    }
    if !matches!(i.arch.as_str(), "x64" | "arm64") {
        return Err(UpdateError::BadInstaller("unknown architecture".into()));
    }
    Ok(())
}

/// Hash a downloaded installer and compare it with the signed entry.
pub fn verify_file(path: &Path, i: &Installer) -> Result<(), UpdateError> {
    let mut f = std::fs::File::open(path).map_err(|e| UpdateError::Io(e.to_string()))?;
    let len = f
        .metadata()
        .map_err(|e| UpdateError::Io(e.to_string()))?
        .len();
    if len != i.size {
        return Err(UpdateError::Mismatch);
    }
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| UpdateError::Io(e.to_string()))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    if hex(&h.finalize()) != i.sha256 {
        return Err(UpdateError::Mismatch);
    }
    Ok(())
}

pub fn sha256_hex(data: &[u8]) -> String {
    hex(&Sha256::digest(data))
}

/// `MAJOR.MINOR.PATCH[-pre]`; a release sorts after its pre-releases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub nums: [u64; 3],
    pub pre: Option<String>,
}

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim().trim_start_matches('v');
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) if !p.is_empty() => (c, Some(p.to_owned())),
            Some(_) => return None,
            None => (s, None),
        };
        let mut nums = [0u64; 3];
        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() != 3 {
            return None;
        }
        for (n, p) in nums.iter_mut().zip(parts) {
            if p.is_empty() || p.len() > 9 || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *n = p.parse().ok()?;
        }
        Some(Version { nums, pre })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        self.nums.cmp(&o.nums).then(match (&self.pre, &o.pre) {
            (None, None) => Equal,
            (None, Some(_)) => Greater,
            (Some(_), None) => Less,
            (Some(a), Some(b)) => cmp_pre(a, b),
        })
    }
}

fn cmp_pre(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut x, mut y) = (a.split('.'), b.split('.'));
    loop {
        match (x.next(), y.next()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(p), Some(q)) => {
                let o = match (p.parse::<u64>(), q.parse::<u64>()) {
                    (Ok(m), Ok(n)) => m.cmp(&n),
                    (Ok(_), Err(_)) => std::cmp::Ordering::Less,
                    (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
                    (Err(_), Err(_)) => p.cmp(q),
                };
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn key(n: u8) -> SigningKey {
        signing_key_from_seed([n; 32])
    }

    fn manifest() -> Manifest {
        Manifest {
            product: PRODUCT.into(),
            channel: "stable".into(),
            version: "0.2.0".into(),
            published_at: NOW - 100,
            expires_at: NOW + 3600,
            notes: "Fixes".into(),
            notes_url: None,
            installer: Installer {
                url: "https://example.org/DownloadManager_Setup_x64.exe".into(),
                sha256: sha256_hex(b"installer"),
                size: 9,
                arch: "x64".into(),
            },
        }
    }

    fn checks() -> Checks<'static> {
        Checks {
            now: NOW,
            channel: "stable",
            current_version: "0.1.0",
            arch: "x64",
            min_published: 0,
        }
    }

    fn signed(m: &Manifest, k: &SigningKey) -> Vec<u8> {
        serde_json::to_vec(&sign(m, k).unwrap()).unwrap()
    }

    #[test]
    fn accepts_a_valid_manifest() {
        let k = key(1);
        let v = verify(&signed(&manifest(), &k), &[k.verifying_key()], &checks()).unwrap();
        assert!(v.newer);
        assert_eq!(v.manifest, manifest());
        let mut c = checks();
        c.current_version = "0.2.0";
        let v = verify(&signed(&manifest(), &k), &[k.verifying_key()], &c).unwrap();
        assert!(!v.newer, "same version is not an update");
    }

    #[test]
    fn rejects_untrusted_or_tampered_data() {
        let (k, other) = (key(1), key(2));
        let trusted = [k.verifying_key()];
        assert_eq!(
            verify(&signed(&manifest(), &other), &trusted, &checks()),
            Err(UpdateError::NotSigned)
        );
        // Replace the payload with a different manifest, keep the signature.
        let mut env = sign(&manifest(), &k).unwrap();
        let mut evil = manifest();
        evil.installer.url = "https://evil.example/x.exe".into();
        env.payload = B64.encode(serde_json::to_vec(&evil).unwrap());
        assert_eq!(
            verify(&serde_json::to_vec(&env).unwrap(), &trusted, &checks()),
            Err(UpdateError::BadSignature)
        );
        // Forge the key id of a trusted key.
        let mut env = sign(&manifest(), &other).unwrap();
        env.signatures[0].key_id = key_id(&k.verifying_key());
        assert_eq!(
            verify(&serde_json::to_vec(&env).unwrap(), &trusted, &checks()),
            Err(UpdateError::BadSignature)
        );
        assert!(matches!(
            verify(b"{not json", &trusted, &checks()),
            Err(UpdateError::Malformed(_))
        ));
        assert_eq!(
            verify(&vec![b' '; MAX_ENVELOPE + 1], &trusted, &checks()),
            Err(UpdateError::TooLarge)
        );
        assert_eq!(
            verify(&signed(&manifest(), &k), &[], &checks()),
            Err(UpdateError::NotSigned),
            "a build without keys trusts nothing"
        );
    }

    #[test]
    fn rejects_stale_rollback_and_foreign_manifests() {
        let k = key(1);
        let trusted = [k.verifying_key()];
        let mut m = manifest();
        m.expires_at = NOW - 1;
        assert_eq!(
            verify(&signed(&m, &k), &trusted, &checks()),
            Err(UpdateError::Expired)
        );
        let mut c = checks();
        c.min_published = NOW;
        assert_eq!(
            verify(&signed(&manifest(), &k), &trusted, &c),
            Err(UpdateError::Rollback)
        );
        let mut m = manifest();
        m.product = "other".into();
        assert!(matches!(
            verify(&signed(&m, &k), &trusted, &checks()),
            Err(UpdateError::WrongProduct(_))
        ));
        let mut m = manifest();
        m.channel = "beta".into();
        assert!(matches!(
            verify(&signed(&m, &k), &trusted, &checks()),
            Err(UpdateError::WrongChannel(_))
        ));
        let mut m = manifest();
        m.installer.arch = "arm64".into();
        assert!(matches!(
            verify(&signed(&m, &k), &trusted, &checks()),
            Err(UpdateError::BadInstaller(_))
        ));
    }

    #[test]
    fn installer_entries_are_checked_before_signing() {
        let k = key(1);
        let mut m = manifest();
        m.installer.url = "http://example.org/x.exe".into();
        assert!(sign(&m, &k).is_err(), "plain HTTP");
        let mut m = manifest();
        m.installer.sha256 = "ABC".into();
        assert!(sign(&m, &k).is_err());
        let mut m = manifest();
        m.installer.size = MAX_INSTALLER + 1;
        assert!(sign(&m, &k).is_err());
        assert!(allowed_url("http://127.0.0.1:8080/x"));
        assert!(allowed_url("http://localhost/x"));
        assert!(!allowed_url("http://10.0.0.1/x"));
        assert!(!allowed_url("file:///C:/x.exe"));
    }

    #[test]
    fn file_verification() {
        let dir = std::env::temp_dir().join(format!("vdm-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("setup.exe");
        let m = manifest();
        std::fs::write(&p, b"installer").unwrap();
        assert_eq!(verify_file(&p, &m.installer), Ok(()));
        std::fs::write(&p, b"installex").unwrap();
        assert_eq!(verify_file(&p, &m.installer), Err(UpdateError::Mismatch));
        std::fs::write(&p, b"install").unwrap();
        assert_eq!(verify_file(&p, &m.installer), Err(UpdateError::Mismatch));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn versions_compare() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("0.10.0") > v("0.9.9"));
        assert!(v("1.0.0") > v("1.0.0-rc.1"));
        assert!(v("1.0.0-rc.2") > v("1.0.0-rc.1"));
        assert!(v("1.0.0-rc.10") > v("1.0.0-rc.9"));
        assert!(v("1.0.0-beta") < v("1.0.0-rc"));
        assert_eq!(v("v1.2.3"), v("1.2.3"));
        for bad in [
            "1.2",
            "1.2.3.4",
            "a.b.c",
            "1.2.3-",
            "",
            "1..3",
            "1234567890.0.0",
        ] {
            assert!(Version::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn keys_round_trip() {
        let k = key(7);
        let hexk = signing_key_to_hex(&k);
        assert_eq!(
            signing_key_from_hex(&hexk).unwrap().to_bytes(),
            k.to_bytes()
        );
        let pubs = format!(
            "{} , {}",
            public_key_hex(&k.verifying_key()),
            public_key_hex(&key(8).verifying_key())
        );
        assert_eq!(public_keys_from_list(&pubs).unwrap().len(), 2);
        assert!(public_keys_from_list("zz").is_err());
        assert!(public_keys_from_list("").unwrap().is_empty());
    }
}
