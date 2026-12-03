fn main() {
    println!("cargo:rerun-if-env-changed=RSRS_CONTRACT_FIXTURES");
    if std::env::var_os("RSRS_CONTRACT_FIXTURES").is_none_or(|value| value.is_empty()) {
        let fixtures = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../test-support/runtime-control");
        assert!(
            fixtures.is_dir(),
            "missing contract fixtures: {}",
            fixtures.display()
        );
        println!(
            "cargo:rustc-env=RSRS_CONTRACT_FIXTURES={}",
            fixtures.display()
        );
    }
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.ends_with("-linux-gnu") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
    } else if target.contains("apple-darwin") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path");
    }
}
