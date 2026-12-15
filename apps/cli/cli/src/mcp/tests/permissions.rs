use super::*;

#[test]
fn exe_matches_dest_rejects_empty() -> Result<(), String> {
    let dest = std::path::PathBuf::from("C:/x/rsrs.exe");
    if exe_matches_dest("", &dest) {
        return Err("empty exe should not match".into());
    }
    Ok(())
}

#[test]
fn default_bin_dir_is_under_data_dir() -> Result<(), String> {
    let _lock = crate::TEST_ENV_LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    let prev_data = respire::env::var("RSRS_DATA_DIR").ok();
    let prev_bin = respire::env::var("RSRS_BIN_DIR").ok();
    std::env::remove_var("RSRS_BIN_DIR");
    std::env::set_var("RSRS_DATA_DIR", dir.path());
    let got = bin_dir();
    let want = dir.path().join("bin");
    let restore = || {
        match prev_data {
            Some(value) => std::env::set_var("RSRS_DATA_DIR", value),
            None => std::env::remove_var("RSRS_DATA_DIR"),
        }
        match prev_bin {
            Some(value) => std::env::set_var("RSRS_BIN_DIR", value),
            None => std::env::remove_var("RSRS_BIN_DIR"),
        }
    };
    if got != want {
        restore();
        return Err(format!("bin_dir {} != {}", got.display(), want.display()));
    }
    restore();
    Ok(())
}

#[test]
fn binary_installation_keeps_a_current_executable_without_sdk_libraries() -> anyhow::Result<()> {
    let temporary = tempfile::tempdir()?;
    let source_dir = temporary.path().join("source");
    let destination_dir = temporary.path().join("destination");
    std::fs::create_dir(&source_dir)?;
    let source = source_dir.join("rsrs");
    let executable = destination_dir.join("rsrs");
    std::fs::write(&source, b"synthetic standalone CLI payload")?;
    let library = source_dir.join("unrelated-native-library.bin");
    std::fs::write(&library, b"not a CLI dependency")?;
    install_binary(&source, &executable).map_err(anyhow::Error::msg)?;
    assert_eq!(std::fs::read(&executable)?, b"synthetic standalone CLI payload");
    assert!(!destination_dir.join("unrelated-native-library.bin").exists());
    let before = std::fs::metadata(&executable)?;
    std::fs::remove_file(library)?;
    install_binary(&source, &executable).map_err(anyhow::Error::msg)?;
    let after = std::fs::metadata(&executable)?;
    assert_eq!(after.modified()?, before.modified()?);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(after.ino(), before.ino());
    }
    #[cfg(unix)]
    let mut original = std::fs::File::open(&executable)?;
    std::fs::write(&source, b"upgraded standalone CLI")?;
    install_binary(&source, &executable).map_err(anyhow::Error::msg)?;
    assert_eq!(std::fs::read(&executable)?, b"upgraded standalone CLI");
    #[cfg(unix)]
    {
        let mut retained = Vec::new();
        std::io::Read::read_to_end(&mut original, &mut retained)?;
        assert_eq!(retained, b"synthetic standalone CLI payload");
    }
    assert_eq!(std::fs::read_dir(&destination_dir)?.count(), 1);
    Ok(())
}

#[test]
fn materialize_bin_honors_override_dir() -> Result<(), String> {
    let _lock = crate::TEST_ENV_LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let dir = tempfile::tempdir().map_err(|err| err.to_string())?;
    let prev = respire::env::var("RSRS_BIN_DIR").ok();
    std::env::set_var("RSRS_BIN_DIR", dir.path());
    let path = materialize_bin()?;
    if !path.starts_with(dir.path()) {
        if let Some(value) = prev {
            std::env::set_var("RSRS_BIN_DIR", value);
        } else {
            std::env::remove_var("RSRS_BIN_DIR");
        }
        return Err(format!("bin path {} not under override", path.display()));
    }
    if !path.exists() {
        if let Some(value) = prev {
            std::env::set_var("RSRS_BIN_DIR", value);
        } else {
            std::env::remove_var("RSRS_BIN_DIR");
        }
        return Err("materialized bin missing".to_owned());
    }
    let again = materialize_bin()?;
    if again != path {
        if let Some(value) = prev {
            std::env::set_var("RSRS_BIN_DIR", value);
        } else {
            std::env::remove_var("RSRS_BIN_DIR");
        }
        return Err("second materialize changed path".to_owned());
    }
    if let Some(value) = prev {
        std::env::set_var("RSRS_BIN_DIR", value);
    } else {
        std::env::remove_var("RSRS_BIN_DIR");
    }
    Ok(())
}
