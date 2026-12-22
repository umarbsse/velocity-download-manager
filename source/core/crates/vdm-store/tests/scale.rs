//! Large histories stay fast: 10,000 downloads (8 segments each) are listed
//! in well under a second. Slow to set up (each insert is a durable
//! transaction), so it is opt-in: `scripts/bench-scale.ps1` runs it with
//! `--release -- --ignored --nocapture` and keeps the database (VDM_SCALE_DB)
//! to measure vdmcore and Velocity with a large history.

use std::time::Instant;

use vdm_engine::{DownloadState, Segment, Status};
use vdm_store::Store;

#[test]
#[ignore = "slow; run by scripts/bench-scale.ps1"]
fn ten_thousand_downloads_list_quickly() {
    let dir = tempfile::tempdir().unwrap();
    let db = std::env::var_os("VDM_SCALE_DB")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| dir.path().join("v.db"));
    let _ = std::fs::remove_file(&db);
    let store = Store::open(&db).unwrap();
    let t = Instant::now();
    for i in 0..10_000u64 {
        let mut st = DownloadState::new(format!("https://h.test/files/{i}.zip"), dir.path());
        st.file_name = Some(format!("{i}.zip"));
        st.status = if i % 3 == 0 {
            Status::Completed
        } else {
            Status::Paused
        };
        st.segments = (0..8)
            .map(|k| Segment {
                start: k * 1000,
                end: k * 1000 + 999,
                pos: k * 1000 + 500,
            })
            .collect();
        store.insert(&mut st).unwrap();
    }
    let insert = t.elapsed();
    let t = Instant::now();
    let all = store.list().unwrap();
    let list = t.elapsed();
    assert_eq!(all.len(), 10_000);
    assert_eq!(
        all[0].file_name.as_deref(),
        Some("9999.zip"),
        "newest first"
    );
    assert_eq!(all[0].segments.len(), 8);
    assert_eq!(all[9_999].segments[7].pos, 7500);
    let t = Instant::now();
    for i in (0..10_000).step_by(100) {
        assert!(store
            .find_by_url(&format!("https://h.test/files/{i}.zip"))
            .unwrap()
            .is_some());
    }
    let find = t.elapsed() / 100;
    println!("insert 10k: {insert:?}, list 10k: {list:?}, duplicate check: {find:?}");
    // Generous bound so slow CI machines and debug builds pass; the release
    // number is recorded in docs/PERFORMANCE.md.
    assert!(list.as_secs_f64() < 5.0, "listing took {list:?}");
}
