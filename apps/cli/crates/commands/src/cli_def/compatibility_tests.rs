#![cfg(test)]
use crate::cli_def::{Cli, Command};
use clap::Parser;

#[test]
fn compatibility_history_paging_flags_reach_the_existing_command_surface() {
    let parsed = Cli::try_parse_from([
        "rsrs",
        "--json",
        "sync-history",
        "--local-conflicts",
        "--after",
        "local:compatibility:one",
    ])
    .unwrap();
    assert!(matches!(parsed.command,Some(Command::SyncHistory {
        local_conflicts:true,remote:false,after:Some(value),..
    }) if value=="local:compatibility:one"));
    assert!(Cli::try_parse_from(["rsrs", "sync-history", "--after", "one"]).is_err());
    assert!(
        Cli::try_parse_from(["rsrs", "sync-history", "--remote", "--local-conflicts"]).is_err()
    );
}
