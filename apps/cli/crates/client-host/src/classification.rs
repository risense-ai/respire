//! Host provider settings in the existing rsrs/classify:* credential namespace.
//! No account credentials or arbitrary service/label access are exposed.

use anyhow::{anyhow, Result};

const SERVICE: &str = "rsrs";

#[derive(Clone, Copy)]
enum Backend {
    #[cfg(any(not(target_os = "linux"), test))]
    Native,
    #[cfg(all(target_os = "linux", not(test)))]
    SecretService,
    #[cfg(all(target_os = "linux", not(test)))]
    Kernel,
}

impl Backend {
    fn name(self) -> &'static str {
        match self {
            #[cfg(any(not(target_os = "linux"), test))]
            Self::Native => "native",
            #[cfg(all(target_os = "linux", not(test)))]
            Self::SecretService => "secret_service",
            #[cfg(all(target_os = "linux", not(test)))]
            Self::Kernel => "kernel",
        }
    }
}

fn backends() -> &'static [Backend] {
    #[cfg(all(target_os = "linux", not(test)))]
    {
        &[Backend::SecretService, Backend::Kernel]
    }
    #[cfg(any(not(target_os = "linux"), test))]
    {
        &[Backend::Native]
    }
}

fn credential_entry(label: &str, backend: Backend) -> std::result::Result<keyring::Entry, keyring::Error> {
    #[cfg(test)]
    {
        let (expected, entry) = tests::ENTRY.take().expect("classification ENTRY hook was not primed");
        assert_eq!(label, expected, "classification requested the wrong label");
        let _ = backend;
        Ok(entry)
    }
    #[cfg(not(test))]
    match backend {
        #[cfg(any(not(target_os = "linux"), test))]
        Backend::Native => keyring::Entry::new(SERVICE, label),
        #[cfg(all(target_os = "linux", not(test)))]
        Backend::SecretService => keyring::secret_service::default_credential_builder()
            .build(None, SERVICE, label)
            .map(keyring::Entry::new_with_credential),
        #[cfg(all(target_os = "linux", not(test)))]
        Backend::Kernel => keyring::keyutils::default_credential_builder()
            .build(None, SERVICE, label)
            .map(keyring::Entry::new_with_credential),
    }
}

fn credential_error(operation: &str, backend: Backend, error: keyring::Error) -> anyhow::Error {
    let category = match error {
        keyring::Error::NoEntry => "missing",
        keyring::Error::NoStorageAccess(_) => "access_denied",
        keyring::Error::PlatformFailure(_) => "platform_failure",
        keyring::Error::Ambiguous(_) => "ambiguous",
        keyring::Error::BadEncoding(_) => "bad_encoding",
        keyring::Error::Invalid(_, _) => "invalid",
        _ => "unavailable",
    };
    anyhow!("classification credential {operation} failed ({}, {category})", backend.name())
}

enum LookupError {
    Unavailable(anyhow::Error),
    Structural(anyhow::Error),
}

// Only absence or unreachable backend permits checking the next backend; structural errors fail closed.
fn find_credential(label: &str) -> std::result::Result<Option<(Backend, String)>, LookupError> {
    let mut last_error: Option<anyhow::Error> = None;
    let mut any_reachable = false;
    for &backend in backends() {
        let entry = match credential_entry(label, backend) {
            Ok(entry) => entry,
            Err(keyring::Error::NoEntry) => { any_reachable = true; continue; }
            Err(error @ (keyring::Error::Ambiguous(_) | keyring::Error::BadEncoding(_) | keyring::Error::Invalid(_, _))) => {
                return Err(LookupError::Structural(credential_error("initialization", backend, error)));
            }
            Err(error) => {
                last_error.get_or_insert_with(|| credential_error("initialization", backend, error));
                continue;
            }
        };
        match entry.get_password() {
            Ok(value) => return Ok(Some((backend, value))),
            Err(keyring::Error::NoEntry) => { any_reachable = true; continue; }
            Err(error @ (keyring::Error::Ambiguous(_) | keyring::Error::BadEncoding(_) | keyring::Error::Invalid(_, _))) => {
                return Err(LookupError::Structural(credential_error("read", backend, error)));
            }
            Err(error) => {
                last_error.get_or_insert_with(|| credential_error("read", backend, error));
            }
        }
    }
    if !any_reachable {
        if let Some(error) = last_error {
            return Err(LookupError::Unavailable(error));
        }
    }
    Ok(None)
}

