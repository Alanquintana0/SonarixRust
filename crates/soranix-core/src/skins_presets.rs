use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{CoreError, CoreResult};
use crate::storage::{write_private_file, AppPaths};

const MAX_SKIN_BYTES: usize = 20_000_000;
const MAX_PRESET_BYTES: usize = 2_000_000;
const MAX_STARTUP_SOUND_BYTES: usize = 20 * 1024 * 1024;
const ZIP_MAGIC: [u8; 4] = [0x50, 0x4b, 0x03, 0x04];

pub fn sanitize_skin_name(name: &str) -> CoreResult<String> {
    let base = Path::new(name)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let re = Regex::new(r"(?i)\.(wsz|zip)$").unwrap();
    if base.is_empty() || !re.is_match(&base) {
        return Err(CoreError::validation("not a skin file"));
    }
    Ok(base)
}

pub fn skins_list(paths: &AppPaths) -> CoreResult<Vec<String>> {
    fs::create_dir_all(&paths.skins_dir)?;
    let re = Regex::new(r"(?i)\.(wsz|zip)$").unwrap();
    let mut out = Vec::new();
    for entry in fs::read_dir(&paths.skins_dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if re.is_match(&name) {
            out.push(name);
        }
    }
    out.sort();
    Ok(out)
}

pub fn skins_builtin(paths: &AppPaths) -> Vec<String> {
    let Ok(rd) = fs::read_dir(&paths.skins_builtin_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.to_ascii_lowercase().ends_with(".wsz") {
            out.push(name);
        }
    }
    out.sort();
    out
}

pub fn skins_read(paths: &AppPaths, name: &str) -> CoreResult<Vec<u8>> {
    fs::create_dir_all(&paths.skins_dir)?;
    let safe = sanitize_skin_name(name)?;
    let user_file = paths.skins_dir.join(&safe);
    if user_file.is_file() {
        return Ok(fs::read(user_file)?);
    }
    let builtin_file = paths.skins_builtin_dir.join(&safe);
    if builtin_file.is_file() {
        return Ok(fs::read(builtin_file)?);
    }
    Err(CoreError::not_found("Skin not found"))
}

pub fn skins_add(paths: &AppPaths, name: &str, bytes: &[u8]) -> CoreResult<String> {
    fs::create_dir_all(&paths.skins_dir)?;
    let safe = sanitize_skin_name(name)?;
    if bytes.len() > MAX_SKIN_BYTES {
        return Err(CoreError::validation("skin too big"));
    }
    if bytes.len() < 4 || bytes[0..4] != ZIP_MAGIC {
        return Err(CoreError::validation("not a valid skin archive"));
    }
    fs::write(paths.skins_dir.join(&safe), bytes)?;
    Ok(safe)
}

pub fn skins_remove(paths: &AppPaths, name: &str) -> CoreResult<bool> {
    fs::create_dir_all(&paths.skins_dir)?;
    let safe = sanitize_skin_name(name)?;
    let _ = fs::remove_file(paths.skins_dir.join(safe));
    Ok(true)
}

pub fn sanitize_preset_name(name: &str) -> CoreResult<(String, PathBuf)> {
    let base = Path::new(name)
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let stripped = base
        .strip_suffix(".json")
        .or_else(|| base.strip_suffix(".JSON"))
        .unwrap_or(&base);
    let cleaned: String = stripped
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().to_string();
    if trimmed.is_empty() || trimmed.len() > 180 || trimmed.chars().all(|c| c == '.') {
        return Err(CoreError::validation("bad preset name"));
    }
    Ok((trimmed.clone(), PathBuf::from(format!("{trimmed}.json"))))
}

pub fn presets_list(paths: &AppPaths) -> CoreResult<Vec<String>> {
    fs::create_dir_all(&paths.presets_dir)?;
    let mut out = Vec::new();
    for entry in fs::read_dir(&paths.presets_dir)?.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.to_ascii_lowercase().ends_with(".json") {
            let stem = name[..name.len() - 5].to_string();
            out.push(stem);
        }
    }
    out.sort();
    Ok(out)
}

