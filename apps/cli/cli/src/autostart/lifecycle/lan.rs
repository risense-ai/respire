//! Local LAN configuration and one-time credential commands.
use super::*;
use crate::autostart::{LanCommand, LanTokenCommand};
use crate::output::{Item, ResultEnvelope, Status};

pub(super) fn execute(command: &LanCommand) -> Result<()> {
    match command {
        LanCommand::Status => lan_status(),
        LanCommand::Enable => lan_set(true),
        LanCommand::Disable => lan_set(false),
        LanCommand::Token {
            command: LanTokenCommand::Reset,
        } => lan_token_reset(),
        LanCommand::Token {
            command: LanTokenCommand::Revoke,
        } => lan_token_revoke(),
    }
}

fn lan_status() -> Result<()> {
    let value = status()?;
    let summary = json!({
        "lan_enabled": value["lan_enabled"],
        "lan_configured": value["lan_configured"],
        "lan_token_source": value["lan_token_source"],
        "runtime_running": value["runtime"]["running"],
    });
    let items = [
        "lan_enabled",
        "lan_configured",
        "lan_token_source",
        "runtime_running",
    ]
    .into_iter()
    .map(|key| {
        Item::new(
            key,
            Status::Ok,
            summary[key]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| summary[key].to_string()),
        )
    })
    .collect();
    crate::emit_result(ResultEnvelope::new(
        "runtime.lan.status",
        Status::Ok,
        summary,
        items,
    ))
}

fn lan_set(enable: bool) -> Result<()> {
    crate::runtime_policy::require_host("LAN serving configuration")?;
    let takeover = crate::runtime_policy::takeover_lock()?;
    let root = respire_client_host::paths::main_data_dir();
    let health = crate::rpc::probe_runtime()?;
    let owned = health.as_ref().filter(|health| {
        !health.installation_root.is_empty()
            && crate::mcp::same_path(Path::new(&health.installation_root), &root)
    });
    let mut source = match owned {
        Some(health) => health
            .lan_token_source
            .as_deref()
            .unwrap_or("none")
            .to_owned(),
        None if enable => crate::net_rpc::local_lan_token_source(&root)?.to_owned(),
        None => crate::net_rpc::local_lan_token_source(&root)
            .unwrap_or("invalid")
            .to_owned(),
    };
    if enable {
        if owned.is_none() && crate::autostart::managed_enabled()? {
            anyhow::ensure!(crate::net_rpc::has_persistent_lan_token(&root)?,
                "managed autostart strips RSRS_RPC_TOKEN; configure a persistent LAN token with 'rsrs runtime lan token reset' while Runtime is running");
        }
        anyhow::ensure!(matches!(source.as_str(), "env" | "hash"),
            "cannot enable LAN serving without a configured LAN token; run 'rsrs runtime lan token reset' or set RSRS_RPC_TOKEN first");
    }
    let previous_runtime_enabled = owned.map(|health| health.lan_enabled);
    let edit = crate::client_config::prepare_allow_lan(enable)?;
    let changed = edit.previous_enabled() != enable;
    let needs_restart = owned.is_some_and(|health| health.lan_enabled != enable);
    let mut restarted = false;
    let mut enabled = owned.is_some_and(|health| health.lan_enabled);
    let result = (|| -> Result<()> {
        if changed {
            edit.publish()?;
        }
        if needs_restart {
            restarted = true;
            crate::rpc::restart_runtime_locked(&takeover, Duration::from_secs(10))?;
            let health = crate::net_rpc::health()?;
            anyhow::ensure!(
                health.lan_enabled == enable,
                "Runtime did not apply the LAN setting"
            );
            enabled = health.lan_enabled;
            source = health.lan_token_source.unwrap_or_else(|| "none".to_owned());
        }
        Ok(())
    })();
    if let Err(error) = result {
        let mut failures = Vec::new();
        if let Some(previous) = previous_runtime_enabled.filter(|_| restarted) {
            let rollback = (|| -> Result<()> {
                let restore = match crate::rpc::probe_runtime()? {
                    None => true,
                    Some(health) => !health.installation_root.is_empty()
                        && crate::mcp::same_path(Path::new(&health.installation_root), &root)
                        && (health.lan_enabled != previous
                            || crate::autostart::background_paused()),
                };
                if restore {
                    edit.rollback()?;
                    let runtime_edit = crate::client_config::prepare_allow_lan(previous)?;
                    let result = (|| -> Result<()> {
                        if runtime_edit.previous_enabled() != previous {
                            runtime_edit.publish()?;
                        }
                        crate::rpc::restart_runtime_locked(&takeover, Duration::from_secs(10))?;
                        anyhow::ensure!(
                            crate::net_rpc::health()?.lan_enabled == previous,
                            "Runtime did not restore the previous LAN setting"
                        );
                        Ok(())
                    })();
                    if let Err(rollback) = runtime_edit.rollback() {
                        return Err(match result {
                            Err(error) => error.context(format!("temporary config rollback failed: {rollback:#}")),
                            Ok(()) => rollback,
                        });
                    }
                    result?;
                }
                Ok(())
            })();
            if let Err(rollback) = rollback {
                failures.push(format!("Runtime rollback failed: {rollback:#}"));
            }
        }
        if let Err(rollback) = edit.rollback() {
            failures.push(format!("config rollback failed: {rollback:#}"));
        }
        if !failures.is_empty() {
            return Err(error.context(failures.join("; ")));
        }
        return Err(error);
    }
    super::emit(
        if enable {
            "runtime.lan.enable"
        } else {
            "runtime.lan.disable"
        },
        json!({"lan_enabled":enabled,"lan_configured":enable,"lan_token_source":source,"restarted":restarted}),
    )
}

fn lan_token_reset() -> Result<()> {
    let token = crate::net_rpc::reset_lan_token()?;
    let mut result = ResultEnvelope::new(
        "runtime.lan.token.reset",
        Status::Ok,
        json!({"token":token,"lan_token_source":"hash","displayed_once":true}),
        vec![
            Item::new("lan token", Status::Ok, token),
            Item::new("lan_token_source", Status::Ok, "hash"),
        ],
    );
    result
        .actions
        .push("Copy this token now; it will not be shown again.".into());
    crate::emit_result(result)
}

fn lan_token_revoke() -> Result<()> {
    let configured = respire_client_host::config::allow_lan()?;
    crate::net_rpc::revoke_lan_token()?;
    let mut result = ResultEnvelope::new(
        "runtime.lan.token.revoke",
        Status::Ok,
        json!({"revoked":true,"lan_token_source":"none"}),
        vec![Item::new("lan token", Status::Ok, "revoked")],
    );
    if configured {
        result
            .actions
            .push("LAN serving is still configured; disable LAN or reset a new token.".into());
    }
    crate::emit_result(result)
}

#[cfg(test)]
mod tests;
