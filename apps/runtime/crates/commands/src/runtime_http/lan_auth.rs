use std::{
    env,
    fs::{self, File, Metadata},
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

use anyhow::{bail, ensure, Context, Result};
use respire_app::memory::crypto::random_hex;
use sha2::{Digest, Sha256};

const TOKEN_ENV: &str = "RSRS_RPC_TOKEN";
const RECORD_PREFIX: &str = "v1:sha256:";
const RECORD_LIMIT: u64 = 512;
static TOKEN_MANAGEMENT: Mutex<()> = Mutex::new(());

#[derive(Debug, PartialEq, Eq)]
pub enum BindPolicy {
    Loopback(String),
    AllowLan,
}

pub fn validate_host_policy(host: &str, allow_lan: bool) -> Result<BindPolicy> {
    if allow_lan {
        ensure!(
            host == "127.0.0.1",
            "--allow-lan requires the default --host 127.0.0.1"
        );
        return Ok(BindPolicy::AllowLan);
    }
    ensure!(
        host == "localhost" || host.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback()),
        "--host must be localhost or a literal IPv4 loopback address; use --allow-lan for LAN access"
    );
    Ok(BindPolicy::Loopback(host.to_owned()))
}

pub(crate) fn resolve_bind_addr(host: &str, allow_lan: bool, port: u16) -> Result<SocketAddr> {
    let ip = match validate_host_policy(host, allow_lan)? {
        BindPolicy::AllowLan => Ipv4Addr::UNSPECIFIED,
        BindPolicy::Loopback(host) if host == "localhost" => Ipv4Addr::LOCALHOST,
        BindPolicy::Loopback(host) => host.parse()?,
    };
    Ok(SocketAddr::from((ip, port)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LanTokenSource {
    None,
    Hash,
    Env,
}

impl LanTokenSource {
    pub(crate) fn as_str(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Hash => Some("hash"),
            Self::Env => Some("env"),
        }
    }
}

struct HashRecord {
    salt: [u8; 16],
    digest: [u8; 32],
    fingerprint: [u8; 32],
}

enum ActiveToken {
    Env(String),
    Hash(HashRecord),
}

impl ActiveToken {
    fn fingerprint(&self) -> [u8; 32] {
        match self {
            Self::Env(token) => fingerprint(token.as_bytes()),
            Self::Hash(record) => record.fingerprint,
        }
    }
}

pub(crate) fn lan_token_hash_path() -> PathBuf {
    crate::rpc_worker::runtime_dir().join("lan_token.hash")
}

fn token_is_strong(token: &str) -> bool {
    token.chars().take(32).count() == 32
        && !token
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control() || byte == b',')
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

fn read_hash_record(path: &Path) -> Result<Option<HashRecord>> {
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

fn active_token() -> Result<Option<ActiveToken>> {
    match env::var(TOKEN_ENV) {
        Ok(token) => {
            ensure!(
                token_is_strong(&token),
                "{TOKEN_ENV} must be at least 32 characters without ASCII whitespace or control characters"
            );
            Ok(Some(ActiveToken::Env(token)))
        }
        Err(env::VarError::NotPresent) => {
            let path = std::path::absolute(lan_token_hash_path())?;
            Ok(read_hash_record(&path)?.map(ActiveToken::Hash))
        }
        Err(env::VarError::NotUnicode(_)) => bail!("{TOKEN_ENV} must be valid Unicode"),
    }
}

pub(crate) fn lan_token_source() -> Result<LanTokenSource> {
    Ok(match active_token()? {
        Some(ActiveToken::Env(_)) => LanTokenSource::Env,
        Some(ActiveToken::Hash(_)) => LanTokenSource::Hash,
        None => LanTokenSource::None,
    })
}

pub fn require_lan_token_configured() -> Result<()> {
    ensure!(
        lan_token_source()? != LanTokenSource::None,
        "--allow-lan requires a configured LAN token; set {TOKEN_ENV} or reset the LAN token"
    );
    Ok(())
}

fn fingerprint(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn salted_digest(salt: &[u8], token: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(salt);
    hash.update(token.as_bytes());
    hash.finalize().into()
}

fn equal_fingerprint(left: &[u8; 32], right: &[u8; 32]) -> bool {
    left.iter()
        .zip(right)
        .fold(0_u8, |difference, (a, b)| difference | (a ^ b))
        == 0
}

pub(crate) fn constant_time_eq_str(left: &str, right: &str) -> bool {
    equal_fingerprint(
        &fingerprint(left.as_bytes()),
        &fingerprint(right.as_bytes()),
    )
}

pub(crate) fn verify_lan_token(candidate: &str) -> Option<[u8; 32]> {
    if !token_is_strong(candidate) {
        return None;
    }
    let active = active_token().ok().flatten()?;
    let matches = match &active {
        ActiveToken::Env(token) => constant_time_eq_str(candidate, token),
        ActiveToken::Hash(record) => {
            equal_fingerprint(&salted_digest(&record.salt, candidate), &record.digest)
        }
    };
    matches.then(|| active.fingerprint())
}

pub(crate) fn lan_record_is_current(expected_fp: &[u8; 32]) -> bool {
    active_token()
        .ok()
        .flatten()
        .is_some_and(|active| equal_fingerprint(expected_fp, &active.fingerprint()))
}

#[derive(Debug)]
pub(crate) enum TokenManageError {
    ManagedByEnv,
    Internal(anyhow::Error),
}

impl From<anyhow::Error> for TokenManageError {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(error)
    }
}

fn begin_token_management() -> Result<MutexGuard<'static, ()>, TokenManageError> {
    let guard = TOKEN_MANAGEMENT
        .lock()
        .map_err(|_| anyhow::anyhow!("LAN token management lock is poisoned"))?;
    if env::var_os(TOKEN_ENV).is_some() {
        return Err(TokenManageError::ManagedByEnv);
    }
    Ok(guard)
}

pub(crate) fn reset_lan_token() -> Result<String, TokenManageError> {
    let _guard = begin_token_management()?;
    Ok(write_new_token()?)
}

fn write_new_token() -> Result<String> {
    let path = std::path::absolute(lan_token_hash_path())?;
    checked_record_metadata(&path)?;
    let parent = path.parent().context("LAN token path has no parent")?;
    fs::create_dir_all(parent).context("could not create the LAN token directory")?;
    checked_record_metadata(&path)?;

    let token = format!("rsrs_lan_{}", random_hex(32));
    let salt_hex = random_hex(16);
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

pub(crate) fn revoke_lan_token() -> Result<(), TokenManageError> {
    let _guard = begin_token_management()?;
    let path = std::path::absolute(lan_token_hash_path()).context("invalid LAN token path")?;
    checked_record_metadata(&path)?;
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(anyhow::Error::new(err)
            .context("could not remove the LAN token record")
            .into()),
    }
}