fn read_label_lookup(label: &str) -> std::result::Result<Option<String>, LookupError> {
    match find_credential(label)? {
        Some((backend, value)) => {
            if value.is_empty() {
                return Err(LookupError::Structural(anyhow!(
                    "classification credential is empty ({})",
                    backend.name()
                )));
            }
            Ok(Some(value))
        }
        None => Ok(None),
    }
}

fn read_label(label: &str) -> Result<Option<String>> {
    match read_label_lookup(label) {
        Ok(value) => Ok(value),
        Err(LookupError::Unavailable(error) | LookupError::Structural(error)) => Err(error),
    }
}

fn save_label(label: &str, value: &str) -> Result<()> {
    let backend = match find_credential(label) {
        Ok(Some((backend, _))) => backend,
        Ok(None) | Err(LookupError::Unavailable(_)) => backends().iter().copied()
            .find(|candidate| crate::host_credentials::probe_backend_available(candidate.name()))
            .or_else(|| backends().first().copied())
            .ok_or_else(|| anyhow!("no classification credential backend configured"))?,
        Err(LookupError::Structural(error)) => return Err(error),
    };
    let entry = credential_entry(label, backend)
        .map_err(|error| credential_error("initialization", backend, error))?;
    entry.set_password(value)
        .map_err(|error| credential_error("write", backend, error))?;
    let stored = entry.get_password()
        .map_err(|error| credential_error("readback", backend, error))?;
    anyhow::ensure!(stored == value, "classification credential readback mismatch ({})", backend.name());
    if backend.name() == "kernel" {
        eprintln!("warning: Linux credentials are in the volatile kernel keyring; enabling Secret Service alone does not preserve existing keys across reboot; restore or re-import them into the persistent store");
    }
    Ok(())
}

/// classify backend slot (separate account under the same OS keyring service).
/// DS backends are keyed by **endpoint host** — official deepseek.com and b.ai relay keys
/// are not interchangeable; sharing one slot overwrites the other (hit 2026-09-20).
/// Host from an endpoint URL, used as the DS key-slot suffix (e.g. api.deepseek.com / api.b.ai).
pub fn host_of(base: &str) -> String {
    let b = base.trim();
    let rest = b.split_once("://").map(|(_, r)| r).unwrap_or(b);
    rest.split(['/', '?', '#'])
        .next()
        .unwrap_or(rest)
        .to_owned()
}

/// Save a classify backend key (backend ∈ "ds" | "typesafe").
pub fn save_classify_key(backend: &str, key: &str) -> Result<()> {
    save_label(&format!("classify:{backend}"), key)
}

