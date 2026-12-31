use super::*;
use std::io::Cursor;

#[test]
fn authenticated_legacy_archive_converts_only_its_detached_stage() -> Result<()> {
    restore_legacy_archive(false)
}

#[test]
#[ignore = "requires local BGE-M3 via RSRS_M3_DIR"]
fn titleless_diary_restore_reopens_with_local_bge_recall() -> Result<()> {
    std::env::var_os("RSRS_M3_DIR").context("set RSRS_M3_DIR to a local model")?;
    restore_legacy_archive(true)
}

fn restore_legacy_archive(rebuild: bool) -> Result<()> {
    use crate::core_sdk::profiles;
    use serde_json::json;
    use crate::{MemoryEngine, MemoryEntry, MemoryTransport};
    use crate::transport::local::LocalStore;
    use crate::snapshot::{create, digest_file, inventory, schema_digest, verify_backup};
    let directory = crate::test_lock::Isolate::new()?;
    #[cfg(windows)]
    let root = respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(directory.path())?;
    #[cfg(not(windows))]
    let root = directory.path().canonicalize()?;
    let keys = crate::SessionKeys::from_legacy_urk([42; 32])?;
    let source = root.join("rsrs.db");
    let legacy = LocalStore::open(&source)?;
    let mut profile: profiles::Selection = serde_json::from_value(json!({
        "model":"fixture", "backend":"remote", "engine":"cpu",
        "profile":{"id":"fixture","embedding":{"model_id":"fixture","revision":"r1",
            "dimensions":8,"max_tokens":32,"pooling":"sentence_embedding","normalize":true,
            "query_prefix":"","document_prefix":""}},
        "backend_profile":{"id":"remote","backend":"host_transport","provider":"fixture","protocol":"openai_embeddings"}
    }))?;
    profile.generation = profiles::generation_key_for_profile(&profile)?;
    let entry: MemoryEntry = serde_json::from_value(serde_json::json!({
        "id":"archive-entry","kind":"Context","tags":["second","first"],
        "title":"","content":format!("{}\u{5c3e}\u{90e8}", "Unicode \u{6587}\u{672c}\n".repeat(90)),
        "user":"payload-author","computer":"fixture","project":"legacy",
        "created_at":"2026-12-01T00:00:00Z","updated_at":"2026-12-02T00:00:00Z",
        "emotion":0.25,"parent_id":"","importance":"trivial","future":{"nested":[null,{"number":7}]}
    }))?;
    legacy.put(&MemoryEngine::seal_sync_snapshot(&keys, &entry, "alice")?)?;
    let queue = serde_json::to_value(legacy.outgoing_through(i64::MAX, Some(&keys))?)?;
    let selected = create(&root, "alice", "detached conversion", &keys)?;
    let original = root.join("snapshots").join(format!("{}.db", selected.id));
    let metadata = original.with_extension("json");
    let unchanged = [&source, &original, &metadata].map(std::fs::read);
    let ownership = crate::lock::LibraryLock::acquire(&root, std::time::Duration::from_secs(1))?;
    let mut wire = Vec::new();
    seal_verified_snapshot(&root, &ownership, &keys, "alice", &selected.id, &mut wire, || Ok(()))?;
    for (key, account) in [(&crate::SessionKeys::from_urk([8; 32])?, "alice"), (&keys, "bob")] {
        let mut output = Vec::new();
        assert!(open_to_stage(key, account, wire.as_slice(), &mut output, || Ok(())).is_err());
        assert!(output.is_empty(), "authentication fails before any database bytes are written");
    }
    let detached = root.join("detached.db");
    let manifest = open_to_stage(&keys, "alice", wire.as_slice(),
        crate::snapshot::private_new(&detached)?, || Ok(()))?;
    assert_eq!(serde_json::to_value(&manifest)?, serde_json::to_value(&selected)?);
    assert_eq!(serde_json::to_value(verify_backup(&root, &selected.id, &keys)?)?, serde_json::to_value(&selected)?);
    assert_eq!(digest_file(&detached)?, manifest.database_sha256);
    assert_eq!(schema_digest(&detached)?, manifest.database_schema_sha256);
    assert_eq!(inventory(&detached)?, (manifest.entries, manifest.sqlite_user_version));
    // Authenticate inconsistent metadata with the fixture key. The database bytes still match.
    let target = source.canonicalize()?;
    for field in ["schema", "witness", "partial"] {
        let mut inconsistent = verify_backup(&root, &selected.id, &keys)?;
        let expected = if field == "schema" {
            inconsistent.database_schema_sha256 = "0".repeat(64);
            "staged backup schema digest mismatch"
        } else {
            if field == "partial" {
                inconsistent.witness_count = None;
            } else {
                inconsistent.witness_count = Some(u64::MAX);
            }
            "snapshot witness checkpoint mismatch"
        };
        let mut archive = Vec::new();
        seal_to_stage(&keys, "alice", inconsistent, File::open(&original)?, &mut archive, || Ok(()))?;
        let stage = root.join(format!("{field}.db"));
        let authenticated = open_to_stage(&keys, "alice", archive.as_slice(),
            crate::snapshot::private_new(&stage)?, || Ok(()))?;
        let error = prepare_verified_stage(&keys, "alice", &target, &stage, &authenticated, &legacy)
            .err().context("inconsistent archive was published")?;
        assert!(error.to_string().contains(expected), "{error:#}");
        assert_eq!(digest_file(&stage)?, selected.database_sha256);
    }
    LocalStore::upgrade_plaintext_snapshot(&detached, &keys)?;
    let converted = LocalStore::open_plaintext(&detached)?;
    assert_eq!(serde_json::to_value(converted.entry(&entry.id)?.context("converted entry missing")?.0)?, serde_json::to_value(&entry)?);
    assert_eq!(converted.all(true)?.first().context("converted owner missing")?.user, "alice");
    assert_eq!(serde_json::to_value(converted.outgoing_through(i64::MAX, Some(&keys))?)?, queue);
    for (path, before) in [&source, &original, &metadata].into_iter().zip(unchanged) {
        assert_eq!(std::fs::read(path)?, before?, "original image remains unchanged: {}", path.display());
    }
    drop(converted);
    let transitional = rusqlite::Connection::open(&detached)?;
    transitional.pragma_update(None, "user_version", 2)?;
    drop(transitional);
    let mut v2 = verify_backup(&root, &selected.id, &keys)?;
    v2.sqlite_user_version = 2;
    v2.database_schema_sha256 = schema_digest(&detached)?;
    v2.database_sha256 = digest_file(&detached)?;
    let error = prepare_verified_stage(&keys, "alice", &target, &detached, &v2, &legacy)
        .err().context("v1 writer accepted v2")?;
    assert!(error.to_string().contains("explicit local writer"), "{error:#}");
    drop(legacy);
    std::fs::remove_file(&source)?;
    let live = LocalStore::open_plaintext(&source)?;
    live.activate_selection(&profile, &live.memory_revision()?)?;
    let custody = tempfile::tempdir_in(&root)?;
    let stage = custody.path().join("prepared.db");
    let unpack = || open_to_stage(&keys, "alice", wire.as_slice(), crate::snapshot::private_new(&stage)?, || Ok(()));
    let authenticated = unpack()?;
    let failure = prepare_verified_stage(&keys, "alice", &target, &stage, &authenticated, &live)
        .err().context("accepted a remote restore model")?;
    assert!(failure.to_string().contains("requires a local embedding model"), "{failure:#}");
    assert!(live.entry(&entry.id)?.is_none());
    assert_eq!(digest_file(&stage)?, selected.database_sha256);
    assert!(!root.join("core-index").exists());
    assert_eq!(std::fs::read_dir(custody.path())?.count(), 1);
    if !rebuild { return Ok(()); }
    crate::service::set_data_dir(root.to_str().context("invalid fixture root")?)?;
    drop(live);
    std::fs::remove_file(&source)?;
    let live = LocalStore::open_plaintext(&source)?;
    let stale = prepare_verified_stage(&keys, "alice", &target, &stage, &authenticated, &live)?;
    rusqlite::Connection::open(&stage)?.pragma_update(None, "application_id", 9876)?;
    assert!(stale(&live).err().context("changed stage published")?.to_string().contains("changed before publication"));
    assert!(live.entry(&entry.id)?.is_none());
    assert_eq!(std::fs::read_dir(custody.path())?.count(), 1);
    std::fs::remove_file(&stage)?;
    let drift = prepare_verified_stage(&keys, "alice", &target, &stage, &unpack()?, &live)?;
    let mut newer = entry.clone();
    newer.content = "accepted during detached rebuild".into();
    live.put_entry(&newer, "alice", &newer.updated_at, false, None)?;
    let revision = live.memory_revision()?;
    let boundary = live.outgoing_boundary()?;
    assert!(drift(&live).err().context("overwrote new edit")?.to_string().contains("target changed"));
    assert_eq!(live.memory_revision()?, revision);
    assert_eq!(live.outgoing_boundary()?, boundary);
    assert_eq!(live.entry(&entry.id)?.context("lost edit")?.0.content, newer.content);
    std::fs::remove_file(&stage)?;
    let invalid = prepare_verified_stage(&keys, "alice", &target, &stage, &unpack()?, &live)?;
    let db = rusqlite::Connection::open(&target)?;
    db.execute("INSERT INTO meta(key,value) VALUES(?1,x'ff')", [profiles::ACTIVE_SELECTION_KEY])?;
    assert!(invalid(&live).is_err(), "unreadable selection treated as default");
    db.execute("DELETE FROM meta WHERE key=?1", [profiles::ACTIVE_SELECTION_KEY])?;
    std::fs::remove_file(&stage)?;
    let publish = prepare_verified_stage(&keys, "alice", &target, &stage, &unpack()?, &live)?;
    // Reproduce equal cache keys for different images of the same library.
    let counter: i64 = rusqlite::Connection::open(&stage)?.query_row(
        "SELECT revision FROM retrieval_revision WHERE singleton=1", [], |row| row.get(0))?;
    db.execute("UPDATE retrieval_revision SET revision=?1 WHERE singleton=1", [counter])?;
    drop(db);
    let (_, pending, warm) = crate::resident::recall_catalog(&keys, &live)?;
    assert_eq!(pending, 1);
    let outcome = publish(&live)?;
    assert!(outcome.post_commit_warning.is_none());
    drop(live);
    let verify = |expected: Option<&str>| -> Result<()> {
        let (reopened, installed) = crate::service::open_runtime_store(&ownership)?;
        assert_eq!(installed.as_deref(), expected);
        assert_eq!(reopened.snapshot_quarantine_id()?.as_ref(), Some(&selected.id));
        assert!(reopened.ensure_snapshot_sync_allowed().is_err());
        let row = reopened.active_indexed_memory_exact(&entry.id, &reopened.active_generation_key()?)?.context("missing entry")?;
        let locator = row.local_artifact.strip_prefix(b"rsi1:").context("missing locator")?;
        let relative = Path::new("core-index").join(std::str::from_utf8(locator)?);
        assert!(root.join(&relative).is_file() && !custody.path().join(relative).exists());
        let (_, pending, lease) = crate::resident::recall_catalog(&keys, &reopened)?;
        assert!(!std::sync::Arc::ptr_eq(&warm, &lease));
        assert_eq!(pending, 0);
        let _scope = lease.enter();
        let model = crate::memory::bge::BgeEmbedder::load()?;
        let results: Vec<MemoryEntry> = crate::core_sdk::query(&model, &[],
            &crate::MemoryQuery::new("Unicode 文本").limit(1), "plain")?;
        assert_eq!(serde_json::to_value(&results)?, json!([entry]));
        crate::resident::clear()?;
        assert_eq!(serde_json::to_value(reopened.outgoing_through(i64::MAX, Some(&keys))?)?, queue);
        assert_eq!(digest_file(&original)?, selected.database_sha256);
        Ok(())
    };
    verify(None)?;
    let receipt = crate::snapshot::restore_locked(&root, "alice", &keys, &selected.id, &ownership)?;
    verify(Some(&selected.id))?;
    crate::snapshot::complete_restore(&root, &receipt)?;
    crate::snapshot::ensure_no_incomplete_restore(&root)?;
    verify(None)
}

