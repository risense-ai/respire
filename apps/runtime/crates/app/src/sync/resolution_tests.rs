#![cfg(test)]

use super::*;

#[test]
fn lost_decision_reply_survives_reopen_without_another_upload() -> Result<()> {
    for action in ["keep_current", "take_incoming"] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("resolution.db");
        let keys = SessionKeys::from_urk([11; 32])?;
        let store = LocalStore::create_preview(&path)?;
        store.begin_sync_epoch("e")?;
        store.meta_set("sync_v2_resolution_support", "1")?;
        let current = seal(&keys, "entry", "current")?;
        let incoming = seal(&keys, "entry", "incoming")?;
        let initial = serde_json::from_value(
            json!({"epoch":"e","until":2,"cursor":2,"has_more":false,"total":1,"alive":1,
            "changes":[{"rev":1,"status":"applied","blob":current},
                       {"rev":2,"status":"conflict_saved","blob":incoming}]}),
        )?;
        store.apply_page(&keys, &initial, true)?;
        store.queue_conflict_resolution(&keys, "e", 2, 1, action, None)?;
        let pull = |rev| json!({"epoch":"e","cursor":rev,"until":rev,"has_more":false,"total":1,"alive":1,"changes":[]});
        let resolutions = (
            "/v2/conflicts/resolutions?epoch=e&after=0",
            200,
            json!({"epoch":"e","cursor":0,"until":0,"has_more":false,"resolutions":[]}),
        );
        let capabilities = (
            "/sync/capabilities",
            200,
            json!({"protocols":[2],"epoch":"e","push_items":100,"push_bytes":1048576,"conflict_resolution":true}),
        );
        let mut first = vec![
            capabilities.clone(),
            ("/v2/pull?epoch=e&after=2", 200, pull(2)),
        ];
        let mut head = 1;
        let mut op_id = None;
        if action == "take_incoming" {
            let candidate = store
                .prepare_outbox_seal(&keys, store.outgoing_boundary()?)?
                .unwrap();
            store.commit_outbox_seal(candidate)?;
            let ops = store.outgoing()?;
            assert_eq!(ops.len(), 1);
            head = 3;
            op_id = Some(ops[0].op_id.clone());
            let push = json!({
                "request": {"epoch":"e","items":ops},
                "reply": {"results":[{"op_id":op_id,"status":"applied","head_rev":3,"stored_rev":3}]}
            });
            first.push(("/v2/push/batch", 200, push));
            let mut page = pull(3);
            page["changes"] =
                json!([{"rev":3,"op_id":op_id,"blob":ops[0].blob,"status":"applied"}]);
            first.push(("/v2/pull?epoch=e&after=2", 200, page));
        }
        first.push(resolutions.clone());
        let expected_head = if head == 1 { 1 } else { 0 };
        let request = json!({"epoch":"e","items":[{
            "action":action, "conflict_rev":2,
            "expected_head_rev":expected_head, "restore_op_id":op_id
        }]});
        first.push(("/v2/conflicts/resolve", 0, json!({"request":request})));
        assert!(replay_requests(&keys, &store, first).is_err());
        drop(store);
        let store = LocalStore::open_existing(&path)?;
        assert_eq!(store.outgoing_resolutions()?.len(), 1);
        let reply = json!({"results":[{
            "outcome":"processed", "conflict_rev":2,
            "resolution":{
                "seq":1, "conflict_rev":2, "id":"entry", "action":action,
                "head_rev":head, "restore_op_id":op_id, "processed_at":"now"
            }
        }]});
        let replay = if head == 1 {
            ("/v2/pull?epoch=e&after=2", 200, pull(2))
        } else {
            ("/v2/pull?epoch=e&after=3", 200, pull(3))
        };
        replay_requests(
            &keys,
            &store,
            vec![
                capabilities,
                replay,
                resolutions.clone(),
                (
                    "/v2/conflicts/resolve",
                    200,
                    json!({"request":request,"reply":reply}),
                ),
                resolutions,
            ],
        )?;
        assert_eq!(
            store.processed_conflict_action("e", 2)?.as_deref(),
            Some(action)
        );
        assert_eq!(
            store.read_record("entry")?.unwrap().payload.content,
            if head == 1 { "current" } else { "incoming" }
        );
        assert!(store.outgoing()?.is_empty());
    }
    Ok(())
}
