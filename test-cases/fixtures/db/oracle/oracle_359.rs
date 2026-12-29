// Compiled beside writer-359.rs inside the frozen Runtime test module.
fn capture(store: &LocalStore, keys: &SessionKeys, mut entry: MemoryEntry) -> Result<()> {
    entry.id = "split".into();
    entry.content = "\u{96ea}".repeat(501) + "tail";
    entry.emotion = 0.375;
    entry.tags = vec!["a".into(), "b".into()];
    entry.see_also.push("b".into());
    entry.supersedes = "earlier".into();
    entry.superseded_by = "later".into();
    let mut split = MemoryEngine::seal_for_indexing(keys, &entry, "route")?;
    split.updated_at = "2026-02-01T00:00:00Z".into();

    let raw = |row: &crate::StoredMemory| -> Result<Value> {
        Ok(serde_json::from_str(
            &keys.decrypt_content(&row.ciphertext, &row.nonce)?,
        )?)
    };
    let mut payload = raw(&split)?;
    payload["future"] = json!({"nullable":null,"empty":""});
    (split.nonce, split.ciphertext) = keys.encrypt_content(&payload.to_string())?;
    store.put_inner(&split, false)?;

    let mut evidence = json!({});
    for id in ["parent", "child", "extension", "split"] {
        let row = store
            .active_memory_exact(id)?
            .ok_or_else(|| anyhow::anyhow!("missing fixture head {id}"))?;
        evidence[id] = json!({
            "wire": row,
            "raw": raw(&row)?,
            "typed": MemoryEngine::open(keys, &row)?,
        });
    }
    let mut history = Vec::new();
    for op in store.outgoing()? {
        history.push(json!({"operation": op, "raw": raw(&op.blob)?}));
    }
    evidence["pending"] = json!(history);
    let output = std::path::PathBuf::from(std::env::var("ORACLE_359_OUTPUT")?);
    std::fs::write(
        output.join("reads.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    Ok(())
}
