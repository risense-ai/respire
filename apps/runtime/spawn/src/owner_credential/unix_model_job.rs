use super::*;
use std::os::fd::IntoRawFd;
use std::path::PathBuf;

/// Retains exact private directory identities for a single staged model job.
pub struct ModelJobRoot {
    base: File,
    slot: File,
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
        let parent = open_base(base)?;
        use crate::owner_credential::model_job::{job_name, limit, SLOTS};
        let name = job_name()?;
        let leaf = CString::new(name.as_bytes()).map_err(|_| denied())?;
        let mut claim = None;
        for slot_name in SLOTS {
            let slot_leaf = CString::new(slot_name).map_err(|_| denied())?;
            match CreatedDirectory::create(&parent, &slot_leaf) {
                Ok(slot) => {
                    lock_slot(slot.file()?)?;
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
        clear_scratch(&self.scratch, self.scratch_identity.dev, None, true)?;
        remove_checked_dir(&self.directory, c"scratch", &self.scratch)?;
        remove_checked_dir(&self.directory, c"index", &self.index)?;
        remove_checked_dir(&self.slot, &self.leaf, &self.directory)?;
        remove_checked_dir(&self.base, &self.slot_leaf, &self.slot)
    }

    /// Caller serializes reclamation and job admission under the serving owner lock.
    pub fn reclaim_stale_slots(base: &Path) -> io::Result<usize> {
        use crate::owner_credential::model_job::SLOTS;
        let base = open_base(base)?;
        let mut reclaimed = 0;
        for name in SLOTS {
            match reclaim_slot(&base, name) {
                Ok(true) => reclaimed += 1,
                Ok(false) => {}
                Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {}
                Err(error) => {
                    eprintln!("retaining private model switch slot {name}: {error}");
                }
            }
        }
        Ok(reclaimed)
    }

    #[cfg(all(test, feature = "test-private-space-root"))]
    pub(in crate::owner_credential) fn make_non_private_slot_fixture(
        base: &Path,
        slot_name: &str,
    ) -> io::Result<PathBuf> {
        use std::os::unix::fs::PermissionsExt;
        let path = base.join(slot_name);
        std::fs::create_dir(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        Ok(path)
    }
}

fn reclaim_slot(base: &File, name: &str) -> io::Result<bool> {
    use crate::owner_credential::model_job::is_job_name;
    let leaf = CString::new(name).map_err(|_| denied())?;
    let Some(slot) = open_private_dir(base, &leaf)? else {
        return Ok(false);
    };
    match lock_slot(&slot) {
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(false),
        result => result?,
    }
    for job_name in directory_names(&slot)? {
        if !job_name.to_str().is_ok_and(is_job_name) {
            continue;
        }
        let Some(job) = open_private_dir(&slot, &job_name)? else {
            continue;
        };
        let index = open_private_dir(&job, c"index")?;
        let index_identity = index
            .as_ref()
            .map(File::metadata)
            .transpose()?
            .map(|metadata| (metadata.dev(), metadata.ino()));
        let device = job.metadata()?.dev();
        clear_scratch(&job, device, index_identity, false)?;
        clear_scratch(&job, device, index_identity, true)?;
        if let Some(index) = index {
            remove_checked_dir(&job, c"index", &index)?;
        }
        remove_checked_dir(&slot, &job_name, &job)?;
    }
    remove_checked_dir(base, &leaf, &slot)?;
    Ok(true)
}

fn lock_slot(slot: &File) -> io::Result<()> {
    if unsafe { libc::flock(slot.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn open_private_dir(parent: &File, name: &CStr) -> io::Result<Option<File>> {
    match named_file(parent.as_raw_fd(), name, libc::O_RDONLY | libc::O_DIRECTORY, 0) {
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

fn remove_checked_dir(parent: &File, name: &CStr, directory: &File) -> io::Result<()> {
    if !Identity::from_metadata(&directory.metadata()?).still_names(parent.as_raw_fd(), name) {
        return Err(denied());
    }
    remove_dir(parent, name)
}

fn directory_names(directory: &File) -> io::Result<Vec<CString>> {
    struct Entries(*mut libc::DIR);
    impl Drop for Entries {
        fn drop(&mut self) {
            unsafe { libc::closedir(self.0) };
        }
    }
    let descriptor = named_file(directory.as_raw_fd(), c".", libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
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
    let mut names = Vec::new();
    loop {
        unsafe { *errno = 0 };
        let entry = unsafe { libc::readdir(entries.0) };
        if entry.is_null() {
            return match unsafe { *errno } {
                0 => Ok(names),
                code => Err(io::Error::from_raw_os_error(code)),
            };
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name != c"." && name != c".." {
            names.push(name.to_owned());
        }
    }
}

fn clear_scratch(
    directory: &File,
    device: u64,
    index_identity: Option<(u64, u64)>,
    remove_entries: bool,
) -> io::Result<()> {
    for name in directory_names(directory)? {
        let parent = directory.as_raw_fd();
        let mut stat = MaybeUninit::<libc::stat>::uninit();
        if unsafe { libc::fstatat(parent, name.as_ptr(), stat.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let stat = unsafe { stat.assume_init() };
        if index_identity.is_some()
            && (name.as_c_str() == c"index"
                || index_identity == Some((stat.st_dev as u64, stat.st_ino as u64)))
        {
            continue;
        }
        if stat.st_uid != unsafe { libc::geteuid() } || stat.st_dev as u64 != device {
            return Err(denied());
        }
        match stat.st_mode & libc::S_IFMT {
            libc::S_IFDIR => {
                let child = named_file(parent, &name, libc::O_RDONLY | libc::O_DIRECTORY, 0)?;
                let metadata = child.metadata()?;
                if (metadata.dev(), metadata.ino()) != (device, stat.st_ino as u64)
                    || metadata.uid() != stat.st_uid
                    || metadata.mode() & 0o002 != 0
                {
                    return Err(denied());
                }
                reject_extended_acl(&child)?;
                clear_scratch(&child, device, None, remove_entries)?;
                if remove_entries {
                    remove_checked_dir(directory, &name, &child)?;
                }
            }
            libc::S_IFREG if stat.st_nlink == 1 => {
                if remove_entries && unsafe { libc::unlinkat(parent, name.as_ptr(), 0) } != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            _ => return Err(denied()),
        }
    }
    Ok(())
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
