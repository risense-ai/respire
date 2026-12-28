#![cfg(test)]

//! Preview #386. Only the loopback peer supplies responses.
use anyhow::{ensure, Result};
use respire_app::{
    sync::sync_all,
    transport::{local::LocalStore, remote::RemoteTransport},
    MemoryTransport, SessionKeys,
};
use serde_json::{json, Value};
#[path = "ciphertext_egress/capture.rs"]
mod capture;
#[path = "ciphertext_egress/diagnostics.rs"]
mod diagnostics;
#[path = "ciphertext_egress/fixture.rs"]
mod fixture;
use capture::*;
use fixture::*;

fn isolated(name: &str, run: impl FnOnce(&std::path::Path) -> Result<()>) -> Result<()> {
    if let Some(dir) = std::env::var_os("P386_CHILD_DIR") {
        let dir = std::path::PathBuf::from(dir);
        let data = dir.join("data");
        ensure!(
            dir.is_absolute()
                && dir.parent() == Some(std::env::temp_dir().as_path())
                && dir.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("p386-"))
                && std::env::var_os("HOME").as_deref() == Some(dir.as_os_str())
                && std::env::var_os("USERPROFILE").as_deref() == Some(dir.as_os_str())
                && std::env::var_os("RSRS_DATA_DIR").as_deref() == Some(data.as_os_str())
                && data.is_dir(),
            "invalid isolated child directory"
        );
        return run(&dir.join("preview.db"));
    }
    let dir = tempfile::Builder::new().prefix("p386-").tempdir()?;
    let data = dir.path().join("data");
    std::fs::create_dir(&data)?;
    let output = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", name, "--nocapture"])
        .env("P386_CHILD_DIR", dir.path())
        .env("HOME", dir.path())
        .env("USERPROFILE", dir.path())
        .env("RSRS_DATA_DIR", data)
        .env("RSRS_SYNC_TIMING", "1")
        .output()?;
    let stdout = String::from_utf8(output.stdout)?;
    let stderr = String::from_utf8(output.stderr)?;
    for (sink, output) in [("returned error or stdout", &stdout), ("stderr", &stderr)] {
        ensure!(
            clean(output),
            "{sink} disclosure (tail={}, authorization={})",
            output.contains(TAIL),
            output.contains(AUTH)
        );
    }
    ensure!(
        output.status.success() && stdout.contains("1 passed"),
        "child failed: {stderr}"
    );
    Ok(())
}

fn legacy() -> Step {
    ("/sync/capabilities", 404, json!(""))
}

fn pull() -> Step {
    ok("/pull", json!({"cursor":1,"blobs":[]}))
}

fn capabilities() -> Step {
    ok(
        "/sync/capabilities",
        json!({"protocols":[2],"epoch":"e","push_items":100,"push_bytes":1048576}),
    )
}

fn page() -> Value {
    json!({"epoch":"e","cursor":0,"until":0,"changes":[],"has_more":false,"total":0,"alive":0})
}

fn snapshot() -> Step {
    ok("/v2/snapshot?epoch=e&after=0", page())
}

fn incremental() -> Step {
    ok("/v2/pull?epoch=e&after=0", page())
}

#[test]
fn legacy_retry_and_fallback() -> Result<()> {
    isolated("legacy_retry_and_fallback", |path| {
        let store = library(path)?;
        store.put_record(&record()?)?;
        let keys = keys()?;
        let (lost, first) = capture(
            vec![legacy(), pull(), ("/push/batch", 0, Value::Null)],
            |remote| sync_all(&keys, &store, remote),
        )?;
        assert!(lost.is_err());
        batch(&first[0], false, TIME)?;
        drop(store);
        let store = LocalStore::open_preview(path)?;
        let fetch = ok("/pull?since=1", json!({"cursor":1,"blobs":[]}));
        let (result, retry) = capture(
            vec![
                legacy(),
                fetch.clone(),
                ("/push/batch", 404, json!("")),
                ok("/push", json!({"replaced":true})),
                fetch,
            ],
            |remote| sync_all(&keys, &store, remote),
        )?;
        assert_eq!(result?.pushed, 1);
        batch(&retry[0], false, TIME)?;
        blob(&retry[1], false, TIME)?;
        ensure!(first[0] == retry[0] && retry[1] == first[0]["items"][0]);
        Ok(())
    })
}

