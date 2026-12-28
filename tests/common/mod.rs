//! Shared helpers for integration tests. Everything runs against fixture hosts, never the real system.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

pub mod fake_kuma;
pub mod incus;
pub mod server;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cestmoi::host::{FixtureHost, Host};

/// Directory of a fixture host (`tests/fixtures/hosts/<name>`).
pub fn fixture_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/hosts").join(name)
}

/// A fresh, empty scratch directory under cargo's target tmp dir, unique to the test that asks.
pub fn scratch(name: &str) -> PathBuf {
    let dir = scratch_path(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Where [`scratch`] put the directory of this name (without touching it). The name is followed by
/// a short hash of the test this thread runs (libtest names each test's thread after it): two
/// tests that pick the same name, `init-adguard-yes` in `init.rs` and in `init_adguard.rs`, ran in
/// separate binaries one after the other, and in `tests/suite` they run side by side. A hash and
/// not the name: a Unix socket's path has room for 108 bytes (`daemon-ipc`'s `run/moi.sock`).
/// Call it from the test's own thread.
pub fn scratch_path(name: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::thread::current().name().unwrap_or("").hash(&mut h);
    Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{:08x}", h.finish() as u32))
}

/// The `minimal` fixture host, read-only.
pub fn minimal() -> FixtureHost {
    FixtureHost::open(&fixture_dir("minimal")).unwrap()
}

/// The `minimal` fixture host with a writable overlay in a scratch dir named after the test.
pub fn minimal_rw(test: &str) -> Arc<FixtureHost> {
    Arc::new(minimal().with_overlay(&scratch(test)).unwrap())
}

/// Write `moi.toml` (and optionally a 0600 `secrets.toml`) into the overlay under `/etc/moi`.
pub fn write_config(host: &FixtureHost, config: &str, secrets: Option<&str>) {
    host.create_dir_all(Path::new("/etc/moi"), 0o755).unwrap();
    host.write(Path::new("/etc/moi/moi.toml"), config.as_bytes(), 0o644).unwrap();
    if let Some(s) = secrets {
        host.write(Path::new("/etc/moi/secrets.toml"), s.as_bytes(), 0o600).unwrap();
    }
}

/// Compare with a golden file; `MOI_UPDATE_GOLDEN=1` rewrites it instead.
pub fn assert_golden(path: &Path, actual: &str) {
    if std::env::var_os("MOI_UPDATE_GOLDEN").is_some() {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("golden file {} missing ({e}); run MOI_UPDATE_GOLDEN=1 cargo test", path.display()));
    assert!(
        expected == actual,
        "output differs from golden file {}\n--- expected\n{expected}\n--- actual\n{actual}\n(MOI_UPDATE_GOLDEN=1 cargo test regenerates it; review the diff)",
        path.display()
    );
}

/// The one Cloudflare token on a fixture server that has none: `[cloudflare]` with the secret the
/// atlas fixture holds, and the account on record, as after `moi cloudflare r2`.
pub fn with_cloudflare_token(host: &dyn Host) {
    let path = Path::new("/etc/moi/moi.toml");
    let text = host.read_to_string(path).unwrap();
    let text = format!("{text}\n[cloudflare]\napi_token = \"secret:cf_api_token\"\n");
    host.write(path, text.as_bytes(), 0o644).unwrap();
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    state.ensure(host).unwrap();
    let db = state.open_db(host).unwrap();
    cestmoi::cloudflare::r2::Buckets { account: "FAKEaccount0000000000000000000001".to_string(), ..Default::default() }
        .save(&db);
}

/// The names of the entries of a gzipped tar archive.
pub fn tar_names(gz: &[u8]) -> Vec<String> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(gz));
    archive.entries().unwrap().map(|e| e.unwrap().path().unwrap().display().to_string()).collect()
}

/// Take the room from a server's disk, or give it back: nothing can be written, to a file or into `moi.db`.
pub fn room(fixture: &cestmoi::host::FixtureHost, db: &rusqlite::Connection, there: bool) {
    fixture.set_room(there);
    let mut named =
        db.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'").unwrap();
    let tables: Vec<String> = named.query_map([], |r| r.get(0)).unwrap().flatten().collect();
    for table in tables {
        for what in ["INSERT", "UPDATE", "DELETE"] {
            let line = if there {
                format!("DROP TRIGGER full_{table}_{what}")
            } else {
                format!(
                    "CREATE TRIGGER full_{table}_{what} BEFORE {what} ON {table} BEGIN SELECT RAISE(FAIL, 'database or disk is full'); END"
                )
            };
            db.execute(&line, []).unwrap();
        }
    }
}
