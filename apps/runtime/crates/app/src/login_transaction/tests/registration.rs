    #[test]
    fn registration_requires_host_material_before_remote_or_credential_effects() -> Result<()> {
        for material in [None, Some(respire_protocol::HostAuthKeygenMaterial {
            kdf_salt: "invalid".into(), wrapped_urk: "invalid".into(), urk_nonce: "invalid".into(),
            super_password: "synthetic-host-super".into(),
            keyring_account: format!("login-{}", uuid::Uuid::new_v4().simple()), keyring_backend: "native".into(),
        })] {
            let isolated = crate::test_lock::Isolate::new()?;
            let _keyring = crate::migration::memory_keyring_for_test();
            let root = isolated.path().canonicalize()?;
            let ownership = AuthOwnership::acquire(&root, &root)?;
            let id = uuid::Uuid::new_v4().to_string();
            let params = HostAuthRegisterParams {
                schema_version: 1, binding: respire_protocol::ControlBinding {
                    installation_root: root.clone(), profile: root.clone(),
                    launch_id: uuid::Uuid::new_v4().to_string(), expected_account_id: None,
                }, identity: HostAuthIdentity::Absent, addr: "https://never-contact.invalid".into(),
                user: "synthetic-register".into(), password: "synthetic-host-password".into(),
                super_password: None, material,
            };
            assert!(control_register(&ownership, &id, &id, &params).is_err());
            let journal = load_journal()?;
            assert!(journal.operations[0].phase == AuthPhase::Admitted);
            assert!(journal.operations[0].backend.is_none());
            assert!(journal.active.as_ref().is_some_and(|active|
                active.backends.is_empty() && active.pass_backends.is_empty()));
            assert!(!root.join("session.json").exists());
            let durable = String::from_utf8(std::fs::read(recovery_path())?)?;
            assert!(!durable.contains("synthetic-host-super") && !durable.contains("synthetic-host-password"));
            assert_eq!(control_register(&ownership, &id, &id, &params)?.outcome, HostAuthAccountOutcome::Unknown);
        }
        Ok(())
    }

    #[test]
    fn registration_commits_and_rolls_back_without_runtime_credential_custody() -> Result<()> {
        registration_fixture(RegistrationFinish::Rollback)
    }

    #[test]
    fn committed_registration_journal_accepts_the_old_reader() -> Result<()> {
        registration_fixture(RegistrationFinish::Complete)
    }

    #[test]
    fn registration_completion_preserves_recovery_when_second_live_verification_fails() -> Result<()> {
        registration_fixture(RegistrationFinish::RejectReplacement)
    }

    enum RegistrationFinish {
        Rollback,
        Complete,
        RejectReplacement,
    }

    fn registration_fixture(finish: RegistrationFinish) -> Result<()> {
        let isolated = crate::test_lock::Isolate::new()?;
        let _keyring = crate::migration::memory_keyring_for_test();
        let root = isolated.path().canonicalize()?;
        let ownership = AuthOwnership::acquire(&root, &root)?;
        let id = uuid::Uuid::new_v4().to_string();
        let (secret, _, salt, wrapped, nonce) = crate::auth::new_vault_v4()?;
        let alias = format!("login-{}", uuid::Uuid::new_v4().simple());
        let server = tiny_http::Server::http("127.0.0.1:0")
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        let addr = format!("http://{}", server.server_addr());
        let worker = std::thread::spawn(move || -> std::result::Result<tiny_http::Server, String> {
            for register in [false, true] {
                let request = server.recv_timeout(std::time::Duration::from_secs(20))
                    .map_err(|error| error.to_string())?.ok_or("registration fixture received no request")?;
                let body = if register {
                    assert_eq!(request.method(), &tiny_http::Method::Post);
                    assert_eq!(request.url(), "/register");
                    json!({"token":"synthetic-register-token","session_id":"synthetic-register-session"})
                } else {
                    assert_eq!(request.method(), &tiny_http::Method::Get);
                    assert!(request.url().starts_with("/auth/salt?"));
                    json!({"salt":"11".repeat(16)})
                };
                request.respond(tiny_http::Response::from_string(body.to_string()))
                    .map_err(|error| error.to_string())?;
            }
            Ok(server)
        });
        let params = HostAuthRegisterParams {
            schema_version: 1, binding: respire_protocol::ControlBinding {
                installation_root: root.clone(), profile: root.clone(),
                launch_id: uuid::Uuid::new_v4().to_string(), expected_account_id: None,
            }, identity: HostAuthIdentity::Absent, addr, user: "synthetic-register".into(),
            password: "synthetic-host-password".into(), super_password: None,
            material: Some(respire_protocol::HostAuthKeygenMaterial {
                kdf_salt: salt, wrapped_urk: wrapped, urk_nonce: nonce, super_password: secret.clone(),
                keyring_account: alias.clone(), keyring_backend: "native".into(),
            }),
        };
        let registered = control_register(&ownership, &id, &id, &params);
        let server = worker.join().map_err(|_| anyhow::anyhow!("registration fixture panicked"))?
            .map_err(|error| anyhow::anyhow!(error))?;
        let registered = registered?;
        assert_eq!(registered.outcome, HostAuthAccountOutcome::AwaitingVerification);
        assert!(registered.super_password.is_none());
        assert!(crate::keystore::read_imported(&alias, "super", "native").is_err());
        assert!(crate::keystore::read_imported(&alias, "pass", "native").is_err());
        let bytes = std::fs::read(root.join("session.json"))?;
        let session: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(session["keyring_account"], alias);
        assert_eq!(session["wrapped_urk"], params.material.as_ref().context("host material missing")?.wrapped_urk);
        let identity = HostAuthIdentity::Bound { account_id: digest(params.user.as_bytes()), session_sha256: digest(&bytes) };
        assert!(is_registration_receipt(&root, &root, &id, &id)?);
        if matches!(finish, RegistrationFinish::Complete) {
            let mut journal = load_journal()?;
            journal.operations[0].phase = AuthPhase::Prepared;
            journal.active.as_mut().context("missing recovery")?.destination = Some(DestinationLibrary::New);
            save_journal(&mut journal)?;
            let before = std::fs::read(recovery_path())?;
            assert!(control_account_result(&ownership, &identity, &id, &id).is_err());
            assert_eq!(std::fs::read(recovery_path())?, before);
            std::fs::rename(crate::service::database_path(&root)?, root.join("unproven.db"))?;
            assert_eq!(control_account_result(&ownership, &identity, &id, &id)?.outcome,
                HostAuthAccountOutcome::AwaitingVerification);
            load_journal()?.active.context("missing recovery")?.verify_destination(&root)?;
        }
        assert!(control_account_result(&ownership, &identity, &id, &id)?.super_password.is_none());
        let journal = load_journal()?;
        assert!(journal.active.as_ref().is_some_and(|active|
            active.backends.is_empty() && active.pass_backends.is_empty()));
        let durable = String::from_utf8(std::fs::read(recovery_path())?)?;
        assert!(!durable.contains(&secret) && !durable.contains("synthetic-host-password"));
        if !matches!(finish, RegistrationFinish::Rollback) {
            drop(ownership);
            if matches!(finish, RegistrationFinish::RejectReplacement) {
                let path = crate::service::database_path(&root)?;
                std::fs::rename(&path, root.join("original.db"))?;
                drop(crate::transport::local::LocalStore::open_plaintext(&path)?);
                let error = super::control_account_complete(&root, &root, &identity, &id, &id, None, None, |_| Ok(()))
                    .err().context("replacement reached publication")?;
                assert_eq!(error.to_string(), "login destination library changed");
                assert!(server.try_recv()?.is_none());
                assert_eq!(std::fs::read(recovery_path())?, durable.as_bytes());
                std::fs::rename(&path, root.join("unapproved.db"))?;
                std::fs::rename(root.join("original.db"), &path)?;
            }
            // Start at the already-published checkpoint to isolate local completion.
            let mut journal = load_journal()?;
            journal.operations[0].account.as_mut().context("registration missing")?.published_vault = true;
            save_journal(&mut journal)?;
            let wrong = uuid::Uuid::new_v4().to_string();
            let before = std::fs::read(recovery_path())?;
            assert!(super::control_account_complete(&root, &root, &identity, &wrong, &id,
                None, None, |_| panic!("foreign operation reached live verification")).is_err());
            assert_eq!(std::fs::read(recovery_path())?, before);
            if matches!(finish, RegistrationFinish::RejectReplacement) {
                let mut calls = 0;
                let replacement_error = "serving Runtime changed between live verifications";
                let result = super::control_account_complete(&root, &root, &identity, &id, &id,
                    None, None, |receipt| {
                        assert_eq!(receipt.operation_id, id);
                        calls += 1;
                        anyhow::ensure!(calls == 1, "{replacement_error}");
                        Ok(())
                    });
                assert_eq!(calls, 2);
                let error = result.err().context("completion accepted a replacement Runtime")?;
                assert_eq!(error.to_string(), replacement_error);
                let journal = load_journal()?;
                assert!(journal.operations[0].phase == AuthPhase::AwaitingVerification);
                assert_eq!(journal.active.as_ref().and_then(|active| active.operation_id.as_deref()),
                    Some(id.as_str()));
                assert_eq!(std::fs::read(recovery_path())?, before);
                assert_eq!(std::fs::read(root.join("session.json"))?, bytes);
                return Ok(());
            }
            let mut calls = 0;
            let path = crate::service::database_path(&root)?;
            let approved = root.join("approved.db");
            let swapped = super::control_account_complete(&root, &root, &identity, &id, &id,
                None, None, |_| {
                    calls += 1;
                    if calls == 2 {
                        std::fs::rename(&path, &approved)?;
                        drop(crate::transport::local::LocalStore::open_plaintext(&path)?);
                    }
                    Ok(())
                });
            assert_eq!(swapped.err().context("replacement accepted")?.to_string(), "login destination library changed");
            assert_eq!(std::fs::read(recovery_path())?, before);
            assert!(crate::transport::local::LocalStore::open_plaintext(&path)?.verify_sync_binding(&params.user, &params.addr).is_err());
            std::fs::rename(&path, root.join("replacement.db"))?;
            std::fs::rename(&approved, &path)?;
            calls = 0;
            let result = super::control_account_complete(&root, &root, &identity, &id, &id,
                None, None, |receipt| {
                    assert_eq!(receipt.operation_id, id);
                    calls += 1;
                    Ok(())
                })?;
            assert_eq!(calls, 2);
            assert_eq!(result.outcome, HostAuthAccountOutcome::Committed);
            let bytes = std::fs::read(recovery_path())?;
            let parsed: Journal = serde_json::from_slice(&bytes)?;
            assert!(parsed.operations[0].phase == AuthPhase::Committed);
            // Read the file through the pre-observation account schema independently.
            #[derive(Deserialize)]
            struct PriorJournal { operations: Vec<PriorRecord> }
            #[derive(Deserialize)]
            struct PriorRecord { account: PriorAccount }
            #[allow(dead_code)]
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct PriorAccount {
                register: bool,
                addr: String,
                user: String,
                source_identity: HostAuthIdentity,
                target: Option<PathBuf>,
                authorization: Option<Value>,
                vault: Option<Value>,
                #[serde(default)]
                published_vault: bool,
                #[serde(default)]
                vault_pending: bool,
                login: Option<login::LoginProgress>,
            }
            let prior: PriorJournal = serde_json::from_slice(&bytes)?;
            assert!(prior.operations[0].account.register);
            verified_plaintext_sync(&root, &session, &secret, server)?;
            return Ok(());
        }
        assert_eq!(control_account_rollback(ownership, &identity, &id, &id)?.outcome, HostAuthAccountOutcome::RolledBack);
        assert!(!root.join("session.json").exists());
        assert!(server.recv_timeout(std::time::Duration::from_millis(50))?.is_none(),
            "registration result or rollback repeated remote authentication");
        Ok(())
    }

    #[test]
    fn prepared_auth_candidate_requires_its_original_host_material() -> Result<()> {
        let isolated = crate::test_lock::Isolate::new()?;
        let keyring = crate::migration::memory_keyring_for_test();
        let root = isolated.path().canonicalize()?;
        let ownership = AuthOwnership::acquire(&root, &root)?;
        let id = uuid::Uuid::new_v4().to_string();
        let alias = format!("login-{}", uuid::Uuid::new_v4().simple());
        let candidate = serde_json::to_vec(&json!({"vault_version":4,"kdf_salt":"invalid",
            "wrapped_urk":"invalid","urk_nonce":"invalid","keyring_account":alias,
            "keyring_backend":"unavailable-test-backend","auth_operation_id":id}))?;
        let identity = HostAuthIdentity::Unbound { operation_id: id.clone(), session_sha256: digest(&candidate) };
        let mut journal = Journal { schema_version: 2, active: Some(Recovery {
            directory: root.clone(), original: None, config: None, alias: alias.clone(),
            backends: Vec::new(), pass_backends: Vec::new(), totp_backends: Vec::new(), directory_existed: true, operation_id: Some(id.clone()), owns_config: false, ..Recovery::default()
        }), operations: vec![AuthRecord {
            operation_id: id.clone(), idempotency_key: id, fingerprint: keygen_fingerprint(&root, &root, false)?,
            root: root.clone(), profile: root.clone(), original_sha256: None,
            candidate: Some(candidate.clone()), candidate_backup: None, candidate_sha256: Some(digest(&candidate)), restored: None,
            alias, backend: Some("unavailable-test-backend".into()), phase: AuthPhase::Prepared, account: None, identity: None, key_operation: None, space_operation: None, profile_remove: None,
        }] };
        save_journal(&mut journal)?;
        std::fs::write(root.join("session.json"), &candidate)?;
        assert!(ownership.recover(&identity).is_err());
        assert!(load_journal()?.active.is_some());
        assert!(verify_auth_identity(&root, &root, &identity).is_err());
        assert_eq!(std::fs::read(root.join("session.json"))?, candidate);
        let (super_password, _, kdf_salt, wrapped_urk, urk_nonce) = crate::auth::new_vault_v4()?;
        let material = respire_protocol::HostAuthKeygenMaterial { super_password, kdf_salt,
            wrapped_urk, urk_nonce, keyring_account: journal.operations[0].alias.clone(),
            keyring_backend: "native".into() };
        let candidate = serde_json::to_vec(&json!({"vault_version":4,"kdf_salt":material.kdf_salt,
            "wrapped_urk":material.wrapped_urk,"urk_nonce":material.urk_nonce,
            "keyring_account":material.keyring_account,"keyring_backend":material.keyring_backend,
            "auth_operation_id":journal.operations[0].operation_id}))?;
        let record = &mut journal.operations[0];
        record.candidate_sha256 = Some(digest(&candidate));
        record.candidate = Some(candidate.clone());
        record.backend = Some(material.keyring_backend.clone());
        let identity = HostAuthIdentity::Unbound { operation_id: record.operation_id.clone(),
            session_sha256: digest(&candidate) };
        save_journal(&mut journal)?;
        std::fs::write(root.join("session.json"), &candidate)?;
        let original_journal = std::fs::read(recovery_path())?;
        assert!(ownership.recover_keygen(&identity, None).is_err());
        assert_eq!(std::fs::read(recovery_path())?, original_journal);
        let mut invalid = material.clone();
        invalid.super_password = "wrong-host-material".into();
        assert!(ownership.recover_keygen(&identity, Some(&invalid)).is_err());
        assert_eq!(std::fs::read(recovery_path())?, original_journal);
        ownership.recover_keygen(&identity, Some(&material))?;
        let journal = load_journal()?;
        assert!(journal.active.is_none());
        assert_eq!(auth_result(&journal.operations[0], Some(&material))?.outcome, HostAuthOutcome::Committed);
        verify_locked_auth_identity(&root, &root, &identity)?;
        verify_auth_identity(&root, &root, &identity)?;
        assert_eq!(std::fs::read(root.join("session.json"))?, candidate);
        Ok(())
    }

    fn verified_plaintext_sync(root: &Path, session: &Value, secret: &str, server: tiny_http::Server) -> Result<()> {
        use crate::transport::local::LocalStore;
        use crate::sync::{build_remote_from_env, sync_all};
        let user = session["user"].as_str().context("missing fixture user")?;
        let keys = crate::auth::unlock_session_keys(session, "", Some(secret), user)?;
        crate::auth::supply_runtime_session(serde_json::from_value(json!({
            "schema_version":respire_protocol::credentials::CREDENTIAL_SCHEMA_V,"profile":root,
            "session_sha256":digest(&std::fs::read(root.join("session.json"))?),
            "instance_id":uuid::Uuid::new_v4().to_string(),"generation":1,"super_password":secret
        }))?)?;
        let remote = build_remote_from_env()?;
        let path = crate::service::database_path(root)?;
        crate::service::initialize_runtime_store()?.verify_sync_binding(user, session["addr"].as_str().context("address missing")?)?;
        LocalStore::upgrade_plaintext_snapshot(&path, &keys)?;
        let store = LocalStore::open_plaintext(&path)?;
        let stamp = "2026-01-01T00:00:00Z";
        let entry = serde_json::from_value(json!({"id":"pending-a","title":"title","content":"private text",
            "kind":"Context","tags":[],"emotion":0.0,"parent_id":"","importance":"important",
            "computer":"local","user":"author","project":"","created_at":stamp,"updated_at":stamp}))?;
        store.put_entry(&entry, user, stamp, false, None)?;
        let address = session["addr"].as_str().context("missing fixture address")?;
        store.verify_sync_binding(user, address)?;
        let db = rusqlite::Connection::open(&path)?;
        LocalStore::bind_verified_sync_account(&db, user, address)?;
        assert!(LocalStore::bind_verified_sync_account(&db, "other", address).is_err());
        drop(db);
        assert!(store.verify_sync_binding("other", address).is_err());
        assert!(store.verify_sync_binding(user, "https://other.invalid").is_err());
        let id = store.sync_library_id()?;
        for bind in [false, true] {
            assert!(!LocalStore::check_sync_destination(&path, &id, user, address, bind)?);
            assert!(LocalStore::check_sync_destination(&path, &id, "other", address, bind).is_err());
            assert!(LocalStore::check_sync_destination(&path, &id, user, "https://other.invalid", bind).is_err());
        }
        let other = LocalStore::open_plaintext(&root.join("other.db"))?;
        other.put_entry(&entry, user, stamp, false, None)?;
        let other_id = other.sync_library_id()?;
        assert!(!LocalStore::check_sync_destination(&root.join("other.db"), &other_id, user, address, true)?);
        assert!(sync_all(&keys, &other, &remote).is_err());
        assert_eq!(other.sync_counts()?.0, 1);
        assert!(server.try_recv()?.is_none());
        let worker = std::thread::spawn(move || -> Result<()> {
            for path in ["/sync/capabilities", "/pull", "/push/batch", "/pull"] {
                let mut request = server.recv_timeout(std::time::Duration::from_secs(5))?.context("missing request")?;
                assert_eq!(request.url().split('?').next(), Some(path));
                if path == "/sync/capabilities" {
                    request.respond(tiny_http::Response::empty(404))?;
                } else if path == "/push/batch" {
                    let wire: Value = serde_json::from_reader(request.as_reader())?;
                    assert_eq!(wire["items"][0]["id"], "pending-a");
                    assert!(!wire.to_string().contains("private text"));
                    request.respond(tiny_http::Response::from_string(json!({"replaced":[true]}).to_string()))?;
                } else {
                    request.respond(tiny_http::Response::from_string(json!({"blobs":[],"cursor":0,"total":0,"alive":0}).to_string()))?;
                }
            }
            Ok(())
        });
        let result = sync_all(&keys, &store, &remote);
        crate::auth::clear_runtime_session()?;
        worker.join().map_err(|_| anyhow!("sync peer failed"))??;
        assert_eq!(result?.pushed, 1);
        assert_eq!(store.sync_counts()?.0, 0);
        Ok(())
    }
