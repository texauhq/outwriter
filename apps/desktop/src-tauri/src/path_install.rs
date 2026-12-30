use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallCliOutcome {
    pub installed_path: String,
    pub target_dir: String,
    pub already_in_path: bool,
    pub path_updated: bool,
    pub shell_hint: Option<String>,
}

pub fn cli_binary_filename_for(is_windows: bool) -> &'static str {
    if is_windows {
        "outwriter.exe"
    } else {
        "outwriter"
    }
}

pub fn install_binary_to_dir(
    sidecar_src: &Path,
    target_bin_dir: &Path,
) -> Result<PathBuf, String> {
    let meta = std::fs::metadata(sidecar_src).map_err(|e| {
        format!(
            "outwriter sidecar binary not found at `{}`: {e}",
            sidecar_src.display()
        )
    })?;
    if !meta.is_file() {
        return Err(format!(
            "outwriter sidecar source `{}` is not a regular file",
            sidecar_src.display()
        ));
    }
    if meta.len() == 0 {
        return Err(format!(
            "outwriter sidecar source `{}` is an empty placeholder stub (build `outwriter` CLI first)",
            sidecar_src.display()
        ));
    }

    std::fs::create_dir_all(target_bin_dir).map_err(|e| {
        format!(
            "failed to create target CLI directory `{}`: {e}",
            target_bin_dir.display()
        )
    })?;

    let filename = cli_binary_filename_for(cfg!(windows));
    let dest = target_bin_dir.join(filename);
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let staging = target_bin_dir.join(format!(
        ".{filename}.tmp.{}.{nonce}",
        std::process::id()
    ));

    std::fs::copy(sidecar_src, &staging).map_err(|e| {
        let _ = std::fs::remove_file(&staging);
        format!(
            "failed copying sidecar `{}` to `{}`: {e}",
            sidecar_src.display(),
            staging.display()
        )
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o755)).map_err(
            |e| {
                let _ = std::fs::remove_file(&staging);
                format!(
                    "failed setting executable permissions on `{}`: {e}",
                    staging.display()
                )
            },
        )?;
    }

    if let Err(rename_err) = std::fs::rename(&staging, &dest) {
        // Windows rename fallback if an existing destination blocks direct replacement
        if dest.exists() && std::fs::remove_file(&dest).is_ok() {
            std::fs::rename(&staging, &dest).map_err(|e| {
                let _ = std::fs::remove_file(&staging);
                format!(
                    "failed installing CLI binary to `{}`: {e}",
                    dest.display()
                )
            })?;
        } else {
            let _ = std::fs::remove_file(&staging);
            return Err(format!(
                "failed moving staged CLI binary to `{}`: {rename_err}",
                dest.display()
            ));
        }
    }

    Ok(dest)
}

fn is_non_empty_file(path: &Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

fn is_sidecar_suffixed_name(file_name: &str, is_windows: bool) -> bool {
    let lower = file_name.to_ascii_lowercase();
    if lower == "outwriter-desktop"
        || lower == "outwriter-desktop.exe"
        || lower.starts_with("outwriter-desktop-")
    {
        return false;
    }
    if !lower.starts_with("outwriter-") {
        return false;
    }
    if lower.ends_with(".d")
        || lower.ends_with(".pdb")
        || lower.ends_with(".tmp")
        || lower.ends_with(".rlib")
    {
        return false;
    }
    if is_windows {
        lower.ends_with(".exe")
    } else {
        !lower.ends_with(".exe")
    }
}

pub fn resolve_sidecar_source_from_candidates(
    exe_path: Option<&Path>,
    extra_search_dirs: &[PathBuf],
    is_windows: bool,
) -> Result<PathBuf, String> {
    let canonical_exe = exe_path.and_then(|p| std::fs::canonicalize(p).ok());
    let mut dirs = Vec::new();

    if let Some(exe) = exe_path
        && let Some(parent) = exe.parent()
    {
        dirs.push(parent.to_path_buf());
        if let Some(contents_dir) = parent.parent() {
            dirs.push(contents_dir.join("Resources"));
            dirs.push(contents_dir.join("Resources").join("binaries"));
        }
    }
    for extra in extra_search_dirs {
        if !dirs.contains(extra) {
            dirs.push(extra.clone());
        }
    }

    let plain_name = cli_binary_filename_for(is_windows);

    for dir in &dirs {
        if !dir.is_dir() {
            continue;
        }

        let exact = dir.join(plain_name);
        if is_non_empty_file(&exact) {
            let same_as_exe = exe_path.is_some_and(|e| e == exact)
                || (canonical_exe.is_some()
                    && std::fs::canonicalize(&exact).ok() == canonical_exe);
            if !same_as_exe {
                return Ok(exact);
            }
        }

        if let Ok(entries) = std::fs::read_dir(dir) {
            let mut matches: Vec<PathBuf> = entries
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|path| {
                    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                        return false;
                    };
                    if !is_sidecar_suffixed_name(name, is_windows) || !is_non_empty_file(path) {
                        return false;
                    }
                    let same_as_exe = exe_path.is_some_and(|e| e == path)
                        || (canonical_exe.is_some()
                            && std::fs::canonicalize(path).ok() == canonical_exe);
                    !same_as_exe
                })
                .collect();
            matches.sort();
            if let Some(found) = matches.into_iter().next() {
                return Ok(found);
            }
        }
    }

    let searched = dirs
        .iter()
        .map(|d| d.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "could not locate bundled `outwriter` CLI sidecar binary (searched: {searched})"
    ))
}