pub fn presets_read(paths: &AppPaths, name: &str) -> CoreResult<String> {
    fs::create_dir_all(&paths.presets_dir)?;
    let (_, rel) = sanitize_preset_name(name)?;
    let full = paths.presets_dir.join(rel);
    let meta = fs::metadata(&full)?;
    if meta.len() as usize > MAX_PRESET_BYTES {
        return Err(CoreError::validation("preset too big"));
    }
    Ok(fs::read_to_string(full)?)
}

pub fn presets_add(paths: &AppPaths, name: &str, text: &str) -> CoreResult<String> {
    fs::create_dir_all(&paths.presets_dir)?;
    let (stem, rel) = sanitize_preset_name(name)?;
    if text.len() > MAX_PRESET_BYTES {
        return Err(CoreError::validation("preset too big"));
    }
    let parsed: Value = serde_json::from_str(text)
        .map_err(|_| CoreError::validation("not a Butterchurn preset"))?;
    if !parsed.is_object() {
        return Err(CoreError::validation("not a Butterchurn preset"));
    }
    fs::write(paths.presets_dir.join(rel), text)?;
    Ok(stem)
}

pub fn presets_remove(paths: &AppPaths, name: &str) -> CoreResult<bool> {
    fs::create_dir_all(&paths.presets_dir)?;
    let (_, rel) = sanitize_preset_name(name)?;
    let _ = fs::remove_file(paths.presets_dir.join(rel));
    Ok(true)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartupSoundMeta {
    pub name: String,
    pub mime: String,
}

#[derive(Debug, Clone)]
pub struct StartupSoundData {
    pub name: String,
    pub mime: String,
    pub data: Vec<u8>,
}

pub fn startup_sound_mime(ext: &str) -> Option<&'static str> {
    match ext.to_ascii_lowercase().as_str() {
        "mp3" => Some("audio/mpeg"),
        "wav" => Some("audio/wav"),
        "ogg" | "oga" | "opus" => Some("audio/ogg"),
        "m4a" => Some("audio/mp4"),
        "aac" => Some("audio/aac"),
        "flac" => Some("audio/flac"),
        _ => None,
    }
}

pub fn startup_sound_save_from_path(paths: &AppPaths, src: &Path) -> CoreResult<StartupSoundMeta> {
    let ext = src
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_default();
    let mime = startup_sound_mime(&ext)
        .ok_or_else(|| CoreError::validation("Unsupported startup sound format"))?;
    let meta = fs::metadata(src)?;
    if meta.len() as usize > MAX_STARTUP_SOUND_BYTES {
        return Err(CoreError::validation("Startup sound must be <= 20 MB"));
    }
    let name = src
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "startup".to_string());
    fs::create_dir_all(&paths.user_data)?;
    fs::copy(src, paths.user_data.join("startup-sound"))?;
    let info = StartupSoundMeta {
        name,
        mime: mime.to_string(),
    };
    write_private_file(
        &paths.user_data.join("startup-sound.json"),
        serde_json::to_string(&info)?.as_bytes(),
    )?;
    Ok(info)
}

pub fn startup_sound_clear(paths: &AppPaths) -> bool {
    let _ = fs::remove_file(paths.user_data.join("startup-sound"));
    let _ = fs::remove_file(paths.user_data.join("startup-sound.json"));
    true
}

pub fn startup_sound_get(paths: &AppPaths) -> Option<StartupSoundData> {
    let meta_text = fs::read_to_string(paths.user_data.join("startup-sound.json")).ok()?;
    let meta: StartupSoundMeta = serde_json::from_str(&meta_text).ok()?;
    let data = fs::read(paths.user_data.join("startup-sound")).ok()?;
    Some(StartupSoundData {
        name: meta.name,
        mime: meta.mime,
        data,
    })
}
