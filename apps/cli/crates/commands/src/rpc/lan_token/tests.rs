use super::*;
use std::io::{Read, Write};
use std::net::TcpListener;

struct TokenEnv(Vec<(&'static str, Option<std::ffi::OsString>)>);
impl TokenEnv {
    fn new() -> Self {
        let values = ["RSRS_RPC_TOKEN", "ONEMEMORY_RPC_TOKEN", "RESPIRE_RPC_TOKEN"]
            .map(|key| (key, std::env::var_os(key)))
            .to_vec();
        for (key, _) in &values {
            std::env::remove_var(key);
        }
        Self(values)
    }
}
impl Drop for TokenEnv {
    fn drop(&mut self) {
        for (key, value) in &self.0 {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

fn request(
    reset: bool,
    status: u16,
    body: &str,
    extra: &str,
) -> Result<(Result<Option<String>>, String)> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let token = dir.as_path().join("token");
    fs::write(&token, "local-management-token")?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}", listener.local_addr()?);
    let reply = format!("HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}", body.len());
    let server = std::thread::spawn(move || -> Result<String> {
        let (mut stream, _) = listener.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut bytes = Vec::new();
        let mut block = [0; 1024];
        loop {
            let count = stream.read(&mut block)?;
            anyhow::ensure!(count > 0, "request ended before headers");
            bytes.extend_from_slice(&block[..count]);
            if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
                let headers = String::from_utf8(bytes[..end].to_vec())?;
                let length = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")?
                            .trim()
                            .parse::<usize>()
                            .ok()
                    })
                    .unwrap_or(0);
                if bytes.len() >= end + 4 + length {
                    break;
                }
            }
        }
        stream.write_all(reply.as_bytes())?;
        Ok(String::from_utf8(bytes)?)
    });
    let outcome = manage_lan_token_at(&base, &token, reset);
    let received = server
        .join()
        .map_err(|_| anyhow::anyhow!("mock server panicked"))??;
    Ok((outcome, received))
}

#[test]
fn reset_and_revoke_use_only_local_bearer_without_browser_headers() -> Result<()> {
    let _lock = crate::TEST_ENV_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let _env = TokenEnv::new();
    std::env::set_var("RSRS_RPC_TOKEN", "environment-token");
    let (result, wire) = request(true, 200, r#"{"token":"one-time-token"}"#, "")?;
    assert_eq!(result?, Some("one-time-token".into()));
    let lower = wire.to_ascii_lowercase();
    assert!(wire.starts_with("POST /api/runtime/lan-token/reset HTTP/1.1"));
    assert!(lower.contains("authorization: bearer local-management-token\r\n"));
    assert!(lower.contains("content-type: application/json\r\n"));
    assert!(wire.ends_with("\r\n\r\n{}"));
    assert!(
        !lower.contains("origin:")
            && !lower.contains("cookie:")
            && !lower.contains("environment-token")
    );
    for status in [204, 202] {
        let (result, wire) = request(false, status, "", "")?;
        assert_eq!(result?, None);
        assert!(wire.starts_with("DELETE /api/runtime/lan-token HTTP/1.1"));
        assert!(wire
            .to_ascii_lowercase()
            .contains("authorization: bearer local-management-token\r\n"));
        assert!(wire.ends_with("\r\n\r\n"));
    }
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let error = manage_lan_token_at("http://127.0.0.1:1", &dir.as_path().join("missing"), true)
        .err()
        .context("missing local token accepted")?;
    assert_eq!(
        error.to_string(),
        "local runtime/token file is unavailable; start Runtime first"
    );
    Ok(())
}

#[test]
fn response_errors_and_redirects_do_not_leak_tokens() -> Result<()> {
    for (status, message) in [
        (409, "LAN token is managed by RSRS_RPC_TOKEN; unset RSRS_RPC_TOKEN to manage a stored token"),
        (401, "LAN token management rejected (HTTP 401): local runtime/token authentication failed"),
        (403, "LAN token management rejected (HTTP 403): loopback request without browser headers required"),
        (404, "Runtime does not support LAN token management; upgrade Runtime"),
    ] {
        let (result, _) = request(true, status, "secret-response-token", "")?;
        assert_eq!(result.err().context("error response accepted")?.to_string(), message);
    }
    for body in [
        "invalid secret-response-token",
        "{}",
        r#"{"token":""}"#,
        r#"{"token":7}"#,
    ] {
        let (result, _) = request(true, 200, body, "")?;
        let error = result.err().context("invalid token response accepted")?;
        assert!(!format!("{error:#}").contains("secret-response-token"));
    }
    let redirect = TcpListener::bind("127.0.0.1:0")?;
    redirect.set_nonblocking(true)?;
    let (result, _) = request(
        true,
        302,
        "",
        &format!("Location: http://{}/stolen\r\n", redirect.local_addr()?),
    )?;
    assert!(result.is_err());
    assert_eq!(
        redirect
            .accept()
            .err()
            .context("redirect was followed")?
            .kind(),
        std::io::ErrorKind::WouldBlock
    );
    Ok(())
}

#[test]
fn rejects_nonliteral_nonloopback_or_decorated_urls() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let token = dir.as_path().join("token");
    fs::write(&token, "local-management-token")?;
    for base in [
        "https://127.0.0.1",
        "http://localhost",
        "http://127.1",
        "http://192.0.2.1",
        "http://0.0.0.0",
        "http://[::]",
        "http://user@127.0.0.1",
        "http://127.0.0.1/path",
        "http://127.0.0.1?query",
        "http://127.0.0.1#fragment",
    ] {
        let error = manage_lan_token_at(base, &token, true)
            .err()
            .context("unsafe base accepted")?;
        assert!(
            error.to_string().contains("literal loopback HTTP"),
            "{base}"
        );
    }
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    drop(listener);
    assert_eq!(
        manage_lan_token_at(&format!("http://{address}"), &token, true)
            .err()
            .context("closed listener accepted")?
            .to_string(),
        NOT_RUNNING
    );
    // An IPv6 literal passes URL validation before the missing-token check.
    assert!(
        manage_lan_token_at("http://[::1]:15169", &dir.as_path().join("missing"), false)
            .err()
            .context("missing token accepted")?
            .to_string()
            .contains("local runtime/token")
    );
    Ok(())
}