fn manifest(account: &str, db: &[u8]) -> Manifest {
    Manifest {
        schema_version: 1,
        id: "123456789abcdef0123456789abcdef0".into(),
        created_at: "2026-11-25T00:00:00Z".into(),
        note: "test archive".into(),
        database_sha256: format!("{:x}", Sha256::digest(db)),
        bytes: db.len() as u64,
        entries: 1,
        source_library: "same-toolchain test source".into(),
        account_fingerprint: format!("{:x}", Sha256::digest(account.as_bytes())),
        sqlite_user_version: 1,
        database_schema_sha256: "test schema".into(),
        sdk_version: "1.0".into(),
        sdk_abi: 1,
        model: "test model".into(),
        witness_head: None,
        witness_count: None,
        witness_intact: None,
        witness_problem: None,
    }
}

fn archive(db: &[u8], keys: &crate::SessionKeys) -> Result<Vec<u8>> {
    let mut payload = Vec::new();
    seal_to_stage(keys, "alice", manifest("alice", db), db, &mut payload, || Ok(()))?;
    Ok(payload)
}

#[test]
fn streams_multichunk_database_in_both_existing_vault_namespaces() -> Result<()> {
    let db = vec![21; 3 * 64 * 1024 + 1];
    let current = crate::SessionKeys::from_urk([7; 32])?;
    let legacy = crate::SessionKeys::from_legacy_urk([7; 32])?;
    for (writer, reader) in [(&current, &legacy), (&legacy, &current)] {
        let payload = archive(&db, writer)?;
        let mut output = Vec::new();
        let mut checkpoints = 0;
        let restored = open_to_stage(reader, "alice", Cursor::new(payload), &mut output, || {
            checkpoints += 1;
            Ok(())
        })?;
        assert_eq!(restored.bytes, db.len() as u64);
        assert_eq!(output, db);
        assert!(checkpoints >= 5);
    }
    Ok(())
}

