use super::*;
use serde_json::json;

fn entry() -> Result<MemoryEntry> {
    let mut stored = StoredMemory::new_pending("memory-id".into(), "routing-owner".into());
    stored.local_kind = "decision".into();
    stored.local_tags = " first, , second ,".into();
    stored.local_title = "private-title".into();
    stored.local_parent_id = "parent".into();
    stored.local_created_at = "created".into();
    stored.updated_at = "updated".into();
    stored.local_plain = LocalPlaintext {
        has_plaintext: true, content: "\u{8bb0}\u{5fc6}\u{5185}\u{5bb9}".repeat(601),
        emotion: 0.75, supersedes: "previous".into(), superseded_by: "next".into(),
        see_also: vec!["z-link".into(), "a-link".into()],
        unknown_fields: Default::default(),
        author: "private-author".into(), ..Default::default()
    };
    MemoryEngine::open(&SessionKeys::local_only(), &stored)
}

#[test]
fn local_only_roundtrip_and_relationships() -> Result<()> {
    let keys = SessionKeys::local_only();
    let original = entry()?;
    assert!(original.content.chars().count() > 2000);
    let mut stored = MemoryEngine::seal_for_indexing(&keys, &original, "routing-owner")?;
    stored.local_artifact = vec![7, 8, 9];
    assert!(stored.ciphertext.is_empty() && stored.nonce.is_empty());
    assert!(stored.local_plain.has_plaintext);
    assert!(!stored.local_plain.purged);
    assert_eq!(stored.local_plain.author, original.user);
    assert_ne!(stored.user, original.user);
    assert!(stored.source_token().starts_with("v2:"));
    assert_eq!(stored.source_token().len(), 35);
    let opened = MemoryEngine::open(&keys, &stored)?;
    assert_eq!(serde_json::to_value(&opened)?, serde_json::to_value(&original)?);
    assert_eq!(opened.tags, vec!["first", "second"]);
    assert_eq!(MemoryEngine::payload_parent(&keys, &stored)?, "parent");
    let edges = MemoryEngine::reseal_edges(&keys, &stored, "edges-stamp", |p| {
        p.supersedes = "new-previous".into();
        p.superseded_by = "new-next".into();
        p.see_also.reverse();
        p.modified_by = "editor".into();
    })?;
    assert_ne!(edges.source_token(), stored.source_token());
    let parent = MemoryEngine::reseal_parent(&keys, &edges, "new-parent", "parent-stamp")?;
    assert_ne!(parent.source_token(), edges.source_token());
    assert_eq!(parent.local_artifact, stored.local_artifact);
    assert_eq!(edges.local_artifact, stored.local_artifact);
    assert!(parent.ciphertext.is_empty() && parent.nonce.is_empty());
    assert_eq!(MemoryEngine::payload_parent(&keys, &parent)?, "new-parent");
    let opened = MemoryEngine::open(&keys, &parent)?;
    assert_eq!(opened.content, original.content);
    assert_eq!(opened.emotion, original.emotion);
    assert_eq!(opened.unknown_fields, original.unknown_fields);
    assert_eq!(opened.user, original.user);
    assert_eq!(opened.see_also, vec!["a-link", "z-link"]);
    assert_eq!(opened.supersedes, "new-previous");
    assert_eq!(opened.superseded_by, "new-next");
    assert_eq!(opened.parent_id, "new-parent");
    assert_eq!(opened.updated_at, "parent-stamp");
    assert_eq!(opened.modified_by, "editor");
    let invalid = MemoryEngine::reseal_edges(&keys, &stored, "bad", |p| p.content.clear());
    assert!(invalid.is_err());
    let mut with_unknown = original.clone();
    with_unknown.unknown_fields = serde_json::from_value(json!({"future_field": {
        "nested": [1, {"value": "private-extension"}]
    }}))?;
    assert!(MemoryEngine::seal_for_indexing(&keys, &with_unknown, "routing-owner").is_err());
    Ok(())
}

#[test]
fn open_and_hydrate_preserve_legacy_unknown_fields() -> Result<()> {
    let vault = SessionKeys::from_urk([7; 32])?;
    let local = SessionKeys::local_only();
    let mut stored = StoredMemory::new_pending("legacy-id".into(), "routing-owner".into());
    let payload = json!({
        "kind": "context", "tags": "legacy", "title": "legacy-title", "content": "legacy-body",
        "user": "legacy-author", "computer": "pc", "project": "p",
        "created_at": "c", "updated_at": "u",
        "future_field": {"nested": [1, {"value": "private-extension"}]}
    });
    (stored.nonce, stored.ciphertext) = vault.encrypt_content(&serde_json::to_string(&payload)?)?;
    hydrate_local(&vault, &mut stored)?;
    let opened = MemoryEngine::open(&local, &stored)?;
    assert_eq!(opened.unknown_fields["future_field"]["nested"][1]["value"], "private-extension");
    assert_eq!(opened.user, "legacy-author");
    let wire = serde_json::to_string(&stored)?;
    assert!(!wire.contains("private-extension"));
    assert!(!wire.contains("future_field"));
    Ok(())
}

