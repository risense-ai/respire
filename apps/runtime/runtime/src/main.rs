//! Standalone `rsrs-runtime` binary: the loopback RPC host split out of the
//! CLI binary (runtime split WP-3, milestone M1 "two runnable binaries").
//!
//! The CLI or Client2 owns startup, supervision and shutdown through RPC.
//! This executable serves in the foreground and never launches another Runtime.

mod auth_control;
mod config_control;
mod host_control;
mod identity_control;
mod identity_write_control;
mod key_control;
mod maintenance_control;
mod metadata_control;
mod migration_control;
mod model_control;
mod profile_maintenance;
mod snapshot_authority;
mod space_control;
mod host_lock;
mod startup_control;
mod startup_identity;

use std::io::Write;
use std::process::ExitCode;

use anyhow::{Context, Result};

use respire_commands::host_hooks::{self, HostHooks};
use respire_commands::net_rpc;
use respire_commands::rpc_serve::{self, RuntimeFlags};
use respire_protocol::RuntimeIdentity;

#[cfg(not(feature = "e2e-loopback-mirror"))]
const VERSION: &str = env!("CARGO_PKG_VERSION");
#[cfg(feature = "e2e-loopback-mirror")]
const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "+e2e-loopback-mirror");

fn main() -> ExitCode {
    for name in [
        "RSRS_SUPER",
        "RSRS_SUPER_FILE",
        "RSRS_PASS",
        "RESPIRE_SUPER",
        "RESPIRE_SUPER_FILE",
        "RESPIRE_PASS",
        "ONEMEMORY_SUPER",
        "ONEMEMORY_SUPER_FILE",
        "ONEMEMORY_PASS",
    ] {
        std::env::remove_var(name);
    }
    // Remove the inherited secret before any worker or business code can spawn.
    match consume_boot_token().and_then(run) {
        Ok(code) => ExitCode::from(code.clamp(0, 255) as u8),
        Err(error) => {
            respire_logging::error(format_args!("rsrs-runtime failed"));
            eprintln!("rsrs-runtime: {error:#}");
            ExitCode::from(2)
        }
    }
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map(|location| location.to_string())
            .unwrap_or_else(|| "unknown".to_owned());
        respire_logging::log_panic(info.payload(), &location);
        previous(info);
    }));
}

fn consume_boot_token() -> Result<Option<String>> {
    let token = std::env::var_os("RSRS_RUNTIME_BOOT_TOKEN");
    std::env::remove_var("RSRS_RUNTIME_BOOT_TOKEN");
    token
        .map(|token| {
            token
                .into_string()
                .map_err(|_| anyhow::anyhow!("runtime boot token is not valid Unicode"))
        })
        .transpose()
}

struct Flags {
    json: bool,
    serve: bool,
    version: bool,
    foreground: bool,
    allow_lan: bool,
    host: String,
    port: Option<u16>,
    data_dir: Option<std::path::PathBuf>,
    supervised: bool,
}

impl Default for Flags {
    fn default() -> Self {
        Self {
            json: false,
            serve: false,
            version: false,
            foreground: false,
            allow_lan: false,
            host: "127.0.0.1".to_owned(),
            port: None,
            data_dir: None,
            supervised: false,
        }
    }
}

fn usage() -> &'static str {
    "Usage: rsrs-runtime serve [--allow-lan] [--host 127.0.0.1] [--port 15169] [--data-dir DIR] [--supervised] [--foreground]\n       rsrs-runtime --version\n"
}

#[cfg(any(windows, test))]
fn should_detach_console(
    foreground: bool,
    already_detached: bool,
    has_plugin_channel: bool,
    has_console: bool,
) -> bool {
    !foreground && !already_detached && !has_plugin_channel && has_console
}