#[test]
fn different_key_account_or_altered_manifest_never_writes_db_bytes() -> Result<()> {
    let keys = crate::SessionKeys::from_urk([7; 32])?;
    let other = crate::SessionKeys::from_urk([8; 32])?;
    let payload = archive(b"database bytes", &keys)?;
    let mut output = Vec::new();
    assert!(open_to_stage(&other, "alice", payload.as_slice(), &mut output, || Ok(())).is_err());
    assert!(open_to_stage(&keys, "bob", payload.as_slice(), &mut output, || Ok(())).is_err());

    let header_size = u32::from_be_bytes(payload[8..12].try_into()?) as usize;
    let mut header: Header = serde_json::from_slice(&payload[12..12 + header_size])?;
    header.manifest.entries += 1;
    let altered = serde_json::to_vec(&header)?;
    let archive = [
        MAGIC.as_slice(),
        &(altered.len() as u32).to_be_bytes(),
        altered.as_slice(),
        &payload[12 + header_size..],
    ].concat();
    assert!(open_to_stage(&keys, "alice", archive.as_slice(), &mut output, || Ok(())).is_err());
    assert!(output.is_empty());
    Ok(())
}

#[test]
fn rejects_truncated_modified_trailing_oversized_and_cancelled_archives() -> Result<()> {
    let keys = crate::SessionKeys::from_urk([7; 32])?;
    let payload = archive(b"database bytes", &keys)?;
    let mut altered = payload.clone();
    if let Some(last) = altered.last_mut() {
        *last ^= 1;
    }
    let mut trailing = payload.clone();
    trailing.push(0);
    let mut oversized = payload.clone();
    oversized[8..12].copy_from_slice(&(MAX_HEADER as u32 + 1).to_be_bytes());
    for invalid in [&payload[..payload.len() - 1], &altered, &trailing, &oversized] {
        assert!(open_to_stage(&keys, "alice", invalid, std::io::sink(), || Ok(())).is_err());
    }

    let mut written = Vec::new();
    let mut checks = 0;
    assert!(open_to_stage(&keys, "alice", payload.as_slice(), &mut written, || {
        checks += 1;
        anyhow::ensure!(checks == 1, "cancelled");
        Ok(())
    }).is_err());
    assert!(written.is_empty());
    Ok(())
}

