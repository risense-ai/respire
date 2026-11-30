use super::*;

#[test]
fn claim_failure_displays_only_positive_skipped_counts() {
    let mut failure = ClaimFailure {
        cause: limit(),
        report: ReclaimReport::default(),
    };
    assert_eq!(failure.to_string(), "too many retained private model jobs");
    failure.report.skipped = 2;
    assert!(failure.to_string().ends_with("; skipped missing entries: 2"));
}

#[test]
fn scan_reports_partial_sweep_when_slot_removal_fails() {
    let report = scan(|name, failures| {
        if name == SLOTS[0] {
            failures.removed_any = true;
            return Err(io::Error::other("slot removal failed"));
        }
        Ok(false)
    });
    assert_eq!(report.retained[0].reason, "slot removal failed (partially swept)");
}

pub(in crate::owner_credential) fn fixture() -> io::Result<(std::path::PathBuf, std::path::PathBuf)>
{
    let parent = std::env::temp_dir().canonicalize()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let parent = parent.join(format!(
        "respire-model-job-fixture-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir(&parent)?;
    #[cfg(windows)]
    let base = crate::owner_credential::LocalSpaceNamespace::make_fixture_installation(&parent)
        .map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("create private model job fixture: {error}"),
            )
        })?;
    #[cfg(unix)]
    let base = {
        use std::os::unix::fs::DirBuilderExt;
        let base = parent.join("owner-only-installation");
        std::fs::DirBuilder::new().mode(0o700).create(&base)?;
        base
    };
    Ok((parent, base))
}

#[test]
fn native_job_root_reserves_only_bounded_owner_private_children() -> io::Result<()> {
    let (parent, base) = fixture()?;
    let mut jobs = Vec::new();
    for _ in 0..SLOTS.len() {
        jobs.push(ModelJobRoot::create(&base)?);
    }
    assert!(ModelJobRoot::create(&base).is_err());
    let mut one = jobs.pop().ok_or_else(limit)?;
    let first = one.root()?.to_path_buf();
    assert!(first.starts_with(&base));
    {
        use std::io::{Read, Seek, Write};
        let mut spool = one.create_source_spool()?;
        spool.write_all(b"sealed fixture row")?;
        spool.rewind()?;
        let mut body = Vec::new();
        spool.read_to_end(&mut body)?;
        assert_eq!(body, b"sealed fixture row");
        assert!(one.create_source_spool().is_err());
        let mut prepared = one.create_prepared_spool()?;
        prepared.write_all(b"opaque derived fixture bytes")?;
        assert!(one.create_prepared_spool().is_err());
    }
    let cache = one.scratch_root()?.join("cache").join("nested");
    std::fs::create_dir_all(&cache)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o775))?;
    }
    std::fs::write(cache.join("data"), b"worker scratch")?;
    one.remove_empty()?;
    assert!(!first.exists());
    let new = ModelJobRoot::create(&base)?;
    let new_path = new.root()?.to_path_buf();
    assert_ne!(first, new_path);
    let index = new.index_root()?;
    let unknown = index.join("unowned-marker");
    let legacy = new_path.join("legacy.tmp");
    std::fs::write(&legacy, b"retained until stale reclamation")?;
    std::fs::write(&unknown, b"must survive native job cleanup")?;
    assert!(new.remove_empty().is_err());
    assert_eq!(std::fs::read(&unknown)?, b"must survive native job cleanup");
    assert!(legacy.exists());
    let inspected = ModelJobRoot::inspect_retained_slots(&base)?;
    assert_eq!(inspected.retained.len(), 1);
    assert!(inspected.retained[0].reason.ends_with("index is not empty"));
    let reclaimed = ModelJobRoot::reclaim_stale_slots(&base)?;
    assert_eq!(reclaimed.reclaimed, 0);
    assert_eq!(reclaimed.retained.len(), 1);
    assert!(reclaimed.retained[0].reason.ends_with("index is not empty (partially swept)"));
    assert_eq!(std::fs::read(&unknown)?, b"must survive native job cleanup");
    assert!(!legacy.exists());
    for job in jobs {
        job.remove_empty()?;
    }
    std::fs::remove_file(unknown)?;
    assert_eq!(ModelJobRoot::reclaim_stale_slots(&base)?.reclaimed, 1);
    std::fs::remove_dir(base)?;
    std::fs::remove_dir(parent)?;
    Ok(())
}

