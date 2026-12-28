#![cfg(test)]

//! Compiled only into the storage unit-test binary. The parent owns termination.
use super::*;
use anyhow::Context;
use rusqlite::{hooks::Action, params, ErrorCode};
use serde_json::{json, Value};
use std::{cell::Cell, env, fs, time::Instant};

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
}

fn requested(stage: &str) -> bool {
    ACTIVE.get() && env::var("PREVIEW_395_ACTION").as_deref() == Ok(stage)
}

pub(in super::super) fn boundary(stage: &str) {
    if requested(stage) {
        fs::write("boundary", stage).unwrap();
        // A closed parent pipe must also release a stranded child.
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).unwrap();
        panic!("parent did not terminate the rehearsal child");
    }
}

pub(super) fn before_ddl(tx: &Transaction<'_>) -> Result<()> {
    boundary("before-ddl");
    if requested("full") {
        let pages: i64 = tx.query_row("PRAGMA page_count", [], |r| r.get(0))?;
        let limit: i64 =
            tx.query_row(&format!("PRAGMA max_page_count={pages}"), [], |r| r.get(0))?;
        ensure!(limit == pages);
    }
    if requested("mid-batch") {
        let mut updates = 0;
        tx.update_hook(Some(move |action, _: &str, table: &str, _: i64| {
            if action == Action::SQLITE_UPDATE && table == "memories" {
                updates += 1;
                if updates == 4 {
                    boundary("mid-batch");
                }
            }
        }));
    }
    Ok(())
}

fn unlock(index: usize) -> Result<SessionKeys> {
    let fixture: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../crypto/fixtures/vault-v1-v4.json"
    )))?;
    let vector = &fixture["vectors"][index];
    let text = |name: &str| fixture[name].as_str().context("missing fixture input");
    let wrapped = vector["wrapped_urk"].as_str().unwrap();
    let nonce = vector["nonce"].as_str().unwrap();
    let salt = text("salt")?;
    let secret = text("secret_key")?;
    let factor = text("super_password")?;
    match vector["version"].as_u64() {
        Some(1) => SessionKeys::unlock(
            text("login")?,
            text("account_secret")?,
            salt,
            wrapped,
            nonce,
        ),
        Some(2) => SessionKeys::unlock_super(factor, salt, wrapped, nonce),
        Some(3) => SessionKeys::unlock_vault(factor, secret, salt, wrapped, nonce),
        Some(4) => SessionKeys::unlock_v4(secret, salt, wrapped, nonce),
        _ => anyhow::bail!("unknown fixture"),
    }
}

fn seed(
    path: &Path,
    scope: &str,
    rows: usize,
    width: usize,
    version: u8,
    keys: &SessionKeys,
) -> Result<()> {
    ensure!(!path.exists());
    ensure!(matches!(
        (rows, width),
        (0 | 16 | 1000 | 100000, 128) | (100, 1048576)
    ));
    if version == 0 {
        fs::write(
            path,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../../test-cases/fixtures/db/respire-1x-synthetic.db"
            )),
        )?;
    } else {
        drop(LocalStore::open(path)?);
    }
    let writers = [
        SessionKeys::from_legacy_urk(keys.urk)?,
        SessionKeys::from_urk(keys.urk)?,
    ];
    let mut db = Connection::open(path)?;
    witness::register_witness_functions(&db)?;
    db.execute_batch("PRAGMA journal_mode=WAL")?;
    let tx = db.transaction()?;
    for i in 0..rows {
        let id = format!("{scope}-{i:06}");
        let body = id.clone() + &"X".repeat(width - id.len());
        let payload = json!({"title":"title","kind":"context","tags":"","content":body,
            "user":"inner","computer":"","project":"","created_at":"created","updated_at":"clock"});
        let (nonce, cipher) = writers[i % 2].encrypt_content(&payload.to_string())?;
        tx.prepare_cached("INSERT INTO memories(id,user,updated_at,ciphertext,nonce,dirty,title,kind,created_at,importance)
          VALUES(?1,?2,'outer',?3,?4,?5,'title','context','created','normal')")?
            .execute(params![id,scope,cipher,nonce,rows==16 && i<2])?;
    }
    if rows == 16 {
        tx.execute_batch("INSERT INTO memories(id,deleted,dirty) VALUES('empty',1,0)")?;
        tx.execute(
            "UPDATE memories SET updated_at='later' WHERE id=?1",
            [format!("{scope}-000000")],
        )?;
        if scope == "bound" && version == 1 {
            tx.execute_batch("INSERT INTO meta VALUES('sync_v2_epoch','preview')")?;
        }
        if scope == "beta" {
            tx.execute_batch("DELETE FROM sync_outbox WHERE seq=2")?;
        }
    }
    tx.commit()?;
    Ok(())
}

