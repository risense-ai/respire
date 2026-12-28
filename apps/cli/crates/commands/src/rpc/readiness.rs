//! Authenticate the owner's local store independently of cloud credentials.
use super::*;
use respire_protocol::RuntimeRequestScope;
use respire_runtime_sdk::types::{
    HealthResponse, HealthResponseStatus, RuntimeReadinessLocal, RuntimeReadinessMigration,
};
use ureq::OrAnyStatus;

fn probe(address: SocketAddr, token: Option<&str>) -> Result<Option<HealthResponse>> {
    let mut request = agent()
        .get(&format!("http://{address}/v1/health"))
        .timeout(Duration::from_secs(2));
    if let Some(token) = token {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    let response = request.call().or_any_status()?;
    match response.status() {
        404 => return Ok(None),
        200 => {}
        status => bail!("Runtime /v1/health HTTP {status}"),
    }
    response
        .into_json()
        .map(Some)
        .context("invalid Runtime /v1/health HTTP 200")
}

/// A published MCP endpoint can use a different port from the CLI default.
/// Negotiate policy and readiness together, once per scoped connection.
pub fn scoped_health(
    address: SocketAddr,
    scope: &RuntimeRequestScope,
    pid: u32,
) -> Result<Option<HealthResponse>> {
    anyhow::ensure!(
        address.ip().is_loopback() && address.port() != 0,
        "invalid local endpoint"
    );
    let token = read_token()?;
    let Some(mut health) = probe(address, token.as_deref())? else {
        return Ok(None);
    };
    anyhow::ensure!(
        !health.instance_id.trim().is_empty() && health.instance_id == scope.instance_id,
        "Runtime instance changed during discovery"
    );
    if !health.capabilities.iter().any(|cap| cap == "readiness.v1") {
        health.readiness = None;
        return Ok(Some(health));
    }
    // A fresh host has no Vault unlock to provision the loopback bearer. Only
    // create one after public discovery identifies this exact owner. Never
    // replace a rejected credential or downgrade a private discovery failure.
    if token.is_none() {
        anyhow::ensure!(
            health.pid == Some(i64::from(pid))
                && health.generation == Some(scope.generation)
                && health.status != HealthResponseStatus::Starting,
            "Runtime owner changed before local credential creation"
        );
        let created = load_or_create_token()?;
        health = probe(address, Some(&created))?.context("Runtime discovery disappeared")?;
        anyhow::ensure!(
            health.instance_id == scope.instance_id
                && health.capabilities.iter().any(|cap| cap == "readiness.v1"),
            "Runtime changed during local credential creation"
        );
    }
    verify_readiness(&health, scope, pid)?;
    Ok(Some(health))
}

pub(super) fn verify_readiness(
    health: &HealthResponse,
    scope: &RuntimeRequestScope,
    pid: u32,
) -> Result<()> {
    let readiness = health
        .readiness
        .as_ref()
        .context("Runtime omitted advertised readiness")?;
    let profile = health
        .data_dir
        .as_deref()
        .context("Runtime omitted readiness profile")?;
    anyhow::ensure!(
        health.status != HealthResponseStatus::Starting
            && health.pid == Some(i64::from(pid))
            && health.generation == Some(scope.generation)
            && health.account_id.as_ref().and_then(Option::as_ref) == Some(&scope.account_id)
            && fs::canonicalize(profile)?
                == respire_client_host::config::control_roots()?
                    .1
                    .canonicalize()?,
        "Runtime owner changed during readiness discovery"
    );
    anyhow::ensure!(
        health.store_ready == Some(readiness.local == RuntimeReadinessLocal::Ready)
            && !(readiness.local == RuntimeReadinessLocal::Ready
                && readiness.migration == RuntimeReadinessMigration::Unknown),
        "Runtime local readiness is inconsistent"
    );
    Ok(())
}

/// A ready legacy store may still require a session. Reuse the same scope for
/// the subsequent operation so an owner replacement cannot receive the write.
pub(super) fn verify_store(owner: &Health, scope: &RuntimeRequestScope) -> Result<bool> {
    let address = local_address(owner)?;
    let Some(health) = scoped_health(address, scope, owner.pid)? else {
        return Ok(false);
    };
    let Some(readiness) = health.readiness else {
        return Ok(false);
    };
    let profile = health.data_dir.context("missing readiness profile")?;
    anyhow::ensure!(
        health.store_ready == Some(owner.store_ready)
            && (owner.data_dir == profile
                || fs::canonicalize(&owner.data_dir)? == fs::canonicalize(profile)?),
        "Runtime store changed during readiness discovery"
    );
    Ok(owner.store_ready && readiness.migration == RuntimeReadinessMigration::None)
}

pub fn structured_store_ready(owner: &Health) -> Result<bool> {
    if !owner.store_ready {
        return Ok(false);
    }
    verify_store(owner, &request_scope(owner)?)
}

/// Use the published numeric loopback endpoint without changing host selection.
pub(super) fn local_address(owner: &Health) -> Result<SocketAddr> {
    let address: SocketAddr = owner.url.strip_prefix("http://")
        .context("missing Runtime HTTP endpoint")?.trim_end_matches('/').parse()?;
    anyhow::ensure!(owner.server == "respire" && owner.pid > 0
        && address.ip().is_loopback() && address.port() != 0,
        "expected a local-only Runtime");
    Ok(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advertised_address_rejects_foreign_or_ambiguous_endpoints() -> Result<()> {
        let mut owner: Health = serde_json::from_value(json!({
            "server":"respire", "bin":"fixture", "pid":42, "v":1
        }))?;
        for url in ["http://127.0.0.1:27169/", "http://[::1]:27169"] {
            owner.url = url.into();
            assert_eq!(local_address(&owner)?.port(), 27169);
        }
        for url in ["http://192.0.2.1:27169", "http://127.0.0.1:0",
            "https://127.0.0.1:27169", "http://localhost:27169",
            "http://127.0.0.1:27169/path", "http://user@127.0.0.1:27169", ""] {
            owner.url = url.into();
            assert!(local_address(&owner).is_err(), "{url}");
        }
        owner.url = "http://127.0.0.1:27169".into();
        owner.pid = 0;
        assert!(local_address(&owner).is_err());
        owner.pid = 42;
        owner.server = "other".into();
        assert!(local_address(&owner).is_err());
        Ok(())
    }
}
