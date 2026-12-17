use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use regex::Regex;
use reqwest::header::{ACCEPT, USER_AGENT};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::{CoreError, CoreResult};
use crate::storage::AppPaths;

pub const REPO: &str = "mixooo/Soranix";
const RELEASE_PREFIX: &str = "https://github.com/mixooo/Soranix/releases/download/";
const UA: &str = "Soranix-Updater";

pub fn from_repo(url: &str) -> bool {
    url.starts_with(RELEASE_PREFIX)
}

pub fn is_newer(a: &str, b: &str) -> bool {
    let parse = |s: &str| -> [u64; 3] {
        let cleaned = s.trim().trim_start_matches('v');
        let mut nums = [0u64; 3];
        for (i, part) in cleaned.split('.').take(3).enumerate() {
            let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            nums[i] = digits.parse().unwrap_or(0);
        }
        nums
    };
    parse(a) > parse(b)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub digest: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PickedAsset {
    pub name: String,
    pub msi_url: String,
    pub sum_url: String,
    pub sha: Option<String>,
    pub size_mb: u64,
}

pub fn pick_asset(
    platform: &str,
    arch: &str,
    is_appimage: bool,
    assets: &[ReleaseAsset],
) -> Option<PickedAsset> {
    let sha_digest = |a: &ReleaseAsset| -> Option<String> {
        let d = a.digest.as_deref()?;
        let hex_re = Regex::new(r"(?i)^sha256:([0-9a-f]{64})$").unwrap();
        hex_re.captures(d).map(|c| c[1].to_ascii_lowercase())
    };

    if platform == "win32" {
        let msi = assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase().ends_with(".msi"))?;
        let sum = assets
            .iter()
            .find(|a| a.name.to_ascii_lowercase() == format!("{}.sha256", msi.name.to_ascii_lowercase()))?;
        if !from_repo(&msi.browser_download_url) || !from_repo(&sum.browser_download_url) {
            return None;
        }
        return Some(PickedAsset {
            name: msi.name.clone(),
            msi_url: msi.browser_download_url.clone(),
            sum_url: sum.browser_download_url.clone(),
            sha: sha_digest(msi),
            size_mb: (msi.size as f64 / 1_048_576.0).round() as u64,
        });
    }

    let picked = if platform == "darwin" {
        let suffix = format!("-{arch}.dmg");
        assets
            .iter()
            .find(|a| a.name.ends_with(&suffix) && sha_digest(a).is_some())?
    } else if is_appimage {
        assets
            .iter()
            .find(|a| a.name.ends_with(".AppImage") && sha_digest(a).is_some())?
    } else {
        assets
            .iter()
            .find(|a| a.name.ends_with(".deb") && sha_digest(a).is_some())?
    };

    if !from_repo(&picked.browser_download_url) {
        return None;
    }

    Some(PickedAsset {
        name: picked.name.clone(),
        msi_url: picked.browser_download_url.clone(),
        sum_url: String::new(),
        sha: sha_digest(picked),
        size_mb: (picked.size as f64 / 1_048_576.0).round() as u64,
    })
}

#[derive(Debug, Clone)]
pub struct UpdateCandidate {
    pub version: String,
    pub notes: String,
    pub asset: PickedAsset,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProgress {
    pub version: String,
    pub pct: i64,
}

pub type UpdateEventCallback = Arc<dyn Fn(Value) + Send + Sync>;

pub struct UpdaterManager {
    paths: AppPaths,
    client: reqwest::Client,
    current_version: String,
    api_url: String,
    latest: Mutex<Option<UpdateCandidate>>,
    progress: Mutex<Option<UpdateProgress>>,
    busy: Mutex<bool>,
    on_event: Mutex<Option<UpdateEventCallback>>,
}

impl UpdaterManager {
    pub fn new(paths: AppPaths, client: reqwest::Client, current_version: impl Into<String>) -> Arc<Self> {
        Self::with_url(
            paths,
            client,
            current_version,
            &format!("https://api.github.com/repos/{REPO}/releases/latest"),
        )
    }

    pub fn with_url(
        paths: AppPaths,
        client: reqwest::Client,
        current_version: impl Into<String>,
        api_url: &str,
    ) -> Arc<Self> {
        Arc::new(Self {
            paths,
            client,
            current_version: current_version.into(),
            api_url: api_url.to_string(),
            latest: Mutex::new(None),
            progress: Mutex::new(None),
            busy: Mutex::new(false),
            on_event: Mutex::new(None),
        })
    }

    pub fn set_event_callback(&self, cb: UpdateEventCallback) {
        *self.on_event.lock().unwrap() = Some(cb);
    }

    pub fn progress(&self) -> Option<UpdateProgress> {
        self.progress.lock().unwrap().clone()
    }

    pub fn latest(&self) -> Option<UpdateCandidate> {
        self.latest.lock().unwrap().clone()
    }

    fn emit(&self, ev: Value) {
        if let Some(cb) = self.on_event.lock().unwrap().clone() {
            cb(ev);
        }
    }