#[test]
fn local_source_inspects_files_and_environment() -> Result<()> {
    let _lock = crate::TEST_ENV_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let _env = TokenEnv::new();
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let runtime = dir.as_path().join("runtime");
    assert_eq!(local_lan_token_source(dir.as_path())?, "none");
    fs::create_dir(&runtime)?;
    assert_eq!(local_lan_token_source(dir.as_path())?, "none");
    let hash = runtime.join("lan_token.hash");
    fs::write(
        &hash,
        format!("v1:sha256:{}:{}\n", "ab".repeat(16), "cd".repeat(32)),
    )?;
    assert_eq!(local_lan_token_source(dir.as_path())?, "hash");
    for token in [
        "",
        "weak",
        "1234567890123456789012345678901",
        "123456789012345678901234567890123,",
        "123456789012345678901234567890123 ",
        "123456789012345678901234567890123\n",
        "123456789012345678901234567890123\u{7f}",
    ] {
        std::env::set_var("RSRS_RPC_TOKEN", token);
        assert!(
            local_lan_token_source(dir.as_path()).is_err(),
            "invalid token accepted"
        );
    }
    std::env::set_var("RSRS_RPC_TOKEN", "x".repeat(32));
    assert_eq!(local_lan_token_source(dir.as_path())?, "env");
    fs::write(&hash, "corrupt")?;
    assert_eq!(local_lan_token_source(dir.as_path())?, "env");
    assert!(has_persistent_lan_token(dir.as_path()).is_err());
    std::env::remove_var("RSRS_RPC_TOKEN");
    fs::remove_file(&hash)?;
    fs::create_dir(&hash)?;
    assert!(local_lan_token_source(dir.as_path()).is_err());
    fs::remove_dir(&hash)?;
    fs::remove_dir(&runtime)?;
    fs::write(&runtime, "not-a-directory")?;
    assert!(local_lan_token_source(dir.as_path()).is_err());
    Ok(())
}

#[test]
fn local_source_rejects_invalid_hash_records() -> Result<()> {
    let _lock = crate::TEST_ENV_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let _env = TokenEnv::new();
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    fs::create_dir(dir.as_path().join("runtime"))?;
    let path = dir.as_path().join("runtime/lan_token.hash");
    for record in [
        String::new(),
        "malformed".to_owned(),
        "{}".to_owned(),
        "v1:sha256::".to_owned(),
        format!("v1:sha256:{}:{}", "ab".repeat(15), "cd".repeat(32)),
        format!("v1:sha256:{}:{}", "ab".repeat(16), "zz".repeat(32)),
        "x".repeat(513),
    ] {
        fs::write(&path, record)?;
        assert!(local_lan_token_source(dir.as_path()).is_err());
        std::env::set_var("RSRS_RPC_TOKEN", "x".repeat(32));
        assert_eq!(local_lan_token_source(dir.as_path())?, "env");
        assert!(has_persistent_lan_token(dir.as_path()).is_err());
        std::env::remove_var("RSRS_RPC_TOKEN");
    }
    Ok(())
}

