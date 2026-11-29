use super::*;

#[test]
fn readonly_inspection_rpcs_do_not_kick_background_indexing() {
    let readonly_cases: &[&[&str]] = &[
        &["status"],
        &["--json", "status"],
        &["memory-revision"],
        &["doctor"],
        &["--json", "doctor", "--remote"],
        &["model", "progress"],
        &["--json", "model", "progress"],
        &["model", "catalog"],
        &["model", "engine"],
        &["model", "probe"],
        &["account", "list"],
        &["space", "list"],
        &["space", "members", "space-1"],
        &["config"],
        &["agent-config"],
        &["session", "list"],
        &["query-log"],
        &["list"],
        &["show", "mem-1"],
        &["diary"],
        &["diary-search", "needle"],
        &["diary-fragment", "src-1", "frag-1"],
        &["recall", "needle"],
        &["history", "mem-1"],
        &["review"],
        &["extract", "--targets"],
        &["--definitely-unknown-flag"],
    ];
    for case in readonly_cases {
        let args: Vec<String> = case.iter().map(|arg| (*arg).to_owned()).collect();
        assert!(
            !should_kick_index_after_non_exclusive(&args),
            "read-only or invalid RPC must not kick background indexing: {args:?}"
        );
    }

    let mutating_cases: &[&[&str]] = &[
        &["remember", "hello world"],
        &["update", "mem-1", "--content", "updated"],
        &["extract"],
        &["defrag"],
    ];
    for case in mutating_cases {
        let args: Vec<String> = case.iter().map(|arg| (*arg).to_owned()).collect();
        assert!(
            should_kick_index_after_non_exclusive(&args),
            "mutating non-exclusive RPC must kick background indexing: {args:?}"
        );
    }
}
