use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Mutex;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::CoreResult;
use crate::storage::write_private_file;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GpuAutoDecision {
    pub off: bool,
    pub reason: String,
    pub gpu: String,
    pub at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crash: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuCrash {
    pub at: i64,
    pub reason: String,
    pub code: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuConfig {
    pub mode: String,
    #[serde(default)]
    pub auto: Option<GpuAutoDecision>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub crashes: Vec<GpuCrash>,
}

impl Default for GpuConfig {
    fn default() -> Self {
        Self {
            mode: "auto".to_string(),
            auto: None,
            name: String::new(),
            crashes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuDeviceInfo {
    pub vendor_id: u32,
    pub device_id: u32,
    pub driver_version: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuStateResponse {
    pub mode: String,
    pub active: bool,
    pub next: bool,
    pub auto: Option<GpuAutoDecision>,
    pub name: String,
    pub crashes: Vec<GpuCrash>,
}

pub fn load_gpu_config(user_data: &Path) -> GpuConfig {
    let p = user_data.join("gpu.json");
    let Ok(text) = fs::read_to_string(&p) else {
        return GpuConfig::default();
    };
    let mut cfg: GpuConfig = serde_json::from_str(&text).unwrap_or_default();
    if !matches!(cfg.mode.as_str(), "auto" | "on" | "off") {
        cfg.mode = "auto".to_string();
    }
    cfg
}

pub fn save_gpu_config(user_data: &Path, cfg: &GpuConfig) -> CoreResult<()> {
    let p = user_data.join("gpu.json");
    write_private_file(&p, serde_json::to_string_pretty(cfg)?.as_bytes())
}

pub fn gpu_off_now(cfg: &GpuConfig, cli_disable_gpu: bool) -> bool {
    cli_disable_gpu
        || cfg.mode == "off"
        || (cfg.mode == "auto" && cfg.auto.as_ref().is_some_and(|a| a.off))
}

pub fn gpu_judge(platform: &str, devices: &[GpuDeviceInfo]) -> GpuAutoDecision {
    let real: Vec<&GpuDeviceInfo> = devices.iter().filter(|d| d.vendor_id != 0x1414).collect();
    let now = Utc::now().timestamp_millis();
    let gpu = real
        .iter()
        .map(|d| format!("{:04x}:{:04x}:{}", d.vendor_id, d.device_id, d.driver_version))
        .collect::<Vec<_>>()
        .join("|");

    if platform != "win32" {
        return GpuAutoDecision {
            off: false,
            reason: String::new(),
            gpu,
            at: now,
            crash: None,
        };
    }

    if real.is_empty() {
        return GpuAutoDecision {
            off: true,
            reason: "No hardware GPU found".to_string(),
            gpu,
            at: now,
            crash: None,
        };
    }

    for d in &real {
        let major: u32 = d
            .driver_version
            .split('.')
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if major > 0 && major < 24 {
            return GpuAutoDecision {
                off: true,
                reason: format!("Old GPU driver ({})", d.driver_version),
                gpu,
                at: now,
                crash: None,
            };
        }
        if d.vendor_id == 0x8086 && d.device_id < 0x1600 {
            return GpuAutoDecision {
                off: true,
                reason: format!("Legacy Intel GPU (0x{:04x})", d.device_id),
                gpu,
                at: now,
                crash: None,
            };
        }
    }

    GpuAutoDecision {
        off: false,
        reason: String::new(),
        gpu,
        at: now,
        crash: None,
    }
}

pub fn record_gpu_crash(
    user_data: &Path,
    cfg: &mut GpuConfig,
    gpu_off_currently: bool,
    reason: &str,
    code: i32,
) -> Option<String> {
    let now = Utc::now().timestamp_millis();
    cfg.crashes.push(GpuCrash {
        at: now,
        reason: reason.to_string(),
        code,
    });
    if cfg.crashes.len() > 10 {
        let start = cfg.crashes.len() - 10;
        cfg.crashes.drain(0..start);
    }

    let mut auto_off_reason = None;
    if cfg.mode == "auto" && !gpu_off_currently {
        let recent = cfg.crashes.iter().filter(|c| now - c.at <= 10 * 60_000).count();
        if recent >= 2 {
            let msg = "GPU process crashed repeatedly".to_string();
            cfg.auto = Some(GpuAutoDecision {
                off: true,
                reason: msg.clone(),
                gpu: cfg.auto.as_ref().map(|a| a.gpu.clone()).unwrap_or_default(),
                at: now,
                crash: Some(true),
            });
            auto_off_reason = Some(msg);
        }
    }
    let _ = save_gpu_config(user_data, cfg);
    auto_off_reason
}

pub fn gpu_state_response(cfg: &GpuConfig, active: bool) -> GpuStateResponse {
    let next = match cfg.mode.as_str() {
        "on" => true,
        "off" => false,
        _ => !cfg.auto.as_ref().is_some_and(|a| a.off),
    };
    GpuStateResponse {
        mode: cfg.mode.clone(),
        active,
        next,
        auto: cfg.auto.clone(),
        name: cfg.name.clone(),
        crashes: cfg.crashes.clone(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayConfig {
    pub close_tray: bool,
    pub startup: bool,
}

impl Default for TrayConfig {
    fn default() -> Self {
        Self {
            close_tray: true,
            startup: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrayState {
    pub tray: bool,
    pub startup: bool,
    pub dev: bool,
}

pub fn load_tray_config(user_data: &Path) -> TrayConfig {
    let p = user_data.join("tray.json");
    fs::read_to_string(&p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save_tray_config(user_data: &Path, cfg: &TrayConfig) -> CoreResult<()> {
    write_private_file(
        &user_data.join("tray.json"),
        serde_json::to_string_pretty(cfg)?.as_bytes(),
    )
}

pub struct LanguageManager {
    available: HashSet<String>,
    locales_dir: std::path::PathBuf,
    user_data: std::path::PathBuf,
    state: Mutex<(String, HashMap<String, String>)>,
}

impl LanguageManager {
    pub fn new(frontend_dir: &Path, user_data: &Path) -> Self {
        let locales_dir = frontend_dir.join("locales");
        let mut available = HashSet::from(["en".to_string()]);
        if let Ok(raw) = fs::read_to_string(locales_dir.join("languages.json")) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(arr) = val.as_array() {
                    for entry in arr {
                        if let Some(code) = entry.get("code").and_then(Value::as_str) {
                            available.insert(code.to_lowercase());
                        } else if let Some(code) = entry.as_str() {
                            available.insert(code.to_lowercase());
                        }
                    }
                } else if let Some(obj) = val.as_object() {
                    for k in obj.keys() {
                        available.insert(k.to_lowercase());
                    }
                }
            }
        }

        let saved = fs::read_to_string(user_data.join("language.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.get("language").and_then(Value::as_str).map(String::from))
            .unwrap_or_else(|| "en".to_string());

        let resolved = resolve_lang_code(&available, &saved);
        let strings = load_locale_map(&locales_dir, &resolved);
        Self {
            available,
            locales_dir,
            user_data: user_data.to_path_buf(),
            state: Mutex::new((resolved, strings)),
        }
    }

    pub fn set_language(&self, requested: &str) -> CoreResult<String> {
        let resolved = resolve_lang_code(&self.available, requested);
        let strings = load_locale_map(&self.locales_dir, &resolved);
        let payload = json!({ "language": resolved });
        write_private_file(
            &self.user_data.join("language.json"),
            payload.to_string().as_bytes(),
        )?;
        let mut guard = self.state.lock().unwrap();
        *guard = (resolved.clone(), strings);
        Ok(resolved)
    }

    pub fn current(&self) -> String {
        self.state.lock().unwrap().0.clone()
    }

    pub fn tr(&self, key: &str) -> String {
        let guard = self.state.lock().unwrap();
        guard
            .1
            .get(key)
            .cloned()
            .unwrap_or_else(|| key.to_string())
    }
}

pub fn resolve_lang_code(available: &HashSet<String>, requested: &str) -> String {
    let norm = requested.trim().to_lowercase().replace('_', "-");
    if available.contains(&norm) {
        return norm;
    }
    if let Some((base, _)) = norm.split_once('-') {
        if available.contains(base) {
            return base.to_string();
        }
    }
    "en".to_string()
}

fn load_locale_map(locales_dir: &Path, code: &str) -> HashMap<String, String> {
    if code == "en" {
        return HashMap::new();
    }
    let Ok(raw) = fs::read_to_string(locales_dir.join(format!("{code}.json"))) else {
        return HashMap::new();
    };
    serde_json::from_str::<HashMap<String, String>>(&raw).unwrap_or_default()
}
