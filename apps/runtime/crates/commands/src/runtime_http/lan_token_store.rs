//! Salted-hash LAN token record storage and symlink-safe filesystem checks.
use super::lan_auth::{fingerprint, salted_digest};
use anyhow::{ensure, Context, Result};
use std::{
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub(super) const RECORD_PREFIX: &str = "v1:sha256:";
const RECORD_LIMIT: u64 = 512;

pub(super) struct HashRecord {
    pub(super) salt: [u8; 16],
    pub(super) digest: [u8; 32],
    pub(super) fingerprint: [u8; 32],
}

pub(crate) fn lan_token_hash_path() -> PathBuf {
    crate::rpc_worker::runtime_dir().join("lan_token.hash")
}

fn checked_metadata(path: &Path) -> Result<Option<Metadata>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).context("could not inspect the LAN token path"),
    };
    reject_links(&metadata)?;
    Ok(Some(metadata))
}

fn reject_links(metadata: &Metadata) -> Result<()> {
    ensure!(!metadata.is_symlink(), "LAN token path contains a symlink");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        ensure!(
            metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "LAN token path contains a reparse point"
        );
    }
    Ok(())
}

fn checked_record_metadata(path: &Path) -> Result<Option<Metadata>> {
    for parent in path.ancestors().skip(1) {
        if let Some(metadata) = checked_metadata(parent)? {
            ensure!(metadata.is_dir(), "LAN token parent must be a directory");
        }
    }
    let metadata = checked_metadata(path)?;
    if let Some(metadata) = &metadata {
        ensure!(
            metadata.is_file(),
            "LAN token record must be a regular file"
        );
    }
    Ok(metadata)
}

pub(super) fn read_hash_record(path: &Path) -> Result<Option<HashRecord>> {
    let Some(metadata) = checked_record_metadata(path)? else {
        return Ok(None);
    };
    ensure!(
        metadata.len() <= RECORD_LIMIT,
        "LAN token record is too large"
    );
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options
        .open(path)
        .context("could not open the LAN token record")?;
    let opened = file.metadata()?;
    reject_links(&opened)?;
    ensure!(opened.is_file(), "LAN token record must be a regular file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            (opened.dev(), opened.ino()) == (metadata.dev(), metadata.ino()),
            "LAN token record changed while opening"
        );
    }
    let mut bytes = Vec::new();
    file.take(RECORD_LIMIT + 1)
        .read_to_end(&mut bytes)
        .context("could not read the LAN token record")?;
    ensure!(
        bytes.len() as u64 <= RECORD_LIMIT,
        "LAN token record is too large"
    );
    let fingerprint = fingerprint(&bytes);
    let text = std::str::from_utf8(&bytes).context("invalid LAN token record")?;
    let text = text.strip_suffix('\n').unwrap_or(text);
    let (salt_hex, digest_hex) = text
        .strip_prefix(RECORD_PREFIX)
        .and_then(|record| record.split_once(':'))
        .context("invalid LAN token record")?;
    let mut salt = [0; 16];
    let mut digest = [0; 32];
    hex::decode_to_slice(salt_hex, &mut salt)
        .map_err(|_| anyhow::anyhow!("invalid LAN token salt"))?;
    hex::decode_to_slice(digest_hex, &mut digest)
        .map_err(|_| anyhow::anyhow!("invalid LAN token digest"))?;
    Ok(Some(HashRecord {
        salt,
        digest,
        fingerprint,
    }))
}

pub(super) fn write_new_token() -> Result<String> {
    let path = std::path::absolute(lan_token_hash_path())?;
    checked_record_metadata(&path)?;
    let parent = path.parent().context("LAN token path has no parent")?;
    fs::create_dir_all(parent).context("could not create the LAN token directory")?;
    checked_record_metadata(&path)?;

    let token = format!("rsrs_lan_{}", respire_app::memory::crypto::random_hex(32));
    let salt_hex = respire_app::memory::crypto::random_hex(16);
    let salt = hex::decode(&salt_hex)?;
    let digest_hex = hex::encode(salted_digest(&salt, &token));

    // NamedTempFile creates files with mode 0600 on Unix and cleans up on failure.
    let mut temp = tempfile::NamedTempFile::new_in(parent)
        .context("could not create the temporary LAN token record")?;
    write!(temp, "{RECORD_PREFIX}{salt_hex}:{digest_hex}")
        .context("could not write the LAN token record")?;
    temp.as_file()
        .sync_all()
        .context("could not flush the LAN token record")?;
    let temp_path = temp.into_temp_path();
    checked_record_metadata(&path)?;
    respire_spawn::durable::replace_file(&temp_path, &path)
        .context("could not confirm publication of the LAN token record; retry the reset")?;
    Ok(token)
}

pub(super) fn remove_token_record() -> Result<()> {
    let path = std::path::absolute(lan_token_hash_path()).context("invalid LAN token path")?;
    checked_record_metadata(&path)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(anyhow::Error::new(err).context("could not remove the LAN token record")),
    }
}
