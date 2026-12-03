use std::{fs, io, path::Path};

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
                !production.contains("Command::new(\"netstat\")"),
                "{} must not spawn netstat",
                path.display()
            );
        }
    }
    Ok(())
}

#[test]
fn prod_rust_forbids_netstat_subprocess() -> io::Result<()> {
    let fixture = "fn live() {}\n#[cfg(test)]\nmod tests {\n    let brace = \"}\";\n}\n";
    assert_eq!(production_source(fixture), "fn live() {}");
    let followed_by_production = format!("{fixture}fn more_production() {{}}\n");
    assert_eq!(
        production_source(&followed_by_production),
        followed_by_production
    );
    check_no_netstat(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
}

#[test]
fn bind_runtime_host_policy_matches_lan_flag() -> anyhow::Result<()> {
    use crate::runtime_http::lan_auth::resolve_bind_addr;
    use std::net::{Ipv4Addr, SocketAddr};

    let port = 15169;
    for host in ["127.0.0.1", "localhost"] {
        let address = resolve_bind_addr(host, false, port)?;
        assert!(address.ip().is_loopback(), "{host} must bind loopback");
        assert!(address.is_ipv4(), "{host} must bind IPv4");
        assert_eq!(address.port(), port);
    }
    for host in ["0.0.0.0", "::", "192.168.1.50"] {
        assert!(
            resolve_bind_addr(host, false, port).is_err(),
            "{host} must be rejected without LAN access"
        );
    }
    assert_eq!(
        resolve_bind_addr("127.0.0.1", true, port)?,
        SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))
    );
    for host in ["0.0.0.0", "192.168.1.50", "localhost", ""] {
        assert!(
            resolve_bind_addr(host, true, port).is_err(),
            "{host:?} must be rejected with LAN access"
        );
    }
    Ok(())
}