pub fn resolve_sidecar_source_path() -> Result<PathBuf, String> {
    let current_exe = std::env::current_exe().ok();
    let mut extra_dirs = Vec::new();

    if let Some(ref exe) = current_exe
        && let Some(exe_dir) = exe.parent()
    {
        // When running from `target/{debug,release}/deps/...` or `target/{debug,release}/outwriter-desktop`
        if exe_dir.file_name().and_then(|n| n.to_str()) == Some("deps")
            && let Some(profile_dir) = exe_dir.parent()
        {
            extra_dirs.push(profile_dir.to_path_buf());
        }
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    extra_dirs.push(manifest_dir.join("binaries"));
    if let Some(workspace_root) = manifest_dir
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
    {
        extra_dirs.push(workspace_root.join("target").join("release"));
        extra_dirs.push(workspace_root.join("target").join("debug"));
    }

    resolve_sidecar_source_from_candidates(current_exe.as_deref(), &extra_dirs, cfg!(windows))
}

fn normalize_windows_path_entry(entry: &str) -> String {
    let trimmed = entry.trim().trim_matches('"').trim();
    let unified = trimmed.replace('/', "\\");
    let stripped = if unified.len() > 3 {
        unified.trim_end_matches('\\')
    } else {
        unified.as_str()
    };
    stripped.to_ascii_lowercase()
}

pub fn merge_windows_user_path(existing_path: &str, target_dir: &str) -> (String, bool) {
    let clean_target = target_dir
        .trim()
        .trim_matches('"')
        .trim()
        .trim_end_matches(['\\', '/']);
    if clean_target.is_empty() {
        return (existing_path.to_string(), false);
    }

    let norm_target = normalize_windows_path_entry(clean_target);
    let already_present = existing_path
        .split(';')
        .map(normalize_windows_path_entry)
        .any(|entry| !entry.is_empty() && entry == norm_target);

    if already_present {
        return (existing_path.to_string(), false);
    }

    let trimmed_existing = existing_path.trim().trim_end_matches(';');
    let merged = if trimmed_existing.is_empty() {
        clean_target.to_string()
    } else {
        format!("{trimmed_existing};{clean_target}")
    };
    (merged, true)
}

fn normalize_dir_for_comparison(dir: &Path) -> PathBuf {
    std::fs::canonicalize(dir).unwrap_or_else(|_| {
        let raw = dir.to_string_lossy();
        let trimmed = raw.trim_end_matches(['/', '\\']);
        if trimmed.is_empty() {
            dir.to_path_buf()
        } else {
            PathBuf::from(trimmed)
        }
    })
}

pub fn is_dir_in_path_env(target_dir: &Path, path_env: Option<&OsStr>) -> bool {
    let Some(raw_path) = path_env else {
        return false;
    };
    let norm_target = normalize_dir_for_comparison(target_dir);

    std::env::split_paths(raw_path).any(|entry| {
        if entry.as_os_str().is_empty() {
            return false;
        }
        let norm_entry = normalize_dir_for_comparison(&entry);
        if cfg!(windows) {
            norm_entry
                .to_string_lossy()
                .eq_ignore_ascii_case(&norm_target.to_string_lossy())
        } else {
            norm_entry == norm_target
        }
    })
}

pub fn default_cli_install_dir() -> Result<PathBuf, String> {
    if cfg!(windows) {
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
            && !local_app_data.as_os_str().is_empty()
        {
            return Ok(local_app_data.join("OutWriter").join("bin"));
        }
        if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from)
            && !profile.as_os_str().is_empty()
        {
            return Ok(profile
                .join("AppData")
                .join("Local")
                .join("OutWriter")
                .join("bin"));
        }
        Err("could not determine Windows %LOCALAPPDATA% directory".to_string())
    } else {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| "could not determine user HOME directory".to_string())?;
        Ok(home.join(".local").join("bin"))
    }
}

