//! Config directory and time helpers.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// The per-machine config directory for this app (the subdirectory comes from the
/// active [`crate::Profile`]).
///
/// Windows: `%ProgramData%\<subdir>`. Elsewhere: `$XDG_CONFIG_HOME/<subdir>` or
/// `~/.config/<subdir>` (a temp dir as last resort).
pub fn config_dir() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\ProgramData"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .unwrap_or_else(std::env::temp_dir)
    };
    base.join(crate::profile().config_subdir)
}

/// Secure the configuration directory before privileged processes read it.
/// Permission or creation failures stop startup instead of leaving configuration
/// writable by an unprivileged account.
pub fn ensure_dirs() -> anyhow::Result<()> {
    use anyhow::Context;
    let dir = config_dir();
    secure_directory(&dir)
        .with_context(|| format!("could not secure configuration directory {}", dir.display()))
}

fn secure_directory(dir: &std::path::Path) -> anyhow::Result<()> {
    if std::fs::symlink_metadata(dir).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        anyhow::bail!("configuration cannot be a symbolic link: {}", dir.display());
    }
    std::fs::create_dir_all(dir)?;
    #[cfg(windows)]
    harden_dir(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(windows)]
fn harden_dir(path: &std::path::Path) -> anyhow::Result<()> {
    use std::os::windows::{fs::MetadataExt, fs::OpenOptionsExt, io::AsRawHandle};

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{LocalFree, BOOL, HANDLE, HLOCAL, WIN32_ERROR};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SetSecurityInfo, SDDL_REVISION_1,
        SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{
        GetSecurityDescriptorDacl, GetSecurityDescriptorOwner, ACL, DACL_SECURITY_INFORMATION,
        OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        PSID,
    };

    // SYSTEM (SY) and Builtin Administrators (BA) get full control (FA), inherited
    // by child objects and containers (OICI). The protection flag below, not the
    // SDDL, breaks inheritance from the parent.
    const SDDL: &str = "O:BAD:(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)";
    let sddl_wide: Vec<u16> = SDDL.encode_utf16().chain(std::iter::once(0)).collect();

    // SAFETY: `sddl_wide` is a valid NUL-terminated UTF-16 string; `psd` receives a
    // newly allocated self-relative descriptor we free with LocalFree below.
    let mut psd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl_wide.as_ptr()),
            SDDL_REVISION_1,
            &mut psd,
            None,
        )?;
    }

    let result = (|| -> anyhow::Result<()> {
        // Pull the DACL out of the parsed descriptor.
        let mut present = BOOL(0);
        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut defaulted = BOOL(0);
        // SAFETY: `psd` is a valid descriptor from the call above.
        unsafe { GetSecurityDescriptorDacl(psd, &mut present, &mut dacl, &mut defaulted)? };
        if !present.as_bool() || dacl.is_null() {
            anyhow::bail!("parsed security descriptor had no DACL");
        }

        let mut owner = PSID::default();
        let mut owner_defaulted = BOOL(0);
        // SAFETY: descriptor remains allocated through SetSecurityInfo.
        unsafe { GetSecurityDescriptorOwner(psd, &mut owner, &mut owner_defaulted)? };
        // Open the object itself, never a reparse target. Deny concurrent writes
        // and replacement until both its owner and protected DACL are secured.
        let file = std::fs::OpenOptions::new()
            .access_mode(0x0002_0000 | 0x0004_0000 | 0x0008_0000) // READ_CONTROL, WRITE_DAC, WRITE_OWNER
            .share_mode(1) // FILE_SHARE_READ only
            .custom_flags(0x0020_0000 | 0x0200_0000) // OPEN_REPARSE_POINT, BACKUP_SEMANTICS
            .open(path)?;
        let metadata = file.metadata()?;
        if metadata.file_attributes() & 0x400 != 0 {
            anyhow::bail!(
                "configuration cannot contain reparse points: {}",
                path.display()
            );
        }
        // SAFETY: the file owns a live handle; owner/DACL point into live psd.
        let err = unsafe {
            SetSecurityInfo(
                HANDLE(file.as_raw_handle()),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION
                    | DACL_SECURITY_INFORMATION
                    | PROTECTED_DACL_SECURITY_INFORMATION,
                owner,
                PSID::default(),
                Some(dacl as *const ACL),
                None,
            )
        };
        if err != WIN32_ERROR(0) {
            anyhow::bail!(
                "SetSecurityInfo failed for {} (error {})",
                path.display(),
                err.0
            );
        }
        drop(file);
        // Existing files may retain an attacker-controlled owner or explicit
        // ACEs. Secure them too, after their parent can no longer be modified.
        if metadata.is_dir() {
            for child in std::fs::read_dir(path)? {
                harden_dir(&child?.path())?;
            }
        }
        Ok(())
    })();

    // SAFETY: `psd.0` was allocated by ConvertStringSecurityDescriptor... above.
    unsafe {
        let _ = LocalFree(HLOCAL(psd.0));
    }
    result
}

/// Current time in unix seconds.
pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
#[cfg(all(test, windows))]
mod security_tests {
    #[test]
    #[ignore = "requires an elevated Windows token"]
    fn security_hardening_owns_children_and_rejects_junctions() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().join("configuration");
        let outside = fixture.path().join("outside");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(root.join("jobs.json"), b"fixture").unwrap();
        super::harden_dir(&root).unwrap();
        let status = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-Command", r#"
$ErrorActionPreference='Stop'
$env:PSModulePath=@("$PSHOME\Modules","$env:SystemRoot\System32\WindowsPowerShell\v1.0\Modules") -join ';'
foreach ($path in @($env:PBSGUI_ACL_TEST_ROOT, (Join-Path $env:PBSGUI_ACL_TEST_ROOT 'jobs.json'))) {
    $acl=Get-Acl -LiteralPath $path
    if ($acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne 'S-1-5-32-544' -or -not $acl.AreAccessRulesProtected) { exit 1 }
    foreach ($ace in $acl.GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])) {
        if ($ace.IdentityReference.Value -notin @('S-1-5-18','S-1-5-32-544') -or $ace.AccessControlType -ne 'Allow') { exit 2 }
    }
}
New-Item -ItemType Junction -Path (Join-Path $env:PBSGUI_ACL_TEST_ROOT 'link') -Target $env:PBSGUI_ACL_TEST_OUTSIDE | Out-Null
"#])
            .env("PBSGUI_ACL_TEST_ROOT", &root)
            .env("PBSGUI_ACL_TEST_OUTSIDE", &outside)
            .status().unwrap();
        assert!(
            status.success(),
            "ACL ownership/allowlist validation failed"
        );
        let error = super::harden_dir(&root).unwrap_err();
        assert!(error.to_string().contains("reparse"), "{error}");
        assert!(outside.read_dir().unwrap().next().is_none());
    }
}

#[cfg(test)]
mod directory_tests {
    #[test]
    fn configuration_creation_errors_are_returned() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().join("configuration");
        std::fs::write(&path, b"not a directory").unwrap();
        assert!(super::secure_directory(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"not a directory");
    }

    #[cfg(unix)]
    #[test]
    fn existing_configuration_is_private_and_symbolic_links_are_rejected() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().join("configuration");
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o777)).unwrap();
        super::secure_directory(&root).unwrap();
        assert_eq!(
            std::fs::metadata(&root).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let outside = fixture.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        let before = std::fs::metadata(&outside).unwrap().permissions().mode();
        let link = fixture.path().join("link");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(super::secure_directory(&link).is_err());
        assert_eq!(
            std::fs::metadata(&outside).unwrap().permissions().mode(),
            before
        );
    }
}
