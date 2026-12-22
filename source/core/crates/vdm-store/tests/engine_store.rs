//! Engine + SQLite store together: pause, close the database, reopen it (as a
//! restarted program would), resume, and verify the file.

use std::sync::Arc;
use std::time::Duration;

use vdm_engine::{DownloadState, Engine, EngineConfig, Status};
use vdm_store::Store;
use vdm_testserver::{expected_bytes, TestServer};

fn cfg() -> EngineConfig {
    EngineConfig {
        retry_base: Duration::from_millis(50),
        retry_max: Duration::from_millis(400),
        checkpoint_interval: Duration::from_millis(150),
        min_split: 64 * 1024,
        ..EngineConfig::default()
    }
}

#[test]
fn resume_from_sqlite_after_restart() {
    let server = TestServer::start().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("velocity.db");
    let size = 5_000_000usize;
    let url = server.url(&format!("/file/{size}?seed=21&rate=1500000"));

    let id = {
        let store = Arc::new(Store::open(&db).unwrap());
        let mut st = DownloadState::new(url, dir.path().join("out"));
        st.max_connections = 3;
        store.insert(&mut st).unwrap();
        let h = Engine::new(cfg(), store.clone()).start(st);
        std::thread::sleep(Duration::from_millis(700));
        h.pause();
        let paused = h.wait();
        assert_eq!(paused.status, Status::Paused, "{:?}", paused.error);
        assert!(paused.downloaded() > 0);
        paused.id
    };

    let store = Arc::new(Store::open(&db).unwrap());
    let loaded = store.load(id).unwrap().unwrap();
    assert_eq!(loaded.status, Status::Paused);
    assert!(loaded.downloaded() > 0);
    let done = Engine::new(cfg(), store.clone()).start(loaded).wait();
    assert_eq!(done.status, Status::Completed, "{:?}", done.error);
    let data = std::fs::read(done.final_path.as_ref().unwrap()).unwrap();
    assert!(data == expected_bytes(21, 0, 0, size));
    assert_eq!(store.load(id).unwrap().unwrap().status, Status::Completed);
}