#[test]
fn native_snapshot_envelope_preserves_committed_wal_and_excludes_grants() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let profile = directory.path();
    let keys = crate::SessionKeys::from_urk([7; 32])?;
    let live = rusqlite::Connection::open(profile.join("rsrs.db"))?;
    live.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE memories(id TEXT PRIMARY KEY, ciphertext TEXT, nonce TEXT);
         CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT);
         CREATE TABLE access_grants(token_hash TEXT);
         INSERT INTO access_grants VALUES ('private-grant-does-not-travel');",
    )?;
    let (nonce, ciphertext) = keys.encrypt_content("fixture plaintext")?;
    live.execute(
        "INSERT INTO memories VALUES ('fixture', ?1, ?2)",
        rusqlite::params![ciphertext, nonce],
    )?;
    let id = super::super::create(profile, "alice", "fixture", &keys)?.id;
    let lock = crate::lock::LibraryLock::acquire(profile, std::time::Duration::ZERO)?;
    let mut archive = Vec::new();
    seal_verified_snapshot(profile, &lock, &keys, "alice", &id, &mut archive, || Ok(()))?;
    assert!(!archive
        .windows(b"private-grant-does-not-travel".len())
        .any(|window| window == b"private-grant-does-not-travel"));
    let imported = profile.join("detached-test.db");
    let restored = open_to_stage(
        &keys, "alice", archive.as_slice(), File::create(&imported)?, || Ok(()),
    )?;
    assert_eq!(restored.id, id);
    let separate = rusqlite::Connection::open(&imported)?;
    let (ciphertext, nonce): (String, String) = separate.query_row(
        "SELECT ciphertext, nonce FROM memories WHERE id='fixture'",
        [], |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(keys.decrypt_content(&ciphertext, &nonce)?, "fixture plaintext");
    assert_eq!(separate.query_row("SELECT count(*) FROM access_grants", [], |row| row.get::<_, u64>(0))?, 0);
    assert_eq!(live.query_row("SELECT count(*) FROM access_grants", [], |row| row.get::<_, u64>(0))?, 1);
    Ok(())
}


