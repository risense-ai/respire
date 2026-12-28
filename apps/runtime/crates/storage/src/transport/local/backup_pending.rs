//! Shared pending backup custody. Startup caller must hold the profile lock.
use anyhow::{ensure, Result};
use respire_spawn::owner_credential::MigrationCopy;
use std::path::{Path, PathBuf};
pub(crate) fn create(profile: &Path) -> Result<MigrationCopy> {
    ensure!(
        profile.canonicalize()? == profile,
        "backup custody root changed"
    );
    Ok(MigrationCopy::create(
        profile,
        &format!(".backup-export-{}.pending", uuid::Uuid::new_v4().simple()),
    )?)
}
#[cfg(unix)]
fn current_euid() -> u32 {
    respire_spawn::effective_uid()
}
fn is_hex32(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_stage_file_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".pending") else {
        return false;
    };
    let Some(rest) = stem
        .strip_prefix(".backup-archive-")
        .or_else(|| stem.strip_prefix(".backup-export-"))
    else {
        return false;
    };
    !rest.is_empty()
        && rest.len() <= 64
        && rest
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn is_stage_dir_name(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix(".backup-archive-")
        .or_else(|| name.strip_prefix(".backup-export-"))
    else {
        return false;
    };
    is_hex32(rest)
}

fn is_safe_regular_owner_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.file_type().is_symlink() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != current_euid() {
            return false;
        }
    }
    true
}

fn try_remove_stage_dir(dir: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != current_euid() {
            return;
        }
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = Vec::new();
    for (idx, item) in entries.enumerate() {
        if idx >= 16 {
            return;
        }
        let Ok(entry) = item else {
            return;
        };
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            return;
        };
        if !matches!(
            name_str,
            "prepared.db" | "prepared.db-journal" | "prepared.db-wal" | "prepared.db-shm"
        ) {
            return;
        }
        let child = entry.path();
        if !is_safe_regular_owner_file(&child) {
            return;
        }
        children.push(child);
    }
    for child in children {
        if std::fs::remove_file(&child).is_err() {
            return;
        }
    }
    let _ = std::fs::remove_dir(dir);
}

/// The caller verifies and locks the canonical owner profile before sweeping.
pub fn sweep(profile: &Path) {
    if profile.canonicalize().ok().as_deref() != Some(profile) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(profile) else {
        return;
    };
    for (idx, item) in entries.enumerate() {
        if idx >= 4096 {
            break;
        }
        let Ok(entry) = item else {
            continue;
        };
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let path = entry.path();
        if is_stage_file_name(name_str) && is_safe_regular_owner_file(&path) {
            let _ = std::fs::remove_file(&path);
        } else if is_stage_dir_name(name_str) {
            try_remove_stage_dir(&path);
        }
    }
}
