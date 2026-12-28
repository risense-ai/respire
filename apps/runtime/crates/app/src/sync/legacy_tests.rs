#![cfg(test)]

use super::*;
use crate::transport::remote::RemoteConfig;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

fn seal(keys: &SessionKeys, id: &str, text: &str) -> Result<StoredMemory> {
    respire_crypto::MemoryEngine::seal_record(
        keys,
        respire_protocol::LocalRecord::from_entry(&entry(id, text), "u"),
    )
}

fn replay(
    keys: &SessionKeys,
    store: &LocalStore,
    steps: Vec<(&str, u16, Value)>,
) -> Result<SyncStats> {
    let cap = ("/sync/capabilities", 404, Value::Null);
    replay_requests(keys, store, std::iter::once(cap).chain(steps).collect())
}

fn replay_requests(
    keys: &SessionKeys,
    store: &LocalStore,
    steps: Vec<(&str, u16, Value)>,
) -> Result<SyncStats> {
    let server = TcpListener::bind("127.0.0.1:0")?;
    server.set_nonblocking(true)?;
    let remote = RemoteTransport::new(RemoteConfig {
        address: format!("http://{}", server.local_addr()?),
        token: "synthetic".into(),
    });
    std::thread::scope(|scope| {
        let peer = scope.spawn(move || {
            let timeout = std::time::Duration::from_secs(5);
            for (path, status, data) in steps {
                let deadline = std::time::Instant::now() + timeout;
                let mut socket = loop {
                    match server.accept() {
                        Ok((socket, _)) => break socket,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(std::time::Instant::now() < deadline, "missing {path}");
                            std::thread::sleep(std::time::Duration::from_millis(2));
                        }
                        Err(e) => panic!("{e}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket.set_read_timeout(Some(timeout)).unwrap();
                let mut reader = BufReader::new(&socket);
                let mut lines = reader.by_ref().lines();
                let line = lines.next().unwrap().unwrap();
                assert_eq!(line.split_whitespace().nth(1), Some(path));
                let mut size = 0;
                for header in lines.map(|line| line.unwrap()).take_while(|line| !line.is_empty()) {
                    if let Some(n) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                        size = n.trim().parse().unwrap();
                    }
                }
                if path == "/v2/conflicts/resolve" || path == "/v2/push/batch" {
                    let mut bytes = vec![0; size];
                    reader.read_exact(&mut bytes).unwrap();
                    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), data["request"]);
                    if status == 0 {
                        continue;
                    }
                }
                if path == "/push/batch" {
                    let mut bytes = vec![0; size];
                    reader.read_exact(&mut bytes).unwrap();
                    let body: Value = serde_json::from_slice(&bytes).unwrap();
                    let items = body["items"].as_array().unwrap();
                    assert!(items.iter().all(|item| item.get("op_id").is_none()));
                    if status == 0 {
                        assert_eq!(items[0]["ciphertext"], data["ciphertext"]);
                        continue; // Drop the socket after accepting the body.
                    }
                }
                let body = data.get("reply").unwrap_or(&data).to_string();
                write!(
                    socket,
                    "HTTP/1.1 {status} test\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                ).unwrap();
            }
        });
        let result = sync_all(keys, store, &remote);
        peer.join().unwrap();
        result
    })
}

#[test]
fn corrupt_middle_rolls_back_fetch_and_cursor() -> Result<()> {
    let keys = SessionKeys::from_urk([8; 32])?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("rollback.db");
    let store = LocalStore::open(&path)?;
    store.meta_set("sync_cursor", "4")?;
    let mut blobs = vec![
        seal(&keys, "a", "first")?,
        seal(&keys, "b", "second")?,
        seal(&keys, "c", "last")?,
    ];
    let valid = blobs[1].clone();
    blobs[1].ciphertext = "broken".into();
    assert!(replay(
        &keys,
        &store,
        vec![("/pull?since=4", 200, json!({"cursor":7,"blobs":blobs}))]
    )
    .is_err());
    drop(store);
    let store = LocalStore::open(&path)?;
    assert_eq!(store.meta_get("sync_cursor")?.as_deref(), Some("4"));
    assert!(store.all(true)?.is_empty());
    assert!(store.sync_history(None)?.is_empty());
    blobs[1] = valid;
    assert_eq!(store.apply_legacy(&keys, blobs, 7)?, 3);
    assert!(store.outgoing()?.is_empty());
    Ok(())
}

