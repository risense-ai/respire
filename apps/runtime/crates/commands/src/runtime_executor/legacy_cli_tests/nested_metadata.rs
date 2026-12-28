use super::{capture_run, with_owned_library};
use anyhow::{Context, Result};
use respire_app::{metadata_gate, service};
use rusqlite::{types::Value, Connection};
use serde_json::json;
use std::collections::BTreeMap;

fn command(args: &[&str]) -> Result<crate::output::ResultEnvelope> {
    let result = capture_run(
        std::iter::once("--json")
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect(),
    );
    anyhow::ensure!(result.exit == 0, "{args:?}: {:?}", result.envelope);
    Ok(result.envelope)
}

fn row(db: &Connection, id: &str) -> Result<BTreeMap<String, Value>> {
    let mut query = db.prepare("SELECT * FROM memories WHERE id=?1")?;
    let names: Vec<_> = query
        .column_names()
        .iter()
        .map(|name| name.to_string())
        .collect();
    Ok(query.query_row([id], |row| {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| Ok((name.clone(), row.get(index)?)))
            .collect()
    })?)
}

fn unchanged(before: &BTreeMap<String, Value>, after: &BTreeMap<String, Value>, edited: &[&str]) {
    for (name, value) in before {
        if !edited.contains(&name.as_str()) {
            assert_eq!(after.get(name), Some(value), "unexpected change to {name}");
        }
    }
}