/// Load a classify backend key: OS keyring → env (DS_API_KEY / TYPESAFE_API_KEY) → None.
pub fn load_classify_key(backend: &str) -> Result<Option<String>> {
    match read_label_lookup(&format!("classify:{backend}")) {
        Ok(Some(value)) => return Ok(Some(value)),
        Ok(None) | Err(LookupError::Unavailable(_)) => {}
        Err(LookupError::Structural(error)) => return Err(error),
    }
    let var = if backend.starts_with("ds") {
        "DS_API_KEY"
    } else {
        "TYPESAFE_API_KEY"
    };
    match crate::env::var(var) {
        Ok(value) => Ok((!value.is_empty()).then_some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => anyhow::bail!("{var} is not valid Unicode"),
    }
}

/// Remember the last DS endpoint used (including path, e.g. https://api.b.ai/v1)
/// so a stored key is not paired with a host that dropped the path.
pub fn save_ds_last_base(base: &str) -> Result<()> {
    save_label("classify:ds-last-base", base)
}

/// Load the last DS endpoint used (full base).
pub fn load_ds_last_base() -> Result<Option<String>> {
    read_label("classify:ds-last-base")
}

/// Remember the last model used for an endpoint (relay names differ: official deepseek-chat, b.ai deepseek-v4.1-flash).
pub fn save_ds_model(host: &str, model: &str) -> Result<()> {
    save_label(&format!("classify:ds-model@{host}"), model)
}

/// Load the last model used for an endpoint.
pub fn load_ds_model(host: &str) -> Result<Option<String>> {
    read_label(&format!("classify:ds-model@{host}"))
}

/// Remember the classify backend choice (GUI "AI backend" dropdown; "jev" | "ds").
pub fn save_classify_backend(backend: &str) -> Result<()> {
    save_label("classify:last-backend", backend)
}

/// Load the last classify backend (None if unset; caller picks the default).
pub fn load_classify_backend() -> Result<Option<String>> {
    match read_label("classify:last-backend")? {
        Some(value) if value == "jev" || value == "ds" => Ok(Some(value)),
        Some(_) => anyhow::bail!("stored classification backend is invalid"),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::env::test_support::{EnvRestore, ENV_LOCK};
    use keyring::{mock, Entry, Error};
    use std::cell::Cell;

    thread_local! {
        pub(super) static ENTRY: Cell<Option<(String, Entry)>> = const { Cell::new(None) };
    }

    fn next_keyring_value(label: &str, value: Result<&str, Error>) -> Result<()> {
        let entry = Entry::new_with_credential(mock::default_credential_builder().build(None, SERVICE, "fixture")?);
        match value {
            Ok(value) => entry.set_password(value)?,
            Err(error) => entry.get_credential().downcast_ref::<mock::MockCredential>()
                .ok_or_else(|| anyhow!("expected mock credential"))?.set_error(error),
        }
        ENTRY.set(Some((label.to_owned(), entry)));
        Ok(())
    }

    #[test]
    fn host_of_accepts_urls_and_bare_hosts() {
        for (base, host) in [
            (" https://api.deepseek.com/v1?x=1#fragment ", "api.deepseek.com"),
            ("http://localhost:8080?x=1", "localhost:8080"),
            ("api.b.ai#fragment", "api.b.ai"),
            ("api.b.ai/v1", "api.b.ai"),
            ("  ", ""),
        ] {
            assert_eq!(host_of(base), host);
        }
    }

    #[test]
    fn classify_key_uses_keyring_before_environment_and_fails_closed() -> Result<()> {
        let _guard = ENV_LOCK.lock().map_err(|_| anyhow!("env lock poisoned"))?;
        let _ds = EnvRestore::set("DS_API_KEY", Some("ds-env-fixture"));
        let _typesafe = EnvRestore::set("TYPESAFE_API_KEY", Some("typesafe-env-fixture"));
        next_keyring_value("classify:ds", Ok("stored-fixture"))?;
        assert!(matches!(find_credential("classify:ds"), Ok(Some((Backend::Native, key))) if key == "stored-fixture"));
        for (backend, env_key) in [("ds", "ds-env-fixture"), ("typesafe", "typesafe-env-fixture")] {
            next_keyring_value(&format!("classify:{backend}"), Ok("stored-fixture"))?;
            assert_eq!(load_classify_key(backend)?.as_deref(), Some("stored-fixture"));
            for error in [Error::NoEntry, Error::NoStorageAccess(Box::new(std::io::Error::other("offline")))] {
                next_keyring_value(&format!("classify:{backend}"), Err(error))?;
                assert_eq!(load_classify_key(backend)?.as_deref(), Some(env_key));
            }
            let structural = [
                ("empty", Ok("")),
                ("ambiguous", Err(Error::Ambiguous(Vec::new()))),
                ("bad_encoding", Err(Error::BadEncoding(vec![0xff]))),
                ("invalid", Err(Error::Invalid("account".into(), "invalid".into()))),
            ];
            for (category, value) in structural {
                next_keyring_value(&format!("classify:{backend}"), value)?;
                assert!(load_classify_key(backend).expect_err(category).to_string().contains(category));
            }
        }
        let _ds_empty = EnvRestore::set("DS_API_KEY", Some(""));
        let _typesafe_empty = EnvRestore::set("TYPESAFE_API_KEY", Some(""));
        for backend in ["ds", "typesafe"] {
            next_keyring_value(&format!("classify:{backend}"), Err(Error::NoEntry))?;
            assert_eq!(load_classify_key(backend)?, None);
        }
        Ok(())
    }
}