fn run(boot_token: Option<String>) -> Result<i32> {
    if std::env::args().nth(1).as_deref() == Some("--host-soft-logout-internal") {
        anyhow::ensure!(boot_token.is_none() && std::env::args_os().count() == 2, "invalid native logout invocation");
        return native_soft_logout();
    }
    if std::env::args().nth(1).as_deref() == Some("--host-lock-internal") {
        anyhow::ensure!(
            boot_token.is_none() && std::env::args_os().count() == 2,
            "private host lock accepts no boot token or public runtime arguments"
        );
        return host_lock::run();
    }
    if std::env::args().nth(1).as_deref() == Some("--startup-control-internal") {
        anyhow::ensure!(
            boot_token.is_none() && std::env::args_os().count() == 2,
            "private startup control accepts no boot token or public runtime arguments"
        );
        return startup_control::run();
    }
    if std::env::args().nth(1).as_deref() == Some("--model-install-internal") {
        anyhow::ensure!(
            boot_token.is_none() && std::env::args_os().count() == 2,
            "private model install accepts no boot token or public runtime arguments"
        );
        return model_control::run_install();
    }
    if std::env::args().nth(1).as_deref() == Some("--model-control-internal") {
        anyhow::ensure!(
            boot_token.is_none() && std::env::args_os().count() == 2,
            "private model control accepts no boot token or public runtime arguments"
        );
        return model_control::run();
    }
    if std::env::args().nth(1).as_deref() == Some("--host-cold-keygen-internal") {
        anyhow::ensure!(
            boot_token.is_none() && std::env::args_os().count() == 2,
            "private cold keygen accepts no boot token or public runtime arguments"
        );
        return host_control::run_cold_keygen();
    }
    if std::env::args().nth(1).as_deref() == Some("--host-control-internal") {
        anyhow::ensure!(
            boot_token.is_none() && std::env::args_os().count() == 2,
            "private host control accepts no boot token or public runtime arguments"
        );
        return host_control::run();
    }
    if std::env::args().nth(1).as_deref() == Some("--backend-load-probe-internal") {
        anyhow::ensure!(
            boot_token.is_none() && std::env::args_os().count() == 2,
            "private backend probe accepts no boot token or public runtime arguments"
        );
        // Dispatch before flags, authorization, hooks, keyring, store or listener initialization.
        respire_commands::model_assets::run_backend_probe_helper()?;
        return Ok(0);
    }
    if std::env::args()
        .nth(1)
        .is_some_and(|arg| arg == "--core-worker-internal")
    {
        anyhow::ensure!(
            boot_token.is_none(),
            "core workers cannot consume runtime boot authorization"
        );
        return match respire_core_sdk::worker::run() {
            Ok(()) => Ok(0),
            Err(error) => {
                eprintln!("core worker: {error:#}");
                Ok(2)
            }
        };
    }
    let flags = match parse_flags(std::env::args().skip(1)) {
        Ok(flags) => flags,
        Err(error) => {
            eprintln!("{error:#}\n{}", usage());
            return Ok(2);
        }
    };

    anyhow::ensure!(
        !flags.version || (!flags.supervised && boot_token.is_none()),
        "boot authorization and --supervised are only valid when serving"
    );
    if flags.version {
        if flags.json {
            print_envelope("version", true, 0, None, None);
        } else {
            println!("rsrs-runtime {VERSION}");
        }
        return Ok(0);
    }
    apply_data_dir(&flags)?;
    if let Some(port) = flags.port {
        std::env::set_var("RSRS_RPC_PORT", port.to_string());
    }
    if let Err(error) = respire_app::service::validate_client_config() {
        if flags.json {
            print_envelope("configuration", false, 2, Some(&format!("{error:#}")), None);
            return Ok(2);
        }
        return Err(error).context("Runtime client configuration is invalid");
    }
    #[cfg(windows)]
    {
        let already_detached = std::env::var_os("RSRS_RUNTIME_DETACHED_CHILD").is_some();
        std::env::remove_var("RSRS_RUNTIME_DETACHED_CHILD");
        if should_detach_console(
            flags.foreground,
            already_detached,
            std::env::var_os("RSRS_HOST_PLUGIN_CHANNEL").is_some(),
            respire_spawn::has_console_window(),
        ) {
            if rpc_serve::probe_runtime_with_lan(flags.allow_lan)? {
                return Ok(0);
            }
            if flags.allow_lan {
                respire_commands::runtime_http::require_lan_token_configured()?;
            }
            let forward_args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
            respire_spawn::spawn_detached_self(
                &std::env::current_exe()?,
                &forward_args,
                boot_token.as_deref(),
            )?;
            return Ok(0);
        }
    }
    // Bare invocation serves in the foreground.
    serve_command(&flags, boot_token.as_deref())
}

