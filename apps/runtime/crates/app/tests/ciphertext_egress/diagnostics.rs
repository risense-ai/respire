use super::*;
use respire_app::transport::remote::RemoteConfig;

fn check_error(error: &anyhow::Error, retry: bool) -> Result<()> {
    let typed = error.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<ureq::Error>(),
            Some(ureq::Error::Transport(_))
        )
    });
    ensure!(typed == retry, "incorrect transport retry classification");
    for cause in error.chain() {
        let text = format!("{cause} {cause:?}");
        ensure!(
            clean(&text) && !text.contains("127.0.0.1") && !text.contains("timeout"),
            "untrusted data in error chain"
        );
    }
    Ok(())
}

#[test]
fn transport_error_keeps_retry_type_without_url_or_header() -> Result<()> {
    isolated(
        "diagnostics::transport_error_keeps_retry_type_without_url_or_header",
        |_| {
            // Invalid header values fail before dispatch. Both send paths must discard
            // ureq's URL, header and underlying diagnostic while retaining the retry type.
            let config = RemoteConfig {
                address: format!("http://127.0.0.1:0/{TAIL}"),
                token: format!("{AUTH}\r\n{TAIL}"),
            };
            let remote = RemoteTransport::new(config.clone());
            check_error(&remote.capabilities().unwrap_err(), true)?;
            check_error(&remote.count().unwrap_err(), true)?;
            // A real connection failure also carries the request URL in ureq.
            let unreachable = RemoteTransport::new(RemoteConfig {
                address: config.address.clone(),
                token: AUTH.into(),
            });
            check_error(
                &unreachable.pull_v2(TAIL, 0, None, false).unwrap_err(),
                true,
            )?;
            ensure!(
                clean(&format!("{config:?}")),
                "configuration debug disclosure"
            );
            Ok(())
        },
    )
}

#[test]
fn malformed_values_do_not_escape_serde_or_trigger_retry() -> Result<()> {
    isolated(
        "diagnostics::malformed_values_do_not_escape_serde_or_trigger_retry",
        |_| {
            let echo = format!("{TAIL} timeout {AUTH}");
            let steps = vec![
                ok("/sync/capabilities", json!({"protocols":[echo]})),
                ok("/count", json!({"count":echo})),
                ok(
                    "/v2/pull?epoch=e&after=0",
                    json!({"epoch":"e","cursor":echo}),
                ),
                (
                    "/max",
                    503,
                    json!({"message":echo,"detail":"sync history compacted; restart snapshot"}),
                ),
            ];
            let (result, _) = capture(steps, |remote| {
                let caps = remote.capabilities().unwrap_err();
                let count = remote.count().unwrap_err();
                let page = remote.pull_v2("e", 0, None, false).unwrap_err();
                let status = remote.max_updated_at().unwrap_err();
                for error in [&caps, &count, &page, &status] {
                    check_error(error, false)?;
                }
                ensure!(status.to_string() == "remote request failed (503)");
                Ok(())
            })?;
            result
        },
    )
}

#[test]
fn compacted_snapshot_restarts_once_without_echo() -> Result<()> {
    isolated(
        "diagnostics::compacted_snapshot_restarts_once_without_echo",
        |path| {
            let store = library(path)?;
            store.begin_sync_epoch("e")?;
            store.meta_set("sync_v2_snapshot_cursor", "2")?;
            store.meta_set("sync_v2_snapshot_until", "5")?;
            let compacted =
                json!({"error":"sync history compacted; restart snapshot", "detail":TAIL});
            let (result, _) = capture(
                vec![
                    capabilities(),
                    (
                        "/v2/snapshot?epoch=e&after=2&until=5",
                        409,
                        compacted.clone(),
                    ),
                    ("/v2/snapshot?epoch=e&after=0", 409, compacted),
                ],
                |remote| sync_all(&keys()?, &store, remote),
            )?;
            let error = result.unwrap_err();
            check_error(&error, false)?;
            ensure!(error
                .to_string()
                .contains("sync history compacted; restart snapshot"));
            Ok(())
        },
    )
}

#[test]
fn malformed_authenticated_payload_is_private() -> Result<()> {
    isolated(
        "diagnostics::malformed_authenticated_payload_is_private",
        |path| {
            let store = library(path)?;
            let keys = keys()?;
            let mut sealed = respire_app::MemoryEngine::seal_record(&keys, record()?)?;
            let mut malformed = payload();
            malformed["emotion"] = json!(TAIL);
            (sealed.nonce, sealed.ciphertext) = keys.encrypt_content(&malformed.to_string())?;
            let (result, _) = capture(
                vec![legacy(), ok("/pull", json!({"cursor":1,"blobs":[sealed]}))],
                |remote| sync_all(&keys, &store, remote),
            )?;
            let error = result.unwrap_err();
            ensure!(error.to_string().contains("payload parse failed"));
            check_error(&error, false)?;
            ensure!(store.legacy_fetch_cursor()?.is_none());
            ensure!(store.read_record("entry")?.is_none());
            Ok(())
        },
    )
}

#[test]
fn fallback_rechecks_each_send() -> Result<()> {
    use respire_app::sync::{sync_controlled, SyncControl};
    use std::cell::Cell;

    struct Gate(Cell<usize>);
    impl SyncControl for Gate {
        fn local<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
            action()
        }
        fn remote<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
            let remaining = self.0.get();
            ensure!(remaining > 0, "scope ended");
            self.0.set(remaining - 1);
            action()
        }
    }
    isolated("diagnostics::fallback_rechecks_each_send", |path| {
        let store = library(path)?;
        for id in ["first", "second"] {
            let mut edit = record()?;
            edit.id = id.into();
            store.put_record(&edit)?;
        }
        for allowed in 0..=1 {
            let mut steps = vec![legacy(), pull(), ("/push/batch", 404, Value::Null)];
            if allowed == 1 {
                steps[1] = ok("/pull?since=1", json!({"cursor":1,"blobs":[]}));
                steps.push(ok("/push", json!({"replaced":true})));
            }
            let gate = Gate(Cell::new(3 + allowed));
            let (result, posts) = capture(steps, |remote| {
                sync_controlled(&keys()?, &store, remote, &gate, None)
            })?;
            ensure!(result.unwrap_err().to_string() == "scope ended");
            ensure!(posts.len() == 1 + allowed);
            ensure!(store.sync_counts()?.0 == 2);
        }
        Ok(())
    })
}

#[test]
fn invalid_child_directory_is_rejected() -> Result<()> {
    let name = "diagnostics::invalid_child_directory_is_rejected";
    if std::env::var_os("P386_INVALID_CASE").is_some() {
        return isolated(name, |_| panic!("invalid directory reached fixture"));
    }
    let dir = tempfile::tempdir()?;
    for invalid in [
        std::path::Path::new(""),
        std::path::Path::new("."),
        dir.path(),
    ] {
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", name, "--nocapture"])
            .env("P386_INVALID_CASE", "1")
            .env("P386_CHILD_DIR", invalid)
            .current_dir(dir.path())
            .output()?;
        ensure!(!output.status.success());
        ensure!(String::from_utf8(output.stderr)?.contains("invalid isolated child directory"));
    }
    Ok(())
}
