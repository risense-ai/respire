use std::io;

const PREFIX: &str = "job-";
pub(super) const SLOTS: [&str; 4] = [
    ".model-switch-slot-0",
    ".model-switch-slot-1",
    ".model-switch-slot-2",
    ".model-switch-slot-3",
];

pub(super) fn job_name() -> io::Result<String> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| io::Error::other("model job entropy unavailable"))?;
    let mut name = PREFIX.to_owned();
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in nonce {
        name.push(char::from(HEX[usize::from(byte >> 4)]));
        name.push(char::from(HEX[usize::from(byte & 15)]));
    }
    Ok(name)
}

pub(super) fn limit() -> io::Error {
    io::Error::other("too many retained private model jobs")
}

pub(super) fn is_job_name(name: &str) -> bool {
    name.strip_prefix(PREFIX).is_some_and(|nonce| {
        nonce.len() == 32 && nonce.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

#[cfg(all(test, feature = "test-private-space-root"))]
mod tests {
    use super::*;
    use crate::owner_credential::ModelJobRoot;

    fn fixture() -> io::Result<(std::path::PathBuf, std::path::PathBuf)> {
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
        let base =
            crate::owner_credential::LocalSpaceNamespace::make_fixture_installation(&parent)?;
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
        assert_eq!(ModelJobRoot::reclaim_stale_slots(&base)?, 0);
        assert_eq!(std::fs::read(&unknown)?, b"must survive native job cleanup");
        assert!(!legacy.exists());
        for job in jobs {
            job.remove_empty()?;
        }
        std::fs::remove_file(unknown)?;
        assert_eq!(ModelJobRoot::reclaim_stale_slots(&base)?, 1);
        std::fs::remove_dir(base)?;
        std::fs::remove_dir(parent)?;
        Ok(())
    }

    #[test]
    fn reclaims_all_four_dead_slots_with_legacy_worker_files() -> io::Result<()> {
        let (parent, base) = fixture()?;
        for _ in SLOTS {
            let job = ModelJobRoot::create(&base)?;
            let root = job.root()?.to_owned();
            let scratch = job.scratch_root()?;
            drop(job);
            std::fs::remove_dir(scratch)?;
            std::fs::write(root.join("scratch"), b"legacy scratch file")?;
            let cache = root.join("D3DSCache");
            std::fs::create_dir(&cache)?;
            std::fs::write(cache.join("cache.bin"), b"legacy cache")?;
            std::fs::write(root.join("worker.tmp"), b"legacy temp file")?;
        }
        assert!(ModelJobRoot::create(&base).is_err());
        assert_eq!(ModelJobRoot::reclaim_stale_slots(&base)?, SLOTS.len());
        ModelJobRoot::create(&base)?.remove_empty()?;
        std::fs::remove_dir(base)?;
        std::fs::remove_dir(parent)?;
        Ok(())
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
        std::fs::write(&bad_keep, b"sibling scratch must stay untouched")?;
        let outside = base.join("outside-target.bin");
        std::fs::write(&outside, b"linked outside file")?;
        let bad_hardlink = bad_scratch.join("hardlink.bin");
        std::fs::hard_link(&outside, &bad_hardlink)?;
        #[cfg(unix)]
        let bad_symlink = {
            let link = bad_scratch.join("link.bin");
            std::os::unix::fs::symlink(&outside, &link)?;
            link
        };
        drop(bad_file_job);

        let healthy_dead = ModelJobRoot::create(&base)?;
        assert!(healthy_dead.root()?.starts_with(base.join(SLOTS[2])));
        std::fs::write(healthy_dead.scratch_root()?.join("cache.bin"), b"stale cache")?;
        std::fs::write(healthy_dead.root()?.join("legacy.tmp"), b"stale temp")?;
        drop(healthy_dead);

        assert_eq!(ModelJobRoot::reclaim_stale_slots(&base)?, 1);
        assert!(!base.join(SLOTS[2]).exists());
        assert_eq!(std::fs::read(&slot0_keep)?, b"bad slot permissions");
        assert_eq!(std::fs::read(&bad_keep)?, b"sibling scratch must stay untouched");
        assert_eq!(std::fs::read(&bad_hardlink)?, b"linked outside file");
        assert_eq!(std::fs::read(&outside)?, b"linked outside file");
        #[cfg(unix)]
        assert!(bad_symlink.symlink_metadata()?.file_type().is_symlink());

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
        assert_eq!(ModelJobRoot::reclaim_stale_slots(&base)?, 0);
        assert_eq!(std::fs::read(&file_slot)?, b"not a directory slot");
        let job_c = ModelJobRoot::create(&base)?;
        assert!(job_c.root()?.starts_with(base.join(SLOTS[3])));
        job_c.remove_empty()?;

        assert!(ModelJobRoot::reclaim_stale_slots(&outside).is_err());
        assert_eq!(std::fs::read(&slot0_keep)?, b"bad slot permissions");
        assert_eq!(std::fs::read(&bad_keep)?, b"sibling scratch must stay untouched");
        assert_eq!(std::fs::read(&file_slot)?, b"not a directory slot");
        std::fs::remove_dir_all(parent)?;
        Ok(())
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
}
