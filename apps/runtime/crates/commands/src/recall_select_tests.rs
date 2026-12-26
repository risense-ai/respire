use anyhow::{Context, Result};
use clap::Parser;

#[test]
fn recall_parser_accepts_local_recall_and_rejects_mode_flags() -> Result<()> {
    assert!(crate::cli_def::Cli::try_parse_from(["rsrs", "recall", "needle", "--titles"]).is_ok());
    for mode in ["fast", "quality"] {
        let error = crate::cli_def::Cli::try_parse_from(["rsrs", "recall", "needle", "--mode", mode])
            .err()
            .context("retired mode flag accepted")?;
        assert_eq!(error.kind(), clap::error::ErrorKind::UnknownArgument);
    }
    Ok(())
}