#[test]
fn reclaims_all_four_dead_slots_with_legacy_worker_files() -> io::Result<()> {
    let (parent, base) = fixture()?;
    let outside = base.join("outside.bin");
    let outside_bytes = b"outside bytes\0\xff";
    std::fs::write(&outside, outside_bytes)?;
    for _ in SLOTS {
        let job = ModelJobRoot::create(&base)?;
        let root = job.root()?.to_owned();
        let scratch = job.scratch_root()?;
        drop(job);
        std::fs::remove_dir(scratch)?;
        std::fs::write(root.join("scratch"), b"legacy scratch file")?;
        let cache = root.join("unlisted-cache");
        std::fs::create_dir(&cache)?;
        std::fs::write(cache.join("cache.bin"), b"legacy cache")?;
        for name in [
            ".DS_Store",
            "Thumbs.db",
            "notes.txt",
            "index.bak",
            "worker.tmp",
        ] {
            std::fs::write(root.join(name), b"legacy temp file")?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                root.join("notes.txt"),
                std::fs::Permissions::from_mode(0o444),
            )?;
        }
        for directory in [&root, &cache] {
            std::fs::hard_link(&outside, directory.join("outside-hardlink"))?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(&outside, directory.join("outside-symlink"))?;
        }
    }
    let inspected = ModelJobRoot::inspect_retained_slots(&base)?;
    assert!(inspected.retained.is_empty());
    assert_eq!(inspected.skipped, 0);
    assert!(ModelJobRoot::create(&base).is_err());
    let report = ModelJobRoot::reclaim_stale_slots(&base)?;
    assert_eq!(report.reclaimed, SLOTS.len(), "{report:?}");
    assert_eq!(report.skipped, 0);
    assert_eq!(std::fs::read(&outside)?, outside_bytes);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(outside.metadata()?.nlink(), 1);
    }
    ModelJobRoot::create(&base)?.remove_empty()?;
    std::fs::remove_file(outside)?;
    std::fs::remove_dir(base)?;
    std::fs::remove_dir(parent)?;
    Ok(())
}

