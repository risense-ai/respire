//! Use the OS ACL API through PowerShell without unsafe code or new dependencies.
use std::{os::windows::process::CommandExt, path::Path, process::Command};
use anyhow::{ensure, Context, Result};

pub(super) fn check(path: &Path, initialize: bool) -> Result<()> {
    let system = std::env::var_os("SystemRoot").context("Windows system directory is unavailable")?;
    let script = r#"
$ErrorActionPreference = 'Stop'
$path = $env:RSRS_CUSTODY_ACL_PATH
$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
if ($env:RSRS_CUSTODY_ACL_INITIALIZE -eq '1') {
    $acl = [System.Security.AccessControl.DirectorySecurity]::new()
    $acl.SetOwner($sid)
    $acl.SetAccessRuleProtection($true, $false)
    $rule = [System.Security.AccessControl.FileSystemAccessRule]::new($sid, 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow')
    $acl.AddAccessRule($rule)
    [System.IO.Directory]::SetAccessControl($path, $acl)
}
$acl = if ([System.IO.Directory]::Exists($path)) {
    [System.IO.Directory]::GetAccessControl($path)
} else { [System.IO.File]::GetAccessControl($path) }
if ($acl.GetOwner([System.Security.Principal.SecurityIdentifier]) -ne $sid) {
    throw 'env custody must belong to the current user'
}
foreach ($rule in $acl.GetAccessRules($true, $true, [System.Security.Principal.SecurityIdentifier])) {
    if ($rule.AccessControlType -eq 'Allow' -and $rule.IdentityReference -ne $sid) {
        throw ('env custody permissions must be owner-only: ' + $rule.IdentityReference.Value + '; expected: ' + $sid.Value)
    }
}
"#;
    let output = Command::new(Path::new(&system).join("System32/WindowsPowerShell/v1.0/powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .env("RSRS_CUSTODY_ACL_PATH", path)
        .env("RSRS_CUSTODY_ACL_INITIALIZE", if initialize { "1" } else { "0" })
        .creation_flags(0x08000000)
        .output().context("cannot inspect Windows env custody ACL")?;
    ensure!(output.status.success(), "Windows env custody ACL is not private or could not be verified: {}",
        String::from_utf8_lossy(&output.stderr).trim());
    Ok(())
}
