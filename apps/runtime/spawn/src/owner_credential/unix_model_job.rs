use super::*;
use crate::owner_credential::model_job::{scan, EntryFailures, ReclaimReport};
use std::os::fd::IntoRawFd;
use std::path::PathBuf;
/// Retains exact private directory identities for a single staged model job.
pub struct ModelJobRoot {
    base: File,
    slot: File,
    pub(in crate::owner_credential) slot_name: &'static str,
    slot_leaf: CString,
    slot_identity: Identity,
    directory: File,
    index: File,
    scratch: File,
    spools: [Option<(File, Identity)>; 2],
    identity: Identity,
    index_identity: Identity,
    scratch_identity: Identity,
    leaf: CString,
    path: PathBuf,
}

impl ModelJobRoot {
    /// Caller serializes job admission under the original serving owner lock.
    pub fn create(base: &Path) -> io::Result<Self> {
        Self::create_with(base, || Ok(()))
    }

    pub(in crate::owner_credential) fn create_with(
        base: &Path,
        after_claim: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Self> {
        Self::create_with_lock(base, after_claim, lock_slot)
    }

    pub(in crate::owner_credential) fn create_with_lock(
        base: &Path,
        after_claim: impl FnOnce() -> io::Result<()>,
        mut lock: impl FnMut(&File) -> io::Result<()>,
    ) -> io::Result<Self> {
        let parent = open_base(base)?;
        use crate::owner_credential::model_job::{job_name, limit, SLOTS};
        let name = job_name()?;
        let leaf = CString::new(name.as_bytes()).map_err(|_| denied())?;
        let mut claim = None;
        for slot_name in SLOTS {
            let slot_leaf = CString::new(slot_name).map_err(|_| denied())?;
            match CreatedDirectory::create(&parent, &slot_leaf) {
                Ok(mut slot) => {
                    match lock(slot.file()?) {
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            slot.identity = None;
                            continue;
                        }
                        result => result?,
                    }
                    claim = Some((slot_name, slot_leaf, slot));
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        let (slot_name, slot_leaf, slot) = claim.ok_or_else(limit)?;
        after_claim()?;
        let directory = CreatedDirectory::create(slot.file()?, &leaf)?;
        let index = CreatedDirectory::create(directory.file()?, c"index")?;
        let scratch = CreatedDirectory::create(directory.file()?, c"scratch")?;
        let (scratch, scratch_identity) = scratch.finish()?;
        let (index, index_identity) = index.finish()?;
        let (directory, identity) = directory.finish()?;
        let (slot, slot_identity) = slot.finish()?;

        let job = Self {
            base: parent,
            slot,
            slot_name,
            slot_leaf,
            slot_identity,
            directory,
            index,
            scratch,
            spools: [None, None],
            identity,
            index_identity,
            scratch_identity,
            leaf,
            path: base.join(slot_name).join(name),
        };
        job.check()?;
        Ok(job)
    }

    pub fn root(&self) -> io::Result<&Path> {
        self.check()?;
        Ok(&self.path)
    }

    pub fn index_root(&self) -> io::Result<PathBuf> {
        Ok(self.root()?.join("index"))
    }

    pub fn scratch_root(&self) -> io::Result<PathBuf> {
        Ok(self.root()?.join("scratch"))
    }

    fn check(&self) -> io::Result<()> {
        check(&self.directory, 0o700, true)?;
        check(&self.index, 0o700, true)?;
        check(&self.scratch, 0o700, true)?;
        check(&self.slot, 0o700, true)?;
        let base_path = self
            .path
            .parent()
            .and_then(Path::parent)
            .ok_or_else(denied)?;
        let current = open_base(base_path)?;
        let left = Identity::from_metadata(&current.metadata()?);
        let right = Identity::from_metadata(&self.base.metadata()?);
        if (left.dev, left.ino) != (right.dev, right.ino) {
            return Err(denied());
        }
        if !self.identity.still_names(self.slot.as_raw_fd(), &self.leaf)
            || !self
                .slot_identity
                .still_names(self.base.as_raw_fd(), &self.slot_leaf)
            || !self
                .index_identity
                .still_names(self.directory.as_raw_fd(), c"index")
            || !self
                .scratch_identity
                .still_names(self.directory.as_raw_fd(), c"scratch")
        {
            return Err(denied());
        }
        Ok(())
    }

    /// Allocate the single Runtime-owned encrypted spool. The Core child
    /// never receives this path; the caller retains the exact opened file.
    pub fn create_source_spool(&mut self) -> io::Result<File> {
        self.create_spool(0)
    }

    /// Only verified prepared opaque artifacts belong in this file.
    pub fn create_prepared_spool(&mut self) -> io::Result<File> {
        self.create_spool(1)
    }

    fn create_spool(&mut self, index: usize) -> io::Result<File> {
        self.check()?;
        if self.spools[index].is_some() {
            return Err(denied());
        }
        let leaf = [c"source.rows", c"prepared.rows"][index];
        let file = named_file(
            self.directory.as_raw_fd(),
            leaf,
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
            0o600,
        )?;
        let identity = Identity::from_metadata(&check(&file, 0o600, false)?);
        let staged = file.try_clone();
        self.spools[index] = Some((file, identity));
        staged
    }

    /// Call only after native child reaping. Only scratch contents are swept.
    pub fn remove_empty(self) -> io::Result<()> {
        self.check()?;
        for (index, spool) in self.spools.iter().enumerate() {
            let Some((file, identity)) = spool else {
                continue;
            };
            let parent = self.directory.as_raw_fd();
            let leaf = [c"source.rows", c"prepared.rows"][index];
            check(file, 0o600, false)?;
            if !identity.still_names(parent, leaf) {
                return Err(denied());
            }
            // SAFETY: retained directory and exact owned regular file identity.
            if unsafe { libc::unlinkat(parent, leaf.as_ptr(), 0) } != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        let mut failures = EntryFailures::default();
        ScratchSweep {
            device: self.scratch_identity.dev,
            uid: unsafe { libc::geteuid() },
            index: Some((self.index_identity.dev, self.index_identity.ino)),
            remove_entries: true,
            root_mount_id: mount_id(&self.scratch)?,
        }
        .clear(&self.scratch, false, &mut failures)?;
        failures.result()?;
        remove_checked_dir(&self.directory, c"scratch", &self.scratch_identity)?;
        remove_checked_dir(&self.directory, c"index", &self.index_identity)?;
        remove_checked_dir(&self.slot, &self.leaf, &self.identity)?;
        remove_checked_dir(&self.base, &self.slot_leaf, &self.slot_identity)
    }

    /// Caller serializes reclamation and job admission under the serving owner lock.
    pub(in crate::owner_credential) fn scan_slots(base: &Path, remove_entries: bool) -> io::Result<ReclaimReport> {
        let base = open_base(base)?;
        Ok(scan(|name, failures| {
            reclaim_slot(&base, name, remove_entries, failures)
        }))
    }

    #[cfg(all(test, feature = "test-private-space-root"))]
    pub(in crate::owner_credential) fn make_non_private_slot_fixture(base: &Path, slot_name: &str) -> io::Result<PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        let path = base.join(slot_name);
        std::fs::create_dir(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        Ok(path)
    }
}

fn reclaim_slot(
    base: &File,
    name: &str,
    remove_entries: bool,
    failures: &mut EntryFailures,
) -> io::Result<bool> {
    use crate::owner_credential::model_job::is_job_name;
    let leaf = CString::new(name).map_err(|_| denied())?;
    let Some(slot) = open_private_dir(base, &leaf)? else {
        return Ok(false);
    };
    let slot_mount_id = mount_id(&slot)?;
    check_mount(mount_id(base)?, slot_mount_id)?;
    let uid = unsafe { libc::geteuid() };
    match lock_slot(&slot) {
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(false),
        result => result?,
    }
    if !remove_entries {
        check_unlink_access(base)?;
        check_unlink_access(&slot)?;
    }
    walk_entries(&slot, |name| {
        let result = (|| {
            if !name.to_str().is_ok_and(is_job_name) {
                return Err(io::Error::other("unexpected entry in slot"));
            }
            let job = open_private_dir(&slot, name)?.ok_or(io::ErrorKind::NotFound)?;
            let root_mount_id = mount_id(&job)?;
            check_mount(slot_mount_id, root_mount_id)?;
            let identity = Identity::from_metadata(&job.metadata()?);
            let index = match entry_stat(&job, c"index") {
                Ok(stat) => Some((stat.st_dev as u64, stat.st_ino as u64)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(error),
            };
            let before = failures.count;
            ScratchSweep {
                device: identity.dev,
                uid,
                index,
                remove_entries,
                root_mount_id,
            }
            .clear(&job, true, failures)?;
            if remove_entries && failures.count == before {
                remove_checked_dir(&slot, name, &identity)?;
                failures.removed_any = true;
            }
            Ok(())
        })();
        failures.record(&name, result);
        Ok(())
    })?;
    if failures.count != 0 {
        return Ok(false);
    }
    if remove_entries {
        remove_checked_dir(base, &leaf, &Identity::from_metadata(&slot.metadata()?))?;
    }
    Ok(remove_entries)
}

pub(in crate::owner_credential) fn lock_slot(slot: &File) -> io::Result<()> {
    loop {
        if unsafe { libc::flock(slot.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn open_private_dir(parent: &File, name: &CStr) -> io::Result<Option<File>> {
    match named_file(
        parent.as_raw_fd(),
        name,
        libc::O_RDONLY | libc::O_DIRECTORY,
        0,
    ) {
        Ok(directory) => {
            let metadata = check(&directory, 0o700, true)?;
            if metadata.dev() != parent.metadata()?.dev() {
                return Err(denied());
            }
            Ok(Some(directory))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(target_os = "linux")]
fn mount_id(file: &File) -> io::Result<Option<u64>> {
    let mut stat: libc::statx = unsafe { std::mem::zeroed() };
    // A bind mount can share its parent's device number.
    let status = unsafe {
        libc::syscall(
            libc::SYS_statx,
            file.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            libc::STATX_MNT_ID,
            &mut stat as *mut libc::statx,
        )
    };
    if status != 0 {
        return match io::Error::last_os_error() {
            error if error.raw_os_error() == Some(libc::ENOSYS) => Ok(None),
            error => Err(error),
        };
    }
    Ok((stat.stx_mask & libc::STATX_MNT_ID != 0).then_some(stat.stx_mnt_id))
}

#[cfg(not(target_os = "linux"))]
fn mount_id(_: &File) -> io::Result<Option<u64>> {
    Ok(None)
}

fn check_mount(root_mount_id: Option<u64>, child_mount_id: Option<u64>) -> io::Result<()> {
    match (root_mount_id, child_mount_id) {
        (Some(parent), Some(child)) if parent != child => Err(io::Error::other("foreign mount")),
        _ => Ok(()),
    }
}

fn remove_checked_dir(parent: &File, name: &CStr, identity: &Identity) -> io::Result<()> {
    let stat = entry_stat(parent, name)?;
    if (stat.st_dev as u64, stat.st_ino as u64) != (identity.dev, identity.ino) {
        return Err(denied());
    }
    remove_dir(parent, name)
}

fn walk_entries(directory: &File, mut visit: impl FnMut(&CStr) -> io::Result<()>) -> io::Result<()> {
    struct Entries(*mut libc::DIR);
    impl Drop for Entries {
        fn drop(&mut self) {
            unsafe { libc::closedir(self.0) };
        }
    }
    let descriptor = named_file(
        directory.as_raw_fd(),
        c".",
        libc::O_RDONLY | libc::O_DIRECTORY,
        0,
    )?;
    let entries = unsafe { libc::fdopendir(descriptor.as_raw_fd()) };
    if entries.is_null() {
        return Err(io::Error::last_os_error());
    }
    let _ = descriptor.into_raw_fd();
    let entries = Entries(entries);
    #[cfg(target_os = "linux")]
    let errno = unsafe { libc::__errno_location() };
    #[cfg(target_os = "macos")]
    let errno = unsafe { libc::__error() };
    loop {
        unsafe { *errno = 0 };
        let entry = unsafe { libc::readdir(entries.0) };
        if entry.is_null() {
            return match unsafe { *errno } {
                0 => Ok(()),
                code => Err(io::Error::from_raw_os_error(code)),
            };
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name != c"." && name != c".." {
            visit(name)?;
        }
    }
}

fn check_unlink_access(parent: &File) -> io::Result<()> {
    if unsafe {
        libc::faccessat(
            parent.as_raw_fd(),
            c".".as_ptr(),
            libc::W_OK | libc::X_OK,
            libc::AT_EACCESS,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn entry_stat(directory: &File, name: &CStr) -> io::Result<libc::stat> {
    let mut stat = MaybeUninit::uninit();
    if unsafe {
        libc::fstatat(
            directory.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { stat.assume_init() })
}

struct ScratchSweep {
    device: u64,
    uid: libc::uid_t,
    index: Option<(u64, u64)>,
    remove_entries: bool,
    root_mount_id: Option<u64>,
}

impl ScratchSweep {
    fn clear(&self, directory: &File, job_root: bool, failures: &mut EntryFailures) -> io::Result<()> {
        let mut check_access = !self.remove_entries;
        walk_entries(directory, |name| {
            if std::mem::take(&mut check_access) {
                check_unlink_access(directory)?;
            }
            let result = if job_root && name == c"index" {
                self.clear_index(directory, name)
                    .map(|()| failures.removed_any |= self.remove_entries)
            } else {
                self.clear_entry(directory, name, failures)
            };
            failures.record(&name, result);
            Ok(())
        })
    }

    fn clear_index(&self, directory: &File, name: &CStr) -> io::Result<()> {
        let child = open_private_dir(directory, name)?.ok_or(io::ErrorKind::NotFound)?;
        check_mount(self.root_mount_id, mount_id(&child)?)?;
        let identity = Identity::from_metadata(&child.metadata()?);
        if Some((identity.dev, identity.ino)) != self.index {
            return Err(denied());
        }
        if self.remove_entries {
            match remove_checked_dir(directory, name, &identity) {
                Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {
                    Err(io::Error::other("index is not empty"))
                }
                result => result,
            }
        } else {
            walk_entries(&child, |_| Err(io::Error::other("index is not empty")))
        }
    }

    fn clear_entry(&self, directory: &File, name: &CStr, failures: &mut EntryFailures) -> io::Result<()> {
        let parent = directory.as_raw_fd();
        let stat = entry_stat(directory, name)?;
        if stat.st_uid != self.uid || stat.st_dev as u64 != self.device {
            return Err(io::Error::other("foreign owner or device"));
        }
        if self.index == Some((self.device, stat.st_ino as u64)) {
            return Err(io::Error::other("index alias"));
        }
        let kind = stat.st_mode & libc::S_IFMT;
        match kind {
            libc::S_IFDIR => {
                let child = named_file(parent, name, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
                let metadata = child.metadata()?;
                let identity = Identity::from_metadata(&metadata);
                if (identity.dev, identity.ino) != (self.device, stat.st_ino as u64)
                    || metadata.uid() != stat.st_uid
                    || metadata.mode() & 0o002 != 0
                {
                    return Err(denied());
                }
                check_mount(self.root_mount_id, mount_id(&child)?)?;
                reject_extended_acl(&child)?;
                let before = failures.count;
                self.clear(&child, false, failures)?;
                if self.remove_entries && failures.count == before {
                    remove_checked_dir(directory, name, &identity)?;
                    failures.removed_any = true;
                }
            }
            libc::S_IFREG | libc::S_IFLNK | libc::S_IFSOCK | libc::S_IFIFO => {
                if self.remove_entries {
                    if unsafe { libc::unlinkat(parent, name.as_ptr(), 0) } != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    failures.removed_any = true;
                }
            }
            _ => return Err(io::Error::other("unsupported entry type")),
        }
        Ok(())
    }
}

struct CreatedDirectory<'a> {
    parent: &'a File,
    leaf: CString,
    file: Option<File>,
    identity: Option<Identity>,
}

impl<'a> CreatedDirectory<'a> {
    fn create(parent: &'a File, leaf: &CStr) -> io::Result<Self> {
        create_dir(parent, leaf)?;
        let directory = named_file(
            parent.as_raw_fd(),
            leaf,
            libc::O_RDONLY | libc::O_DIRECTORY,
            0,
        )?;
        let identity = Identity::from_metadata(&directory.metadata()?);
        let created = Self {
            parent,
            leaf: leaf.to_owned(),
            file: Some(directory),
            identity: Some(identity),
        };
        check(created.file()?, 0o700, true)?;
        Ok(created)
    }

    fn file(&self) -> io::Result<&File> {
        self.file.as_ref().ok_or_else(denied)
    }

    fn finish(mut self) -> io::Result<(File, Identity)> {
        let file = self.file.take().ok_or_else(denied)?;
        let identity = self.identity.take().ok_or_else(denied)?;
        Ok((file, identity))
    }
}

impl Drop for CreatedDirectory<'_> {
    fn drop(&mut self) {
        if self
            .identity
            .as_ref()
            .is_some_and(|identity| identity.still_names(self.parent.as_raw_fd(), &self.leaf))
        {
            let _ = remove_dir(self.parent, &self.leaf);
        }
    }
}
fn create_dir(parent: &File, name: &CStr) -> io::Result<()> {
    // SAFETY: parent is retained and name is a fixed/validated leaf.
    if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
fn remove_dir(parent: &File, name: &CStr) -> io::Result<()> {
    // SAFETY: held parent; removal applies only to an empty checked directory.
    if unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(all(test, feature = "test-private-space-root"))]
mod tests {
    use super::*;
    use crate::owner_credential::model_job::tests::fixture;
    #[test]
    fn streaming_visitor_counts_a_vanished_entry() -> io::Result<()> {
        let (parent, base) = fixture()?;
        std::fs::write(base.join("vanishing"), b"scratch")?;
        let directory = open_base(&base)?;
        let report = scan(|_, failures| {
            walk_entries(&directory, |name| {
                std::fs::remove_file(base.join("vanishing"))?;
                failures.record(&name, entry_stat(&directory, name).map(|_| ()));
                Ok(())
            })?;
            Ok(false)
        });
        assert_eq!((report.skipped, report.retained.len()), (1, 0));
        std::fs::remove_dir_all(parent)
    }
}