#[cfg(windows)]
fn broadcast_windows_environment_change() {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SendMessageTimeoutW(
            hwnd: isize,
            msg: u32,
            wparam: usize,
            lparam: *const u16,
            fu_flags: u32,
            u_timeout: u32,
            lpdw_result: *mut usize,
        ) -> isize;
    }

    const HWND_BROADCAST: isize = 0xffff;
    const WM_SETTINGCHANGE: u32 = 0x001A;
    const SMTO_ABORTIFHUNG: u32 = 0x0002;

    let mut env_wide: Vec<u16> = "Environment".encode_utf16().collect();
    env_wide.push(0);
    let mut result: usize = 0;
    // SAFETY: `env_wide` is a valid NUL-terminated UTF-16 buffer that outlives the synchronous call,
    // and `result` is a valid writable pointer for the timeout result.
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            env_wide.as_ptr(),
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        );
    }
}

#[cfg(windows)]
fn ensure_windows_user_path_contains(target_dir: &Path) -> Result<bool, String> {
    use winreg::RegKey;
    use winreg::RegValue;
    use winreg::enums::{HKEY_CURRENT_USER, REG_EXPAND_SZ};

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (env_key, _) = hkcu
        .create_subkey("Environment")
        .map_err(|e| format!("failed opening HKCU\\Environment registry key: {e}"))?;

    let existing: String = env_key.get_value("Path").unwrap_or_default();
    let target_str = target_dir.to_string_lossy();
    let (merged, changed) = merge_windows_user_path(&existing, &target_str);

    if changed {
        if merged.contains('%') {
            let mut utf16: Vec<u16> = merged.encode_utf16().collect();
            utf16.push(0);
            let bytes: Vec<u8> = utf16.into_iter().flat_map(u16::to_le_bytes).collect();
            let reg_val = RegValue {
                bytes: bytes.into(),
                vtype: REG_EXPAND_SZ,
            };
            env_key
                .set_raw_value("Path", &reg_val)
                .map_err(|e| format!("failed writing HKCU\\Environment Path: {e}"))?;
        } else {
            env_key
                .set_value("Path", &merged)
                .map_err(|e| format!("failed writing HKCU\\Environment Path: {e}"))?;
        }

        broadcast_windows_environment_change();
    }

    Ok(changed)
}

