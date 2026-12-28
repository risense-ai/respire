//! Executable protocol fixture for CLI ownership tests. It never opens a library.
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref() != Some("--profile-identity-internal") {
        return Err("identity-only test executable".into());
    }
    std::thread::sleep(std::time::Duration::from_millis(50));
    let mut header = [0; 4];
    std::io::stdin().read_exact(&mut header)?;
    let length = u32::from_be_bytes(header) as usize;
    if length == 0 || length > 16384 {
        return Err("invalid request frame".into());
    }
    let mut payload = vec![0; length];
    std::io::stdin().read_exact(&mut payload)?;
    let request: serde_json::Value = serde_json::from_slice(&payload)?;
    let root =
        std::path::PathBuf::from(std::env::var_os("RSRS_DATA_DIR").ok_or("missing fixture root")?)
            .canonicalize()?;
    let profile = root.clone();
    if request["schema_version"] != 1
        || request["installation_root"] != serde_json::to_value(&root)?
        || request["profile"] != serde_json::to_value(&profile)?
    {
        return Err("foreign fixture scope".into());
    }
    let source = match std::fs::read(profile.join("session.json")) {
        Ok(bytes) => {
            let value: serde_json::Value = serde_json::from_slice(&bytes)?;
            value
                .get("user")
                .and_then(serde_json::Value::as_str)
                .filter(|user| !user.is_empty())
                .ok_or("unsupported fixture session")?
                .to_owned()
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => profile.display().to_string(),
        Err(error) => return Err(error.into()),
    };
    let pid = std::process::id();
    let birth = process_birth(pid)?;
    let response = serde_json::to_vec(&serde_json::json!({
        "schema_version":1, "installation_root":root, "profile":profile,
        "account_id":digest(source.as_bytes()), "local_store_ready":false,
        "helper_pid":pid, "helper_birth":birth,
    }))?;
    let mut output = std::io::stdout().lock();
    output.write_all(&(response.len() as u32).to_be_bytes())?;
    output.write_all(&response)?;
    output.flush()?;
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn process_birth(pid: u32) -> Result<String, Box<dyn std::error::Error>> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let output = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!("(Get-Process -Id {pid}).StartTime.ToUniversalTime().ToFileTimeUtc()"),
            ])
            .creation_flags(0x08000000)
            .output()?;
        if !output.status.success() {
            return Err("fixture birth lookup failed".into());
        }
        return Ok(String::from_utf8(output.stdout)?.trim().to_owned());
    }
    #[cfg(target_os = "linux")]
    {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
        return Ok(stat
            .rsplit_once(')')
            .and_then(|(_, tail)| tail.split_whitespace().nth(19))
            .ok_or("fixture birth missing")?
            .to_owned());
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let output = std::process::Command::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "lstart="])
            .env("LC_ALL", "C")
            .output()?;
        if !output.status.success() {
            return Err("fixture birth lookup failed".into());
        }
        return Ok(String::from_utf8(output.stdout)?.trim().to_owned());
    }
}
