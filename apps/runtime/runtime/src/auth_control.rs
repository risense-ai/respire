//! Account operations on the inherited channel, after the parent's grant checks.
use anyhow::{ensure, Context, Result};
use respire_app::login_transaction::{self, AuthOwnership};
use respire_protocol::host_control::*;
use respire_protocol::RpcRequest;
mod target_identity;

pub(crate) const LOGIN_PROGRESS_METHOD: &str = "control.auth.login_progress";

pub(crate) fn validate_account_frame(request: &RpcRequest) -> Result<()> {
    let canonical = |value: &str| uuid::Uuid::parse_str(value)
        .is_ok_and(|id| id.get_version_num() == 4 && id.to_string() == value);
    ensure!(request.v == respire_commands::rpc_worker::PROTOCOL_V
        && canonical(&request.id) && request.operation_id.as_deref().is_some_and(canonical)
        && request.idempotency_key.as_ref().is_some_and(|key| !key.is_empty() && key.len() <= 128
            && key.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte)))
        && request.args.len() == 1 && request.scope.is_none() && request.parent_operation_id.is_none()
        && request.queue_wait_ms.is_none() && request.lifecycle.is_none(), "invalid account control request");
    Ok(())
}

pub(crate) enum AccountRequest {
    Register(HostAuthRegisterParams),
    Login(HostAuthLoginParams),
    Result(HostAuthAccountParams),
    Complete(HostAuthAccountParams),
    Rollback(HostAuthAccountParams),
}

impl AccountRequest {
    pub(crate) fn parse(request: &RpcRequest) -> Result<Self> {
        validate_account_frame(request)?;
        let (parsed, schema) = match request.method.as_str() {
            HOST_AUTH_REGISTER_METHOD => {
                let params: HostAuthRegisterParams = serde_json::from_str(&request.args[0]).context("invalid register parameters")?;
                let schema = params.schema_version;
                (Self::Register(params), schema)
            }
            HOST_AUTH_LOGIN_METHOD => {
                let params: HostAuthLoginParams = serde_json::from_str(&request.args[0]).context("invalid login parameters")?;
                let schema = params.schema_version;
                (Self::Login(params), schema)
            }
            HOST_AUTH_ACCOUNT_RESULT_METHOD | HOST_AUTH_ACCOUNT_COMPLETE_METHOD | HOST_AUTH_ACCOUNT_ROLLBACK_METHOD => {
                let params: HostAuthAccountParams = serde_json::from_str(&request.args[0]).context("invalid account receipt parameters")?;
                let schema = params.schema_version;
                let parsed = match request.method.as_str() {
                    HOST_AUTH_ACCOUNT_RESULT_METHOD => Self::Result(params),
                    HOST_AUTH_ACCOUNT_COMPLETE_METHOD => Self::Complete(params),
                    _ => Self::Rollback(params),
                };
                (parsed, schema)
            }
            _ => anyhow::bail!("unsupported account control method"),
        };
        ensure!(schema == HOST_AUTH_SCHEMA_V, "unsupported account control schema");
        Ok(parsed)
    }

    pub(crate) fn binding(&self) -> &ControlBinding {
        match self {
            Self::Register(params) => &params.binding,
            Self::Login(params) => &params.binding,
            Self::Result(params) | Self::Complete(params) | Self::Rollback(params) => &params.binding,
        }
    }

    pub(crate) fn identity(&self) -> &HostAuthIdentity {
        match self {
            Self::Register(params) => &params.identity,
            Self::Login(params) => &params.identity,
            Self::Result(params) | Self::Complete(params) | Self::Rollback(params) => &params.identity,
        }
    }

    /// Receipt operations inherit their original family; caller-controlled methods cannot relabel it.
    pub(crate) fn is_host_registration(&self, request: &RpcRequest) -> Result<bool> {
        match self {
            Self::Register(_) => Ok(true),
            Self::Login(_) => Ok(false),
            Self::Result(_) | Self::Complete(_) | Self::Rollback(_) => {
                login_transaction::is_registration_receipt(&self.binding().installation_root,
                    &self.binding().profile,
                    request.operation_id.as_deref().context("account operation ID is missing")?,
                    request.idempotency_key.as_deref().context("account idempotency key is missing")?)
            }
        }
    }

    /// Only completion may run alongside the receipt's verified target Runtime.
    pub(crate) fn is_completion(&self) -> bool { matches!(self, Self::Complete(_)) }