#[test]
fn local_source_rejects_symlinks() -> Result<()> {
    let _lock = crate::TEST_ENV_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let _env = TokenEnv::new();
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let runtime = dir.as_path().join("runtime");
    fs::create_dir(&runtime)?;
    let target = dir.as_path().join("target");
    fs::create_dir(&target)?;
    let hash_target = target.join("hash");
    fs::write(&hash_target, "hash")?;
    let hash = runtime.join("lan_token.hash");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&hash_target, &hash)?;
    #[cfg(windows)]
    junction(&target, &hash)?;
    assert!(local_lan_token_source(dir.as_path()).is_err());
    #[cfg(unix)]
    fs::remove_file(&hash)?;
    #[cfg(windows)]
    fs::remove_dir(&hash)?;
    fs::remove_dir(&runtime)?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &runtime)?;
    #[cfg(windows)]
    junction(&target, &runtime)?;
    assert!(local_lan_token_source(dir.as_path()).is_err());
    #[cfg(unix)]
    fs::remove_file(&runtime)?;
    #[cfg(windows)]
    fs::remove_dir(&runtime)?;
    Ok(())
}

#[test]
fn local_source_accepts_non_ascii_control_character() -> Result<()> {
    let _lock = crate::TEST_ENV_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let _env = TokenEnv::new();
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    std::env::set_var("RSRS_RPC_TOKEN", format!("{}\u{0085}", "a".repeat(31)));
    assert_eq!(local_lan_token_source(&root)?, "env");
    Ok(())
}

#[test]
fn local_source_rejects_linked_ancestor() -> Result<()> {
    let _lock = crate::TEST_ENV_LOCK
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let _env = TokenEnv::new();
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let real = root.join("real");
    let alias = root.join("alias");
    fs::create_dir_all(real.join("install/runtime"))?;
    fs::write(
        real.join("install/runtime/lan_token.hash"),
        format!("v1:sha256:{}:{}\n", "ab".repeat(16), "cd".repeat(32)),
    )?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real, &alias)?;
    #[cfg(windows)]
    junction(&real, &alias)?;
    let result = (|| -> Result<()> {
        assert!(has_persistent_lan_token(&alias.join("install")).is_err());
        assert!(local_lan_token_source(&alias.join("install")).is_err());
        Ok(())
    })();
    #[cfg(unix)]
    fs::remove_file(&alias)?;
    #[cfg(windows)]
    fs::remove_dir(&alias)?;
    result
}

#[test]
fn interrupted_request_reports_unconfirmed_outcome_without_token() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let token = root.join("token");
    fs::write(&token, "local-management-token")?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}", listener.local_addr()?);
    let server = std::thread::spawn(move || -> Result<()> {
        let (mut stream, _) = listener.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut bytes = Vec::new();
        let mut block = [0; 1024];
        while !bytes.windows(4).any(|part| part == b"\r\n\r\n") {
            let count = stream.read(&mut block)?;
            anyhow::ensure!(count > 0, "request ended before headers");
            bytes.extend_from_slice(&block[..count]);
        }
        Ok(())
    });
    let outcome = manage_lan_token_at(&base, &token, true);
    server.join().map_err(|_| anyhow::anyhow!("server panicked"))??;
    let error = outcome.err().context("interrupted request succeeded")?;
    let message = format!("{error:#}");
    assert!(message.contains("timed out or was interrupted"));
    assert!(message.contains("the change may have been applied"));
    assert!(!message.contains(NOT_RUNNING));
    assert!(!message.contains("local-management-token"));
    Ok(())
}

#[test]
fn oversized_record_reports_size_limit() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    fs::create_dir(root.join("runtime"))?;
    fs::write(root.join("runtime/lan_token.hash"), "x".repeat(513))?;
    let error = has_persistent_lan_token(&root)
        .err().context("oversized record accepted")?;
    assert_eq!(error.to_string(), "LAN token record is too large");
    Ok(())
}

#[cfg(windows)]
fn junction(target: &Path, link: &Path) -> Result<()> {
    use std::os::windows::process::CommandExt;
    let output = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .creation_flags(0x08000000)
        .output()?;
    anyhow::ensure!(output.status.success(), "cannot create junction fixture");
    Ok(())
}
