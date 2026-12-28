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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileIdentity {
    schema_version: u32,
    installation_root: PathBuf,
    profile: PathBuf,
    account_id: String,
    helper_pid: u32,
    helper_birth: String,
}

impl VerifiedRuntime {
    /// Fixed private read only: no store creation, grant, credentials or takeover.
    /// Cloud session identity remains a separate fence around this exchange.
    pub fn serving_account(&self, root: &Path, profile: &Path) -> Result<String> {
        self.revalidate()?;
        let root = respire_client_host::config::normalize_control_path(root)?.canonicalize()?;
        let profile =
            respire_client_host::config::normalize_control_path(profile)?.canonicalize()?;
        let selected = respire_client_host::config::control_roots()?;
        anyhow::ensure!(
            selected.0.canonicalize()? == root,
            "identity installation changed"
        );
        let auth = crate::identity(&profile)?;
        let request = serde_json::json!({
            "schema_version": 1, "installation_root": root, "profile": profile,
            "controller_pid": std::process::id(),
            "controller_birth": crate::launch::process_birth(std::process::id())?
                .context("identity controller birth unavailable")?,
        });
        let mut frames = Vec::new();
        crate::exchange::append_request_frame(&mut frames, &serde_json::to_vec(&request)?)?;
        let account = crate::exchange::exchange_helper(
            self.path(),
            "--profile-identity-internal",
            frames,
            Instant::now() + Duration::from_secs(10),
            |_, output| Ok((read_identity(output)?, 0)),
            |response, pid, birth| validate(response, &root, &profile, pid, birth),
        )?;
        self.revalidate()?;
        anyhow::ensure!(
            respire_client_host::config::control_roots()? == selected
                && crate::identity(&profile)? == auth,
            "identity selection or cloud session changed during read"
        );
        Ok(account)
    }
}

fn read_identity(output: &mut impl Read) -> Result<ProfileIdentity> {
    crate::exchange::read_frame(output, MAX_FRAME)
        .map_err(|_| anyhow::anyhow!("invalid profile identity response"))
}

fn validate(
    response: ProfileIdentity,
    root: &Path,
    profile: &Path,
    pid: u32,
    birth: &str,
) -> Result<String> {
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
    Ok(response.account_id)
}

#[cfg(test)]
#[path = "serving_identity/tests.rs"]
mod tests;
