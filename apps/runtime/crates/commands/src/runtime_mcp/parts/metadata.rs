fn metadata_properties() -> serde_json::Map<String, serde_json::Value> {
    let mut fields = serde_json::Map::new();
    for name in ["summary", "valid_until", "review_at"] {
        fields.insert(name.to_owned(), serde_json::json!({"type":"string"}));
    }
    fields.insert(
        "source_refs".into(),
        serde_json::json!({
            "type":"array", "items":{
                "type":"object", "properties":{
                    "id":{"type":"string"}, "revision":{"type":"string"},
                    "required":{"type":"boolean"}
                }, "required":["id","revision","required"], "additionalProperties":false
            }
        }),
    );
    fields.insert(
        "artifact".into(),
        serde_json::json!({
            "type":"object", "properties":{
                "path":{"type":"string"}, "repo":{"type":"string"},
                "commit":{"type":"string"}, "purpose":{"type":"string"}
            }, "additionalProperties":false
        }),
    );
    for name in [
        "clear_summary",
        "clear_source_refs",
        "clear_valid_until",
        "clear_review_at",
        "clear_artifact",
    ] {
        fields.insert(name.to_owned(), serde_json::json!({"type":"boolean"}));
    }
    fields
}

fn append_metadata(cmd: &mut Vec<String>, args: &serde_json::Value) -> Result<(), String> {
    for name in [
        "summary",
        "valid_until",
        "review_at",
        "source_refs",
        "artifact",
    ] {
        let flag = name.replace('_', "-");
        let clear = format!("clear_{name}");
        let clearing = match args.get(&clear) {
            None => false,
            Some(value) => value
                .as_bool()
                .ok_or_else(|| format!("{clear} must be a boolean"))?,
        };
        if let Some(value) = args.get(name) {
            if clearing {
                return Err(format!("{name} conflicts with {clear}"));
            }
            let value = match name {
                "source_refs" if value.is_array() => value.to_string(),
                "artifact" if value.is_object() => value.to_string(),
                "summary" | "valid_until" | "review_at" => value
                    .as_str()
                    .ok_or_else(|| format!("{name} must be a string"))?
                    .to_owned(),
                _ => return Err(format!("invalid {name} metadata")),
            };
            cmd.push(format!("--{flag}={value}"));
        }
        if clearing {
            cmd.push(format!("--clear-{flag}"));
        }
    }
    Ok(())
}