#[cfg(target_os = "linux")]
#[test]
fn authenticated_upload_enters_exact_native_custody_once() -> Result<()> {
    use respire_spawn::owner_credential::ArchiveOperation;
    use std::{fs, os::unix::fs::PermissionsExt};

    let owner = tempfile::tempdir()?;
    let root = owner.path().canonicalize()?;
    let root = root.as_path();
    fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
    let selected = root.join("rsrs.db");
    let unrelated = root.join("other.db");
    fs::write(&selected, "active library remains untouched")?;
    fs::write(&unrelated, "unrelated fixture library")?;
    let db = vec![63; 2 * 64 * 1024 + 1];
    let keys = crate::SessionKeys::from_urk([7; 32])?;
    let mut document = manifest("alice", &db);
    let path = selected.to_str().context("fixture path must be UTF-8")?;
    document.source_library = format!("{:x}", Sha256::digest(path.as_bytes()));
    let mut wire = Vec::new();
    seal_to_stage(&keys, "alice", document, db.as_slice(), &mut wire, || Ok(()))?;

    let operation = ArchiveOperation::from_v4_bytes(*uuid::Uuid::new_v4().as_bytes())?;
    let stage = |wire: &[u8], target: &Path| {
        let mut bytes = wire;
        BackupArchiveHeader::read(&mut bytes)?.authenticate(&keys, "alice")?
            .stage_for_restore(bytes, root, target, operation, || Ok(()))
    };

    let mut altered = wire.clone();
    if let Some(last) = altered.last_mut() { *last ^= 1; }
    assert!(stage(&wire, &unrelated).is_err());
    assert!(stage(&altered, &selected).is_err());
    assert!(stage(&wire[..wire.len() - 1], &selected).is_err());
    assert_eq!(fs::read_dir(root)?.count(), 2, "no partial upload is retained");

    let pending = stage(&wire, &selected)?;
    let handoff = pending.handoff();
    let ready = pending.publish(|| Ok(()))?;
    let actual = ready.consume(|reader| {
        let mut received = Vec::new();
        reader.read_to_end(&mut received)?;
        Ok(received)
    })?;
    assert_eq!(actual, wire);
    handoff.discard(root)?;
    assert_eq!(fs::read_dir(root)?.count(), 2);
    assert_eq!(fs::read(&selected)?, b"active library remains untouched");
    Ok(())
}
