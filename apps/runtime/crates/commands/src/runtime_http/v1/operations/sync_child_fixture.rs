#![cfg(test)]

use super::*;
use respire_protocol::{
    host_control::{HostAuthSessionMaterial, HostAuthVaultFactors},
    HostAuthIdentity,
};

fn hash(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// Selection-route qualification belongs to #403. Change the synthetic fixture
// through the existing owner dispatcher, with its real receipt and lease checks.
pub(super) fn activate(bound: std::net::SocketAddr, id: &str) -> Result<()> {
    use crate::runtime_http::v1::{rest_dispatch, transport};
    let parts = axum::http::Request::get("/v1/spaces")
        .header("host", bound.to_string())
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(())?
        .into_parts()
        .0;
    let id = id.to_owned();
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let scope = transport::authorize(&parts, bound, bound)
                .await
                .map_err(|e| anyhow::anyhow!("fixture selection authorization: {e:?}"))?;
            rest_dispatch::submit(scope, rest_dispatch::Access::Write, move |ctx| {
                ctx.library
                    .patch_device_space(
                        ctx.ownership,
                        &id,
                        auth::DeviceSpacePatch {
                            name: None,
                            active: Some(true),
                        },
                        || ctx.may_commit(),
                    )
                    .map_err(|_| transport::unavailable())?
                    .ok_or_else(transport::unavailable)?;
                Ok(())
            })
            .await
            .map_err(|e| anyhow::anyhow!("fixture selection dispatch: {e:?}"))
        })
}

fn seed(path: &Path, keys: &SessionKeys, id: &str) -> Result<()> {
    let entry = serde_json::from_value(json!({
        "id":id, "kind":"Context", "tags":[], "title":id, "content":"synthetic child content",
        "user":"alice", "computer":"fixture", "project":"", "parent_id":"", "emotion":0,
        "importance":"important", "created_at":"2026-01-01T00:00:00Z", "updated_at":"2026-01-01T00:00:00Z"
    }))?;
    let blob = MemoryEngine::seal_for_indexing(keys, &entry, "alice")?;
    assert!(LocalStore::open(path)?.put_inner(&blob, true)?);
    Ok(())
}

pub(super) fn unlock(root: &Path, password: &str) -> Result<()> {
    auth::supply_runtime_session(respire_protocol::credentials::RuntimeUnlock {
        schema_version: respire_protocol::credentials::CREDENTIAL_SCHEMA_V,
        profile: root.to_owned(),
        session_sha256: hash(fs::read(root.join("session.json"))?),
        instance_id: uuid::Uuid::new_v4().to_string(),
        generation: 1,
        super_password: Some(password.to_owned()),
        login_password: None,
        legacy_secret: None,
        provider_credentials: vec![],
    })
}

pub(super) fn migrate(root: &Path, address: &str) -> Result<(String, String, String)> {
    let (password, urk, salt, wrapped, nonce) = auth::new_vault_v4()?;
    let keys = SessionKeys::from_urk(urk)?;
    let mut session = json!({"user":"alice", "vault_version":4, "kdf_salt":salt,
        "wrapped_urk":wrapped,"urk_nonce":nonce});
    let path = auth::write_session_json(&session)?;
    unlock(root, &password)?;
    let lock = LibraryLock::try_acquire(root)?;
    seed(&root.join("rsrs.db"), &keys, "parent")?;
    let aliases =
        auth::with_runtime_library(root, |_, _, library| -> Result<BTreeMap<String, String>> {
            let mut aliases = BTreeMap::new();
            for name in ["alpha", "beta"] {
                let space = library.create_device_space(&lock, name.into(), || true, || true)?;
                let id = serde_json::to_value(space)?["id"]
                    .as_str()
                    .context("child id")?
                    .to_owned();
                seed(
                    &root
                        .join(".respire-local-spaces-v1")
                        .join(&id)
                        .join("onememory.db"),
                    &keys,
                    name,
                )?;
                library
                    .patch_device_space(
                        &lock,
                        &id,
                        auth::DeviceSpacePatch {
                            name: None,
                            active: Some(name == "beta"),
                        },
                        || true,
                    )?
                    .context("missing child")?;
                aliases.insert(id, name.into());
            }
            Ok(aliases)
        })?
        .context("missing legacy authority")??;
    let id = |name| {
        aliases
            .iter()
            .find(|(_, alias)| *alias == name)
            .map(|(id, _)| id.clone())
            .unwrap()
    };
    let alpha = id("alpha");
    let beta = id("beta");
    let session_sha256 = hash(fs::read(&path)?);
    let identity = HostAuthIdentity::Bound {
        account_id: hash(b"alice"),
        session_sha256: session_sha256.clone(),
    };
    let material = HostAuthSessionMaterial {
        session_sha256,
        factors: HostAuthVaultFactors::V4 {
            super_password: password.clone(),
        },
    };
    lock.migrate_preview(
        &respire_app::migration::PreviewMigration {
            installation: root,
            profile: root,
            identity: &identity,
            aliases: &aliases,
            selected: Some(&beta),
            destination: None,
            epoch: None,
            uncaptured: &BTreeMap::new(),
            backup_budget: u64::MAX,
        },
        Some(&material),
        || false,
    )?;
    session["addr"] = json!(address);
    session["token"] = json!("synthetic-cloud-token");
    auth::write_session_json(&session)?;
    unlock(root, &password)?;
    Ok((alpha, beta, password))
}

