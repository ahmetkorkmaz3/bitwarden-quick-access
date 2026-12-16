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

fn tmp_prefix(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(Error::Storage("invalid file name"))?;
    Ok(format!(".{name}.tmp-"))
}

/// Writes `bytes` to `path` atomically: temp file (0600) in the same directory, `fsync`,
/// `rename`, then `fsync` of the directory. Stale temp files of this target are removed first.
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

fn remove_stale_temps(dir: &Path, prefix: &str) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if e.file_name().to_string_lossy().starts_with(prefix) {
            let _ = fs::remove_file(e.path());
        }
    }
}
