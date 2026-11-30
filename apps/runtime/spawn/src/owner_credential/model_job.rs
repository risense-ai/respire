use std::io;

use super::ModelJobRoot;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedSlot {
    pub slot: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct ReclaimReport {
    pub reclaimed: usize,
    pub retained: Vec<RetainedSlot>,
}

#[derive(Debug)]
struct ClaimFailure {
    cause: io::Error,
    report: ReclaimReport,
}

impl std::fmt::Display for ClaimFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.cause)?;
        if !self.report.retained.is_empty() {
            formatter.write_str("; retained slots: ")?;
        }
        for (index, entry) in self.report.retained.iter().enumerate() {
            if index > 0 {
                formatter.write_str(", ")?;
            }
            write!(formatter, "{}: {}", entry.slot, entry.reason)?;
        }
        Ok(())
    }
}

impl std::error::Error for ClaimFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.cause)
    }
}

impl ReclaimReport {
    pub fn from_claim_error(error: &io::Error) -> Option<&Self> {
        Some(&error.get_ref()?.downcast_ref::<ClaimFailure>()?.report)
    }
}

// Inspectors use native slot locks too. Keep them out of the reclaim-to-claim interval.
static SCAN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn scan_guard() -> io::Result<std::sync::MutexGuard<'static, ()>> {
    SCAN.lock()
        .map_err(|_| io::Error::other("model slot scan lock poisoned"))
}

impl ModelJobRoot {
    pub fn slot_name(&self) -> &'static str {
        self.slot_name
    }

    pub fn paths(&self) -> io::Result<(&Path, PathBuf, PathBuf)> {
        let root = self.root()?;
        Ok((root, root.join("index"), root.join("scratch")))
    }

    pub fn inspect_retained_slots(base: &Path) -> io::Result<Vec<RetainedSlot>> {
        let _guard = scan_guard()?;
        Ok(Self::scan_slots(base, false)?.retained)
    }

    pub fn reclaim_stale_slots(base: &Path) -> io::Result<ReclaimReport> {
        let _guard = scan_guard()?;
        Self::scan_slots(base, true)
    }

    pub fn claim_after_reclaim(base: &Path) -> io::Result<(Self, ReclaimReport)> {
        let _guard = scan_guard()?;
        let report = Self::scan_slots(base, true)?;
        match Self::create(base) {
            Ok(root) => Ok((root, report)),
            Err(cause) => Err(io::Error::new(cause.kind(), ClaimFailure { cause, report })),
        }
    }
}

pub(super) fn scan(mut slot: impl FnMut(&str) -> io::Result<bool>) -> ReclaimReport {
    let mut report = ReclaimReport::default();
    for name in SLOTS {
        match slot(name) {
            Ok(true) => report.reclaimed += 1,
            Ok(false) => (),
            Err(error) => report.retained.push(RetainedSlot {
                slot: name.to_owned(),
                reason: error.to_string(),
            }),
        }
    }
    report
}

pub(super) fn visit_entries<T: std::fmt::Debug>(
    entries: Vec<T>,
    mut visit: impl FnMut(&T) -> io::Result<()>,
) -> io::Result<()> {
    let mut reasons = Vec::new();
    for name in entries {
        if let Err(error) = visit(&name) {
            if error.kind() != io::ErrorKind::NotFound {
                reasons.push(format!("{name:?}: {error}"));
            }
        }
    }
    if reasons.is_empty() {
        Ok(())
    } else {
        Err(io::Error::other(reasons.join(", ")))
    }
}

// The worker used these top-level paths before caches moved under scratch.
pub(super) fn known_job_entry(name: &str, directory: bool) -> bool {
    if directory {
        matches!(name, "scratch" | "D3DSCache")
    } else {
        matches!(
            name,
            "scratch" | "source.rows" | "prepared.rows" | "worker.tmp" | "legacy.tmp"
        )
    }
}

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
        nonce.len() == 32
            && nonce
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