#[test]
#[ignore = "run only through preview-395/run.py"]
fn synthetic_child() -> Result<()> {
    let root = env::current_dir()?;
    ensure!(root == PathBuf::from(env::var("RSRS_DATA_DIR")?));
    let target = PathBuf::from(env::var("CARGO_TARGET_DIR")?);
    ensure!(root.parent() == Some(target.as_path()));
    ensure!(root == PathBuf::from(env::var("HOME")?));
    ensure!(root == PathBuf::from(env::var("USERPROFILE")?));
    let action = env::var("PREVIEW_395_ACTION")?;
    let scope = env::var("PREVIEW_395_SCOPE")?;
    ensure!(matches!(
        scope.as_str(),
        "bound" | "parent" | "alpha" | "beta"
    ));
    let installation = root.join("owner-only-installation");
    let path = installation.join(format!("{scope}.db"));
    let vector = env::var("PREVIEW_395_VECTOR")?.parse()?;
    let version = env::var("PREVIEW_395_VERSION")?.parse()?;
    let rows = env::var("PREVIEW_395_ROWS")?.parse()?;
    let keys = std::cell::OnceCell::new();
    if action == "seed" {
        if !installation.exists() {
            #[cfg(windows)]
            respire_spawn::owner_credential::LocalSpaceNamespace::make_fixture_installation(&root)?;
            #[cfg(not(windows))]
            fs::create_dir(&installation)?;
        }
        return seed(
            &path,
            &scope,
            rows,
            env::var("PREVIEW_395_WIDTH")?.parse()?,
            version,
            &unlock(vector)?,
        );
    }
    ACTIVE.set(true);
    let start = Instant::now();
    let result = LocalStore::upgrade_preview(
        &path,
        |read| {
            ensure!(action != "reopen", "unexpected conversion");
            let size: u64 = read.query_row(
                "SELECT page_count*page_size FROM pragma_page_count, pragma_page_size",
                [],
                |r| r.get(0),
            )?;
            Ok(PreviewUpgrade {
                keys: keys.get_or_init(|| unlock(vector).unwrap()),
                backup_budget: if action == "low" { size - 1 } else { size },
                binding: if scope == "bound" {
                    Binding::Bound {
                        epoch: (version == 1 && rows == 16).then_some("preview"),
                    }
                } else {
                    Binding::Device
                },
                uncaptured: if scope == "beta" {
                    &["beta-000001"]
                } else {
                    &[]
                },
            })
        },
        |_, _| Ok(()),
    );
    let seconds = start.elapsed().as_secs_f64();
    match action.as_str() {
        "low" => ensure!(result
            .unwrap_err()
            .to_string()
            .contains("insufficient space")),
        "busy" | "full" => {
            let error = result.unwrap_err();
            let code = error
                .downcast_ref::<rusqlite::Error>()
                .and_then(|e| e.sqlite_error_code());
            let expected = if action == "busy" {
                ErrorCode::DatabaseBusy
            } else {
                ErrorCode::DiskFull
            };
            ensure!(code == Some(expected), "{error:#}");
        }
        "reopen" => ensure!(result?.is_none()),
        "upgrade" => ensure!(result?.is_some()),
        _ => anyhow::bail!("missed boundary {action}: {result:?}"),
    }
    fs::write("elapsed", seconds.to_string())?;
    let mut release = String::new();
    std::io::stdin().read_line(&mut release)?;
    Ok(())
}
