use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use soranix_core::error::{CoreError, CoreResult};
use soranix_core::storage::{write_private_file, AppPaths, SecretLocker};
use soranix_core::updater::UpdateCandidate;

#[derive(Default)]
pub struct OsSecretLocker;

impl SecretLocker for OsSecretLocker {
    fn is_available(&self) -> bool {
        cfg!(windows)
    }

    #[cfg(windows)]
    fn encrypt(&self, plaintext: &[u8]) -> CoreResult<Vec<u8>> {
        use windows::Win32::Foundation::{HLOCAL, LocalFree};
        use windows::Win32::Security::Cryptography::{
            CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        };
        let mut input = CRYPT_INTEGER_BLOB {
            cbData: plaintext.len() as u32,
            pbData: plaintext.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptProtectData(
                &mut input,
                windows::core::PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .map_err(|e| CoreError::internal(format!("DPAPI encrypt failed: {e}")))?;
            let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = LocalFree(HLOCAL(output.pbData as *mut _));
            Ok(slice)
        }
    }

    #[cfg(not(windows))]
    fn encrypt(&self, _plaintext: &[u8]) -> CoreResult<Vec<u8>> {
        Err(CoreError::internal("OS DPAPI encryption unavailable"))
    }

    #[cfg(windows)]
    fn decrypt(&self, ciphertext: &[u8]) -> CoreResult<Vec<u8>> {
        use windows::Win32::Foundation::{HLOCAL, LocalFree};
        use windows::Win32::Security::Cryptography::{
            CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        };
        let mut input = CRYPT_INTEGER_BLOB {
            cbData: ciphertext.len() as u32,
            pbData: ciphertext.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        unsafe {
            CryptUnprotectData(
                &mut input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
            .map_err(|e| CoreError::internal(format!("DPAPI decrypt failed: {e}")))?;
            let slice = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            let _ = LocalFree(HLOCAL(output.pbData as *mut _));
            Ok(slice)
        }
    }

    #[cfg(not(windows))]
    fn decrypt(&self, _ciphertext: &[u8]) -> CoreResult<Vec<u8>> {
        Err(CoreError::internal("OS DPAPI decryption unavailable"))
    }
}

pub fn set_spotify_links(paths: &AppPaths, on: bool) -> Value {
    if paths.portable {
        return json!({ "on": false });
    }
    let state_file = paths.user_data.join("spotify-links.json");

    #[cfg(windows)]
    {
        if on {
            let prev = reg_query_default(r"HKCU\Software\Classes\spotify\shell\open\command");
            let _ = write_private_file(
                &state_file,
                json!({ "prev": prev }).to_string().as_bytes(),
            );
            let exe = std::env::current_exe()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let cmd = format!("\"{exe}\" \"%1\"");
            let _ = std::process::Command::new("reg")
                .args(["add", r"HKCU\Software\Classes\spotify", "/v", "URL Protocol", "/d", "", "/f"])
                .status();
            let ok = std::process::Command::new("reg")
                .args(["add", r"HKCU\Software\Classes\spotify\shell\open\command", "/ve", "/d", &cmd, "/f"])
                .status()
                .is_ok_and(|s| s.success());
            json!({ "on": ok })
        } else {
            let prev = fs::read_to_string(&state_file)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.get("prev").and_then(Value::as_str).map(String::from));
            if let Some(p) = prev.filter(|s| !s.is_empty()) {
                let _ = std::process::Command::new("reg")
                    .args(["add", r"HKCU\Software\Classes\spotify\shell\open\command", "/ve", "/d", &p, "/f"])
                    .status();
            } else {
                let _ = std::process::Command::new("reg")
                    .args(["delete", r"HKCU\Software\Classes\spotify", "/f"])
                    .status();
            }
            let _ = fs::remove_file(&state_file);
            return json!({ "on": false });
        }
    }

    #[cfg(target_os = "linux")]
    {
        let data_home = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(|| paths.user_data.clone());
        let desktop_dir = data_home.join("applications");
        let desktop_file = desktop_dir.join("soranix-links.desktop");
        if on {
            let prev = std::process::Command::new("xdg-mime")
                .args(["query", "default", "x-scheme-handler/spotify"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            let _ = fs::create_dir_all(&desktop_dir);
            let exe = std::env::var("APPIMAGE").unwrap_or_else(|_| {
                std::env::current_exe()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|_| "soranix".to_string())
            });
            let contents = format!(
                "[Desktop Entry]\nType=Application\nName=Soranix\nExec=\"{exe}\" %u\nNoDisplay=true\nMimeType=x-scheme-handler/spotify;\n"
            );
            if fs::write(&desktop_file, contents).is_err() {
                return json!({ "on": false, "error": "Could not write desktop file" });
            }
            let ok = std::process::Command::new("xdg-mime")
                .args(["default", "soranix-links.desktop", "x-scheme-handler/spotify"])
                .status()
                .is_ok_and(|s| s.success());
            let _ = write_private_file(
                &state_file,
                json!({ "prev": prev }).to_string().as_bytes(),
            );
            json!({ "on": ok })
        } else {
            let prev = fs::read_to_string(&state_file)
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.get("prev").and_then(Value::as_str).map(String::from));
            let _ = fs::remove_file(&desktop_file);
            if let Some(p) = prev.filter(|s| !s.is_empty()) {
                let _ = std::process::Command::new("xdg-mime")
                    .args(["default", &p, "x-scheme-handler/spotify"])
                    .status();
            }
            let _ = fs::remove_file(&state_file);
            json!({ "on": false })
        }
    }

    #[cfg(target_os = "macos")]
    {
        if on {
            let _ = write_private_file(&state_file, b"{}");
            json!({ "on": true })
        } else {
            let _ = fs::remove_file(&state_file);
            json!({ "on": false })
        }
    }
}

#[cfg(windows)]
fn reg_query_default(key: &str) -> String {
    std::process::Command::new("reg")
        .args(["query", key, "/ve"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            let txt = String::from_utf8_lossy(&o.stdout);
            txt.lines()
                .find(|l| l.contains("REG_"))
                .and_then(|l| l.split("REG_").nth(1))
                .and_then(|rest| rest.split_once("    "))
                .map(|(_, v)| v.trim().to_string())
        })
        .unwrap_or_default()
}

pub fn set_autostart(app: &tauri::AppHandle, paths: &AppPaths, on: bool) {
    if paths.portable {
        return;
    }
    use tauri_plugin_autostart::ManagerExt;
    let mgr = app.autolaunch();
    if on {
        let _ = mgr.enable();
    } else {
        let _ = mgr.disable();
    }
}

pub fn apply_downloaded_update(
    app: &tauri::AppHandle,
    _cand: &UpdateCandidate,
    pkg_path: &Path,
) -> CoreResult<()> {
    #[cfg(windows)]
    {
        let dir = pkg_path.parent().unwrap_or_else(|| Path::new("."));
        let log_path = dir.join("install.log");
        let exe = std::env::current_exe().unwrap_or_default();
        let cmdline = format!(
            "ping -n 4 127.0.0.1 >nul & msiexec /i \"{}\" /passive /norestart /l*v \"{}\" & start \"\" \"{}\"",
            pkg_path.display(),
            log_path.display(),
            exe.display()
        );
        std::process::Command::new("cmd.exe")
            .args(["/d", "/s", "/c", &cmdline])
            .spawn()?;
        app.exit(0);
        return Ok(());
    }

    #[cfg(target_os = "macos")]
    {
        let exe = std::env::current_exe()?;
        let exe_str = exe.to_string_lossy();
        if exe_str.starts_with("/Volumes/") || exe_str.contains("/AppTranslocation/") {
            return Err(CoreError::validation(
                "Move Soranix.app to Applications before updating.",
            ));
        }
        let app_dest = exe
            .parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .ok_or_else(|| CoreError::internal("Cannot locate .app bundle"))?
            .to_path_buf();
        let mount = pkg_path.with_extension("mnt");
        fs::create_dir_all(&mount)?;
        let att = std::process::Command::new("hdiutil")
            .args([
                "attach",
                "-nobrowse",
                "-readonly",
                "-mountpoint",
                &mount.to_string_lossy(),
                &pkg_path.to_string_lossy(),
            ])
            .status()?;
        if !att.success() {
            return Err(CoreError::internal("Failed to mount update DMG"));
        }
        let src_app = mount.join("Soranix.app");
        let new_app = app_dest.with_extension("app.new");
        let old_app = app_dest.with_extension("app.old");
        let _ = fs::remove_dir_all(&new_app);
        let copy_ok = std::process::Command::new("ditto")
            .args([src_app.as_os_str(), new_app.as_os_str()])
            .status()
            .is_ok_and(|s| s.success());
        let _ = std::process::Command::new("hdiutil")
            .args(["detach", &mount.to_string_lossy()])
            .status();
        let _ = fs::remove_dir_all(&mount);
        let _ = fs::remove_file(pkg_path);
        if !copy_ok {
            return Err(CoreError::internal("Failed to copy Soranix.app"));
        }
        let _ = fs::remove_dir_all(&old_app);
        fs::rename(&app_dest, &old_app)?;
        if let Err(e) = fs::rename(&new_app, &app_dest) {
            let _ = fs::rename(&old_app, &app_dest);
            return Err(CoreError::Io(e));
        }
        let _ = fs::remove_dir_all(&old_app);
        app.restart();
    }

    #[cfg(target_os = "linux")]
    {
        if let Ok(appimage) = std::env::var("APPIMAGE") {
            let dst = PathBuf::from(&appimage);
            let tmp = dst.with_extension("new");
            fs::copy(pkg_path, &tmp)?;
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))?;
            fs::rename(&tmp, &dst)?;
            let _ = fs::remove_file(pkg_path);
            app.restart();
        } else {
            let status = std::process::Command::new("pkexec")
                .args(["apt-get", "install", "-y", &pkg_path.to_string_lossy()])
                .status()?;
            let _ = fs::remove_file(pkg_path);
            if status.code() == Some(126) {
                return Err(CoreError::auth("the password was not entered"));
            }
            if !status.success() {
                return Err(CoreError::internal("Update install failed"));
            }
            app.restart();
        }
    }
}