#[cfg(all(test, feature = "test-private-space-root"))]
mod tests {
    use super::*;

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
        assert_eq!(ModelJobRoot::reclaim_stale_slots(&base)?.reclaimed, 0);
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
        assert_eq!(
            ModelJobRoot::reclaim_stale_slots(&base)?.reclaimed,
            SLOTS.len()
        );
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
        let unknown = bad_file_job.root()?.join("notes.txt");
        std::fs::write(&unknown, b"unknown job-root data")?;
        let bad_scratch = bad_file_job.scratch_root()?;
        let bad_keep = bad_scratch.join("keep.tmp");
        std::fs::write(&bad_keep, b"safe scratch sibling")?;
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
        std::fs::write(
            healthy_dead.scratch_root()?.join("cache.bin"),
            b"stale cache",
        )?;
        std::fs::write(healthy_dead.root()?.join("legacy.tmp"), b"stale temp")?;
        drop(healthy_dead);

        let inspected = ModelJobRoot::inspect_retained_slots(&base)?;
        assert_eq!(
            inspected
                .iter()
                .map(|slot| slot.slot.as_str())
                .collect::<Vec<_>>(),
            &SLOTS[..2]
        );
        assert!(inspected.iter().all(|slot| !slot.reason.is_empty()));
        assert!(inspected[1].reason.contains("hardlink.bin"));
        #[cfg(unix)]
        assert!(inspected[1].reason.contains("link.bin"));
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
        assert_eq!(ModelJobRoot::reclaim_stale_slots(&base)?.reclaimed, 0);
        assert_eq!(std::fs::read(&file_slot)?, b"not a directory slot");
        let job_c = ModelJobRoot::create(&base)?;
        assert!(job_c.root()?.starts_with(base.join(SLOTS[3])));
        job_c.remove_empty()?;
        std::fs::write(base.join(SLOTS[3]), b"last blocked slot")?;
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

        assert!(ModelJobRoot::reclaim_stale_slots(&outside).is_err());
        assert_eq!(std::fs::read(&slot0_keep)?, b"bad slot permissions");
        assert!(!bad_keep.exists());
        assert_eq!(std::fs::read(&file_slot)?, b"not a directory slot");
        assert_eq!(std::fs::read(unknown)?, b"unknown job-root data");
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
        assert!(job.remove_empty().is_err());
        let report = ModelJobRoot::reclaim_stale_slots(&base)?;
        assert_eq!(report.retained.len(), 1);
        assert!(report.retained[0].reason.contains("cache-link"));
        assert_eq!(std::fs::read(link.join("keep"))?, b"external cache");
        std::fs::remove_dir(link)?;
        assert_eq!(std::fs::read(outside.join("keep"))?, b"external cache");
        assert_eq!(ModelJobRoot::reclaim_stale_slots(&base)?.reclaimed, 1);
        std::fs::remove_dir_all(parent)
    }

    #[cfg(unix)]
    #[test]
    fn scratch_socket_and_fifo_are_removed() -> io::Result<()> {
        use std::os::unix::{ffi::OsStrExt, net::UnixListener};
        let (parent, base) = fixture()?;
        for stale in [false, true] {
            let job = ModelJobRoot::create(&base)?;
            let root = job.root()?.to_owned();
            let scratch = job.scratch_root()?;
            let mut directories = vec![&scratch];
            if stale {
                directories.push(&root);
            }
            for directory in directories {
                let socket = parent.with_file_name(job_name()?);
                drop(UnixListener::bind(&socket)?);
                std::fs::rename(socket, directory.join("runtime.sock"))?;
                let fifo = std::ffi::CString::new(directory.join("pipe").as_os_str().as_bytes())?;
                if unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) } != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if stale {
                drop(job);
                let report = ModelJobRoot::reclaim_stale_slots(&base)?;
                assert_eq!(report.reclaimed, 0);
                assert_eq!(report.retained.len(), 1);
                assert_eq!(report.retained[0].slot, SLOTS[0]);
                assert!(!scratch.exists());
                for name in ["runtime.sock", "pipe"] {
                    assert!(report.retained[0].reason.contains(name));
                    std::fs::remove_file(root.join(name))?;
                }
                assert_eq!(ModelJobRoot::reclaim_stale_slots(&base)?.reclaimed, 1);
            } else {
                job.remove_empty()?;
            }
            assert!(!base.join(SLOTS[0]).exists());
        }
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
}