#[test]
fn v2_restart_replays_exact_operation() -> Result<()> {
    isolated("v2_restart_replays_exact_operation", |path| {
        let store = library(path)?;
        store.put_record(&record()?)?;
        let keys = keys()?;
        let (lost, first) = capture(
            vec![
                capabilities(),
                snapshot(),
                ("/v2/push/batch", 0, Value::Null),
            ],
            |remote| sync_all(&keys, &store, remote),
        )?;
        assert!(lost.is_err());
        batch(&first[0], true, TIME)?;
        let pending = store.sync_history(Some("entry"))?;
        let operation = &first[0]["items"][0];
        ensure!(clean(&serde_json::to_string(&pending)?));
        ensure!(
            pending
                == [
                    json!({"status":"pending", "op_id":operation["op_id"], "blob":operation["blob"]})
                ]
        );
        drop(store);
        let store = LocalStore::open_preview(path)?;
        let (result, retry) = capture(
            vec![
                capabilities(),
                incremental(),
                ok("/v2/push/batch", Value::Null),
                incremental(),
            ],
            |remote| sync_all(&keys, &store, remote),
        )?;
        assert_eq!(result?.pushed, 1);
        ensure!(first == retry, "V2 retry changed");
        Ok(())
    })
}

#[test]
fn remote_history_restore_and_resolution() -> Result<()> {
    isolated("remote_history_restore_and_resolution", |path| {
        let store = library(path)?;
        store.begin_sync_epoch("e")?;
        let keys = keys()?;
        let historical = respire_app::MemoryEngine::seal_record(&keys, record()?)?;
        let history = json!({
            "epoch":"e", "until":1, "cursor":1, "has_more":false, "total":1, "alive":1,
            "changes":[{"rev":1, "status":"conflict_saved", "op_id":"historical", "blob":historical}]
        });
        let (page, _) = capture(
            vec![ok("/v2/pull?epoch=e&after=0&until=1", history)],
            |remote| remote.pull_v2("e", 0, Some(1), false),
        )?;
        store.cache_history(&page?)?;
        let cached = store.sync_history(Some("entry"))?;
        ensure!(clean(&serde_json::to_string(&cached)?));
        ensure!(
            cached
                == [
                    json!({"epoch":"e", "rev":1, "status":"conflict_saved", "op_id":"historical", "blob":historical})
                ]
        );
        blob(&cached[0]["blob"], true, TIME)?;
        store.restore_sync_version(&keys, None, Some(1), Some("e"))?;
        let stamp = store.read_record("entry")?.unwrap().updated_at;
        chrono::DateTime::parse_from_rfc3339(&stamp)?;
        assert_ne!(stamp, TIME);
        let mut cap = capabilities();
        cap.2["conflict_resolution"] = json!(true);
        let resolutions = ok(
            "/v2/conflicts/resolutions?epoch=e&after=0",
            json!({"epoch":"e","cursor":0,"until":0,"has_more":false,"resolutions":[]}),
        );
        let (result, posts) = capture(
            vec![
                cap,
                snapshot(),
                ok("/v2/push/batch", Value::Null),
                ok("/v2/pull?epoch=e&after=0", Value::Null),
                resolutions.clone(),
                ("/v2/conflicts/resolve", 0, Value::Null),
            ],
            |remote| sync_all(&keys, &store, remote),
        )?;
        assert!(result.is_err());
        batch(&posts[0], true, &stamp)?;
        let operation = &posts[0]["items"][0];
        ensure!(operation["blob"]["nonce"] != historical.nonce);
        ensure!(
            posts[1]
                == json!({"epoch":"e","items":[{"conflict_rev":1,"expected_head_rev":0,"action":"restore","restore_op_id":operation["op_id"]}]})
        );
        assert_eq!(store.outgoing_resolutions()?.len(), 1);
        assert_eq!(store.sync_counts()?.0, 0, "pending before reopen");
        drop(store);
        let store = LocalStore::open_preview(path)?;
        let mut cap = capabilities();
        cap.2["conflict_resolution"] = json!(true);
        assert_eq!(store.sync_counts()?.0, 0, "pending after reopen");
        let receipt = json!({"results":[{
            "conflict_rev":1, "outcome":"processed",
            "resolution":{
                "seq":1, "conflict_rev":1, "id":"entry", "action":"restore",
                "head_rev":2, "restore_op_id":operation["op_id"], "processed_at":TIME
            }
        }]});
        let (result, decisions) = capture(
            vec![
                cap,
                ok(
                    "/v2/pull?epoch=e&after=2",
                    json!({
                        "epoch":"e", "cursor":2, "until":2, "has_more":false, "total":1, "alive":1, "changes":[]
                    }),
                ),
                resolutions.clone(),
                ok("/v2/conflicts/resolve", receipt),
                resolutions,
            ],
            |remote| sync_all(&keys, &store, remote),
        )?;
        result?;
        ensure!(decisions == posts[1..]);
        assert!(store.outgoing_resolutions()?.is_empty());
        Ok(())
    })
}

