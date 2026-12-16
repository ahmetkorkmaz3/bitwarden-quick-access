use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

use crate::{Error, Result};

fn io(msg: &'static str) -> impl Fn(std::io::Error) -> Error {
    move |_| Error::Storage(msg)
}

/// Creates `dir` (and missing parents) with mode 0700, or tightens an existing directory.
pub(crate) fn ensure_dir(dir: &Path) -> Result<()> {
    match fs::symlink_metadata(dir) {
        Ok(m) if m.is_dir() => tighten(dir, &m, 0o700),
        Ok(_) => Err(Error::Storage("path is not a directory")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(io("cannot create directory")),
        Err(_) => Err(Error::Storage("cannot read directory")),
    }
}

/// Clears group/other bits when the mode is looser than `mode`.
pub(crate) fn tighten(path: &Path, meta: &fs::Metadata, mode: u32) -> Result<()> {
    if meta.permissions().mode() & 0o077 != 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
            .map_err(io("cannot set permissions"))?;
    }
    Ok(())
}

/// A temp file older than this (by mtime) is a leftover of a crashed write. A younger one
/// may belong to a write that is still running in another process, so it is kept.
const STALE_TEMP_AGE_SECS: u64 = 60;

fn tmp_prefix(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(Error::Storage("invalid file name"))?;
    Ok(format!(".{name}.tmp-"))
}

/// Writes `bytes` to `path` atomically: temp file (0600) in the same directory, `fsync`,
/// `rename`, then `fsync` of the directory. Stale temp files of this target (older than
/// `STALE_TEMP_AGE_SECS`) are removed first.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or(Error::Storage("invalid file path"))?;
    let prefix = tmp_prefix(path)?;
    remove_stale_temps(dir, &prefix);
    let tmp = dir.join(format!("{prefix}{}", uuid::Uuid::new_v4().simple()));
    let result = (|| -> Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(io("cannot create file"))?;
        f.write_all(bytes).map_err(io("cannot write file"))?;
        f.sync_all().map_err(io("cannot sync file"))?;
        drop(f);
        fs::rename(&tmp, path).map_err(io("cannot replace file"))?;
        File::open(dir)
            .and_then(|d| d.sync_all())
            .map_err(io("cannot sync directory"))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// True when the mtime is older than `STALE_TEMP_AGE_SECS`. An unreadable or future
/// mtime is not stale.
pub(crate) fn is_stale(meta: &fs::Metadata) -> bool {
    let max_age = std::time::Duration::from_secs(STALE_TEMP_AGE_SECS);
    meta.modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age > max_age)
}

/// Removes temp files of this target whose mtime is older than `STALE_TEMP_AGE_SECS`.
/// A temp with an unreadable or future mtime is kept.
fn remove_stale_temps(dir: &Path, prefix: &str) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if !e.file_name().to_string_lossy().starts_with(prefix) {
            continue;
        }
        if e.metadata().is_ok_and(|m| is_stale(&m)) {
            let _ = fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    #[test]
    fn write_keeps_fresh_foreign_temp_and_removes_old_one() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("vault.bin");
        // A temp of a write that may still run in another process.
        let fresh = dir.path().join(".vault.bin.tmp-fresh");
        fs::write(&fresh, b"x").unwrap();
        // A temp left by a crash long ago.
        let old = dir.path().join(".vault.bin.tmp-old");
        fs::write(&old, b"x").unwrap();
        let past = SystemTime::now() - Duration::from_secs(STALE_TEMP_AGE_SECS + 60);
        File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(past)
            .unwrap();

        write_atomic(&target, b"data").unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"data");
        assert!(
            fresh.exists(),
            "a fresh temp of another writer must survive"
        );
        assert!(!old.exists(), "an old temp must be removed");
    }
}
