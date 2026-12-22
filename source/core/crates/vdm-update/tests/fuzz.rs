//! Update information comes from the network: mutated envelopes must never
//! panic, and any envelope that verifies must carry exactly the manifest the
//! key holder signed.

use vdm_fuzzkit::Fuzzer;
use vdm_update::*;

#[test]
fn envelopes() {
    let key = signing_key_from_seed([3; 32]);
    let m = Manifest {
        product: PRODUCT.into(),
        channel: "stable".into(),
        version: "1.2.3".into(),
        published_at: 1_800_000_000,
        expires_at: 1_900_000_000,
        notes: "n".into(),
        notes_url: None,
        installer: Installer {
            url: "https://example.org/s.exe".into(),
            sha256: sha256_hex(b"x"),
            size: 1,
            arch: "x64".into(),
        },
    };
    let good = serde_json::to_vec(&sign(&m, &key).unwrap()).unwrap();
    let checks = Checks {
        now: 1_850_000_000,
        channel: "stable",
        current_version: "1.0.0",
        arch: "x64",
        min_published: 0,
    };
    let keys = [key.verifying_key()];
    assert!(verify(&good, &keys, &checks).is_ok());
    Fuzzer::new(
        &[&good],
        &[
            "\"",
            "=",
            "A",
            "/",
            "+",
            "payload",
            "signatures",
            "key_id",
            "sig",
        ],
    )
    .run("update", |b| {
        if let Ok(v) = verify(b, &keys, &checks) {
            assert_eq!(v.manifest, m, "a modified envelope verified");
        }
        let _ = Version::parse(&String::from_utf8_lossy(b));
        let _ = public_keys_from_list(&String::from_utf8_lossy(b));
    });
}
