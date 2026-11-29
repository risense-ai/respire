/// Non-exclusive RPCs include both read-only queries and concurrent writes (`remember`, `update`).
/// Only mutating non-exclusive commands may wake background indexing here; read commands that
/// discover missing artifacts (`recall`, `diary-search`) trigger indexing explicitly on demand.
pub(crate) fn should_kick_index_after_non_exclusive(args: &[String]) -> bool {
    if is_status(args)
        || is_context_query(args)
        || is_readonly_doctor(args)
        || is_readonly_query_log(args)
        || is_readonly_model_query(args)
        || command_name(args) == Some("memory-revision")
    {
        return false;
    }
    let Some(command) = parse_cli(args) else {
        return false;
    };
    crate::gates::is_write_command(&command) || crate::gates::is_write_command_fine(&command)
}
