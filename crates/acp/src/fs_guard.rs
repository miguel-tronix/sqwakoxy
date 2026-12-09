//! Filesystem guard used for ACP `fs/*` requests.
//!
//! The presenter only performs file I/O inside the session's root set
//! (`cwd` plus `additional_directories`). Symlinks are resolved before the
//! containment check so a link cannot escape the workspace.

use std::fs;
use std::path::{Path, PathBuf};

/// Build a canonical root set. Missing roots are ignored (with an error
/// collected for diagnostics).
#[must_use]
pub fn root_set(cwd: &Path, additional: &[PathBuf]) -> (Vec<PathBuf>, Vec<String>) {
    let mut roots = Vec::new();
    let mut errors = Vec::new();
    for root in std::iter::once(cwd.to_path_buf()).chain(additional.iter().cloned()) {
        match root.canonicalize() {
            Ok(canonical) if canonical.is_dir() => {
                if !roots.contains(&canonical) {
                    roots.push(canonical);
                }
            }
            Ok(canonical) => {
                errors.push(format!("root is not a directory: {}", canonical.display()))
            }
            Err(error) => errors.push(format!("cannot resolve root {}: {error}", root.display())),
        }
    }
    (roots, errors)
}

/// Resolve a path for reading and verify it is inside `roots`.
pub fn checked_read_path(roots: &[PathBuf], path: &Path) -> Result<PathBuf, String> {
    let canonical = path
        .canonicalize()
        .map_err(|error| format!("cannot resolve {}: {error}", path.display()))?;
    if !roots.iter().any(|root| canonical.starts_with(root)) {
        return Err(format!(
            "path {} is outside the session root set",
            canonical.display()
        ));
    }
    Ok(canonical)
}

/// Resolve a path for writing. The file may not exist yet, so containment is
/// checked against its closest existing ancestor.
pub fn checked_write_path(roots: &[PathBuf], path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(format!("write path must be absolute: {}", path.display()));
    }
    if let Ok(canonical) = path.canonicalize() {
        if roots.iter().any(|root| canonical.starts_with(root)) {
            return Ok(canonical);
        }
        return Err(format!(
            "path {} is outside the session root set",
            canonical.display()
        ));
    }

    let mut ancestor = path.parent();
    while let Some(candidate) = ancestor {
        if let Ok(canonical) = candidate.canonicalize() {
            if !roots.iter().any(|root| canonical.starts_with(root)) {
                return Err(format!(
                    "path {} is outside the session root set",
                    path.display()
                ));
            }
            return Ok(path.to_path_buf());
        }
        ancestor = candidate.parent();
    }

    Err(format!(
        "no existing ancestor for write path {}",
        path.display()
    ))
}

/// Read a text file, honouring the optional 1-based `line` and `limit` fields.
pub fn read_text_file(
    path: &Path,
    line: Option<u32>,
    limit: Option<u32>,
) -> Result<String, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    if bytes.iter().take(8_192).any(|byte| *byte == 0) {
        return Err(format!("{} is not a text file", path.display()));
    }
    let content =
        String::from_utf8(bytes).map_err(|_| format!("{} is not valid UTF-8", path.display()))?;

    if line.is_none() && limit.is_none() {
        return Ok(content);
    }

    let start = line.unwrap_or(1).max(1) as usize - 1;
    let take = limit.map(|value| value as usize).unwrap_or(usize::MAX);
    let selected: String = content
        .lines()
        .skip(start)
        .take(take)
        .collect::<Vec<_>>()
        .join("\n");
    Ok(selected)
}

/// Write a text file, creating parent directories inside the root set.
pub fn write_text_file(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    fs::write(path, content).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_escapes() {
        let root = std::env::temp_dir();
        let roots = vec![root.canonicalize().unwrap()];
        assert!(checked_read_path(&roots, Path::new("/etc/passwd")).is_err());
        assert!(checked_write_path(&roots, Path::new("/etc/sqwakvox-test")).is_err());
    }

    #[test]
    fn slices_lines() {
        let path =
            std::env::temp_dir().join(format!("sqwakvox-fs-test-{}.txt", std::process::id()));
        fs::write(&path, "one\ntwo\nthree\nfour").unwrap();
        let content = read_text_file(&path, Some(2), Some(2)).unwrap();
        assert_eq!(content, "two\nthree");
        let _ = fs::remove_file(path);
    }
}