pub(super) fn serve_sync(server: &tiny_http::Server, initial: bool, upload: bool) -> Result<()> {
    let paths = if initial {
        vec![
            "/sync/capabilities",
            "/pull",
            "/sync/capabilities",
            "/pull",
            "/push/batch",
            "/pull",
        ]
    } else if upload {
        vec!["/sync/capabilities", "/pull", "/push/batch", "/pull"]
    } else {
        vec!["/sync/capabilities", "/pull"]
    };
    for path in paths {
        let mut request = server
            .recv_timeout(WAIT)?
            .context("missing cloud request")?;
        assert!(
            request.url().starts_with(path),
            "unexpected path {}",
            request.url()
        );
        if path == "/sync/capabilities" {
            request.respond(tiny_http::Response::empty(404))?;
        } else if path == "/push/batch" {
            let body: Value = serde_json::from_reader(request.as_reader())?;
            let items = body["items"].as_array().context("push items")?;
            assert_eq!(items.len(), 1);
            assert_eq!(items[0]["id"], "alpha");
            assert!(items[0].get("user").is_none());
            assert_eq!(items[0]["embedding_enc"], "");
            assert!(!serde_json::to_string(&body)?.contains("synthetic child"));
            request.respond(tiny_http::Response::from_string(
                json!({"replaced":[true]}).to_string(),
            ))?;
        } else {
            request.respond(tiny_http::Response::from_string(
                json!({"blobs":[],"total":0}).to_string(),
            ))?;
        }
    }
    Ok(())
}

pub(super) fn device_history(root: &Path, alpha: &str, beta: &str) -> Result<Vec<Vec<String>>> {
    [root.join("rsrs.db"),
        root.join(".respire-local-spaces-v1").join(alpha).join("onememory.db"),
        root.join(".respire-local-spaces-v1").join(beta).join("onememory.db")]
        .into_iter().map(|path| {
            let connection = rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let mut query = connection.prepare("SELECT json_array(seq,op_id,id,base_rev,parent_op_id,user,ciphertext,nonce,embedding_enc,updated_at,deleted,state) FROM sync_outbox WHERE state='device_pending' ORDER BY seq")?;
            let rows = query.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(rows)
        }).collect()
}

pub(super) fn check_queues(root: &Path, alpha: &str, beta: &str) -> Result<()> {
    for (id, path) in [
        ("parent", root.join("rsrs.db")),
        (
            "alpha",
            root.join(".respire-local-spaces-v1")
                .join(alpha)
                .join("onememory.db"),
        ),
        (
            "beta",
            root.join(".respire-local-spaces-v1")
                .join(beta)
                .join("onememory.db"),
        ),
    ] {
        let connection = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let pending: i64 = connection.query_row(
            "SELECT count(*) FROM sync_outbox WHERE state='device_pending'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(pending, 1, "{id} history must remain ineligible");
        let sendable: i64 = connection.query_row(
            "SELECT count(*) FROM sync_outbox WHERE state IN ('pending','unsealed')",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(sendable, 0, "{id} must have no sendable operations");
        let store = LocalStore::open_read_only(&path)?;
        assert!(store.read_record(id)?.is_some(), "local {id} survives sync");
        let receipt: String = connection.query_row(
            "SELECT value FROM meta WHERE key='preview.store.scope.v1'",
            [],
            |row| row.get(0),
        )?;
        let receipt: Value = serde_json::from_str(&receipt)?;
        if id == "alpha" {
            assert_eq!(receipt["destination"]["account"], "alice");
            assert_eq!(
                store.read_record(id)?.unwrap().payload.content,
                "synthetic child edited"
            );
        } else {
            assert!(receipt["destination"].is_null(), "{id} must remain unbound");
        }
    }
    Ok(())
}