#[test]
fn lost_reply_reconciles_exact_echo_before_retry() -> Result<()> {
    let keys = SessionKeys::from_urk([9; 32])?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("lost.db");
    let store = LocalStore::open(&path)?;
    let sent = seal(&keys, "lost", "original")?;
    store.put(&sent)?;
    assert!(replay(
        &keys,
        &store,
        vec![
            ("/pull", 200, json!({"cursor":2,"blobs":[]})),
            ("/push/batch", 0, json!(sent))
        ]
    )
    .is_err());
    assert_eq!(store.outgoing()?.len(), 1);
    drop(store);
    let store = LocalStore::open(&path)?;
    let stats = replay(
        &keys,
        &store,
        vec![("/pull?since=2", 200, json!({"cursor":3,"blobs":[sent]}))],
    )?;
    assert_eq!((stats.pushed, stats.pending), (0, 0));
    assert!(store.all_dirty()?.is_empty());
    Ok(())
}

#[test]
fn ordered_flags_and_interrupted_winner_refetch() -> Result<()> {
    let keys = SessionKeys::from_urk([10; 32])?;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("rejected.db");
    let store = LocalStore::open(&path)?;
    let accepted = seal(&keys, "a", "accepted")?;
    let mut rejected = seal(&keys, "b", "retained")?;
    rejected.deleted = true;
    let winner = seal(&keys, "b", "winner")?;
    store.put(&accepted)?;
    store.put(&rejected)?;
    store.meta_set("sync_cursor", "6")?;
    for flags in [json!([true]), json!([true, 1])] {
        assert!(replay(
            &keys,
            &store,
            vec![
                ("/pull?since=6", 200, json!({"cursor":6,"blobs":[]})),
                ("/push/batch", 200, json!({"replaced":flags}))
            ]
        )
        .is_err());
        assert_eq!(store.outgoing()?.len(), 2);
    }
    assert!(replay(
        &keys,
        &store,
        vec![
            ("/pull?since=6", 200, json!({"cursor":6,"blobs":[]})),
            ("/push/batch", 200, json!({"replaced":[true,false]})),
            ("/pull", 503, Value::Null)
        ]
    )
    .is_err());
    assert!(store.outgoing()?.is_empty());
    drop(store);
    let store = LocalStore::open(&path)?;
    assert_eq!(store.meta_get("sync_cursor")?.as_deref(), Some("6"));
    // An incomplete full fetch cannot satisfy the outstanding rejection.
    assert!(replay(
        &keys,
        &store,
        vec![("/pull", 200, json!({"cursor":7,"blobs":[accepted]}))]
    )
    .is_err());
    assert_eq!(store.meta_get("sync_cursor")?.as_deref(), Some("6"));
    let stats = replay(
        &keys,
        &store,
        vec![("/pull", 200, json!({"cursor":7,"blobs":[accepted,winner]}))],
    )?;
    assert_eq!((stats.pushed, stats.pending), (0, 0));
    let history = store.sync_history(Some("b"))?;
    assert_eq!(history[0]["status"], "legacy_rejected");
    assert_eq!(history[0]["blob"]["ciphertext"], rejected.ciphertext);
    assert!(store
        .all(false)?
        .iter()
        .any(|m| m.ciphertext == winner.ciphertext));
    replay(
        &keys,
        &store,
        vec![("/pull?since=7", 200, json!({"cursor":7,"blobs":[]}))],
    )?;
    Ok(())
}

#[test]
fn lost_unstored_attempt_retries_only_after_fetch() -> Result<()> {
    let keys = SessionKeys::from_urk([11; 32])?;
    let dir = tempfile::tempdir()?;
    let store = LocalStore::open(&dir.path().join("retry.db"))?;
    let sent = seal(&keys, "retry", "original")?;
    store.put(&sent)?;
    assert!(replay(
        &keys,
        &store,
        vec![
            ("/pull", 200, json!({"cursor":2,"blobs":[]})),
            ("/push/batch", 0, json!(sent)),
        ]
    )
    .is_err());
    let stats = replay(
        &keys,
        &store,
        vec![
            ("/pull?since=2", 200, json!({"cursor":2,"blobs":[]})),
            ("/push/batch", 200, json!({"replaced":[true]})),
            ("/pull?since=2", 200, json!({"cursor":3,"blobs":[sent]})),
        ],
    )?;
    assert_eq!((stats.pushed, stats.pending), (1, 0));
    Ok(())
}

#[path = "resolution_tests.rs"]
mod resolution;
