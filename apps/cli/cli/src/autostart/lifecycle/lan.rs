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
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    struct Environment(Vec<(&'static str, Option<std::ffi::OsString>)>);
    impl Environment {
        fn new() -> Self {
            let values = [
                "RSRS_RPC_PORT",
                "RSRS_RPC_TOKEN",
                "ONEMEMORY_RPC_TOKEN",
                "RESPIRE_RPC_TOKEN",
            ]
            .map(|key| (key, std::env::var_os(key)))
            .to_vec();
            for (key, _) in &values {
                std::env::remove_var(key);
            }
            Self(values)
        }
    }
    impl Drop for Environment {
        fn drop(&mut self) {
            for (key, value) in &self.0 {
                match value {
                    Some(value) => std::env::set_var(key, value),
                    None => std::env::remove_var(key),
                }
            }
        }
    }

    fn probe_with(health: Value) -> Result<Value> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        std::env::set_var("RSRS_RPC_PORT", listener.local_addr()?.port().to_string());
        let server = std::thread::spawn(move || -> Result<()> {
            // health() first opens a connection to check availability.
            let (check, _) = listener.accept()?;
            drop(check);
            let (mut stream, _) = listener.accept()?;
            stream.set_read_timeout(Some(Duration::from_secs(5)))?;
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.windows(4).any(|part| part == b"\r\n\r\n") {
                let read = stream.read(&mut buffer)?;
                anyhow::ensure!(read > 0, "incomplete health request");
                request.extend_from_slice(&buffer[..read]);
            }
            let body = health.to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )?;
            Ok(())
        });
        let result = status();
        server
            .join()
            .map_err(|_| anyhow::anyhow!("health server panicked"))??;
        result
    }

    #[test]
    fn status_reports_owned_foreign_and_stopped_lan_state() -> Result<()> {
        let _isolation = crate::host_ui::test_lock::Isolate::new()?;
        let _environment = Environment::new();
        crate::client_config::prepare_allow_lan(true)?.publish()?;
        let root = respire_client_host::paths::main_data_dir();
        let mut health = json!({"server":"respire","bin":"test","pid":1,"v":1,
            "installation_root":root,"lan_enabled":true,"lan_token_source":"hash"});
        let value = probe_with(health.clone())?;
        assert_eq!(value["lan_enabled"], true);
        assert_eq!(value["lan_configured"], true);
        assert_eq!(value["lan_token_source"], "hash");
        assert_eq!(value["runtime"]["lan_enabled"], true);
        assert_eq!(value["runtime"]["lan_token_source"], "hash");
        health["installation_root"] = json!(root.join("foreign"));
        let value = probe_with(health.clone())?;
        assert!(value["lan_enabled"].is_null());
        assert_eq!(value["lan_configured"], true);
        assert_eq!(value["lan_token_source"], "unknown");
        health["installation_root"] = json!(root);
        health
            .as_object_mut()
            .context("health is not an object")?
            .remove("lan_token_source");
        health
            .as_object_mut()
            .context("health is not an object")?
            .remove("lan_enabled");
        let value = probe_with(health)?;
        assert_eq!(value["runtime"]["lan_enabled"], false);
        assert_eq!(value["runtime"]["lan_token_source"], "none");
        let value = probe_with(json!({"server":"foreign"}))?;
        assert!(value["lan_enabled"].is_null());
        assert_eq!(value["lan_token_source"], "unknown");
        assert_eq!(value["runtime"]["state"], "unreachable_or_unverified");
        // probe_with closes its listener; the configured port is now stopped.
        let value = status()?;
        assert_eq!(value["runtime"]["running"], false);
        assert_eq!(value["lan_enabled"], false);
        assert_eq!(value["lan_configured"], true);
        assert_eq!(value["lan_token_source"], "none");
        Ok(())
    }

    #[test]
    fn stopped_status_reports_invalid_tokens_without_losing_state() -> Result<()> {
        let _isolation = crate::host_ui::test_lock::Isolate::new()?;
        let _environment = Environment::new();
        let listener = TcpListener::bind("127.0.0.1:0")?;
        std::env::set_var("RSRS_RPC_PORT", listener.local_addr()?.port().to_string());
        drop(listener);
        crate::client_config::prepare_allow_lan(true)?.publish()?;
        let root = respire_client_host::paths::main_data_dir();
        fs::create_dir_all(root.join("runtime"))?;
        fs::write(root.join("runtime/lan_token.hash"), "corrupt")?;
        for token in [None, Some("weak")] {
            if let Some(token) = token {
                std::env::set_var("RSRS_RPC_TOKEN", token);
            }
            let value = status()?;
            assert_eq!(value["runtime"]["running"], false);
            assert_eq!(value["lan_enabled"], false);
            assert_eq!(value["lan_configured"], true);
            assert_eq!(value["lan_token_source"], "invalid");
            assert!(lan_set(true).is_err());
            assert!(respire_client_host::config::allow_lan()?);
        }
        Ok(())
    }

    #[test]
    fn enable_without_token_preserves_absent_or_existing_config() -> Result<()> {
        let _isolation = crate::host_ui::test_lock::Isolate::new()?;
        let _environment = Environment::new();
        let listener = TcpListener::bind("127.0.0.1:0")?;
        std::env::set_var("RSRS_RPC_PORT", listener.local_addr()?.port().to_string());
        drop(listener);
        let path = respire_client_host::paths::client_config_path();
        let error = lan_set(true).err().context("LAN enabled without a token")?;
        assert!(error
            .to_string()
            .contains("cannot enable LAN serving without a configured LAN token"));
        assert!(!path.exists());
        let original = b"{ \"allow_lan\": false, \"keep\": true }\r\n";
        fs::write(&path, original)?;
        assert!(lan_set(true).is_err());
        assert_eq!(fs::read(&path)?, original);
        Ok(())
    }

    #[test]
    fn disable_with_invalid_token_restores_loopback_config() -> Result<()> {
        let _isolation = crate::host_ui::test_lock::Isolate::new()?;
        let _environment = Environment::new();
        let listener = TcpListener::bind("127.0.0.1:0")?;
        std::env::set_var("RSRS_RPC_PORT", listener.local_addr()?.port().to_string());
        drop(listener);
        let root = respire_client_host::paths::main_data_dir();
        let token_path = root.join("runtime/lan_token.hash");
        fs::create_dir_all(root.join("runtime"))?;
        for token in ["", "corrupt"] {
            crate::client_config::prepare_allow_lan(true)?.publish()?;
            fs::write(&token_path, token)?;
            lan_set(false)?;
            assert!(!respire_client_host::config::allow_lan()?);
            assert_eq!(fs::read_to_string(&token_path)?, token);
        }
        std::env::set_var("RSRS_RPC_TOKEN", "weak");
        crate::client_config::prepare_allow_lan(true)?.publish()?;
        lan_set(false)?;
        assert!(!respire_client_host::config::allow_lan()?);
        Ok(())
    }

    #[test]
    fn managed_enable_with_only_env_token_preserves_config() -> Result<()> {
        let _isolation = crate::host_ui::test_lock::Isolate::new()?;
        let _environment = Environment::new();
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        std::env::set_var("RSRS_RPC_PORT", port.to_string());
        drop(listener);
        std::env::set_var("RSRS_RPC_TOKEN", "x".repeat(32));
        let root = respire_client_host::paths::main_data_dir().canonicalize()?;
        let owner = "synthetic";
        let registration = crate::autostart::Registration {
            schema: 1,
            platform: crate::autostart::Platform::current()?,
            installation: root.clone(),
            executable: root.join("bin/rsrs"),
            user_home: root.clone(),
            owner: owner.to_owned(),
            id: crate::autostart::identity(&root, owner),
            enabled: true,
            manually_stopped: false,
            maintenance: false,
            environment: BTreeMap::from([("RSRS_RPC_PORT".to_owned(), port.to_string())]),
            artifact_hashes: BTreeMap::new(),
            digest: None,
        };
        let registration_path = crate::autostart::control_path(&root);
        fs::create_dir_all(
            registration_path
                .parent()
                .context("registration has no parent")?,
        )?;
        fs::write(registration_path, serde_json::to_vec(&registration)?)?;
        assert!(crate::autostart::managed_enabled()?);
        let path = respire_client_host::paths::client_config_path();
        let message = "managed autostart strips RSRS_RPC_TOKEN";
        assert!(lan_set(true)
            .err()
            .context("LAN enabled with only an env token")?
            .to_string()
            .contains(message));
        assert!(!path.exists());
        let original = b"{ \"allow_lan\": false, \"keep\": true }\r\n";
        fs::write(&path, original)?;
        assert!(lan_set(true)
            .err()
            .context("LAN enabled with only an env token")?
            .to_string()
            .contains(message));
        assert_eq!(fs::read(&path)?, original);
        Ok(())
    }
}
