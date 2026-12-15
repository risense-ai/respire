pub(crate) fn tool_argv(tool: &str, args: &serde_json::Value) -> Result<Vec<String>, String> {
    let str_field = |name: &str| {
        args.get(name)
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
    };
    let number = |name: &str| match args.get(name) {
        None => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("{name} must be a non-negative integer")),
    };
    let bool_field = |name: &str| match args.get(name) {
        None => Ok(None),
        Some(value) => value
            .as_bool()
            .map(Some)
            .ok_or_else(|| format!("{name} must be a boolean")),
    };
    let bounded = |name: &str, min: u64, max: u64| match args.get(name) {
        None => Ok(None),
        Some(value) => value
            .as_u64()
            .filter(|value| (min..=max).contains(value))
            .map(Some)
            .ok_or_else(|| format!("{name} must be an integer in {min}..={max}")),
    };
    let only_fields = |allowed: &[&str]| -> Result<(), String> {
        let fields = args
            .as_object()
            .ok_or("diary arguments must be an object")?;
        if fields.keys().any(|key| !allowed.contains(&key.as_str())) {
            return Err("unsupported diary tool argument".into());
        }
        Ok(())
    };
    let importance = |name: &str| -> Result<Option<String>, String> {
        if args.get(name).is_none() {
            return Ok(None);
        }
        let value = str_field(name).ok_or(format!("{name} must be important or trivial"))?;
        if !matches!(value.as_str(), "important" | "trivial") {
            return Err(format!("{name} must be important or trivial"));
        }
        Ok(Some(value))
    };

    let argv = match tool {
        "memory_status" => vec!["status".to_owned()],
        "memory_extract" => {
            let dry_run = bool_field("dry_run")? == Some(true);
            if !dry_run && bool_field("confirm")? != Some(true) {
                return Err(
                    "memory_extract writes memories: pass dry_run=true to preview or confirm=true to import"
                        .to_owned(),
                );
            }
            let mut cmd = vec!["extract".to_owned()];
            if let Some(id) = str_field("id") {
                cmd.push(format!("--id={id}"));
            }
            if dry_run {
                cmd.push("--dry-run".to_owned());
            }
            if let Some(limit) = number("limit")? {
                cmd.extend(["--limit".to_owned(), limit.to_string()]);
            }
            if let Some(since) = str_field("since") {
                cmd.push(format!("--since={since}"));
            }
            if let Some(value) = importance("importance")? {
                cmd.extend(["--importance".to_owned(), value]);
            }
            if let Some(parent) = str_field("parent") {
                cmd.push(format!("--parent={parent}"));
            }
            cmd
        }
        "memory_list" => {
            // Keep list metadata-only; memory_show is the explicit full-body read.
            let mut cmd = vec!["list".to_owned(), "--metadata".to_owned()];
            if let Some(limit) = number("limit")? {
                cmd.extend(["--limit".to_owned(), limit.to_string()]);
            }
            cmd
        }
        "memory_recall" => {
            let query = str_field("query").ok_or("missing query")?;
            let mut cmd = vec!["recall".to_owned()];
            if let Some(limit) = number("limit")? {
                cmd.extend(["--limit".to_owned(), limit.to_string()]);
            }
            if let Some(kind) = str_field("type") {
                cmd.push(format!("--type={kind}"));
            }
            if bool_field("related")? == Some(false) {
                cmd.push("--no-related".to_owned());
            }
            if let Some(project) = str_field("project") {
                cmd.push(format!("--project={project}"));
            }
            cmd.extend(["--titles".to_owned(), "--".to_owned(), query]);
            cmd
        }
        "memory_remember" => {
            let content = str_field("content").ok_or("missing content")?;
            let mut cmd = vec!["remember".to_owned()];
            if let Some(title) = str_field("title") {
                cmd.push(format!("--title={title}"));
            }
            if let Some(value) = importance("importance")? {
                cmd.extend(["--importance".to_owned(), value]);
            }
            if let Some(parent) = str_field("parent") {
                cmd.push(format!("--parent={parent}"));
            }
            if let Some(kind) = str_field("type") {
                cmd.push(format!("--type={kind}"));
            }
            if let Some(id) = str_field("supersedes") {
                cmd.push(format!("--supersedes={id}"));
            }
            if let Some(value) = args.get("see_also") {
                let ids = value
                    .as_array()
                    .ok_or("see_also must be an array")?
                    .iter()
                    .map(|value| {
                        value
                            .as_str()
                            .filter(|id| !id.trim().is_empty())
                            .ok_or("see_also IDs must be non-empty strings")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                if !ids.is_empty() {
                    cmd.push(format!("--see-also={}", ids.join(",")));
                }
            }
            if bool_field("force")? == Some(true) {
                cmd.push("--force".to_owned());
            }
            if let Some(value) = args.get("merge_ids") {
                let ids = value.as_str().ok_or("merge_ids must be a string")?;
                if !ids.trim().is_empty() {
                    cmd.push(format!("--merge-ids={ids}"));
                }
            }
            append_metadata(&mut cmd, args)?;
            cmd.extend(["--".to_owned(), content]);
            cmd
        }
        "memory_show" => {
            let id = str_field("id").ok_or("missing id")?;
            vec!["show".to_owned(), "--".to_owned(), id]
        }
        "memory_forget" | "memory_restore" => {
            let id = str_field("id").ok_or("missing id")?;
            let command = if tool == "memory_forget" {
                "forget"
            } else {
                "restore"
            };
            vec![command.to_owned(), "--".to_owned(), id]
        }
        "memory_update" => {
            let id = str_field("id").ok_or("missing id")?;
            let mut cmd = vec!["update".to_owned()];
            if let Some(title) = str_field("title") {
                cmd.push(format!("--title={title}"));
            }
            if let Some(content) = str_field("content") {
                cmd.push(format!("--content={content}"));
            }
            if let Some(tags) = str_field("tags") {
                cmd.push(format!("--tags={tags}"));
            }
            if let Some(kind) = str_field("kind") {
                cmd.push(format!("--kind={kind}"));
            }
            if let Some(value) = importance("importance")? {
                cmd.extend(["--importance".to_owned(), value]);
            }
            append_metadata(&mut cmd, args)?;
            cmd.extend(["--".to_owned(), id]);
            cmd
        }
        "memory_attach" => {
            let id = str_field("id").ok_or("missing id")?;
            let parent = str_field("parent").ok_or("missing parent")?;
            vec![
                "attach".to_owned(),
                format!("--parent={parent}"),
                "--".to_owned(),
                id,
            ]
        }
        "memory_tree" => {
            let mut cmd = vec!["tree".to_owned()];
            if let Some(from) = str_field("from") {
                cmd.push(format!("--from={from}"));
            }
            if bool_field("outline")? == Some(true) {
                cmd.push("--outline".to_owned());
            }
            if let Some(depth) = number("depth")? {
                cmd.extend(["--depth".to_owned(), depth.to_string()]);
            }
            cmd
        }
        "memory_history" => {
            let mut cmd = vec!["history".to_owned()];
            if let Some(limit) = number("limit")? {
                cmd.extend(["--limit".to_owned(), limit.to_string()]);
            }
            if let Some(id) = str_field("id") {
                cmd.extend(["--".to_owned(), id]);
            }
            cmd
        }
        "memory_diary_search" => {
            only_fields(&["query", "mode", "limit", "max_chars"])?;
            let query = str_field("query")
                .filter(|query| query.chars().count() <= 500)
                .ok_or("query must contain 1..=500 Unicode characters")?;
            let mut cmd = vec!["diary-search".to_owned()];
            if let Some(limit) = bounded("limit", 1, 20)? {
                cmd.extend(["--limit".to_owned(), limit.to_string()]);
            }
            if let Some(max_chars) = bounded("max_chars", 512, 12000)? {
                cmd.extend(["--max-chars".to_owned(), max_chars.to_string()]);
            }
            if args.get("mode").is_some() {
                let mode = str_field("mode")
                    .filter(|mode| matches!(mode.as_str(), "lexical" | "hybrid"))
                    .ok_or_else(|| "mode must be lexical or hybrid".to_owned())?;
                cmd.extend(["--mode".to_owned(), mode]);
            }
            cmd.extend(["--".to_owned(), query]);
            cmd
        }
        "memory_diary_fragment" => {
            only_fields(&["source_id", "fragment_id", "neighbors", "max_chars"])?;
            let source = str_field("source_id").ok_or("missing source_id")?;
            let fragment = str_field("fragment_id").ok_or("missing fragment_id")?;
            let mut cmd = vec!["diary-fragment".to_owned()];
            if let Some(neighbors) = bounded("neighbors", 0, 1)? {
                cmd.extend(["--neighbors".to_owned(), neighbors.to_string()]);
            }
            if let Some(max_chars) = bounded("max_chars", 512, 12000)? {
                cmd.extend(["--max-chars".to_owned(), max_chars.to_string()]);
            }
            cmd.extend(["--".to_owned(), source, fragment]);
            cmd
        }
        "memory_diary" => {
            let mut cmd = vec!["diary".to_owned()];
            if let Some(limit) = number("limit")? {
                cmd.extend(["--limit".to_owned(), limit.to_string()]);
            }
            if let Some(date) = str_field("date") {
                cmd.push(format!("--date={date}"));
            }
            if let Some(from) = str_field("from") {
                cmd.push(format!("--from={from}"));
            }
            if let Some(to) = str_field("to") {
                cmd.push(format!("--to={to}"));
            }
            if let Some(contains) = str_field("contains") {
                cmd.push(format!("--contains={contains}"));
            }
            cmd
        }
        "memory_chain" => {
            let id = str_field("id").ok_or("missing id")?;
            let mut cmd = vec!["chain".to_owned()];
            if let Some(depth) = number("depth")? {
                cmd.extend(["--depth".to_owned(), depth.to_string()]);
            }
            cmd.extend(["--".to_owned(), id]);
            cmd
        }
        "memory_query_log_mark" => {
            let ids = str_field("ids").ok_or("missing ids")?;
            let mut cmd = vec!["query-log".to_owned(), "mark".to_owned()];
            match (bool_field("good")?, bool_field("bad")?) {
                (Some(true), Some(true)) => return Err("set only one of good or bad".to_owned()),
                (Some(true), _) => cmd.push("--good".to_owned()),
                (_, Some(true)) => cmd.push("--bad".to_owned()),
                _ => return Err("set good or bad".to_owned()),
            }
            cmd.extend(["--".to_owned(), ids]);
            cmd
        }
        "memory_prompt" => vec!["prompt".to_owned()],
        "memory_candidates" => vec![
            "candidates".to_owned(), "--".to_owned(),
            str_field("content").ok_or("missing content")?,
        ],
        "memory_agent_config" => {
            if !args.as_object().is_some_and(|fields| fields.is_empty()) {
                return Err("memory_agent_config accepts no arguments".to_owned());
            }
            vec!["agent-config".to_owned()]
        }
        "memory_retitle" => vec![
            "retitle".to_owned(),
            format!("--title={}", str_field("title").ok_or("missing title")?),
            "--".to_owned(), str_field("id").ok_or("missing id")?,
        ],
        "memory_sync" => vec!["sync".to_owned()],
        "memory_taxonomy" => vec!["taxonomy".to_owned(), "--list".to_owned()],
        other => return Err(format!("unknown tool {other}")),
    };
    Ok(argv)
}
