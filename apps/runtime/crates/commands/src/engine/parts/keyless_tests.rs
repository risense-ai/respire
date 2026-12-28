use super::*;
use respire_app::transport::local::StoreScope;

fn command(args: &[&str]) -> Result<ResultEnvelope> {
    let result = crate::runtime_executor::capture_run(
        std::iter::once("--json")
            .chain(args.iter().copied())
            .map(String::from)
            .collect(),
    );
    anyhow::ensure!(result.exit == 0, "{args:?}: {:?}", result.envelope);
    Ok(result.envelope)
}

#[test]
fn keyless_local_commands() -> Result<()> {
    // Run with process-local configuration and an empty credential environment.
    if std::env::var_os("RSRS_COMMAND_FIXTURE").is_none() {
        let dir = tempfile::tempdir()?;
        let mut child = std::process::Command::new(std::env::current_exe()?);
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("RSRS_") {
                child.env_remove(key);
            }
        }
        let status = child
            .args([
                "--exact",
                "engine::keyless_tests::keyless_local_commands",
                "--nocapture",
            ])
            .env("HOME", dir.path())
            .env("USERPROFILE", dir.path())
            .env("RSRS_DATA_DIR", dir.path())
            .env("RSRS_COMMAND_FIXTURE", "1")
            .env("RSRS_USER", "unrelated")
            .env("RSRS_CORE_TEST_MODE", "1")
            .env("RSRS_NO_AUTOSYNC", "1")
            .status()?;
        anyhow::ensure!(status.success(), "isolated command fixture failed");
        return Ok(());
    }
    static CREDENTIAL_ACCESS: AtomicBool = AtomicBool::new(false);
    assert!(crate::host_hooks::install(crate::host_hooks::HostHooks {
        note_credential_access: Some(|_| CREDENTIAL_ACCESS.store(true, Ordering::Relaxed)),
        ..Default::default()
    }));
    let root = service::data_dir().canonicalize()?;
    let path = root.join("rsrs.db");
    let store = LocalStore::create_preview(&path)?;
    assert!(command(&[
        "remember",
        "unadmitted",
        "--importance",
        "important",
        "--force"
    ])
    .is_err());
    assert_eq!(store.catalog_counts()?.0, 0);
    store.install_store_scope(
        &StoreScope {
            installation: root.clone(),
            profile: root.clone(),
            database: path.canonicalize()?,
            generation: Uuid::new_v4().to_string(),
            space: "beta".into(),
            owner: "selected".into(),
        },
        None,
    )?;
    drop(store);
    crate::rpc_serve::mark_http_fixture_ready();
    let status = command(&["status"])?;
    assert_eq!(status.summary["unlocked"], true);
    assert_eq!(status.summary["offline"], true);
    let parent = command(&[
        "remember",
        "parent",
        "--title",
        "root",
        "--importance",
        "important",
        "--force",
    ])?;
    let parent = parent.summary["id"].as_str().context("parent id")?;
    let child = command(&[
        "remember",
        "child",
        "--title",
        "leaf",
        "--importance",
        "important",
        "--force",
    ])?;
    let id = child.summary["id"].as_str().context("child id")?;
    // Normal remember uses the ambient structured resident view, not snapshots: [].
    for args in [
        vec!["remember", "root parent", "--importance", "important"],
        vec![
            "remember",
            "root parent",
            "--importance",
            "important",
            "--parent",
            parent,
        ],
    ] {
        let before = LocalStore::open_existing(&path)?.memory_revision()?;
        let candidates = crate::runtime_executor::capture_run(
            std::iter::once("--json")
                .chain(args)
                .map(String::from)
                .collect(),
        )
        .envelope;
        assert!(
            matches!(candidates.status, OutputStatus::Pending),
            "{candidates:?}"
        );
        assert_eq!(candidates.summary["written"], false);
        assert!(
            candidates.details["merge"]
                .as_array()
                .context("merge candidates")?
                .iter()
                .any(|item| item["entry"]["id"] == parent),
            "{candidates:?}"
        );
        let store = LocalStore::open_existing(&path)?;
        assert_eq!(store.catalog_counts()?.0, 2);
        assert_eq!(store.memory_revision()?, before);
        assert!(store.outgoing()?.is_empty());
    }
    let body = "x".repeat(501) + "tail";
    command(&["update", id, "--content", &body])?;
    command(&["attach", id, "--parent", parent])?;
    let shown = command(&["show", id])?;
    assert_eq!(shown.details["entry"]["user"], "selected");
    assert_eq!(shown.details["entry"]["content"], body);
    for _ in 0..2 {
        let recall = command(&["recall", "leaf", "--titles"])?;
        assert_eq!(recall.details[0]["id"], id);
    }
    let chain = command(&["chain", parent])?;
    assert_eq!(chain.details["descendants"][0]["content"], body);
    assert_eq!(
        command(&["chain", id])?.details["ancestors"][0]["id"],
        parent
    );
    assert_eq!(command(&["list"])?.summary["count"], 2);
    assert!(command(&["list", "--metadata"])?.details[0]
        .get("content")
        .is_none());
    let tree = command(&["tree"])?;
    assert_eq!(tree.details[0]["children"][0]["id"], id);
    assert_eq!(command(&["passport"])?.summary["user"], "selected");
    assert_eq!(command(&["repack"])?.summary["fixed"], 0);
    let due = command(&["review", "--due"])?;
    assert_eq!(due.summary["due_count"], 2);
    for expected in [id, parent] {
        assert!(due.details["due"]
            .as_array()
            .context("due items")?
            .iter()
            .any(|item| item["id"] == expected));
    }
    command(&["review", id, "--history"])?;
    command(&["forget", id])?;
    command(&["restore", id])?;
    assert_eq!(
        command(&["show", id])?.details["entry"]["parent_id"],
        parent
    );
    command(&["purge", id])?;
    let store = LocalStore::open_existing(&path)?;
    let revision = store.memory_revision()?;
    command(&["purge", id])?;
    let missing = crate::runtime_executor::capture_run(vec!["restore".into(), id.into()]);
    assert_eq!(missing.exit, 2);
    assert_eq!(missing.envelope.details["error_type"], "user");
    assert!(missing
        .envelope
        .errors
        .iter()
        .any(|message| message.contains("not found")));
    assert_eq!(store.memory_revision()?, revision);
    assert!(store.read_record(id)?.is_none());
    assert!(store.outgoing()?.is_empty());
    let mut converted = store.read_record(parent)?.context("parent record")?;
    converted.id = "converted".into();
    converted.user = "route".into();
    converted.payload.user = "original author".into();
    converted.payload.tags = "a, b,,a".into();
    converted.payload.content = body.clone();
    store.put_record(&converted)?;
    command(&["update", "converted", "--title", "edited"])?;
    let edited = store.read_record("converted")?.context("edited record")?;
    assert_eq!(edited.user, converted.user);
    assert_eq!(edited.payload.user, converted.payload.user);
    assert_eq!(edited.payload.tags, converted.payload.tags);
    assert_eq!(edited.payload.content, body);
    assert_eq!(edited.payload.title, "edited");
    converted.id = "procedure".into();
    converted.payload.kind = "skill".into();
    converted.payload.title = "incomplete procedure".into();
    store.put_record(&converted)?;
    let result = crate::runtime_executor::capture_run(vec!["--json".into(), "audit".into()]);
    assert_eq!(result.exit, 2, "{:?}", result.envelope);
    let audit = result.envelope;
    assert!(matches!(audit.status, OutputStatus::Warn));
    assert_eq!(audit.summary["skill_template_gaps"], 1);
    assert_eq!(audit.summary["skill_template_gaps_skipped"], false);
    let diary = command(&["remember", "synthetic diary line"])?;
    let day = chrono::Local::now().format("%Y-%m-%d").to_string();
    assert_eq!(
        diary.summary["id"],
        diary_track_identity("selected", &day).0
    );
    assert_eq!(
        command(&["diary", "--contains", "synthetic diary line"])?.summary["count"],
        1
    );
    let search = command(&["diary-search", "synthetic diary line", "--mode", "lexical"])?;
    let hit = &search.details["items"][0];
    assert_eq!(hit["source_id"], diary.summary["id"]);
    let fragment = command(&[
        "diary-fragment",
        hit["source_id"].as_str().context("diary source")?,
        hit["fragment_id"].as_str().context("diary locator")?,
    ])?;
    assert_eq!(fragment.details["items"][0]["text"], hit["text"]);
    assert!(!CREDENTIAL_ACCESS.load(Ordering::Relaxed));
    assert!(!root.join("session.json").exists());
    Ok(())
}
