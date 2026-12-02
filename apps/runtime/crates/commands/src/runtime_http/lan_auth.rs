//! IPv4 bind policy and constant-time LAN token verification.
use super::lan_token_store::{
    read_hash_record, remove_token_record, write_new_token, HashRecord,
};
use anyhow::{bail, ensure, Result};
use sha2::{Digest, Sha256};
use std::{
    env,
    net::{Ipv4Addr, SocketAddr, ToSocketAddrs},
    sync::{Mutex, MutexGuard},
};

pub(crate) use super::lan_token_store::lan_token_hash_path;

const TOKEN_ENV: &str = "RSRS_RPC_TOKEN";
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
    match validate_host_policy(host, allow_lan)? {
        BindPolicy::AllowLan => Ok(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))),
        BindPolicy::Loopback(host) if host == "127.0.0.1" => {
            Ok(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
        }
        BindPolicy::Loopback(host) if host == "localhost" => {
            let addresses: Vec<SocketAddr> = (host.as_str(), port).to_socket_addrs()?.collect();
            ensure!(
                !addresses.is_empty() && addresses.iter().all(|addr| addr.ip().is_loopback()),
                "local runtime requires an exclusively loopback localhost address"
            );
            addresses
                .into_iter()
                .find(SocketAddr::is_ipv4)
                .ok_or_else(|| anyhow::anyhow!("localhost has no IPv4 loopback address"))
        }
        BindPolicy::Loopback(host) => Ok(SocketAddr::from((host.parse::<Ipv4Addr>()?, port))),
    }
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

fn token_is_strong(token: &str) -> bool {
    token.chars().take(32).count() == 32
        && !token
            .bytes()
            .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control() || byte == b',')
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

pub(super) fn fingerprint(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

pub(super) fn salted_digest(salt: &[u8], token: &str) -> [u8; 32] {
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

pub(crate) fn revoke_lan_token() -> Result<(), TokenManageError> {
    let _guard = begin_token_management()?;
    remove_token_record()?;
    Ok(())
}