#[test]
fn auxiliary_adapters() -> Result<()> {
    isolated("auxiliary_adapters", |_| {
        let (result, posts) = capture(
            vec![
                pull(),
                ok("/max", json!({"max":TIME})),
                ok("/count", json!({"count":1})),
                ok("/forget", json!({"deleted":true})),
            ],
            |remote| {
                assert!(remote.all(true)?.is_empty());
                assert_eq!(remote.max_updated_at()?.as_deref(), Some(TIME));
                assert_eq!(remote.count()?, 1);
                assert!(remote.forget("entry")?);
                Ok(())
            },
        )?;
        result?;
        ensure!(posts == [json!({"id":"entry"})]);
        Ok(())
    })
}

#[test]
fn oversized_item_stays_local() -> Result<()> {
    isolated("oversized_item_stays_local", |path| {
        let store = library(path)?;
        store.put_record(&record()?)?;
        let mut cap = capabilities();
        cap.2["push_bytes"] = json!(512);
        let (result, posts) = capture(vec![cap, snapshot()], |remote| {
            sync_all(&keys()?, &store, remote)
        })?;
        ensure!(result
            .unwrap_err()
            .to_string()
            .contains("exceeds server batch limit"));
        assert!(posts.is_empty());
        assert_eq!(store.sync_counts()?.0, 1);
        let history = store.sync_history(Some("entry"))?;
        ensure!(clean(&serde_json::to_string(&history)?));
        blob(&history[0]["blob"], true, TIME)
    })
}

fn diagnostic(name: &str, status: u16, v2: bool) -> Result<()> {
    isolated(name, |path| {
        let store = library(path)?;
        store.put_record(&record()?)?;
        let echo = json!({"message":format!("{TAIL} {AUTH}")});
        let steps = if v2 {
            vec![capabilities(), snapshot(), ("/v2/push/batch", status, echo)]
        } else {
            vec![legacy(), pull(), ("/push/batch", status, echo)]
        };
        let (result, posts) = capture(steps, |remote| sync_all(&keys()?, &store, remote))?;
        assert!(result.is_err());
        batch(&posts[0], v2, TIME)?;
        assert_eq!(store.sync_counts()?.0, 1);
        Ok(())
    })
}

#[test]
fn v1_warning_redacts_echo() -> Result<()> {
    diagnostic("v1_warning_redacts_echo", 503, false)
}
#[test]
fn v1_parse_error_redacts_echo() -> Result<()> {
    diagnostic("v1_parse_error_redacts_echo", 200, false)
}
#[test]
fn revoked_session_redacts_echo() -> Result<()> {
    diagnostic("revoked_session_redacts_echo", 401, true)
}
#[test]
fn v2_http_error_redacts_echo() -> Result<()> {
    diagnostic("v2_http_error_redacts_echo", 503, true)
}