    pub async fn check(&self, manual: bool, launch: bool, platform: &str, arch: &str, is_appimage: bool) -> CoreResult<Option<UpdateCandidate>> {
        if self.paths.managed {
            return Ok(None);
        }
        let res = self
            .client
            .get(&self.api_url)
            .header(USER_AGENT, UA)
            .header(ACCEPT, "application/vnd.github+json")
            .timeout(Duration::from_secs(15))
            .send()
            .await;

        let rel: Value = match res {
            Ok(r) if r.status().is_success() => match r.json().await {
                Ok(v) => v,
                Err(e) => {
                    if manual {
                        self.emit(json!({ "state": "error", "message": e.to_string() }));
                    }
                    return Err(CoreError::Http(e));
                }
            },
            Ok(r) => {
                let msg = format!("GitHub answered {}", r.status().as_u16());
                if manual {
                    self.emit(json!({ "state": "error", "message": msg }));
                }
                return Err(CoreError::upstream(msg));
            }
            Err(e) => {
                if manual {
                    self.emit(json!({ "state": "error", "message": e.to_string() }));
                }
                return Err(CoreError::Http(e));
            }
        };

        let ver = rel
            .get("tag_name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim_start_matches('v')
            .to_string();
        let assets: Vec<ReleaseAsset> = rel
            .get("assets")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let picked = pick_asset(platform, arch, is_appimage, &assets);

        if !is_newer(&ver, &self.current_version) || picked.is_none() {
            if manual {
                self.emit(json!({ "state": "none", "version": self.current_version }));
            }
            return Ok(None);
        }

        let cand = UpdateCandidate {
            version: ver.clone(),
            notes: rel
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            asset: picked.unwrap(),
        };
        *self.latest.lock().unwrap() = Some(cand.clone());
        self.emit(json!({
            "state": "available",
            "manual": manual,
            "launch": launch,
            "version": cand.version,
            "current": self.current_version,
            "sizeMB": cand.asset.size_mb,
            "notes": cand.notes,
        }));
        Ok(Some(cand))
    }

    pub async fn download_verified_update(&self) -> CoreResult<Option<(UpdateCandidate, PathBuf)>> {
        if self.paths.managed {
            return Ok(None);
        }
        let cand = self.latest.lock().unwrap().clone();
        let Some(cand) = cand else {
            return Ok(None);
        };
        {
            let mut busy = self.busy.lock().unwrap();
            if *busy {
                return Ok(None);
            }
            *busy = true;
        }

        let res = self.download_inner(&cand).await;
        *self.busy.lock().unwrap() = false;
        *self.progress.lock().unwrap() = None;
        match res {
            Ok(p) => Ok(Some((cand, p))),
            Err(e) => {
                self.emit(json!({ "state": "error", "message": e.to_string() }));
                Err(e)
            }
        }
    }

    async fn download_inner(&self, cand: &UpdateCandidate) -> CoreResult<PathBuf> {
        let base_dir = if cfg!(windows) {
            &self.paths.temp_dir
        } else {
            &self.paths.user_data
        };
        let dl_dir = base_dir.join("Soranix-update");
        fs::create_dir_all(&dl_dir)?;

        let safe_file: String = cand
            .asset
            .name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let file_path = dl_dir.join(safe_file);

        let expected = if let Some(ref s) = cand.asset.sha {
            s.clone()
        } else {
            let text = self
                .client
                .get(&cand.asset.sum_url)
                .header(USER_AGENT, UA)
                .timeout(Duration::from_secs(30))
                .send()
                .await?
                .error_for_status()?
                .text()
                .await?;
            let tok = text
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if tok.len() != 64 || !tok.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(CoreError::upstream("Invalid SHA-256 file in release"));
            }
            tok
        };

        let resp = self
            .client
            .get(&cand.asset.msi_url)
            .header(USER_AGENT, UA)
            .timeout(Duration::from_secs(600))
            .send()
            .await?
            .error_for_status()?;
        let total = resp.content_length().unwrap_or(0);
        let mut out = File::create(&file_path)?;
        let mut hasher = Sha256::new();
        let mut stream = resp.bytes_stream();
        let mut got = 0u64;
        let mut last_pct = -1i64;
        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            out.write_all(&bytes)?;
            hasher.update(&bytes);
            got += bytes.len() as u64;
            let pct = (got * 100).checked_div(total).unwrap_or(0).min(100) as i64;
            if pct != last_pct {
                last_pct = pct;
                *self.progress.lock().unwrap() = Some(UpdateProgress {
                    version: cand.version.clone(),
                    pct,
                });
                self.emit(json!({
                    "state": "downloading",
                    "pct": pct,
                    "version": cand.version,
                }));
            }
        }
        out.flush()?;
        drop(out);

        let actual = hex::encode(hasher.finalize());
        if actual != expected {
            let _ = fs::remove_file(&file_path);
            return Err(CoreError::upstream("Update checksum mismatch"));
        }
        self.emit(json!({
            "state": "installing",
            "version": cand.version,
        }));
        Ok(file_path)
    }
}

/// Keeps `Path` import used on all targets.
#[allow(dead_code)]
fn _is_file_helper(p: &Path) -> bool {
    p.is_file()
}
