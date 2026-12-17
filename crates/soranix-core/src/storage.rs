use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use serde::{Deserialize, Serialize};

use crate::error::{CoreError, CoreResult};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub root_dir: PathBuf,
    pub frontend_dir: PathBuf,
    pub user_data: PathBuf,
    pub temp_dir: PathBuf,
    pub skins_dir: PathBuf,
    pub skins_builtin_dir: PathBuf,
    pub presets_dir: PathBuf,
    pub tools_dir: PathBuf,
    pub music_dir: PathBuf,
    pub portable: bool,
    pub managed: bool,
}

impl AppPaths {
    pub fn discover(root_dir: PathBuf, exe_path: Option<&Path>, env_portable: bool) -> Self {
        let frontend_dir = if root_dir.join("frontend").join("index.html").is_file() {
            root_dir.join("frontend")
        } else {
            root_dir.clone()
        };

        let portable_info = detect_portable(exe_path, env_portable);
        let (user_data, temp_dir, portable) = match portable_info {
            Some((data_dir, tmp_dir)) => (data_dir, tmp_dir, true),
            None => {
                let ud = dirs::config_dir()
                    .unwrap_or_else(|| root_dir.join(".soranix-data"))
                    .join("Soranix");
                let td = std::env::temp_dir().join("soranix-tmp");
                (ud, td, false)
            }
        };

        let skins_dir = user_data.join("Skins");
        let skins_builtin_dir = frontend_dir.join("skins");
        let presets_dir = user_data.join("Presets");
        let tools_dir = user_data.join("tools");
        let music_dir = dirs::audio_dir().unwrap_or_else(|| user_data.clone());
        let managed = root_dir.join("package-manager").exists();

        Self {
            root_dir,
            frontend_dir,
            user_data,
            temp_dir,
            skins_dir,
            skins_builtin_dir,
            presets_dir,
            tools_dir,
            music_dir,
            portable,
            managed,
        }
    }

    pub fn for_testing(root_dir: PathBuf, user_data: PathBuf) -> Self {
        let frontend_dir = if root_dir.join("frontend").is_dir() {
            root_dir.join("frontend")
        } else {
            root_dir.clone()
        };
        Self {
            root_dir: root_dir.clone(),
            frontend_dir: frontend_dir.clone(),
            temp_dir: user_data.join("tmp"),
            skins_dir: user_data.join("Skins"),
            skins_builtin_dir: frontend_dir.join("skins"),
            presets_dir: user_data.join("Presets"),
            tools_dir: user_data.join("tools"),
            music_dir: user_data.join("Music"),
            user_data,
            portable: false,
            managed: false,
        }
    }

    pub fn ensure_user_dirs(&self) -> CoreResult<()> {
        fs::create_dir_all(&self.user_data)?;
        fs::create_dir_all(&self.temp_dir)?;
        Ok(())
    }
}

/// Resolves portable mode directory (`<exeDir>/data`, `<exeDir>/data/soranix-tmp`)
/// when `env_portable` is true or `<exeDir>/portable.txt` exists and is writable.
pub fn detect_portable(exe_path: Option<&Path>, env_portable: bool) -> Option<(PathBuf, PathBuf)> {
    let exe = exe_path?;
    let exe_dir = resolve_exe_dir(exe);
    if !env_portable && !exe_dir.join("portable.txt").exists() {
        return None;
    }
    let data_dir = exe_dir.join("data");
    let tmp_dir = data_dir.join("soranix-tmp");
    if fs::create_dir_all(&tmp_dir).is_err() {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_dir, fs::Permissions::from_mode(0o700));
    }
    let probe = data_dir.join(".soranix-write-probe");
    if fs::write(&probe, b"").is_err() {
        return None;
    }
    let _ = fs::remove_file(&probe);
    Some((data_dir, tmp_dir))
}

pub fn resolve_exe_dir(exe: &Path) -> PathBuf {
    let s = exe.to_string_lossy();
    if let Some(pos) = s.rfind("/Contents/MacOS/") {
        let app_bundle = Path::new(&s[..pos]);
        if let Some(parent) = app_bundle.parent() {
            return parent.to_path_buf();
        }
    }
    exe.parent().unwrap_or_else(|| Path::new(".")).to_path_buf()
}

pub fn clear_dir_contents(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let _ = fs::remove_dir_all(&p);
        } else {
            let _ = fs::remove_file(&p);
        }
    }
}

pub fn write_private_file(path: &Path, bytes: &[u8]) -> CoreResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    fs::write(&tmp, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    }
    fs::rename(&tmp, path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub trait SecretLocker: Send + Sync {
    fn is_available(&self) -> bool;
    fn encrypt(&self, plaintext: &[u8]) -> CoreResult<Vec<u8>>;
    fn decrypt(&self, ciphertext: &[u8]) -> CoreResult<Vec<u8>>;
}

#[derive(Debug, Default)]
pub struct NoopLocker;

impl SecretLocker for NoopLocker {
    fn is_available(&self) -> bool {
        false
    }

    fn encrypt(&self, _plaintext: &[u8]) -> CoreResult<Vec<u8>> {
        Err(CoreError::internal("Secret encryption unavailable"))
    }

    fn decrypt(&self, _ciphertext: &[u8]) -> CoreResult<Vec<u8>> {
        Err(CoreError::internal("Secret decryption unavailable"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockedEnvelope {
    pub locked: bool,
    pub data: String,
}

pub fn save_locked_json<T: Serialize>(
    path: &Path,
    value: &T,
    locker: &Arc<dyn SecretLocker>,
    require_locked: bool,
) -> CoreResult<bool> {
    let raw = serde_json::to_string(value)?;
    if locker.is_available() {
        let enc = locker.encrypt(raw.as_bytes())?;
        let env = LockedEnvelope {
            locked: true,
            data: base64::engine::general_purpose::STANDARD.encode(enc),
        };
        write_private_file(path, serde_json::to_string(&env)?.as_bytes())?;
        Ok(true)
    } else if require_locked {
        Ok(false)
    } else {
        let env = LockedEnvelope {
            locked: false,
            data: raw,
        };
        write_private_file(path, serde_json::to_string(&env)?.as_bytes())?;
        Ok(true)
    }
}

pub fn load_locked_json<T: for<'de> Deserialize<'de>>(
    path: &Path,
    locker: &Arc<dyn SecretLocker>,
) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    let env: LockedEnvelope = serde_json::from_str(&text).ok()?;
    let raw = if env.locked {
        if !locker.is_available() {
            return None;
        }
        let bytes = base64::engine::general_purpose::STANDARD.decode(&env.data).ok()?;
        let dec = locker.decrypt(&bytes).ok()?;
        String::from_utf8(dec).ok()?
    } else {
        env.data
    };
    serde_json::from_str(&raw).ok()
}
