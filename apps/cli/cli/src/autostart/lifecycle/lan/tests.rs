use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;

struct Environment(Vec<(&'static str, Option<std::ffi::OsString>)>);
impl Environment {
    fn new() -> Result<Self> {
        let root = respire_client_host::paths::main_data_dir().canonicalize()?;
        let values = [
            "RSRS_DATA_DIR",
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
        std::env::set_var("RSRS_DATA_DIR", root);
        Ok(Self(values))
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
    let _environment = Environment::new()?;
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
    let _environment = Environment::new()?;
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
    let _environment = Environment::new()?;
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
    let _environment = Environment::new()?;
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
    let _environment = Environment::new()?;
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