#[test]
fn local_source_never_serializes_on_wire() -> Result<()> {
    let keys = SessionKeys::local_only();
    let original = entry()?;
    let stored = MemoryEngine::seal_for_indexing(&keys, &original, "routing-owner")?;
    let wire = serde_json::to_string(&stored)?;
    let value: serde_json::Value = serde_json::from_str(&wire)?;
    assert_eq!(value, json!({
        "id": "memory-id", "user": "routing-owner", "ciphertext": "",
        "nonce": "", "embedding_enc": "", "updated_at": "updated", "deleted": false
    }));
    for secret in [original.content.as_str(), original.title.as_str(), original.user.as_str(),
        stored.local_plain.source_token.as_str(), "private-extension", "future_field", "local_plain"] {
        assert!(!wire.contains(secret));
    }
    let decoded: StoredMemory = serde_json::from_str(&wire)?;
    assert_eq!(decoded.local_plain, LocalPlaintext::default());
    assert_eq!(decoded.local_plain.emotion, -1.0);
    Ok(())
}

#[test]
fn local_keys_refuse_crypto_and_vault_keys_still_roundtrip() -> Result<()> {
    let local = SessionKeys::local_only();
    assert!(!local.has_vault());
    assert_eq!(local.urk, [0; 32]);
    assert!(local.encrypt_content("private").is_err());
    assert!(local.decrypt_content("", "").is_err());
    assert!(local.migrate_embedding("").is_err());
    for keys in [SessionKeys::from_urk([9; 32])?, SessionKeys::from_legacy_urk([9; 32])?] {
        assert!(keys.has_vault());
        let (nonce, ciphertext) = keys.encrypt_content("legacy payload")?;
        assert_eq!(keys.decrypt_content(&ciphertext, &nonce)?, "legacy payload");
        assert!(local.decrypt_content(&ciphertext, &nonce).is_err());
    }
    Ok(())
}

#[test]
fn resolution_comparison_and_hydration() -> Result<()> {
    let local = SessionKeys::local_only();
    let original = entry()?;
    let stored = MemoryEngine::seal_for_indexing(&local, &original, "routing-owner")?;
    let mut changed = stored.clone();
    changed.updated_at = "later".into();
    assert!(MemoryEngine::equivalent_versions(&local, &stored, &changed)?);
    changed.local_plain.content.push('!');
    assert!(!MemoryEngine::equivalent_versions(&local, &stored, &changed)?);
    changed.deleted = true;
    changed.local_plain.purged = true;
    changed.local_artifact = vec![1];
    let token = changed.source_token().to_owned();
    MemoryEngine::prepare_resolution(&local, &mut changed, "resolved", Some("replacement"))?;
    assert_ne!(changed.source_token(), token);
    assert!(!changed.deleted && !changed.local_plain.purged);
    assert!(changed.local_artifact.is_empty());
    assert_eq!(MemoryEngine::open(&local, &changed)?.content, "replacement");
    assert_eq!(changed.local_content_head, "replacement");
    changed.local_plain.author.clear();
    assert_eq!(MemoryEngine::open(&local, &changed)?.user, changed.user);
    changed.local_kind = "unsupported".into();
    assert!(MemoryEngine::open(&local, &changed).is_err());
    assert!(MemoryEngine::payload_parent(&local, &changed).is_err());
    let vault = SessionKeys::from_urk([8; 32])?;
    let mut legacy = StoredMemory::new_pending(stored.id.clone(), stored.user.clone());
    (legacy.nonce, legacy.ciphertext) = vault.encrypt_content(
        &serde_json::to_string(&stored.to_payload_v2())?)?;
    let ciphertext = legacy.ciphertext.clone();
    hydrate_local(&vault, &mut legacy)?;
    assert_eq!(legacy.source_token(), compact_source_token(&ciphertext));
    assert!(legacy.source_token().starts_with("v2:"));
    assert_eq!(legacy.source_token().len(), 35);
    assert_eq!(legacy.local_plain.content, original.content);
    assert_eq!(legacy.local_plain.author, original.user);
    assert!(MemoryEngine::equivalent_versions(&local, &stored, &legacy)?);
    assert_eq!(MemoryEngine::open(&local, &legacy)?.content, original.content);
    Ok(())
}

#[test]
fn purge_and_source_token_fallbacks() {
    let mut stored = StoredMemory::new_pending("id".into(), "owner".into());
    assert!(!stored.is_purged());
    stored.deleted = true;
    assert!(stored.is_purged());
    stored.ciphertext = "legacy-source".into();
    assert!(!stored.is_purged());
    assert_eq!(stored.source_token(), "legacy-source");
    stored.local_plain.has_plaintext = true;
    stored.ciphertext.clear();
    assert!(!stored.is_purged());
    stored.local_plain.purged = true;
    assert!(stored.is_purged());
    stored.local_plain.source_token = fresh_source_token();
    assert_eq!(stored.source_token(), stored.local_plain.source_token);
}