fn parse_flags(args: impl Iterator<Item = String>) -> Result<Flags> {
    let mut flags = Flags::default();
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => flags.json = true,
            "serve" | "--runtime-internal" => flags.serve = true,
            "--version" => flags.version = true,
            "--foreground" => flags.foreground = true,
            "--supervised" => flags.supervised = true,
            "--allow-lan" => flags.allow_lan = true,
            "--host" => {
                flags.host = args.next().context("--host requires a value")?;
            }
            "--port" => {
                let value = args.next().context("--port requires a value")?;
                let port: u16 = value
                    .parse()
                    .context("--port requires a numeric port between 1 and 65535")?;
                anyhow::ensure!(
                    port > 0,
                    "--port requires a numeric port between 1 and 65535"
                );
                flags.port = Some(port);
            }
            "--data-dir" => {
                flags.data_dir = Some(args.next().context("--data-dir requires a value")?.into());
            }
            other => anyhow::bail!(
                "unsupported Runtime argument: {other}; use the CLI or Client2 for host operations"
            ),
        }
    }
    let requested = [flags.serve, flags.version]
        .into_iter()
        .filter(|requested| *requested)
        .count();
    anyhow::ensure!(requested <= 1, "combine at most one of serve and version");
    respire_commands::runtime_http::validate_host_policy(&flags.host, flags.allow_lan)?;
    Ok(flags)
}

