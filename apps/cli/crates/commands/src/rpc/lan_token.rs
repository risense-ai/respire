//! Local-only management of the Runtime's one-time LAN credential.
use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::time::Duration;

use anyhow::{bail, Context, Result};

const NOT_RUNNING: &str = "Runtime is not running; start Runtime before managing the LAN token";

pub fn local_lan_token_source(root: &Path) -> Result<&'static str> {
    if let Some(token) = respire_client_host::env::var_os("RSRS_RPC_TOKEN") {
        anyhow::ensure!(token.to_str().is_some_and(|token|
            token.chars().take(32).count() == 32
                && !token.chars().any(|ch| ch.is_ascii_whitespace() || ch.is_control() || ch == ',')),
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
    for (path, directory) in [
        (root.join("runtime"), true),
        (root.join("runtime/lan_token.hash"), false),
    ] {
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error).context("cannot inspect local LAN token source"),
        };
        let redirected = metadata.file_type().is_symlink();
        #[cfg(windows)]
        let redirected = {
            use std::os::windows::fs::MetadataExt;
            redirected || metadata.file_attributes() & 0x400 != 0
        };
        anyhow::ensure!(!redirected && if directory { metadata.is_dir() } else { metadata.is_file() },
            "local LAN token source must use a regular directory and file, without symlinks/reparse points");
        if directory {
            continue;
        }
        anyhow::ensure!(metadata.len() <= 4096, "LAN token record is too large");
        let mut options = fs::File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        let file = options
            .open(&path)
            .context("cannot open LAN token record")?;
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
        file.take(4097).read_to_end(&mut bytes)?;
        anyhow::ensure!(bytes.len() <= 4096, "LAN token record is too large");
        let text = std::str::from_utf8(&bytes).context("invalid LAN token record")?;
        let (salt, digest) = text
            .strip_suffix('\n')
            .unwrap_or(text)
            .strip_prefix("v1:sha256:")
            .and_then(|record| record.split_once(':'))
            .context("invalid LAN token record")?;
        hex::decode_to_slice(salt, &mut [0; 16]).context("invalid LAN token salt")?;
        hex::decode_to_slice(digest, &mut [0; 32]).context("invalid LAN token digest")?;
    }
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
        Err(ureq::Error::Transport(_)) => bail!(NOT_RUNNING),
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
mod tests {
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
        let dir = tempfile::tempdir()?;
        let token = dir.path().join("token");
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
        let dir = tempfile::tempdir()?;
        let error = manage_lan_token_at("http://127.0.0.1:1", &dir.path().join("missing"), true)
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
        let dir = tempfile::tempdir()?;
        let token = dir.path().join("token");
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
            manage_lan_token_at("http://[::1]:15169", &dir.path().join("missing"), false)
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
        let dir = tempfile::tempdir()?;
        let runtime = dir.path().join("runtime");
        assert_eq!(local_lan_token_source(dir.path())?, "none");
        fs::create_dir(&runtime)?;
        assert_eq!(local_lan_token_source(dir.path())?, "none");
        let hash = runtime.join("lan_token.hash");
        fs::write(
            &hash,
            format!("v1:sha256:{}:{}\n", "ab".repeat(16), "cd".repeat(32)),
        )?;
        assert_eq!(local_lan_token_source(dir.path())?, "hash");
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
                local_lan_token_source(dir.path()).is_err(),
                "invalid token accepted"
            );
        }
        std::env::set_var("RSRS_RPC_TOKEN", "x".repeat(32));
        assert_eq!(local_lan_token_source(dir.path())?, "env");
        fs::write(&hash, "corrupt")?;
        assert_eq!(local_lan_token_source(dir.path())?, "env");
        assert!(has_persistent_lan_token(dir.path()).is_err());
        std::env::remove_var("RSRS_RPC_TOKEN");
        fs::remove_file(&hash)?;
        fs::create_dir(&hash)?;
        assert!(local_lan_token_source(dir.path()).is_err());
        fs::remove_dir(&hash)?;
        fs::remove_dir(&runtime)?;
        fs::write(&runtime, "not-a-directory")?;
        assert!(local_lan_token_source(dir.path()).is_err());
        Ok(())
    }

    #[test]
    fn local_source_rejects_invalid_hash_records() -> Result<()> {
        let _lock = crate::TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let _env = TokenEnv::new();
        let dir = tempfile::tempdir()?;
        fs::create_dir(dir.path().join("runtime"))?;
        let path = dir.path().join("runtime/lan_token.hash");
        for record in [
            String::new(),
            "malformed".to_owned(),
            "{}".to_owned(),
            "v1:sha256::".to_owned(),
            format!("v1:sha256:{}:{}", "ab".repeat(15), "cd".repeat(32)),
            format!("v1:sha256:{}:{}", "ab".repeat(16), "zz".repeat(32)),
            "x".repeat(4097),
        ] {
            fs::write(&path, record)?;
            assert!(local_lan_token_source(dir.path()).is_err());
            std::env::set_var("RSRS_RPC_TOKEN", "x".repeat(32));
            assert_eq!(local_lan_token_source(dir.path())?, "env");
            assert!(has_persistent_lan_token(dir.path()).is_err());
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
        let dir = tempfile::tempdir()?;
        let runtime = dir.path().join("runtime");
        fs::create_dir(&runtime)?;
        let target = dir.path().join("target");
        fs::create_dir(&target)?;
        let hash_target = target.join("hash");
        fs::write(&hash_target, "hash")?;
        let hash = runtime.join("lan_token.hash");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&hash_target, &hash)?;
        #[cfg(windows)]
        junction(&target, &hash)?;
        assert!(local_lan_token_source(dir.path()).is_err());
        #[cfg(unix)]
        fs::remove_file(&hash)?;
        #[cfg(windows)]
        fs::remove_dir(&hash)?;
        fs::remove_dir(&runtime)?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &runtime)?;
        #[cfg(windows)]
        junction(&target, &runtime)?;
        assert!(local_lan_token_source(dir.path()).is_err());
        #[cfg(unix)]
        fs::remove_file(&runtime)?;
        #[cfg(windows)]
        fs::remove_dir(&runtime)?;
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
}