#[test]
fn malformed_index_and_its_hardlink_alias_are_preserved() -> io::Result<()> {
    let (parent, base) = fixture()?;
    let job = ModelJobRoot::create(&base)?;
    let index = job.index_root()?;
    let alias = job.scratch_root()?.join("index-alias");
    let scratch = job.root()?.join("notes.txt");
    drop(job);
    std::fs::remove_dir(&index)?;
    std::fs::write(&index, b"reserved data")?;
    std::fs::hard_link(&index, &alias)?;
    std::fs::write(&scratch, b"safe scratch")?;
    let report = ModelJobRoot::reclaim_stale_slots(&base)?;
    assert_eq!(report.reclaimed, 0);
    assert_eq!(report.retained.len(), 1);
    assert!(
        report.retained[0].reason.contains("index alias"),
        "{report:?}"
    );
    assert_eq!(std::fs::read(index)?, b"reserved data");
    assert_eq!(std::fs::read(alias)?, b"reserved data");
    assert!(!scratch.exists());
    assert!(report.retained[0].reason.ends_with(" (partially swept)"));
    std::fs::remove_dir_all(parent)
}
#[test]
fn reclaim_preserves_broken_slots_and_uses_healthy_slots() -> io::Result<()> {
    let (parent, base) = fixture()?;
    let slot0 = ModelJobRoot::make_non_private_slot_fixture(&base, SLOTS[0])?;
    let slot0_keep = slot0.join("keep-bad-perm.txt");
    std::fs::write(&slot0_keep, b"bad slot permissions")?;

    let bad_file_job = ModelJobRoot::create(&base)?;
    assert!(bad_file_job.root()?.starts_with(base.join(SLOTS[1])));
    let bad_scratch = bad_file_job.scratch_root()?;
    let bad_keep = bad_scratch.join("keep.tmp");
    std::fs::write(&bad_keep, b"safe scratch sibling")?;
    let mut blocked_entries = Vec::new();
    for number in 0..11 {
        let directory = bad_scratch.join(format!("nested-{}", number % 2));
        std::fs::create_dir_all(&directory)?;
        let path = directory.join(format!("blocked-{number}"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::create_dir(&path)?;
            std::fs::write(path.join("keep"), b"unsafe directory contents")?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o702))?;
        }
        #[cfg(windows)]
        {
            std::fs::write(&path, b"read-only scratch")?;
            let mut permissions = path.metadata()?.permissions();
            permissions.set_readonly(true);
            std::fs::set_permissions(&path, permissions)?;
        }
        blocked_entries.push(path);
    }
    drop(bad_file_job);

    let healthy_dead = ModelJobRoot::create(&base)?;
    assert!(healthy_dead.root()?.starts_with(base.join(SLOTS[2])));
    std::fs::write(
        healthy_dead.scratch_root()?.join("cache.bin"),
        b"stale cache",
    )?;
    std::fs::write(healthy_dead.root()?.join("legacy.tmp"), b"stale temp")?;
    drop(healthy_dead);

    let inspected = ModelJobRoot::inspect_retained_slots(&base)?.retained;
    assert_eq!(
        inspected
            .iter()
            .map(|slot| slot.slot.as_str())
            .collect::<Vec<_>>(),
        &SLOTS[..2]
    );
    assert!(inspected.iter().all(|slot| !slot.reason.is_empty()));
    assert_eq!(inspected[1].reason.matches("blocked-").count(), 8);
    assert!(inspected[1].reason.ends_with(", +3 more"));
    assert!(bad_keep.exists() && base.join(SLOTS[2]).exists());
    let (claimed, report) = ModelJobRoot::claim_after_reclaim(&base)?;
    assert_eq!(report.reclaimed, 1);
    assert_eq!(
        report
            .retained
            .iter()
            .map(|slot| &slot.slot)
            .collect::<Vec<_>>(),
        inspected.iter().map(|slot| &slot.slot).collect::<Vec<_>>()
    );
    claimed.remove_empty()?;
    assert!(!base.join(SLOTS[2]).exists());
    assert_eq!(std::fs::read(&slot0_keep)?, b"bad slot permissions");
    assert!(!bad_keep.exists());
    assert_eq!(report.retained[1].reason.matches("blocked-").count(), 8);
    assert!(report.retained[1].reason.ends_with(", +3 more (partially swept)"));
    for path in &blocked_entries {
        #[cfg(unix)]
        assert_eq!(
            std::fs::read(path.join("keep"))?,
            b"unsafe directory contents"
        );
        #[cfg(windows)]
        assert_eq!(std::fs::read(path)?, b"read-only scratch");
    }

    let job_a = ModelJobRoot::create(&base)?;
    let job_b = ModelJobRoot::create(&base)?;
    for job in [&job_a, &job_b] {
        let root = job.root()?;
        assert!(!root.starts_with(base.join(SLOTS[0])));
        assert!(!root.starts_with(base.join(SLOTS[1])));
    }
    assert!(ModelJobRoot::create(&base).is_err());
    job_a.remove_empty()?;
    job_b.remove_empty()?;

    let file_slot = base.join(SLOTS[2]);
    std::fs::write(&file_slot, b"not a directory slot")?;
    assert_eq!(ModelJobRoot::reclaim_stale_slots(&base)?.reclaimed, 0);
    assert_eq!(std::fs::read(&file_slot)?, b"not a directory slot");
    let job_c = ModelJobRoot::create(&base)?;
    assert!(job_c.root()?.starts_with(base.join(SLOTS[3])));
    drop(job_c);
    let last_slot = base.join(SLOTS[3]);
    let unexpected = last_slot.join("unexpected.txt");
    std::fs::write(&unexpected, b"unexpected slot data")?;
    let failure = ModelJobRoot::claim_after_reclaim(&base)
        .err()
        .ok_or_else(|| io::Error::other("unexpected claim"))?;
    let report = ReclaimReport::from_claim_error(&failure)
        .ok_or_else(|| io::Error::other("claim failure lost its report"))?;
    assert_eq!(
        report
            .retained
            .iter()
            .map(|entry| entry.slot.as_str())
            .collect::<Vec<_>>(),
        SLOTS
    );

    assert!(report.retained[3]
        .reason
        .contains("unexpected entry in slot"));
    assert_eq!(std::fs::read(&unexpected)?, b"unexpected slot data");
    assert!(ModelJobRoot::reclaim_stale_slots(&file_slot).is_err());
    assert_eq!(std::fs::read(&slot0_keep)?, b"bad slot permissions");
    assert!(!bad_keep.exists());
    assert_eq!(std::fs::read(&file_slot)?, b"not a directory slot");
    #[cfg(windows)]
    for file in blocked_entries {
        let mut permissions = file.metadata()?.permissions();
        permissions.set_readonly(false);
        std::fs::set_permissions(file, permissions)?;
    }
    std::fs::remove_dir_all(parent)?;
    Ok(())
}
#[cfg(windows)]
#[test]
fn explicit_dacl_scratch_files_are_removed() -> io::Result<()> {
    let (parent, base) = fixture()?;
    for stale in [false, true] {
        let job = ModelJobRoot::create(&base)?;
        let directory = job.scratch_root()?.join("D3DSCache");
        std::fs::create_dir(&directory)?;
        let cache = directory.join("shader.bin");
        std::fs::write(&cache, b"shader cache")?;
        for path in [&directory, &cache] {
            let acl = std::process::Command::new("icacls")
                .arg(path)
                .arg("/inheritance:d")
                .output()?;
            assert!(acl.status.success(), "{acl:?}");
        }
        if stale {
            drop(job);
            ModelJobRoot::reclaim_stale_slots(&base)?;
        } else {
            job.remove_empty()?;
        }
        assert!(!base.join(SLOTS[0]).exists());
    }
    let outside = base.join("outside-cache");
    std::fs::create_dir(&outside)?;
    std::fs::write(outside.join("keep"), b"external cache")?;
    let job = ModelJobRoot::create(&base)?;
    let scratch = job.scratch_root()?;
    let link = scratch.join("cache-link");
    let junction = std::process::Command::new("cmd.exe")
        .current_dir(&scratch)
        .args([
            "/d",
            "/c",
            "mklink",
            "/j",
            "cache-link",
            r"..\..\..\outside-cache",
        ])
        .output()?;
    assert!(junction.status.success(), "{junction:?}");
    drop(job);
    let report = ModelJobRoot::reclaim_stale_slots(&base)?;
    assert_eq!(report.reclaimed, 1, "{report:?}");
    assert!(!link.exists());
    assert_eq!(std::fs::read(outside.join("keep"))?, b"external cache");
    std::fs::remove_dir_all(parent)
}

