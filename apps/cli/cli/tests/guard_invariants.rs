use std::{fs, io, path::Path};

#[test]
fn cli_forbids_server_and_storage_crates() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let forbidden = [
        "axum",
        "fastembed",
        "ort",
        "respire_app",
        "respire_core_sdk",
        "respire_db",
        "respire_search",
        "respire_vector",
        "respire_embed",
        "respire_rerank",
        "respire_sync",
        "respire_vault",
    ];
    for path in [root.join("../Cargo.toml"), root.join("Cargo.toml")] {
        let source = fs::read_to_string(&path)?;
        for line in source.lines() {
            let line = line.split('#').next().unwrap_or("");
            for word in line.split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_' && ch != '-')
            {
                let normalized = word.replace('-', "_");
                assert!(
                    !forbidden.contains(&normalized.as_str()),
                    "{} must not reference server/storage crate {word}",
                    path.display()
                );
            }
        }
    }
    Ok(())
}

fn production_source(source: &str) -> &str {
    let Some(start) = source.rfind("\n#[cfg(test)]") else {
        return source;
    };
    let section = source[start..].trim_start();
    let Some((_, item)) = section.split_once('\n') else {
        return source;
    };
    // Rustfmt leaves the closing brace of a top-level test item at column zero.
    // Counting braces would mistake braces in test strings for Rust syntax.
    let Some((body, rest)) = item.split_once("\n}") else {
        return source;
    };
    let declaration = body.split('{').next().unwrap_or(body);
    if body.contains('{') && !declaration.contains(';') && rest.trim().is_empty() {
        &source[..start]
    } else {
        source
    }
}

fn check_no_netstat(directory: &Path) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if entry.file_type()?.is_dir() {
            if !matches!(
                name.as_ref(),
                "tests" | "legacy_cli_tests" | "target" | ".git"
            ) {
                check_no_netstat(&path)?;
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") && !name.contains("test") {
            let source = fs::read_to_string(&path)?;
            let source = source.replace("\r\n", "\n");
            let production: String = production_source(&source)
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect();
            assert!(
                !production.contains("Command::new(\"netstat\")")
                    && !production.contains("Command::new(\"netstat.exe\")"),
                "{} must not spawn netstat",
                path.display()
            );
        }
    }
    Ok(())
}

#[test]
fn cli_prod_rust_forbids_netstat_subprocess() -> io::Result<()> {
    let fixture = "fn live() {}\n#[cfg(test)]\nmod tests {\n    let brace = \"}\";\n}\n";
    assert_eq!(production_source(fixture), "fn live() {}");
    let followed_by_production = format!("{fixture}fn more_production() {{}}\n");
    assert_eq!(
        production_source(&followed_by_production),
        followed_by_production
    );
    check_no_netstat(&Path::new(env!("CARGO_MANIFEST_DIR")).join(".."))
}

#[test]
fn tcp_listener_matches_runtime_copy() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cli = fs::read(root.join("../spawn/src/tcp_listener.rs"))?;
    let runtime = fs::read(root.join("../../runtime/spawn/src/tcp_listener.rs"))?;
    assert_eq!(
        cli,
        runtime,
        "CLI and Runtime TCP listener implementations must remain identical"
    );
    Ok(())
}
