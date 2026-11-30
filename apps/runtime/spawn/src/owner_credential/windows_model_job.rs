use super::*;
use crate::owner_credential::model_job::{scan, visit_entries, ReclaimReport};
use std::os::windows::ffi::OsStringExt;
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_FILES, ERROR_SHARING_VIOLATION},
    Storage::FileSystem::{
        FileFullDirectoryInfo, FileFullDirectoryRestartInfo, GetFileInformationByHandleEx,
        FILE_ADD_SUBDIRECTORY, FILE_FULL_DIR_INFO, FILE_LIST_DIRECTORY,
    },
};

const SHARE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;

pub struct ModelJobRoot {
    _base: OwnedHandle,
    slot: OwnedHandle,
    pub(in crate::owner_credential) slot_name: &'static str,
    directory: OwnedHandle,
    index: OwnedHandle,
    scratch: OwnedHandle,
    spools: [Option<File>; 2],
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
        let parent = pinned_base_with_sharing(base, SHARE, true)?;
        let user = CurrentUser::query_managed()?;
        user.verify_legacy_profile_owner(parent.as_raw_handle())?;
        use crate::owner_credential::model_job::{job_name, limit, SLOTS};
        let name = job_name()?;
        let mut claim = None;
        for name in SLOTS {
            match create_dir(parent.as_raw_handle(), name, &user) {
                Ok(slot) => {
                    claim = Some((name, slot));
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        let (slot_name, mut slot) = claim.ok_or_else(limit)?;
        after_claim()?;
        let mut directory = create_dir(slot.raw()?, &name, &user)?;
        let mut index = create_dir(directory.raw()?, "index", &user)?;
        let mut scratch = create_dir(directory.raw()?, "scratch", &user)?;
        let scratch = scratch.finish()?;
        let index = index.finish()?;
        let directory = directory.finish()?;
        let slot = slot.finish()?;
        Ok(Self {
            _base: parent,
            slot,
            slot_name,
            directory,
            index,
            scratch,
            spools: [None, None],
            path: base.join(slot_name).join(name),
        })
    }

    pub fn root(&self) -> io::Result<&Path> {
        let base = self
            .path
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| denied("model job has no base"))?;
        let current = pinned_base_with_sharing(base, SHARE, true)?;
        let user = CurrentUser::query_managed()?;
        user.verify_legacy_profile_owner(current.as_raw_handle())?;
        if model_stage::identity(current.as_raw_handle())?
            != model_stage::identity(self._base.as_raw_handle())?
        {
            return Err(denied("model job base identity changed"));
        }
        for directory in [&self.slot, &self.directory, &self.index, &self.scratch] {
            checked_directory(directory.as_raw_handle())?;
            user.verify_new_managed_directory(directory.as_raw_handle())?;
        }
        Ok(&self.path)
    }

    pub fn index_root(&self) -> io::Result<PathBuf> {
        Ok(self.root()?.join("index"))
    }

    pub fn scratch_root(&self) -> io::Result<PathBuf> {
        Ok(self.root()?.join("scratch"))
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
        self.root()?;
        if self.spools[index].is_some() {
            return Err(denied("model job source spool already exists"));
        }
        let user = CurrentUser::query()?;
        let descriptor = user.descriptor()?;
        let source = relative_open(
            self.directory.as_raw_handle(),
            OsStr::new(["source.rows", "prepared.rows"][index]),
            GENERIC_READ | GENERIC_WRITE | META | DELETE,
            SHARE,
            Some(&descriptor),
            FILE_CREATE,
            FILE_NON_DIRECTORY_FILE,
        )?;
        checked_file(source.as_raw_handle(), Some(0))?;
        user.verify_handle(source.as_raw_handle(), true)?;
        let source = File::from(source);
        let access = source.try_clone();
        self.spools[index] = Some(source);
        access
    }

    /// Call only after native child reaping. Only scratch contents are swept.
    pub fn remove_empty(self) -> io::Result<()> {
        self.root()?;
        for file in self.spools.into_iter().flatten() {
            let user = CurrentUser::query()?;
            checked_file(file.as_raw_handle(), None)?;
            user.verify_handle(file.as_raw_handle(), true)?;
            mark_delete(file.as_raw_handle())?;
        }
        clear_scratch(
            self.scratch.as_raw_handle(),
            &CurrentUser::query_managed()?,
            false,
            true,
        )?;
        remove(self.scratch)?;
        remove(self.index)?;
        remove(self.directory)?;
        remove(self.slot)
    }

    /// Caller serializes reclamation and job admission under the serving owner lock.
    pub(in crate::owner_credential) fn scan_slots(
        base: &Path,
        remove_entries: bool,
    ) -> io::Result<ReclaimReport> {
        let base = pinned_base_with_sharing(base, SHARE, true)?;
        let user = CurrentUser::query_managed()?;
        user.verify_legacy_profile_owner(base.as_raw_handle())?;
        Ok(scan(|name| {
            reclaim_slot(base.as_raw_handle(), name, &user, remove_entries)
        }))
    }

    #[cfg(all(test, feature = "test-private-space-root"))]
    pub(in crate::owner_credential) fn make_non_private_slot_fixture(
        base: &Path,
        slot_name: &str,
    ) -> io::Result<PathBuf> {
        let parent = pinned_base_with_sharing(base, SHARE, true)?;
        let user = CurrentUser::query_managed()?;
        user.verify_legacy_profile_owner(parent.as_raw_handle())?;
        let descriptor = user.legacy_fixture_descriptor()?;
        let directory = relative_open(
            parent.as_raw_handle(),
            OsStr::new(slot_name),
            META | FILE_ADD_FILE | FILE_TRAVERSE | FILE_LIST_DIRECTORY,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            Some(&descriptor),
            FILE_CREATE,
            FILE_DIRECTORY_FILE,
        )?;
        drop(directory);
        Ok(base.join(slot_name))
    }
}

fn reclaim_slot(
    base: HANDLE,
    name: &str,
    user: &CurrentUser,
    remove_entries: bool,
) -> io::Result<bool> {
    use crate::owner_credential::model_job::is_job_name;
    let slot = match open_private_dir(base, OsStr::new(name), user) {
        Ok(Some(slot)) => slot,
        Ok(None) => return Ok(false),
        Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => {
            return Ok(false)
        }
        Err(error) => return Err(error),
    };
    visit_entries(directory_names(slot.as_raw_handle())?, |name| {
        if !name.to_str().is_some_and(is_job_name) {
            return Err(denied("unexpected entry in slot"));
        }
        let Some(job) = open_private_dir(slot.as_raw_handle(), name, user)? else {
            return Ok(());
        };
        clear_scratch(job.as_raw_handle(), user, true, remove_entries)?;
        if remove_entries {
            remove(job)?;
        }
        Ok(())
    })?;
    if remove_entries {
        remove(slot)?;
    }
    Ok(remove_entries)
}

fn remove(handle: OwnedHandle) -> io::Result<()> {
    mark_delete(handle.as_raw_handle())
}

fn open_private_dir(
    parent: HANDLE,
    name: &OsStr,
    user: &CurrentUser,
) -> io::Result<Option<OwnedHandle>> {
    match relative_open(
        parent,
        name,
        META | DELETE | FILE_LIST_DIRECTORY | FILE_TRAVERSE,
        SHARE,
        None,
        FILE_OPEN,
        FILE_DIRECTORY_FILE,
    ) {
        Ok(directory) => {
            checked_directory(directory.as_raw_handle())?;
            user.verify_new_managed_directory(directory.as_raw_handle())?;
            Ok(Some(directory))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn directory_names(directory: HANDLE) -> io::Result<Vec<std::ffi::OsString>> {
    const NAME_OFFSET: usize = std::mem::offset_of!(FILE_FULL_DIR_INFO, FileName);
    let mut buffer = [0u64; 1024];
    let mut class = FileFullDirectoryRestartInfo;
    let mut names = Vec::new();
    loop {
        let size = std::mem::size_of_val(&buffer);
        let pointer = buffer.as_mut_ptr();
        if let Err(error) = win(unsafe {
            GetFileInformationByHandleEx(directory, class, pointer.cast(), size as u32)
        }) {
            return if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                Ok(names)
            } else {
                Err(error)
            };
        }
        class = FileFullDirectoryInfo;
        let mut offset = 0;
        loop {
            if offset + std::mem::size_of::<FILE_FULL_DIR_INFO>() > size {
                return Err(denied("invalid model job directory entry"));
            }
            let entry = unsafe {
                pointer
                    .cast::<u8>()
                    .add(offset)
                    .cast::<FILE_FULL_DIR_INFO>()
                    .read_unaligned()
            };
            let start = offset + NAME_OFFSET;
            let length = entry.FileNameLength as usize;
            if length % 2 != 0 || start + length > size {
                return Err(denied("invalid model job directory name"));
            }
            let wide = unsafe {
                std::slice::from_raw_parts(
                    pointer.cast::<u8>().add(start).cast::<u16>(),
                    length / 2,
                )
            };
            let name = std::ffi::OsString::from_wide(wide);
            if name != "." && name != ".." {
                names.push(name);
            }
            if entry.NextEntryOffset == 0 {
                break;
            }
            offset += entry.NextEntryOffset as usize;
        }
    }
}

fn clear_scratch(
    directory: HANDLE,
    user: &CurrentUser,
    job_root: bool,
    remove_entries: bool,
) -> io::Result<()> {
    visit_entries(directory_names(directory)?, |name| {
        if job_root && name.eq_ignore_ascii_case("index") {
            let Some(index) = open_private_dir(directory, name, user)? else {
                return Ok(());
            };
            if !directory_names(index.as_raw_handle())?.is_empty() {
                return Err(io::Error::other("index is not empty"));
            }
            if remove_entries {
                remove(index)?;
            }
            return Ok(());
        }
        let child = relative_open(
            directory,
            name,
            META | DELETE | FILE_LIST_DIRECTORY | FILE_TRAVERSE,
            SHARE,
            None,
            FILE_OPEN,
            0,
        )?;
        let handle = child.as_raw_handle();
        let info = metadata(handle)?;
        user.verify_managed_base(handle)?;
        let directory_entry = info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
        if job_root
            && !name
                .to_str()
                .is_some_and(|name| super::super::model_job::known_job_entry(name, directory_entry))
        {
            return Err(denied("unknown entry outside scratch"));
        }
        if !directory_entry
            && info.dwFileAttributes
                & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_READONLY
                != 0
        {
            return Err(denied("read-only file"));
        }
        if directory_entry {
            checked_directory(handle)?;
            clear_scratch(handle, user, false, remove_entries)?;
        } else {
            checked_file(handle, None)?;
        }
        if remove_entries {
            remove(child)?;
        }
        Ok(())
    })
}

struct CreatedDirectory(Option<OwnedHandle>);
impl CreatedDirectory {
    fn raw(&self) -> io::Result<HANDLE> {
        self.0
            .as_ref()
            .map(AsRawHandle::as_raw_handle)
            .ok_or_else(|| denied("model job lost its staged directory"))
    }
    fn finish(&mut self) -> io::Result<OwnedHandle> {
        self.0
            .take()
            .ok_or_else(|| denied("model job lost its staged directory"))
    }
}
impl Drop for CreatedDirectory {
    fn drop(&mut self) {
        if let Some(handle) = &self.0 {
            // The handle belongs to this setup's exclusive FILE_CREATE.
            let _ = mark_delete(handle.as_raw_handle());
        }
    }
}

fn create_dir(parent: HANDLE, leaf: &str, user: &CurrentUser) -> io::Result<CreatedDirectory> {
    let descriptor = user.managed_directory_descriptor()?;
    let handle = relative_open(
        parent,
        OsStr::new(leaf),
        META | DELETE | FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY | FILE_TRAVERSE | FILE_LIST_DIRECTORY,
        SHARE,
        Some(&descriptor),
        FILE_CREATE,
        FILE_DIRECTORY_FILE,
    )?;
    let handle = CreatedDirectory(Some(handle));
    checked_directory(handle.raw()?)?;
    user.verify_new_managed_directory(handle.raw()?)?;
    Ok(handle)
}