#[test]
fn exposed_controls_are_detected() -> Result<()> {
    use flate2::{write::GzEncoder, Compression};
    use std::io::Write;
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    gzip.write_all(br#"{"items":[{"blob":{"title":"beyond500Canary38\u0036"}}]}"#)?;
    assert_eq!(
        decode(&gzip.finish()?, "gzip").unwrap_err().to_string(),
        "decoded body disclosure"
    );
    for text in [
        TAIL,
        AUTH,
        "private386summary",
        "private386scopeProject",
        "0.38671875",
    ] {
        assert!(!clean(text));
        assert!(decode(json!({"items":[text]}).to_string().as_bytes(), "identity").is_err());
    }
    let mut sealed =
        serde_json::to_value(respire_app::MemoryEngine::seal_record(&keys()?, record()?)?)?;
    blob(&sealed, true, TIME)?;
    for exposed in [
        format!("Authorization: Bearer {AUTH}"),
        format!("/pull?since={TAIL}"),
        format!("warning: server returned 503: {TAIL}"),
        format!("client error: {AUTH}"),
        json!([{"status":"pending", "blob":{"local_content_head":TAIL}}]).to_string(),
    ] {
        assert!(!clean(&exposed));
    }
    sealed["unexpected"] = json!(0);
    assert!(blob(&sealed, true, TIME).is_err());
    Ok(())
}

#[test]
fn unsealed_extension_error_sends_nothing() -> Result<()> {
    isolated("unsealed_extension_error_sends_nothing", |path| {
        let store = library(path)?;
        let mut edit = record()?;
        edit.payload.unknown_fields.insert(
            "private386extensionKey".into(),
            json!({"nested":"private386extensionValue"}),
        );
        store.put_record(&edit)?;
        let (result, posts) = capture(vec![], |remote| sync_all(&keys()?, &store, remote))?;
        ensure!(result
            .unwrap_err()
            .to_string()
            .contains("unsupported_metadata"));
        assert!(posts.is_empty());
        let history = store.sync_history(Some("entry"))?;
        ensure!(clean(&serde_json::to_string(&history)?));
        assert_eq!(history[0]["status"], "unsealed");
        ensure!(
            store.read_record("entry")?.unwrap().payload.unknown_fields
                == edit.payload.unknown_fields
        );
        Ok(())
    })
}

#[test]
fn diary_soft_delete_and_empty_purge() -> Result<()> {
    isolated("diary_soft_delete_and_empty_purge", |path| {
        let store = library(path)?;
        let mut edit = record()?;
        store.put_record(&edit)?;
        edit.deleted = true;
        edit.updated_at = "2025-02-01T00:00:00.000Z".into();
        store.put_record(&edit)?;

        let (result, posts) = capture(
            vec![
                legacy(),
                pull(),
                ok("/push/batch", json!({"replaced":[true,true]})),
                ok("/pull?since=1", json!({"cursor":4,"blobs":[]})),
            ],
            |remote| sync_all(&keys()?, &store, remote),
        )?;
        assert_eq!(result?.pushed, 2);
        let items = posts[0]["items"].as_array().unwrap();
        ensure!(posts[0] == json!({"items":items}) && items.len() == 2);
        blob(&items[0], false, TIME)?;
        check_blob(&items[1], false, &edit.updated_at, true, payload())?;
        ensure!(items[0]["nonce"] != items[1]["nonce"]);
        ensure!(store.purge_memory_exact("entry")?);
        let fetch = ok("/pull?since=4", json!({"cursor":4,"blobs":[]}));
        let (result, purged) = capture(
            vec![
                legacy(),
                fetch.clone(),
                ok("/push/batch", json!({"replaced":[true]})),
                fetch,
            ],
            |remote| sync_all(&keys()?, &store, remote),
        )?;
        assert_eq!(result?.pushed, 1);
        let stamp = purged[0]["items"][0]["updated_at"].as_str().unwrap();
        chrono::DateTime::parse_from_rfc3339(stamp)?;
        ensure!(
            purged[0]
                == json!({"items":[{"id":"entry","deleted":true,"updated_at":stamp,"ciphertext":"","nonce":"","embedding_enc":""}]})
        );
        Ok(())
    })
}

// Previously sealed versions can carry opaque extensions that new edits reject.
#[test]
fn retained_legacy_envelope_excludes_local_projections() -> Result<()> {
    isolated(
        "retained_legacy_envelope_excludes_local_projections",
        |_| {
            use respire_app::transport::protocol::{Operation, PushRequest};
            let mut raw = payload();
            raw["private386top"] = json!({"nested":[null,"private386extension"]});
            for (index, pointer) in [
                "/artifact",
                "/source_refs/0",
                "/verification",
                "/verification/scope",
                "/verification/confirmed_by",
                "/verification/evidence/0",
                "/verification/evidence/1",
                "/verification/evidence/2",
                "/verification/evidence/3",
            ]
            .iter()
            .enumerate()
            {
                raw.pointer_mut(pointer).unwrap()[format!("private386key{index}")] =
                    json!(format!("private386value{index}"));
            }
            let legacy = SessionKeys::from_legacy_urk([86; 32])?;
            let mut stored = respire_app::MemoryEngine::seal_record(&legacy, record()?)?;
            (stored.nonce, stored.ciphertext) = legacy.encrypt_content(&raw.to_string())?;
            stored.local_embedding = Some(b"private386vector".to_vec());
            stored.local_chunks = vec![b"private386chunk".to_vec()];
            stored.local_artifact = b"private386artifact".to_vec();
            stored.local_recall_count = 386123;
            ensure!(!stored.ciphertext.starts_with("rsrs:"));
            let request = PushRequest {
                epoch: "e".into(),
                items: vec![Operation {
                    op_id: "legacy-op".into(),
                    base_rev: Some(1),
                    parent_op_id: Some("prior-op".into()),
                    blob: stored,
                }],
            };
            let (result, posts) = capture(
                vec![
                    ok("/push/batch", json!({"replaced":[true]})),
                    ok("/v2/push/batch", Value::Null),
                ],
                |remote| {
                    ensure!(
                        remote.put_batch(std::slice::from_ref(&request.items[0].blob))? == [true]
                    );
                    remote.push_v2(&request)
                },
            )?;
            result?;
            let v1 = &posts[0]["items"][0];
            let v2 = &posts[1]["items"][0]["blob"];
            ensure!(posts[0] == json!({"items":[v1]}));
            ensure!(
                posts[1]
                    == json!({"epoch":"e","items":[{"op_id":"legacy-op","base_rev":1,"parent_op_id":"prior-op","blob":v2}]})
            );
            for (body, second) in [(v1, false), (v2, true)] {
                check_blob(body, second, TIME, false, raw.clone())?;
                ensure!(
                    body["ciphertext"] == request.items[0].blob.ciphertext
                        && body["nonce"] == request.items[0].blob.nonce
                );
            }
            Ok(())
        },
    )
}

// A received version must never enter the next sync's outbound queue.
fn received_only(name: &str, v2: bool) -> Result<()> {
    isolated(name, |path| {
        let store = library(path)?;
        let keys = keys()?;
        let sealed = respire_app::MemoryEngine::seal_record(&keys, record()?)?;
        let steps = if v2 {
            vec![
                capabilities(),
                ok(
                    "/v2/snapshot?epoch=e&after=0",
                    json!({
                        "epoch":"e", "cursor":1, "until":2, "has_more":true, "total":1, "alive":1,
                        "changes":[{"rev":1,"status":"applied","op_id":"initial","blob":sealed}]
                    }),
                ),
                ok(
                    "/v2/snapshot?epoch=e&after=1&until=2",
                    json!({
                        "epoch":"e", "cursor":2, "until":2, "has_more":false, "total":1, "alive":1,
                        "changes":[]
                    }),
                ),
            ]
        } else {
            vec![legacy(), ok("/pull", json!({"cursor":1,"blobs":[sealed]}))]
        };
        let (result, posts) = capture(steps, |remote| sync_all(&keys, &store, remote))?;
        let stats = result?;
        ensure!(posts.is_empty() && stats.pushed == 0);
        let received = store.read_record("entry")?.unwrap();
        ensure!(serde_json::to_value(received.payload)? == payload());
        assert_eq!(stats.pending, 0, "received body queued for upload");
        Ok(())
    })
}

#[test]
fn legacy_received_body_stays_off_queue() -> Result<()> {
    received_only("legacy_received_body_stays_off_queue", false)
}

#[test]
fn v2_received_body_stays_off_queue() -> Result<()> {
    received_only("v2_received_body_stays_off_queue", true)
}
