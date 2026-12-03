//! Local-only management of the Runtime's one-time LAN credential.
use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};

const RECORD_LIMIT: u64 = 512;
const NOT_RUNNING: &str = "Runtime is not running; start Runtime before managing the LAN token";

pub fn local_lan_token_source(root: &Path) -> Result<&'static str> {
    if let Some(token) = respire_client_host::env::var_os("RSRS_RPC_TOKEN") {
        anyhow::ensure!(token.to_str().is_some_and(|token|
            token.chars().take(32).count() == 32
                && !token.bytes().any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control() || byte == b',')),
            "RSRS_RPC_TOKEN must be at least 32 characters without ASCII whitespace, control characters, or commas");
        return Ok("env");
    }
    Ok(if has_persistent_lan_token(root)? {
        "hash"
    } else {
        "none"
    })
}

pub fn has_persistent_lan_token(root: &Path) -> Result<bool> {
    use std::io::Read;
    let path = std::path::absolute(root.join("runtime/lan_token.hash"))?;
    for parent in path.ancestors().skip(1) {
        if parent.as_os_str().is_empty() {
            continue;
        }
        let metadata = match fs::symlink_metadata(parent) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).context("cannot inspect local LAN token source"),
        };
        anyhow::ensure!(!metadata.is_symlink(), "LAN token path contains a symlink");
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            anyhow::ensure!(metadata.file_attributes() & 0x400 == 0,
                "LAN token path contains a reparse point");
        }
        anyhow::ensure!(metadata.is_dir(), "LAN token parent must be a directory");
    }
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).context("cannot inspect local LAN token source"),
    };
    anyhow::ensure!(!metadata.is_symlink(), "LAN token path contains a symlink");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        anyhow::ensure!(metadata.file_attributes() & 0x400 == 0,
            "LAN token path contains a reparse point");
    }
    anyhow::ensure!(metadata.is_file(), "LAN token record must be a regular file");
    anyhow::ensure!(metadata.len() <= RECORD_LIMIT, "LAN token record is too large");
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = options.open(&path).context("cannot open LAN token record")?;
    let opened = file.metadata()?;
    anyhow::ensure!(opened.is_file(), "LAN token record must be a regular file");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        anyhow::ensure!(
            opened.file_attributes() & 0x400 == 0,
            "LAN token record must not be a reparse point"
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        anyhow::ensure!(
            (opened.dev(), opened.ino()) == (metadata.dev(), metadata.ino()),
            "LAN token record changed while opening"
        );
    }
    let mut bytes = Vec::new();
    file.take(RECORD_LIMIT + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() as u64 <= RECORD_LIMIT, "LAN token record is too large");
    let text = std::str::from_utf8(&bytes).context("invalid LAN token record")?;
    let (salt, digest) = text
        .strip_suffix('\n')
        .unwrap_or(text)
        .strip_prefix("v1:sha256:")
        .and_then(|record| record.split_once(':'))
        .context("invalid LAN token record")?;
    hex::decode_to_slice(salt, &mut [0; 16]).context("invalid LAN token salt")?;
    hex::decode_to_slice(digest, &mut [0; 32]).context("invalid LAN token digest")?;
    Ok(true)
}

fn manage_lan_token_at(base: &str, token_file: &Path, reset: bool) -> Result<Option<String>> {
    let authority = base
        .strip_prefix("http://")
        .context("LAN token management requires literal loopback HTTP")?;
    let ip = authority
        .parse::<SocketAddr>()
        .map(|address| address.ip())
        .ok()
        .or_else(|| {
            authority
                .strip_prefix('[')
                .and_then(|host| host.strip_suffix(']'))
                .unwrap_or(authority)
                .parse::<IpAddr>()
                .ok()
        });
    anyhow::ensure!(ip.is_some_and(|ip| ip.is_loopback()),
        "LAN token management requires literal loopback HTTP without credentials, path, query or fragment");
    let token = respire_client_host::credential::read_token_file(token_file)?
        .context("local runtime/token file is unavailable; start Runtime first")?;
    let agent = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout(Duration::from_secs(10))
        .build();
    let response = if reset {
        agent
            .post(&format!("{base}/api/runtime/lan-token/reset"))
            .set("Authorization", &format!("Bearer {token}"))
            .set("Content-Type", "application/json")
            .send_string("{}")
    } else {
        agent
            .delete(&format!("{base}/api/runtime/lan-token"))
            .set("Authorization", &format!("Bearer {token}"))
            .call()
    };
    let response = match response {
        Ok(response) | Err(ureq::Error::Status(_, response)) => response,
        Err(ureq::Error::Transport(error)) => {
            if matches!(error.kind(), ureq::ErrorKind::ConnectionFailed) {
                bail!(NOT_RUNNING);
            }
            bail!("LAN token management request timed out or was interrupted; the change may have been applied");
        }
    };
    match response.status() {
        409 => bail!("LAN token is managed by RSRS_RPC_TOKEN; unset RSRS_RPC_TOKEN to manage a stored token"),
        401 => bail!("LAN token management rejected (HTTP 401): local runtime/token authentication failed"),
        403 => bail!("LAN token management rejected (HTTP 403): loopback request without browser headers required"),
        404 => bail!("Runtime does not support LAN token management; upgrade Runtime"),
        200 if reset => {
            let value: serde_json::Value = response.into_json()
                .map_err(|_| anyhow::anyhow!("LAN token reset returned invalid JSON"))?;
            let token = value.get("token").and_then(serde_json::Value::as_str)
                .filter(|token| !token.trim().is_empty()).context("LAN token reset returned no token")?;
            Ok(Some(token.to_owned()))
        }
        200..=299 if !reset => Ok(None),
        status => bail!("LAN token management rejected (HTTP {status})"),
    }
}

fn manage_lan_token(reset: bool) -> Result<Option<String>> {
    crate::runtime_policy::require_host("LAN token management")?;
    super::check_connection_to(SocketAddr::from(([127, 0, 0, 1], super::rpc_port())))
        .map_err(|_| anyhow::anyhow!(NOT_RUNNING))?;
    manage_lan_token_at(&super::rpc_base_url(), &super::token_path(), reset)
}

pub fn reset_lan_token() -> Result<String> {
    manage_lan_token(true)?.context("LAN token reset returned no token")
}

pub fn revoke_lan_token() -> Result<()> {
    manage_lan_token(false)?;
    Ok(())
}

#[cfg(test)]
mod tests;