pub fn install_cli_to_user_path() -> Result<InstallCliOutcome, String> {
    let sidecar_src = resolve_sidecar_source_path()?;
    let target_dir = default_cli_install_dir()?;
    let installed_path = install_binary_to_dir(&sidecar_src, &target_dir)?;
    let in_current_env = is_dir_in_path_env(&target_dir, std::env::var_os("PATH").as_deref());

    #[cfg(windows)]
    {
        let path_updated = ensure_windows_user_path_contains(&target_dir)?;
        let already_in_path = in_current_env || !path_updated;
        let shell_hint = if path_updated {
            Some(format!(
                "Added `{}` to your Windows user PATH. Open a new terminal window to run `outwriter`.",
                target_dir.display()
            ))
        } else {
            None
        };
        Ok(InstallCliOutcome {
            installed_path: installed_path.to_string_lossy().into_owned(),
            target_dir: target_dir.to_string_lossy().into_owned(),
            already_in_path,
            path_updated,
            shell_hint,
        })
    }

    #[cfg(not(windows))]
    {
        let shell_hint = if in_current_env {
            None
        } else {
            Some(format!(
                "Add `{dir}` to your shell PATH (for example in ~/.zshrc or ~/.bashrc: `export PATH=\"{dir}:$PATH\"`).",
                dir = target_dir.display()
            ))
        };
        Ok(InstallCliOutcome {
            installed_path: installed_path.to_string_lossy().into_owned(),
            target_dir: target_dir.to_string_lossy().into_owned(),
            already_in_path: in_current_env,
            path_updated: false,
            shell_hint,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_installer_copies_binary_to_target_bin_dir_and_sets_executable_permissions() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_sidecar = tmp.path().join("outwriter-sidecar");
        std::fs::write(&fake_sidecar, b"binary-v1").unwrap();

        let bin_dir = tmp.path().join("bin");
        let dest = install_binary_to_dir(&fake_sidecar, &bin_dir).unwrap();
        assert!(dest.exists());
        assert_eq!(std::fs::read(&dest).unwrap(), b"binary-v1");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o755);
        }

        // Atomic overwrite when reinstalling a newer sidecar binary
        std::fs::write(&fake_sidecar, b"binary-v2").unwrap();
        let dest2 = install_binary_to_dir(&fake_sidecar, &bin_dir).unwrap();
        assert_eq!(dest, dest2);
        assert_eq!(std::fs::read(&dest2).unwrap(), b"binary-v2");
    }

    #[test]
    fn cli_installer_rejects_missing_or_empty_stub_sidecar_source() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("does-not-exist");
        let err = install_binary_to_dir(&missing, &tmp.path().join("bin")).unwrap_err();
        assert!(
            err.contains("sidecar") && err.contains("not found"),
            "unexpected error: {err}"
        );

        let empty_stub = tmp.path().join("outwriter-stub");
        std::fs::write(&empty_stub, b"").unwrap();
        let stub_err = install_binary_to_dir(&empty_stub, &tmp.path().join("bin")).unwrap_err();
        assert!(
            stub_err.contains("empty placeholder stub"),
            "unexpected stub error: {stub_err}"
        );
    }

    #[test]
    fn resolve_sidecar_source_finds_plain_or_target_triple_suffixed_binary_and_skips_host_and_empty_stubs()
    {
        let tmp = tempfile::tempdir().unwrap();
        let app_macos_dir = tmp.path().join("MacOS");
        std::fs::create_dir_all(&app_macos_dir).unwrap();

        // Host desktop binary must NEVER be mistaken for the `outwriter` CLI sidecar
        let fake_exe = app_macos_dir.join("outwriter-desktop");
        std::fs::write(&fake_exe, b"desktop-host-binary").unwrap();

        // Empty build.rs placeholder stub must also be skipped in favor of real non-empty CLI binary
        let stub_dir = tmp.path().join("stubs");
        std::fs::create_dir_all(&stub_dir).unwrap();
        std::fs::write(stub_dir.join("outwriter-aarch64-apple-darwin"), b"").unwrap();

        let fallback_release_dir = tmp.path().join("target-release");
        std::fs::create_dir_all(&fallback_release_dir).unwrap();
        let real_cli = fallback_release_dir.join("outwriter");
        std::fs::write(&real_cli, b"real-cli-binary").unwrap();

        let resolved_fallback = resolve_sidecar_source_from_candidates(
            Some(&fake_exe),
            &[stub_dir, fallback_release_dir],
            false,
        )
        .unwrap();
        assert_eq!(resolved_fallback, real_cli);

        // Once a non-empty bundled sidecar sits next to the app executable, it takes top priority
        let suffixed_sidecar = app_macos_dir.join("outwriter-aarch64-apple-darwin");
        std::fs::write(&suffixed_sidecar, b"bundled-sidecar-bytes").unwrap();

        let resolved_bundled =
            resolve_sidecar_source_from_candidates(Some(&fake_exe), &[], false).unwrap();
        assert_eq!(resolved_bundled, suffixed_sidecar);
    }

    #[test]
    fn windows_user_path_merge_is_idempotent_case_insensitive_and_slash_normalized() {
        let existing = r"C:\Windows\System32;C:\Users\alice\AppData\Local\Programs\Git\cmd";
        let target = r"C:\Users\alice\AppData\Local\OutWriter\bin";

        let (merged, changed) = merge_windows_user_path(existing, target);
        assert!(changed);
        assert_eq!(
            merged,
            r"C:\Windows\System32;C:\Users\alice\AppData\Local\Programs\Git\cmd;C:\Users\alice\AppData\Local\OutWriter\bin"
        );

        // Calling again with different casing and trailing backslash must be a no-op
        let (merged_again, changed_again) = merge_windows_user_path(
            &merged,
            r"c:\users\alice\appdata\local\outwriter\bin\",
        );
        assert!(!changed_again);
        assert_eq!(merged_again, merged);
    }

    #[test]
    fn path_env_detection_matches_normalized_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = tmp.path().join(".local").join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();

        let joined = std::env::join_paths([Path::new("/usr/bin"), bin_dir.as_path()]).unwrap();
        assert!(is_dir_in_path_env(&bin_dir, Some(&joined)));

        let without = std::env::join_paths([Path::new("/usr/bin")]).unwrap();
        assert!(!is_dir_in_path_env(&bin_dir, Some(&without)));
    }
}