    /// The caller has consumed the launch grant, checked its maintenance phase,
    /// bound these parameters to it, and installed the private parent watcher.
    pub(crate) fn execute(&self, request: &RpcRequest, ownership: Option<AuthOwnership>)
        -> Result<respire_protocol::host_control::HostAuthLoginReply> {
        let id = request.operation_id.as_deref().context("account operation ID is missing")?;
        let key = request.idempotency_key.as_deref().context("account idempotency key is missing")?;
        if let Self::Complete(params) = self {
            ensure!(ownership.is_none(), "completion must not hold the running target's library lock");
            let mut first = None;
            let receipt = login_transaction::control_account_complete(&params.binding.installation_root,
                &params.binding.profile, &params.identity, id, key, params.candidate.as_ref(),
                params.migration_password.as_deref(), |receipt| {
                    ensure!(receipt.operation_id == id, "unexpected account operation during verification");
                    let target = receipt.target_profile.as_ref().context("receipt target is missing")?;
                    let account = receipt.account_id.as_deref().context("receipt account is missing")?;
                    let current = target_identity::verified_target_health(target, account)?;
                    target_identity::check_completion_observation(&mut first, current)
                })?;
            return login_transaction::login_reply(receipt);
        }
        let ownership = ownership.context("account library ownership is missing")?;
        let receipt = match self {
            Self::Register(params) => login_transaction::control_register(&ownership, id, key, params)?,
            Self::Login(params) => return login_transaction::control_login(&ownership, id, key, params),
            Self::Result(params) => login_transaction::control_account_result(&ownership, &params.identity, id, key,
                params.candidate.as_ref())?,
            Self::Rollback(params) => login_transaction::control_account_rollback(ownership, &params.identity, id, key)?,
            Self::Complete(_) => anyhow::bail!("completion cannot use account library ownership"),
        };
        login_transaction::login_reply(receipt)
    }
}

pub(crate) fn verify_ready_target_runtime(target: &std::path::Path, account: &str) -> Result<()> {
    target_identity::verified_target_health(target, account).map(|_| ())
}

pub(crate) fn recovery_request(request: &RpcRequest) -> Result<(respire_protocol::ControlBinding, Option<respire_protocol::HostAuthIdentity>)> {
    use respire_protocol::host_control::{HostLoginRecoveryParams,
        HOST_AUTH_SCHEMA_V, HOST_LOGIN_RECOVERY_METHOD, HOST_LOGIN_RECOVERY_STATUS_METHOD};
    let id = uuid::Uuid::parse_str(&request.id)?;
    anyhow::ensure!(request.v == respire_commands::rpc_worker::PROTOCOL_V
        && id.get_version_num() == 4 && id.to_string() == request.id
        && [HOST_LOGIN_RECOVERY_METHOD, HOST_LOGIN_RECOVERY_STATUS_METHOD].contains(&request.method.as_str())
        && request.args.len() == 1 && request.scope.is_none()
        && request.operation_id.is_none() && request.idempotency_key.is_none()
        && request.parent_operation_id.is_none() && request.queue_wait_ms.is_none()
        && request.lifecycle.is_none(), "invalid fixed login recovery request");
    let value: serde_json::Value = serde_json::from_str(&request.args[0])?;
    if request.method == HOST_LOGIN_RECOVERY_STATUS_METHOD && value.get("identity").is_none() {
        let params: respire_protocol::HostControlParams = serde_json::from_value(value)?;
        anyhow::ensure!(params.schema_version == HOST_AUTH_SCHEMA_V, "unsupported login recovery schema");
        return Ok((params.binding, None));
    }
    let params: HostLoginRecoveryParams = serde_json::from_value(value)?;
    anyhow::ensure!(params.schema_version == HOST_AUTH_SCHEMA_V, "unsupported login recovery schema");
    Ok((params.binding, Some(params.identity)))
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn fixed_status_accepts_local_binding_and_mutating_recovery_requires_auth_identity(
    ) -> Result<()> {
        let mut request = RpcRequest {
            v: respire_commands::rpc_worker::PROTOCOL_V,
            id: uuid::Uuid::new_v4().to_string(),
            method: HOST_LOGIN_RECOVERY_STATUS_METHOD.into(),
            args: vec![serde_json::json!({"schema_version":HOST_AUTH_SCHEMA_V, "binding": {
                "installation_root":"/synthetic/root", "profile":"/synthetic/root",
                "launch_id":uuid::Uuid::new_v4().to_string(), "expected_account_id":"a".repeat(64)
            }}).to_string()],
            scope: None,
            operation_id: None,
            idempotency_key: None,
            parent_operation_id: None,
            queue_wait_ms: None,
            lifecycle: None,
        };
        let (binding, identity) = recovery_request(&request)?;
        assert!(identity.is_none());
        assert_eq!(binding.expected_account_id, Some("a".repeat(64)));
        request.method = HOST_LOGIN_RECOVERY_METHOD.into();
        assert!(recovery_request(&request).is_err());
        let mut legacy: serde_json::Value = serde_json::from_str(&request.args[0])?;
        legacy["identity"] = serde_json::to_value(respire_protocol::HostAuthIdentity::Absent)?;
        request.args[0] = legacy.to_string();
        assert!(recovery_request(&request)?.1.is_some());
        request.method = HOST_LOGIN_RECOVERY_STATUS_METHOD.into();
        assert!(recovery_request(&request)?.1.is_some());
        Ok(())
    }
}
