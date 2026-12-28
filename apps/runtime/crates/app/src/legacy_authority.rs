//! Preview #389. Preparation only, before the per-store migration transaction.
use super::{unlock, HostAuthSessionMaterial, HostAuthVaultFactors as Factors};
use crate::memory::SessionKeys;
#[cfg(test)]
use crate::{auth::RuntimeLibrary, login_transaction::AuthOwnership};
use anyhow::{ensure, Context, Result};
#[cfg(test)]
use respire_protocol::HostAuthIdentity;
use serde_json::Value;
#[cfg(test)]
use sha2::{Digest, Sha256};
#[cfg(test)]
use std::{collections::BTreeMap, path::Path};

#[cfg(test)]
#[path = "legacy_authority_tests.rs"]
mod tests;

// Independent, pre-prompt evidence. Never rebuild this from a filtered listing on retry.
#[cfg(test)]
struct Source<'a> {
    installation: &'a Path,
    profile: &'a Path,
    identity: &'a HostAuthIdentity,
    aliases: &'a BTreeMap<String, String>,
    selected: Option<&'a str>,
}

#[cfg(test)]
fn prepare<T>(
    ownership: &AuthOwnership,
    source: &Source<'_>,
    consent: bool,
    resolve: impl FnOnce() -> Result<HostAuthSessionMaterial>,
    use_verified: impl FnOnce(&SessionKeys, &BTreeMap<String, String>, Option<&str>) -> Result<T>,
) -> Result<Option<T>> {
    if !consent {
        return Ok(None);
    }
    let HostAuthIdentity::Bound { session_sha256, .. } = source.identity else {
        anyhow::bail!("legacy owner requires recovery");
    };
    let (root, profile, lock) = ownership.legacy_source(source.identity)?;
    ensure!(
        root == source.installation && profile == source.profile,
        "legacy location changed"
    );
    let bytes = std::fs::read(profile.join("session.json"))?;
    ensure!(
        hex::encode(Sha256::digest(&bytes)) == *session_sha256,
        "legacy session changed"
    );
    let session: Value = serde_json::from_slice(&bytes)?;
    let owner = session["user"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .context("missing owner")?;
    let keys = verified_keys(&session, session_sha256, &resolve()?)?;
    ownership.legacy_source(source.identity)?;
    let library = RuntimeLibrary::legacy(&keys, owner, profile);
    let selected = library.active_device_space(lock)?;
    let aliases: BTreeMap<_, _> = library
        .list_device_spaces(lock)?
        .into_iter()
        .map(|space| space.into_legacy_alias())
        .collect();
    ensure!(
        aliases == *source.aliases
            && selected.as_deref() == source.selected
            && selected.as_ref().is_none_or(|id| aliases.contains_key(id)),
        "legacy space authority changed"
    );
    use_verified(&keys, &aliases, selected.as_deref()).map(Some)
}

pub(in crate::migration) fn verified_keys(
    session: &Value,
    session_sha256: &str,
    material: &HostAuthSessionMaterial,
) -> Result<SessionKeys> {
    let version = match session.get("vault_version") {
        None => 1,
        Some(value) => value.as_u64().context("invalid legacy version")?,
    };
    ensure!((1..=4).contains(&version), "unsupported Vault");
    {
        ensure!(
            material.session_sha256 == session_sha256,
            "stale host material"
        );
        let complete = match (version, &material.factors) {
            (
                1,
                Factors::V1 {
                    password,
                    account_secret,
                },
            ) => !password.is_empty() && !account_secret.is_empty(),
            (2, Factors::V2 { super_password }) | (4, Factors::V4 { super_password }) => {
                !super_password.is_empty()
            }
            (
                3,
                Factors::V3 {
                    super_password,
                    secret_key,
                },
            ) => !super_password.is_empty() && !secret_key.is_empty(),
            _ => false,
        };
        ensure!(complete, "missing or mismatched legacy factors");
        unlock(session, material).map_err(|_| anyhow::anyhow!("legacy Vault unlock failed"))
    }
}
