//! Explicit first use of a published loopback Runtime.
use super::*;
use crate::output::{ResultEnvelope, Status};
use anyhow::ensure;
use sha2::{Digest, Sha256};
use respire_runtime_sdk::types::{
    LocalLibraryDestination, RuntimeReadinessLocal, RuntimeReadinessMigration,
};

pub fn create_library(endpoint: &Path, profile: &Path) -> Result<ResultEnvelope> {
    ensure!(profile.is_absolute(), "confirm the absolute profile path");
    let owner: Health = serde_json::from_slice(&fs::read(endpoint)?)?;
    let scope = request_scope(&owner)?;
    let address: SocketAddr = owner
        .url
        .strip_prefix("http://")
        .context("missing Runtime HTTP endpoint")?
        .trim_end_matches('/')
        .parse()?;
    ensure!(
        owner.server == "respire"
            && owner.pid > 0
            && address.ip().is_loopback()
            && address.port() != 0
            && !owner.lan_enabled,
        "expected a local-only Runtime"
    );
    ensure!(
        fs::canonicalize(profile)? == fs::canonicalize(&owner.data_dir)?,
        "confirmed profile differs from Runtime endpoint"
    );
    let token = read_token()?.context("existing local Runtime bearer required")?;
    let process = runtime_process_identity(owner.pid)?;
    let client = api::client_with_timeout(
        &format!("http://{address}"),
        Some(token),
        Duration::from_secs(35),
    )?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let discover = |expected: &respire_protocol::RuntimeRequestScope| -> Result<_> {
        let health = runtime
            .block_on(openapi_health(&client, Some(&scope.instance_id)))?
            .context("Runtime discovery unavailable")?;
        ensure!(
            health.capabilities.iter().any(|cap| cap == "readiness.v1"),
            "Runtime readiness required"
        );
        ensure!(runtime_process_identity(owner.pid)? == process, "Runtime process changed during creation");
        let expected = if health.readiness.as_ref().is_some_and(|state| state.local == RuntimeReadinessLocal::Ready) {
            expected
        } else { &scope };
        readiness::verify_readiness(&health, expected, owner.pid)?;
        let data_dir = health.data_dir.context("missing profile")?;
        ensure!(
            fs::canonicalize(&data_dir)? == fs::canonicalize(profile)?,
            "selected profile changed"
        );
        Ok((
            data_dir,
            health.readiness.context("missing readiness")?,
            health.capabilities,
        ))
    };
    let (data_dir, state, capabilities) = discover(&scope)?;
    ensure!(
        capabilities.iter().any(|cap| cap == "library.create.v1")
            && state.local == RuntimeReadinessLocal::Uninitialized
            && state.migration == RuntimeReadinessMigration::Unknown,
        "Runtime did not authorize fresh library creation"
    );
    let target = LocalLibraryDestination {
        data_dir,
        instance_id: scope.instance_id.clone(),
        generation: scope.generation,
    };
    // Explicit fresh creation publishes the local owner and advances exactly
    // one generation. Ordinary discovery continues to require its original scope.
    let created = respire_protocol::RuntimeRequestScope {
        account_id: hex::encode(Sha256::digest(b"local")),
        instance_id: scope.instance_id.clone(),
        generation: scope.generation.checked_add(1).context("Runtime generation exhausted")?,
    };
    let reply = runtime.block_on(client.create_local_library(&target));
    // A dropped connection can follow a committed write. Observe once, never replay.
    let refreshed = discover(&created)
        .ok()
        .filter(|(path, _, _)| path == &target.data_dir);
    let local = refreshed.as_ref().map(|(_, state, _)| &state.local);
    let ready = refreshed.as_ref().is_some_and(|(_, state, _)| {
        state.local == RuntimeReadinessLocal::Ready
            && state.migration == RuntimeReadinessMigration::None
    });
    let reason = match reply {
        Ok(_) if ready => {
            return Ok(ResultEnvelope::new(
                "library-create",
                Status::Ok,
                json!({"local":"ready", "data_dir":target.data_dir}),
                vec![],
            ))
        }
        Err(respire_runtime_sdk::Error::ErrorResponse(response))
            if response.status().is_client_error() =>
        {
            match response.status().as_u16() {
                409 => "creation_conflict",
                401 | 403 => "unauthorized",
                _ => "creation_refused",
            }
        }
        _ => "creation_outcome_unknown",
    };
    let mut failure = ResultEnvelope::new(
        "library-create",
        Status::Fail,
        json!({"reason":reason, "local":local, "replayed":false}),
        vec![],
    );
    failure
        .errors
        .push("Creation unconfirmed. Check local library status before retrying.".into());
    Ok(failure)
}
