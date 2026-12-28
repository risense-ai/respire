/// Build the native fixed-read fixture against this test build's dependencies.
pub(crate) fn compile_identity_fixture(output: &Path) -> Result<()> {
    let executable = std::env::current_exe()?;
    let dependencies = executable
        .parent()
        .context("test dependencies directory missing")?;
    let mut command =
        std::process::Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
    // Preserve the build toolchain when tests isolate HOME and USERPROFILE.
    if std::env::var_os("RUSTUP_HOME").is_none() {
        if let Some(home) = option_env!("RUSTUP_HOME").map(PathBuf::from).or_else(|| {
            option_env!("USERPROFILE")
                .or(option_env!("HOME"))
                .map(|home| Path::new(home).join(".rustup"))
        }) {
            command.env("RUSTUP_HOME", home);
        }
    }
    command
        .args(["--edition=2021", "--crate-name", "native_identity_fixture"])
        .arg(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../test-support/native-identity-fixture.rs"),
        )
        .arg("-L")
        .arg(format!("dependency={}", dependencies.display()))
        .arg("-o")
        .arg(output);
    for name in ["serde_json", "sha2"] {
        let prefix = format!("lib{name}-");
        let library = fs::read_dir(dependencies)?
            .collect::<std::io::Result<Vec<_>>>()?
            .into_iter()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|file| file.starts_with(&prefix) && file.ends_with(".rlib"))
            })
            .max_by_key(|entry| {
                entry
                    .metadata()
                    .and_then(|metadata| metadata.modified())
                    .ok()
            })
            .with_context(|| format!("compiled fixture dependency missing: {name}"))?;
        command
            .arg("--extern")
            .arg(format!("{name}={}", library.path().display()));
    }
    let result = command.output()?;
    anyhow::ensure!(
        result.status.success(),
        "native identity fixture compilation failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(())
}