#[test]
fn supported_nested_json_survives_title_reparent_review_restore_and_import() -> Result<()> {
    with_owned_library(true, |root, ownership| {
        let store = crate::engine::build_local()?;
        let enabled = metadata_gate::enable(
            root,
            &ownership,
            "test",
            &crate::engine::build_session()?,
            metadata_gate::Deployment::Isolated,
        )?;
        assert!(enabled.enabled);
        let created = command(&[
            "remember",
            "nested source body",
            "--title",
            "original",
            "--importance",
            "important",
            "--force",
            "--artifact",
            r#"{"path":"fixture"}"#,
        ])?;
        let id = created.summary["id"].as_str().context("created id")?;
        let parent = command(&[
            "remember",
            "parent source",
            "--importance",
            "important",
            "--force",
        ])?;
        let parent_id = parent.summary["id"].as_str().context("parent id")?;
        let db = Connection::open_with_flags(
            store.database_path().context("database")?,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        )?;
        respire_app::transport::local::register_witness_functions(&db)?;
        // Reproduce a converted supported artifact's authoritative SQL shape.
        // Keep the real revision/witness triggers and the normal metadata gate.
        assert_eq!(db.execute("UPDATE memories SET artifact=?2,source_refs='[ ]',see_also='[ ]',extensions='{ }' WHERE id=?1",
            rusqlite::params![id, " { \"path\" : \"fixture\" } "])?, 1);
        for (args, edited_field) in [
            (vec!["update", id, "--title", "edited title"], "title"),
            (vec!["attach", id, "--parent", parent_id], "parent_id"),
        ] {
            let before = row(&db, id)?;
            let witness = store.witness_verify()?;
            command(&args)?;
            unchanged(
                &before,
                &row(&db, id)?,
                &[
                    edited_field,
                    "updated_at",
                    "payload_updated_at",
                    "modified_by",
                ],
            );
            let after = store.witness_verify()?;
            assert!(after.intact);
            assert_eq!(after.count, witness.count + 1);
        }
        let before = row(&db, id)?;
        command(&[
            "review",
            id,
            "--review-at",
            "2099-01-01T00:00:00.000Z",
            "--expected-memory-revision",
            &store.memory_revision()?,
        ])?;
        unchanged(
            &before,
            &row(&db, id)?,
            &[
                "review_at",
                "updated_at",
                "payload_updated_at",
                "modified_by",
            ],
        );
        command(&["forget", id])?;
        let before = row(&db, id)?;
        command(&["restore", id])?;
        unchanged(
            &before,
            &row(&db, id)?,
            &["deleted", "updated_at", "payload_updated_at", "modified_by"],
        );
        let before = row(&db, id)?;
        let report = service::import_json_text(&json!([
            {"id":"old","content":"nested source body","title":"edited title","kind":"context",
             "memory_contract":1,"artifact":{"path":"fixture"},"review_at":"2099-01-01T00:00:00.000Z"},
            {"id":"new","content":"new linked body","see_also":["old"]}
        ]).to_string())?;
        assert_eq!((report.imported, report.duplicates), (1, 1));
        unchanged(
            &before,
            &row(&db, id)?,
            &[
                "see_also",
                "updated_at",
                "payload_updated_at",
                "modified_by",
            ],
        );
        let before = row(&db, id)?;
        command(&["update", id, "--artifact", r#"{"path":"changed"}"#])?;
        let after = row(&db, id)?;
        unchanged(
            &before,
            &after,
            &[
                "artifact",
                "updated_at",
                "payload_updated_at",
                "modified_by",
            ],
        );
        assert_eq!(
            after["artifact"],
            Value::Text(r#"{"path":"changed","repo":null,"commit":null,"purpose":null}"#.into())
        );
        assert!(store.witness_verify()?.intact);
        Ok(())
    })
}

#[test]
fn captured_nested_json_seals_exactly_in_both_namespaces() -> Result<()> {
    for legacy in [true, false] {
        with_owned_library(true, |root, ownership| {
            let store = crate::engine::build_local()?;
            metadata_gate::enable(
                root,
                &ownership,
                "test",
                &crate::engine::build_session()?,
                metadata_gate::Deployment::Isolated,
            )?;
            let created = command(&[
                "remember",
                "wire source body",
                "--title",
                "original",
                "--importance",
                "important",
                "--force",
                "--artifact",
                r#"{"path":"fixture"}"#,
            ])?;
            let id = created.summary["id"].as_str().context("created id")?;
            let parent = command(&[
                "remember",
                "wire parent",
                "--importance",
                "important",
                "--force",
            ])?;
            let parent_id = parent.summary["id"].as_str().context("parent id")?;
            let db = Connection::open(store.database_path().context("database")?)?;
            respire_app::transport::local::register_witness_functions(&db)?;
            let revision = format!("sha256:{}", "0".repeat(64));
            let refs =
                format!(r#"[ {{"required":false, "id":"{parent_id}","revision":"{revision}"}} ]"#);
            let verification = format!(
                r#"{{ "claim":"fixture", "scope":{{"project":null}},
                "record_revision":"{revision}","method":"synthetic fixture",
                "confirmed_at":"2026-01-01T00:00:00.000Z",
                "confirmed_by":{{"kind":"human","id":"fixture","event_id":"event"}},
                "evidence":[{{"kind":"primary","locator":"fixture","revision":"{revision}"}}] }}"#
            );
            // Supported converted shapes, after truthful normal metadata enablement.
            // Scope deliberately omits device/version/from/until but has project:null.
            db.execute(
                "UPDATE memories SET artifact=?2,source_refs=?3,verification=?4 WHERE id=?1",
                rusqlite::params![id, r#"{ "path" : "fixture" }"#, refs, verification],
            )?;
            let scope = respire_app::auth::RuntimeLibrary::open_local_parent(&ownership, &store)?;
            assert_eq!(
                store.bind_after_pull(
                    &scope,
                    "test",
                    "http://127.0.0.1:29879",
                    &std::collections::HashSet::new()
                )?,
                2
            );
            let keys = if legacy {
                respire_app::SessionKeys::from_legacy_urk([7; 32])?
            } else {
                respire_app::SessionKeys::from_urk([7; 32])?
            };
            for (args, edited_field) in [
                (vec!["update", id, "--title", "wire edited"], "title"),
                (vec!["attach", id, "--parent", parent_id], "parent_id"),
                (
                    vec!["update", id, "--artifact", r#"{"path":"changed"}"#],
                    "artifact",
                ),
            ] {
                let before = row(&db, id)?;
                command(&args)?;
                let after = row(&db, id)?;
                if edited_field == "artifact" {
                    assert_eq!(
                        after["artifact"],
                        Value::Text(
                            r#"{"path":"changed","repo":null,"commit":null,"purpose":null}"#.into()
                        )
                    );
                }
                unchanged(
                    &before,
                    &after,
                    &[
                        edited_field,
                        "updated_at",
                        "payload_updated_at",
                        "modified_by",
                    ],
                );
                let captured: Vec<u8> = db.query_row(
                    "SELECT local_payload FROM sync_outbox WHERE id=?1 ORDER BY seq DESC LIMIT 1",
                    [id],
                    |row| row.get(0),
                )?;
                let raw: BTreeMap<String, Box<serde_json::value::RawValue>> =
                    serde_json::from_slice(&captured)?;
                for name in ["artifact", "source_refs", "verification"] {
                    let Value::Text(original) = &after[name] else {
                        panic!("missing {name}")
                    };
                    assert_eq!(
                        raw[name].get(),
                        original.trim(),
                        "capture normalized {name}"
                    );
                }
                let boundary = store.outgoing_boundary()?;
                while let Some(candidate) = store.prepare_outbox_seal(&keys, boundary)? {
                    store.commit_outbox_seal(candidate)?;
                }
                let (ciphertext, nonce): (String, String) = db.query_row(
                    "SELECT ciphertext,nonce FROM sync_outbox WHERE id=?1 ORDER BY seq DESC LIMIT 1",
                    [id], |row| Ok((row.get(0)?, row.get(1)?)))?;
                let original = keys.decrypt_content(&ciphertext, &nonce)?;
                assert_eq!(
                    original.as_bytes(),
                    captured,
                    "resealing normalized captured JSON"
                );
                assert_eq!(ciphertext.starts_with("rsrs:v1:"), !legacy);
                assert!(store.witness_verify()?.intact);
            }
            Ok(())
        })?;
    }
    Ok(())
}
