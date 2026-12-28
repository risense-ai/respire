//! Runtime is the sole reader of verified local library ownership.
use crate::VerifiedRuntime;
use anyhow::{Context, Result};
use serde::Deserialize;
use std::{
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MAX_FRAME: usize = 16 * 1024;

pub(crate) fn identity_diagnostic(stderr: &mut impl Read) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stderr.by_ref().take(1025).read_to_end(&mut bytes)?;
    std::io::copy(stderr, &mut std::io::sink())?;
    Ok(bytes)
}

pub(crate) fn empty_identity_response(error: &anyhow::Error) -> bool {
    error.downcast_ref::<std::io::Error>().is_some_and(|error| {
        error.kind() == std::io::ErrorKind::UnexpectedEof
            && error.to_string() == "empty profile identity response"
    })
}

pub(crate) fn unsupported_identity(exit: Option<i32>, empty: bool, diagnostic: &[u8]) -> bool {
    exit == Some(2) && empty && diagnostic == concat!(
        "unsupported Runtime argument: --profile-identity-internal; use the CLI or Client2 for host operations\n",
        "Usage: rsrs-runtime serve [--allow-lan] [--host 127.0.0.1] [--port 15169] [--data-dir DIR] [--supervised] [--foreground]\n",
        "       rsrs-runtime --version\n\n",
    ).as_bytes()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileIdentity {
    schema_version: u32,
    installation_root: PathBuf,
    profile: PathBuf,
    account_id: String,
    local_store_ready: bool,
    helper_pid: u32,
    helper_birth: String,
}

#[derive(Debug)]
pub struct ServingIdentity {
    pub account_id: String,
    pub local_store_ready: bool,
}

impl VerifiedRuntime {
    /// Fixed private read only: no store creation, grant, credentials or takeover.
    pub fn serving_account(&self, root: &Path, profile: &Path) -> Result<String> {
        Ok(self
            .serving_identity(root, profile, Instant::now() + Duration::from_secs(10))?
            .account_id)
    }

    pub fn serving_identity(
        &self,
        root: &Path,
        profile: &Path,
        deadline: Instant,
    ) -> Result<ServingIdentity> {
        anyhow::ensure!(
            Instant::now() < deadline,
            "profile identity deadline exceeded"
        );
        self.revalidate()?;
        let root = respire_client_host::config::normalize_control_path(root)?.canonicalize()?;
        let profile =
            respire_client_host::config::normalize_control_path(profile)?.canonicalize()?;
        let selected = respire_client_host::config::control_roots()?;
        anyhow::ensure!(
            selected.0.canonicalize()? == root,
            "identity installation changed"
        );
        let request = serde_json::json!({
            "schema_version": 1, "installation_root": root, "profile": profile,
            "controller_pid": std::process::id(),
            "include_local_store_state": true,
            "controller_birth": crate::launch::process_birth(std::process::id())?
                .context("identity controller birth unavailable")?,
        });
        let mut frames = Vec::new();
        crate::exchange::append_request_frame(&mut frames, &serde_json::to_vec(&request)?)?;
        let account = crate::exchange::exchange_helper(
            self.path(),
            "--profile-identity-internal",
            frames,
            deadline,
            |_, output| Ok((read_identity(output)?, 0)),
            |response, pid, birth| validate(response, &root, &profile, pid, birth),
        )?;
        anyhow::ensure!(
            Instant::now() < deadline,
            "profile identity deadline exceeded"
        );
        self.revalidate()?;
        anyhow::ensure!(
            respire_client_host::config::control_roots()? == selected,
            "identity selection changed during read"
        );
        anyhow::ensure!(
            Instant::now() < deadline,
            "profile identity deadline exceeded"
        );
        Ok(account)
    }
}

fn read_identity(output: &mut impl Read) -> Result<ProfileIdentity> {
    let mut first = [0; 1];
    if let Err(error) = output.read_exact(&mut first) {
        anyhow::ensure!(
            error.kind() == std::io::ErrorKind::UnexpectedEof,
            "invalid profile identity response"
        );
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "empty profile identity response",
        ))
        .context("invalid profile identity response");
    }
    crate::exchange::read_frame(&mut std::io::Cursor::new(first).chain(output), MAX_FRAME)
        .map_err(|_| anyhow::anyhow!("invalid profile identity response"))
}

fn validate(
    response: ProfileIdentity,
    root: &Path,
    profile: &Path,
    pid: u32,
    birth: &str,
) -> Result<ServingIdentity> {
    anyhow::ensure!(
        response.schema_version == 1
            && response.installation_root == root
            && response.profile == profile
            && response.helper_pid == pid
            && response.helper_birth == birth
            && response.account_id.len() == 64
            && response
                .account_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "profile identity response scope or helper mismatch"
    );
    Ok(ServingIdentity {
        account_id: response.account_id,
        local_store_ready: response.local_store_ready,
    })
}

#[cfg(test)]
#[path = "serving_identity/tests.rs"]
mod tests;
