//! Shared `~/.cache/sqwakvox/<kind>/<hash>` layout for documents that are
//! converted before they can be rendered (EPUB -> PDF, Office -> PDF).
//!
//! The key mixes the source path with its size and modification time, so an
//! edited file is converted again while an unchanged one reuses the copy that
//! is already on disk.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Cache directory for converting `source`, namespaced by `kind` (`epub`,
/// `office`, …). Returns `None` when the source cannot be stat'ed or the
/// directory cannot be created.
pub(crate) fn hashed_dir(source: &Path, kind: &str) -> Option<PathBuf> {
    let meta = fs::metadata(source).ok()?;
    let len = meta.len();
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
        .map(|value| value.as_nanos())
        .unwrap_or(0);

    // FNV-1a keeps keys unique without pulling in a hashing dependency.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in source.to_string_lossy().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for byte in len.to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    for byte in mtime_nanos.to_le_bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }

    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    let dir = base
        .join("sqwakvox")
        .join(kind)
        .join(format!("{hash:016x}"));
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}