#[cfg(test)]
mod frontend_route_tests {
    use super::parse_flags;
    fn parse(args: &[&str]) -> anyhow::Result<super::Flags> {
        parse_flags(args.iter().map(|arg| (*arg).to_owned()))
    }
    #[test]
    fn original_client2_host_commands_require_an_external_host() {
        for command in [
            "config",
            "logout",
            "grant",
            "account",
            "space",
            "migrate",
            "login",
            "keygen",
            "keys-export",
            "inject",
            "inject-status",
            "inject-remove",
            "classify-config",
            "model",
        ] {
            assert!(parse(&["--json", command]).is_err(), "{command}");
        }
        for args in [
            vec!["--host-rpc-stdio"],
            vec!["runtime", "install"],
            vec!["runtime", "enable"],
            vec!["runtime", "account-result", "original-operation"],
            vec!["model", "install-engines"],
        ] {
            assert!(parse(&args).is_err(), "{args:?}");
        }
    }
    #[test]
    fn runtime_flags_enforce_ipv4_lan_policy() -> anyhow::Result<()> {
        assert!(!parse(&["serve"])?.allow_lan);
        assert!(parse(&["serve", "--allow-lan"])?.allow_lan);
        assert!(parse(&["serve", "--host", "127.0.0.1", "--allow-lan"])?.allow_lan);
        assert_eq!(
            parse(&["serve", "--host", "127.0.0.2"])?.host,
            "127.0.0.2"
        );

        for args in [
            &["--host", "0.0.0.0"][..],
            &["--host", "::1"],
            &["--host", "192.168.1.10"],
            &["--allow-lan", "--host", "127.0.0.2"],
            &["--host", "127.0.0.2", "--allow-lan"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
        Ok(())
    }

    #[test]
    fn runtime_only_serves_in_the_foreground() -> anyhow::Result<()> {
        const CHILD: &str = "RSRS_RUNTIME_DATA_ROOT_TEST_CHILD";
        if let Some(root) = std::env::var_os(CHILD) {
            let root = std::path::PathBuf::from(root);
            let mut flags = parse(&[])?;
            std::fs::create_dir_all(&root)?;
            flags.data_dir = Some(root.clone());
            super::apply_data_dir(&flags)?;
            assert_eq!(respire_app::service::main_data_dir().canonicalize()?, root.canonicalize()?);
            assert!(root.is_dir());
            let selected = root.join("accounts").join("existing-profile");
            std::fs::create_dir_all(&selected)?;
            let config = serde_json::to_vec(&serde_json::json!({"data_dir": selected}))?;
            std::fs::write(root.join("client.json"), &config)?;
            super::apply_data_dir(&parse(&[])?)?;
            assert_eq!(respire_app::service::data_dir().canonicalize()?, selected.canonicalize()?);
            assert_eq!(std::fs::read(root.join("client.json"))?, config);
            return Ok(());
        }
        let directory = std::env::temp_dir().join(format!("runtime-data-root-{}", uuid::Uuid::new_v4()));
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", "frontend_route_tests::runtime_only_serves_in_the_foreground", "--nocapture"])
            .env(CHILD, directory.join("new-root"))
            .env_remove("RSRS_DEFAULT_DATA_DIR")
            .output()?;
        anyhow::ensure!(output.status.success(), "data root child failed: {} {}",
            String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        std::fs::remove_dir_all(&directory)?;
        assert!(!parse(&[])?.version);
        assert!(parse(&["serve"])?.serve);
        assert!(parse(&["serve", "--foreground"])?.foreground);
        assert!(!parse(&["serve"])?.foreground);
        assert!(super::should_detach_console(false, false, false, true));
        assert!(!super::should_detach_console(true, false, false, true));
        assert!(!super::should_detach_console(false, true, false, true));
        assert!(!super::should_detach_console(false, false, true, true));
        assert!(!super::should_detach_console(false, false, false, false));
        assert!(parse(&["--runtime-internal"])?.serve);
        assert_eq!(parse(&["serve", "--host", "127.0.0.1"])?.host, "127.0.0.1");
        assert_eq!(parse(&["serve", "--host", "localhost"])?.host, "localhost");
        assert_eq!(parse(&["serve", "--port", "15169"])?.port, Some(15169));
        assert!(parse(&["--version"])?.version);
        for args in [
            vec!["runtime", "start"],
            vec!["runtime", "stop"],
            vec!["runtime", "status"],
            vec!["--stop"],
            vec!["--status"],
            vec!["--runtime-background-internal"],
            vec!["--runtime-exit-observer-internal"],
            vec!["serve", "--port", "0"],
        ] {
            assert!(parse(&args).is_err(), "{args:?}");
        }
        Ok(())
    }
}

fn apply_data_dir(flags: &Flags) -> Result<()> {
    if let Some(dir) = &flags.data_dir {
        std::env::set_var("RSRS_DATA_DIR", dir);
    }
    #[cfg(windows)]
    normalize_configured_data_root()?;
    Ok(())
}

#[cfg(windows)]
fn normalize_configured_data_root() -> Result<()> {
    use std::path::{Component, Path, Prefix};
    let Some(configured) = std::env::var_os("RSRS_DATA_DIR").filter(|path| !path.is_empty()) else {
        return Ok(());
    };
    let path = std::path::absolute(Path::new(&configured))?;
    // Canonicalize the explicitly configured *root*, not individual Runtime
    // files. The credential/endpoint providers still protect every descendant.
    let resolved = respire_app::service::canonical_profile_path(&path)
        .context("cannot resolve the configured Runtime data root")?;
    let Some(Component::Prefix(prefix)) = resolved.components().next() else {
        return Ok(());
    };
    if matches!(prefix.kind(), Prefix::VerbatimDisk(_)) {
        let win32 = resolved
            .to_str()
            .and_then(|path| path.strip_prefix(r"\\?\"))
            .context("configured Runtime data root is not a local Unicode path")?;
        let win32 = Path::new(win32);
        anyhow::ensure!(
            respire_app::service::canonical_profile_path(win32).as_ref() == Some(&resolved),
            "configured Runtime data root changed during normalization"
        );
        std::env::set_var("RSRS_DATA_DIR", win32);
    }
    Ok(())
}

fn publish_identity() {
    let _ = rpc_serve::set_runtime_identity(RuntimeIdentity {
        runtime_version: VERSION.to_owned(),
    });
}

fn serve_command(flags: &Flags, boot_token: Option<&str>) -> Result<i32> {
    // Serving errors must survive detached stderr without persisting request data.
    let log_path = respire_app::service::main_data_dir()
        .join("logs")
        .join("runtime.log");
    let _ = respire_logging::init(respire_logging::LoggingConfig::new(log_path));
    install_panic_hook();
    respire_commands::model_assets::enable_backend_probe_host(
        respire_commands::model_assets::BackendProbeHost::Serving,
    );
    startup_identity::authorize(
        flags.supervised,
        boot_token,
        flags.port.unwrap_or_else(net_rpc::rpc_port),
    )?;
    let installed = host_hooks::install(HostHooks {
        capture_run: Some(respire_commands::runtime_executor::capture_run),
        mcp_http_response: Some(respire_commands::runtime_mcp::http_response),
        managed_id: Some(startup_identity::managed_id),
        verify_managed_boot: Some(startup_identity::verify_managed_boot),
        verify_core_config_maintenance: Some(startup_identity::verify_core_config_maintenance),
        ..HostHooks::default()
    });
    anyhow::ensure!(installed, "Runtime executor hooks were installed twice");
    anyhow::ensure!(
        respire_commands::rpc_worker::install_recall_stats_enqueue(
            rpc_serve::enqueue_recall_stats_local,
        ),
        "Runtime recall statistics hook was installed twice"
    );
    publish_identity();
    if !flags.json {
        println!(
            "runtime=starting host={host} port={port}",
            host = flags.host,
            port = flags
                .port
                .map(|port| port.to_string())
                .unwrap_or_else(|| "default".to_owned())
        );
    }
    rpc_serve::serve(RuntimeFlags {
        port: flags.port,
        host: flags.host.clone(),
        allow_lan: flags.allow_lan,
        status: false,
        stop: false,
    })
    .map_err(|error| {
        if flags.json {
            print_envelope("start", false, 1, Some(&format!("{error:#}")), None);
        }
        error
    })?;
    Ok(0)
}

/// One-line envelope aligned with the CLI `rpc::` reply shape
/// (`{"v":1,"id":"start","ok":true,"exit":0,...}`).
fn print_envelope(id: &str, ok: bool, exit: i32, error: Option<&str>, result: Option<&str>) {
    let mut body = serde_json::json!({
        "v": respire_commands::rpc_worker::PROTOCOL_V,
        "id": id,
        "status": if ok { "ok" } else { "fail" },
        "ok": ok,
        "exit": exit,
        "bin": VERSION,
    });
    if let Some(error) = error {
        body["error"] = serde_json::json!(error);
        body["errors"] = serde_json::json!([error]);
    }
    if let Some(result) = result {
        body["result"] = serde_json::json!(result);
        body["summary"] = serde_json::json!({"result": result, "running": result == "started" || result == "already_running"});
    }
    let stdout = std::io::stdout();
    let mut handle = stdout.lock();
    let _ = writeln!(handle, "{body}");
    let _ = handle.flush();
}

/// Native owner client. It emits only the acknowledged result; no reusable proof leaves this process.
fn native_soft_logout() -> Result<i32> {
    use std::{io::Read, path::Path, time::{Duration, SystemTime, UNIX_EPOCH}};
    use sha2::{Digest, Sha256};
    use respire_commands::rpc_worker;
    #[cfg(windows)]
    normalize_configured_data_root()?;
    let mut input = String::new();
    std::io::stdin().take(37).read_to_string(&mut input)?;
    let id = uuid::Uuid::parse_str(&input)?;
    anyhow::ensure!(input == id.to_string(), "invalid native operation UUID");
    let port = net_rpc::rpc_port();
    let base = format!("http://127.0.0.1:{port}");
    let health = net_rpc::health()?;
    let instance = uuid::Uuid::parse_str(&health.instance_id)?;
    let profile = respire_app::service::data_dir().canonicalize()?;
    let read_endpoint = || startup_identity::read_private_file(&rpc_worker::endpoint_path())?
        .context("missing private endpoint");
    let published = read_endpoint()?;
    let endpoint: serde_json::Value = serde_json::from_slice(&published)?;
    anyhow::ensure!(health.store_ready && health.generation > 0 && health.url == base
        && Path::new(&health.installation_root).canonicalize()? == respire_app::service::main_data_dir().canonicalize()?
        && Path::new(&health.data_dir).canonicalize()? == profile && endpoint["pid"] == health.pid
        && endpoint["instance_id"] == health.instance_id && endpoint["process_start_id"] == health.process_start_id
        && net_rpc::pid_listening_on(port)? == Some(health.pid) && net_rpc::instance_is_running(&health)?,
        "local serving owner changed");
    let session = startup_identity::read_private_file(&profile.join("session.json"))?.context("missing session")?;
    let revision = Sha256::digest(&session);
    let owner = respire_spawn::owner_credential::read_owner_credential(&rpc_worker::runtime_dir(), &health.instance_id)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis().try_into()?;
    let proof = respire_spawn::owner_credential::proof::issue_soft_logout(owner.as_bytes(), id.as_bytes(),
        instance.as_bytes(), health.generation, revision.as_ref(), now).context("logout proof unavailable")?;
    anyhow::ensure!(read_endpoint()? == published, "endpoint changed");
    let agent = ureq::AgentBuilder::new().try_proxy_from_env(false).redirects(0).timeout(Duration::from_secs(35)).build();
    let response = agent.post(&format!("{base}/v1/host/transactions/logout"))
        .set("x-respire-operation-id", &id.to_string()).set("x-respire-session-revision", &format!("{revision:x}"))
        .set("x-respire-host-proof", proof.as_str()).call().map_err(|_| anyhow::anyhow!("logout unconfirmed"))?;
    let reply: serde_json::Value = serde_json::from_reader(response.into_reader().take(1024))?;
    anyhow::ensure!(reply == serde_json::json!({"status":"completed"}), "logout unconfirmed");
    serde_json::to_writer(std::io::stdout().lock(), &reply)?;
    Ok(0)
}