#[cfg(unix)]
#[test]
fn contended_new_slot_is_preserved_and_skipped() -> io::Result<()> {
    let (parent, base) = fixture()?;
    let mut contender = None;
    let job = ModelJobRoot::create_with_lock(
        &base,
        || Ok(()),
        |file| {
            if contender.is_none() {
                let other = std::fs::File::open(base.join(SLOTS[0]))?;
                super::super::unix::model_job::lock_slot(&other)?;
                contender = Some(other);
            }
            super::super::unix::model_job::lock_slot(file)
        },
    )?;
    assert!(base.join(SLOTS[0]).is_dir());
    assert!(job.root()?.starts_with(base.join(SLOTS[1])));
    job.remove_empty()?;
    drop(contender);
    ModelJobRoot::reclaim_stale_slots(&base)?;
    std::fs::remove_dir(base)?;
    std::fs::remove_dir(parent)
}

#[test]
fn model_job_rejects_non_directory_without_creating_a_stage() -> io::Result<()> {
    let (parent, base) = fixture()?;
    let marker = base.join("not-a-directory");
    std::fs::write(&marker, b"fixture")?;
    assert!(ModelJobRoot::create(&marker).is_err());
    assert_eq!(std::fs::read(&marker)?, b"fixture");
    #[cfg(unix)]
    {
        let alias = base.join("alias");
        std::os::unix::fs::symlink(&base, &alias)?;
        assert!(ModelJobRoot::create(&alias).is_err());
        std::fs::remove_file(alias)?;
    }
    assert_eq!(std::fs::read_dir(&base)?.count(), 1);
    std::fs::remove_file(marker)?;
    std::fs::remove_dir(base)?;
    std::fs::remove_dir(parent)?;
    Ok(())
}
#[test]
fn concurrent_owners_cannot_reserve_more_than_four_native_slots() -> io::Result<()> {
    const CONTENDERS: usize = 12;
    let (parent, base) = fixture()?;
    for _ in 0..3 {
        let barrier = std::sync::Barrier::new(CONTENDERS);
        let mut held = std::thread::scope(|scope| {
            let tasks = (0..CONTENDERS)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        ModelJobRoot::create(&base)
                    })
                })
                .collect::<Vec<_>>();
            tasks
                .into_iter()
                .map(|task| {
                    task.join()
                        .map_err(|_| io::Error::other("contender panicked"))
                })
                .collect::<io::Result<Vec<_>>>()
        })?;
        assert_eq!(
            held.iter().filter(|result| result.is_ok()).count(),
            SLOTS.len()
        );
        assert_eq!(std::fs::read_dir(&base)?.count(), SLOTS.len());
        for job in held.drain(..).flatten() {
            job.remove_empty()?;
        }
        assert_eq!(std::fs::read_dir(&base)?.count(), 0);
    }
    std::fs::remove_dir(base)?;
    std::fs::remove_dir(parent)?;
    Ok(())
}
#[test]
fn failed_setup_releases_only_its_new_native_slot() -> io::Result<()> {
    let (parent, base) = fixture()?;
    let confirmed = ModelJobRoot::create(&base)?;
    let keep = confirmed.root()?.to_owned();
    let failed =
        ModelJobRoot::create_with(&base, || Err(io::Error::other("synthetic setup abort")));
    assert!(failed.is_err());
    assert!(keep.exists());
    assert_eq!(std::fs::read_dir(&base)?.count(), 1);
    confirmed.remove_empty()?;
    std::fs::remove_dir(base)?;
    std::fs::remove_dir(parent)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn socket_and_fifo_are_unlinked_without_opening_them() -> io::Result<()> {
    use std::{
        ffi::CString,
        os::unix::{ffi::OsStrExt, net::UnixListener},
    };
    let (parent, base) = fixture()?;
    for stale in [false, true] {
        let job = ModelJobRoot::create(&base)?;
        let root = job.root()?.to_owned();
        let scratch = job.scratch_root()?;
        for directory in std::iter::once(&scratch).chain(stale.then_some(&root)) {
            let socket = parent.with_file_name(job_name()?);
            let _listener = UnixListener::bind(&socket)?;
            std::fs::rename(socket, directory.join("runtime.sock"))?;
            let fifo = CString::new(directory.join("pipe").as_os_str().as_bytes())?;
            if unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        if stale {
            drop(job);
            let report = ModelJobRoot::reclaim_stale_slots(&base)?;
            assert_eq!(report.reclaimed, 1, "{report:?}");
        } else {
            job.remove_empty()?;
        }
        assert!(!root.exists());
    }
    std::fs::remove_dir_all(parent)
}
