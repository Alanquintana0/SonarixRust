use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use regex::Regex;
use reqwest::header::USER_AGENT;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::Semaphore;
use unicode_normalization::UnicodeNormalization;

use crate::error::{CoreError, CoreResult};
use crate::navidrome::{FileDownloadInfo, NavidromeClient};
use crate::plex::PlexClient;
use crate::storage::{write_private_file, AppPaths};

const DL_UA: &str = "Soranix-Downloads";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadSettings {
    pub folder: String,
    pub format: String,
    pub m3u: bool,
    pub original: bool,
}

impl DownloadSettings {
    pub fn default_for(paths: &AppPaths) -> Self {
        let folder = if paths.portable {
            paths.user_data.join("Downloads")
        } else {
            paths.music_dir.join("Soranix")
        };
        Self {
            folder: folder.to_string_lossy().to_string(),
            format: "m4a".to_string(),
            m3u: true,
            original: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct DownloadItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub sc: String,
    #[serde(default)]
    pub nd: String,
    #[serde(default)]
    pub px: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub album_artist: String,
    #[serde(default)]
    pub track: u32,
    #[serde(default)]
    pub dur: u64,
    #[serde(default)]
    pub cover: String,
    #[serde(default)]
    pub genre: String,
    #[serde(default)]
    pub year: String,
    #[serde(default)]
    pub original: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DownloadStartRequest {
    pub items: Vec<DownloadItem>,
    #[serde(default)]
    pub list: Vec<DownloadItem>,
    #[serde(default)]
    pub name: String,
}

pub type DlEventCallback = Arc<dyn Fn(Value) + Send + Sync>;
pub type ScCookieLookup = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Option<String>> + Send>> + Send + Sync>;

struct ActiveJob {
    cancelled: Arc<AtomicBool>,
    child_pids: Arc<Mutex<Vec<u32>>>,
    sc_dir: Mutex<Option<tempfile::TempDir>>,
}

pub struct DownloadManager {
    paths: AppPaths,
    client: reqwest::Client,
    settings: Mutex<DownloadSettings>,
    next_job: AtomicU64,
    jobs: Mutex<HashMap<u64, Arc<ActiveJob>>>,
    installing: tokio::sync::Mutex<()>,
    ffmpeg_cache: Mutex<Option<PathBuf>>,
    navidrome: Arc<NavidromeClient>,
    plex: Arc<PlexClient>,
    on_event: Mutex<Option<DlEventCallback>>,
    sc_oauth_lookup: Mutex<Option<ScCookieLookup>>,
}

impl DownloadManager {
    pub fn new(
        paths: AppPaths,
        client: reqwest::Client,
        navidrome: Arc<NavidromeClient>,
        plex: Arc<PlexClient>,
    ) -> Arc<Self> {
        let settings = load_settings(&paths);
        Arc::new(Self {
            paths,
            client,
            settings: Mutex::new(settings),
            next_job: AtomicU64::new(1),
            jobs: Mutex::new(HashMap::new()),
            installing: tokio::sync::Mutex::new(()),
            ffmpeg_cache: Mutex::new(None),
            navidrome,
            plex,
            on_event: Mutex::new(None),
            sc_oauth_lookup: Mutex::new(None),
        })
    }

    pub fn set_event_callback(&self, cb: DlEventCallback) {
        *self.on_event.lock().unwrap() = Some(cb);
    }

    pub fn set_sc_oauth_lookup(&self, lookup: ScCookieLookup) {
        *self.sc_oauth_lookup.lock().unwrap() = Some(lookup);
    }

    fn emit(&self, ev: Value) {
        if let Some(cb) = self.on_event.lock().unwrap().clone() {
            cb(ev);
        }
    }

    pub fn settings(&self) -> DownloadSettings {
        self.settings.lock().unwrap().clone()
    }

    pub fn set_settings(&self, patch: &Value) -> CoreResult<DownloadSettings> {
        let mut s = self.settings.lock().unwrap();
        if let Some(fmt) = patch.get("format").and_then(Value::as_str) {
            if matches!(fmt, "m4a" | "mp3") {
                s.format = fmt.to_string();
            }
        }
        if let Some(m3u) = patch.get("m3u").and_then(Value::as_bool) {
            s.m3u = m3u;
        }
        if let Some(orig) = patch.get("original").and_then(Value::as_bool) {
            s.original = orig;
        }
        save_settings(&self.paths, &s)?;
        Ok(s.clone())
    }

    pub fn set_folder(&self, folder: String) -> CoreResult<DownloadSettings> {
        let mut s = self.settings.lock().unwrap();
        s.folder = folder;
        save_settings(&self.paths, &s)?;
        Ok(s.clone())
    }

    pub fn is_under_folder(&self, candidate: &Path) -> bool {
        let root = PathBuf::from(&self.settings().folder);
        let r_norm = fs::canonicalize(&root).unwrap_or(root);
        let c_norm = fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf());
        c_norm == r_norm || c_norm.starts_with(&r_norm)
    }

    pub fn ytdlp_path(&self) -> PathBuf {
        let name = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
        self.paths.tools_dir.join(name)
    }

    pub fn own_ffmpeg_path(&self) -> PathBuf {
        let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
        self.paths.tools_dir.join(name)
    }

    pub fn find_ffmpeg(&self) -> Option<PathBuf> {
        if let Some(cached) = self.ffmpeg_cache.lock().unwrap().clone() {
            if cached.is_file() {
                return Some(cached);
            }
        }
        let own = self.own_ffmpeg_path();
        if verify_ffmpeg(&own) {
            *self.ffmpeg_cache.lock().unwrap() = Some(own.clone());
            return Some(own);
        }
        let mut candidates = vec![PathBuf::from("ffmpeg")];
        if cfg!(target_os = "macos") {
            candidates.push(PathBuf::from("/opt/homebrew/bin/ffmpeg"));
            candidates.push(PathBuf::from("/usr/local/bin/ffmpeg"));
        }
        for c in candidates {
            if verify_ffmpeg(&c) {
                *self.ffmpeg_cache.lock().unwrap() = Some(c.clone());
                return Some(c);
            }
        }
        None
    }

    pub fn ytdlp_version(&self) -> String {
        let p = self.ytdlp_path();
        if !p.is_file() {
            return String::new();
        }
        std::process::Command::new(&p)
            .arg("--version")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    }

    pub fn status(&self) -> Value {
        let s = self.settings();
        let yt = self.ytdlp_version();
        let ff = self.find_ffmpeg();
        let ff_own = ff.as_ref().is_some_and(|p| p == &self.own_ffmpeg_path());
        let need_yt: i32 = if !yt.is_empty() {
            0
        } else if cfg!(target_os = "macos") {
            40
        } else {
            23
        };
        let need_ff: i32 = if ff.is_some() {
            0
        } else if cfg!(target_os = "macos") {
            -1
        } else if cfg!(windows) {
            200
        } else {
            65
        };
        json!({
            "settings": s,
            "ytdlp": yt,
            "ffmpeg": ff.is_some(),
            "ffmpegOwn": ff_own,
            "need": {
                "ytdlp": need_yt,
                "ffmpeg": need_ff,
            }
        })
    }

    async fn fetch_checked(
        &self,
        base: &str,
        asset: &str,
        sums_name: &str,
        dest: &Path,
        label: &str,
    ) -> CoreResult<()> {
        let sums_url = format!("{base}/{sums_name}");
        let sums_text = self
            .client
            .get(&sums_url)
            .header(USER_AGENT, DL_UA)
            .timeout(Duration::from_secs(30))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?;

        let mut expected_hex = None;
        for line in sums_text.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 {
                let file_tok = parts.last().unwrap().trim_start_matches('*');
                if file_tok == asset && parts[0].len() == 64 && parts[0].bytes().all(|b| b.is_ascii_hexdigit()) {
                    expected_hex = Some(parts[0].to_ascii_lowercase());
                    break;
                }
            }
        }
        let expected = expected_hex
            .ok_or_else(|| CoreError::upstream(format!("Checksum not found for {asset}")))?;

        if let Some(p) = dest.parent() {
            fs::create_dir_all(p)?;
        }
        let tmp = dest.with_extension("new");
        let resp = self
            .client
            .get(format!("{base}/{asset}"))
            .header(USER_AGENT, DL_UA)
            .timeout(Duration::from_secs(600))
            .send()
            .await?
            .error_for_status()?;
        let total = resp.content_length().unwrap_or(0);
        let mut out = File::create(&tmp)?;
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
                self.emit(json!({
                    "type": "tool",
                    "name": label,
                    "pct": pct,
                    "mb": (got as f64 / 1_048_576.0).round(),
                }));
            }
        }
        out.flush()?;
        drop(out);

        let actual = hex::encode(hasher.finalize());
        if actual != expected {
            let _ = fs::remove_file(&tmp);
            return Err(CoreError::upstream(format!(
                "SHA-256 mismatch while downloading {label}"
            )));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755));
        }
        fs::rename(&tmp, dest)?;
        Ok(())
    }

    pub async fn install(&self, force: &str) -> CoreResult<Value> {
        let _guard = self.installing.lock().await;
        fs::create_dir_all(&self.paths.tools_dir)?;

        if force == "ytdlp" || !self.ytdlp_path().is_file() {
            let asset = if cfg!(windows) {
                "yt-dlp.exe"
            } else if cfg!(target_os = "macos") {
                "yt-dlp_macos"
            } else {
                "yt-dlp_linux"
            };
            self.fetch_checked(
                "https://github.com/yt-dlp/yt-dlp/releases/latest/download",
                asset,
                "SHA2-256SUMS",
                &self.ytdlp_path(),
                "yt-dlp",
            )
            .await?;
        }

        if self.find_ffmpeg().is_none() {
            if cfg!(target_os = "macos") {
                return Err(CoreError::validation(
                    "Install ffmpeg with Homebrew (`brew install ffmpeg`) and retry.",
                ));
            }
            let asset = if cfg!(windows) {
                "ffmpeg-master-latest-win64-gpl.zip"
            } else {
                "ffmpeg-master-latest-linux64-gpl.tar.xz"
            };
            let arc_path = self.paths.tools_dir.join(asset);
            self.fetch_checked(
                "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest",
                asset,
                "checksums.sha256",
                &arc_path,
                "ffmpeg",
            )
            .await?;
            self.emit(json!({
                "type": "tool",
                "name": "ffmpeg",
                "pct": 100,
                "unpack": true,
            }));

            let tmp_dir = self
                .paths
                .tools_dir
                .join(format!("ff-{}", std::process::id()));
            fs::create_dir_all(&tmp_dir)?;
            let tar_bin = if cfg!(windows) {
                "C:\\Windows\\System32\\tar.exe"
            } else {
                "tar"
            };
            let mut cmd = std::process::Command::new(tar_bin);
            if cfg!(windows) {
                cmd.arg("-xf").arg(&arc_path).arg("-C").arg(&tmp_dir);
            } else {
                cmd.arg("-xJf").arg(&arc_path).arg("-C").arg(&tmp_dir);
            }
            let status = cmd.status()?;
            let _ = fs::remove_file(&arc_path);
            if !status.success() {
                let _ = fs::remove_dir_all(&tmp_dir);
                return Err(CoreError::internal("Failed to unpack ffmpeg archive"));
            }

            let stem = asset
                .strip_suffix(".zip")
                .or_else(|| asset.strip_suffix(".tar.xz"))
                .unwrap_or(asset);
            let exe_name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
            let extracted = tmp_dir.join(stem).join("bin").join(exe_name);
            let dest = self.own_ffmpeg_path();
            fs::copy(&extracted, &dest)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(0o755));
            }
            let _ = fs::remove_dir_all(&tmp_dir);
            *self.ffmpeg_cache.lock().unwrap() = Some(dest);
        }

        Ok(self.status())
    }

    pub fn start_job(self: &Arc<Self>, req: DownloadStartRequest) -> CoreResult<Value> {
        if req.items.is_empty() || req.items.len() > 5000 {
            return Err(CoreError::validation("Choose between 1 and 5000 songs."));
        }
        let yt_re = Regex::new(r"^[\w-]{11}$").unwrap();
        let sc_re = Regex::new(r"^https://soundcloud\.com/[\w%.~-]+/[\w%.~-]+(/s-[\w-]+)?$").unwrap();
        let srv_re = Regex::new(r"^[\w-]{1,64}$").unwrap();

        let mut only_srv = true;
        for it in &req.items {
            let valid = if !it.nd.is_empty() {
                srv_re.is_match(&it.nd)
            } else if !it.px.is_empty() {
                srv_re.is_match(&it.px)
            } else {
                only_srv = false;
                if !it.sc.is_empty() {
                    sc_re.is_match(&it.sc)
                } else {
                    yt_re.is_match(&it.id)
                }
            };
            if !valid {
                return Err(CoreError::validation("Invalid song item in download list"));
            }
        }

        if !only_srv && (!self.ytdlp_path().is_file() || self.find_ffmpeg().is_none()) {
            return Err(CoreError::validation(
                "yt-dlp and ffmpeg are not ready yet",
            ));
        }

        let settings = self.settings();
        let base_dir = PathBuf::from(&settings.folder);
        let sub_name = safe_name(&req.name);
        let dir = if sub_name.is_empty() {
            base_dir
        } else {
            base_dir.join(&sub_name)
        };
        fs::create_dir_all(&dir)?;

        let job_id = self.next_job.fetch_add(1, Ordering::Relaxed);
        let active = Arc::new(ActiveJob {
            cancelled: Arc::new(AtomicBool::new(false)),
            child_pids: Arc::new(Mutex::new(Vec::new())),
            sc_dir: Mutex::new(None),
        });
        self.jobs.lock().unwrap().insert(job_id, Arc::clone(&active));

        let mgr = Arc::clone(self);
        let dir_ret = dir.to_string_lossy().to_string();
        tokio::spawn(async move {
            mgr.run_job(job_id, active, req, settings, dir).await;
        });

        Ok(json!({ "job": job_id, "dir": dir_ret }))
    }

    pub fn cancel_job(&self, job_id: u64) -> bool {
        let Some(job) = self.jobs.lock().unwrap().get(&job_id).cloned() else {
            return false;
        };
        job.cancelled.store(true, Ordering::SeqCst);
        let pids = job.child_pids.lock().unwrap().clone();
        for pid in pids {
            kill_pid(pid);
        }
        true
    }

    pub fn shutdown_all(&self) {
        let jobs: Vec<Arc<ActiveJob>> = self.jobs.lock().unwrap().values().cloned().collect();
        for j in jobs {
            j.cancelled.store(true, Ordering::SeqCst);
            for pid in j.child_pids.lock().unwrap().clone() {
                kill_pid(pid);
            }
            drop(j.sc_dir.lock().unwrap().take());
        }
    }

    async fn run_job(
        self: Arc<Self>,
        job_id: u64,
        job: Arc<ActiveJob>,
        req: DownloadStartRequest,
        settings: DownloadSettings,
        dir: PathBuf,
    ) {
        let sc_cookie_file = if settings.original && req.items.iter().any(|i| !i.sc.is_empty()) {
            self.prepare_sc_cookies(&job).await
        } else {
            None
        };

        let sem = Arc::new(Semaphore::new(2));
        let mut handles = Vec::new();
        let files_map: Arc<Mutex<HashMap<usize, PathBuf>>> = Arc::new(Mutex::new(HashMap::new()));

        for (idx, it) in req.items.iter().cloned().enumerate() {
            let permit = Arc::clone(&sem);
            let mgr = Arc::clone(&self);
            let job_ref = Arc::clone(&job);
            let dir_ref = dir.clone();
            let set_ref = settings.clone();
            let cookie_ref = sc_cookie_file.clone();
            let fmap = Arc::clone(&files_map);

            handles.push(tokio::spawn(async move {
                let _p = permit.acquire().await.ok();
                if job_ref.cancelled.load(Ordering::SeqCst) {
                    mgr.emit(json!({
                        "type": "song",
                        "job": job_id,
                        "i": idx,
                        "state": "cancelled",
                    }));
                    return;
                }
                match mgr
                    .download_one(job_id, idx, &job_ref, &it, &set_ref, &dir_ref, cookie_ref.as_deref())
                    .await
                {
                    Ok(Some(out_path)) => {
                        fmap.lock().unwrap().insert(idx, out_path);
                    }
                    Ok(None) => {}
                    Err(CoreError::Cancelled) => {
                        mgr.emit(json!({
                            "type": "song",
                            "job": job_id,
                            "i": idx,
                            "state": "cancelled",
                        }));
                    }
                    Err(e) => {
                        mgr.emit(json!({
                            "type": "song",
                            "job": job_id,
                            "i": idx,
                            "state": "error",
                            "error": e.to_string(),
                        }));
                    }
                }
            }));
        }

        for h in handles {
            let _ = h.await;
        }

        let cancelled = job.cancelled.load(Ordering::SeqCst);
        let mut m3u_path = String::new();
        if settings.m3u && !req.name.is_empty() && !cancelled {
            let map = files_map.lock().unwrap().clone();
            if let Some(p) = write_m3u8(&dir, &req.name, &req.items, &req.list, &map) {
                m3u_path = p.to_string_lossy().to_string();
            }
        }

        drop(job.sc_dir.lock().unwrap().take());
        self.jobs.lock().unwrap().remove(&job_id);
        self.emit(json!({
            "type": "end",
            "job": job_id,
            "cancelled": cancelled,
            "dir": dir.to_string_lossy().to_string(),
            "m3u": m3u_path,
        }));
    }

    async fn prepare_sc_cookies(&self, job: &Arc<ActiveJob>) -> Option<PathBuf> {
        let lookup = self.sc_oauth_lookup.lock().unwrap().clone()?;
        let tok = lookup().await?;
        let tok_re = Regex::new(r"^[\w.\-~+/=]+$").unwrap();
        if !tok_re.is_match(&tok) {
            return None;
        }
        let mut builder = tempfile::Builder::new();
        builder.prefix("soranix-sc-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let dir = builder.tempdir_in(&self.paths.temp_dir).ok()?;
        let cookie_file = dir.path().join("cookies.txt");
        let content = format!(
            "# Netscape HTTP Cookie File\n.soundcloud.com\tTRUE\t/\tTRUE\t0\toauth_token\t{tok}\n"
        );
        write_private_file(&cookie_file, content.as_bytes()).ok()?;
        *job.sc_dir.lock().unwrap() = Some(dir);
        Some(cookie_file)
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_one(
        &self,
        job_id: u64,
        idx: usize,
        job: &Arc<ActiveJob>,
        it: &DownloadItem,
        settings: &DownloadSettings,
        dir: &Path,
        cookie_file: Option<&Path>,
    ) -> CoreResult<Option<PathBuf>> {
        let base = base_of(it);
        if !it.nd.is_empty() || !it.px.is_empty() {
            let info: FileDownloadInfo = if !it.px.is_empty() {
                self.plex.file_for(&it.px).await?
            } else {
                self.navidrome.file_for(&it.nd).await?
            };
            let suffix = if info.suffix.is_empty() {
                "mp3".to_string()
            } else {
                info.suffix
            };
            let dest = dir.join(format!("{base}.{suffix}"));
            if dest.is_file() {
                self.emit(json!({
                    "type": "song",
                    "job": job_id,
                    "i": idx,
                    "state": "exists",
                    "file": dest.to_string_lossy().to_string(),
                }));
                return Ok(Some(dest));
            }
            let part = dir.join(format!("{base}.{suffix}.part"));
            self.emit(json!({
                "type": "song",
                "job": job_id,
                "i": idx,
                "state": "downloading",
                "pct": 0,
            }));
            let resp = self
                .client
                .get(&info.url)
                .timeout(Duration::from_secs(1800))
                .send()
                .await?
                .error_for_status()?;
            let total = resp.content_length().unwrap_or(info.size);
            let mut fh = File::create(&part)?;
            let mut stream = resp.bytes_stream();
            let mut got = 0u64;
            let mut last_pct = -1i64;
            while let Some(chunk) = stream.next().await {
                if job.cancelled.load(Ordering::SeqCst) {
                    drop(fh);
                    let _ = fs::remove_file(&part);
                    return Err(CoreError::Cancelled);
                }
                let bytes = chunk?;
                fh.write_all(&bytes)?;
                got += bytes.len() as u64;
                if let Some(pct) = (got * 100).checked_div(total).map(|p| p.min(100) as i64) {
                    if pct != last_pct {
                        last_pct = pct;
                        self.emit(json!({
                            "type": "song",
                            "job": job_id,
                            "i": idx,
                            "state": "downloading",
                            "pct": pct,
                        }));
                    }
                }
            }
            fh.flush()?;
            drop(fh);
            fs::rename(&part, &dest)?;
            self.emit(json!({
                "type": "song",
                "job": job_id,
                "i": idx,
                "state": "done",
                "file": dest.to_string_lossy().to_string(),
            }));
            return Ok(Some(dest));
        }

        let out_ext = if settings.format == "mp3" { "mp3" } else { "m4a" };
        let check_exts: Vec<&str> = if !it.sc.is_empty() && settings.original {
            vec![
                out_ext, "flac", "wav", "aiff", "aif", "mp3", "m4a", "ogg", "opus",
            ]
        } else {
            vec![out_ext]
        };
        for ext in check_exts {
            let cand = dir.join(format!("{base}.{ext}"));
            if cand.is_file() {
                self.emit(json!({
                    "type": "song",
                    "job": job_id,
                    "i": idx,
                    "state": "exists",
                    "file": cand.to_string_lossy().to_string(),
                }));
                return Ok(Some(cand));
            }
        }

        let tmp_dir = dir.join(format!(".sx-{job_id}-{idx}"));
        fs::create_dir_all(&tmp_dir)?;
        let res = self
            .download_ytdlp_one(job_id, idx, job, it, settings, dir, &tmp_dir, cookie_file)
            .await;
        let _ = fs::remove_dir_all(&tmp_dir);
        res
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_ytdlp_one(
        &self,
        job_id: u64,
        idx: usize,
        job: &Arc<ActiveJob>,
        it: &DownloadItem,
        settings: &DownloadSettings,
        dir: &Path,
        tmp_dir: &Path,
        cookie_file: Option<&Path>,
    ) -> CoreResult<Option<PathBuf>> {
        let out_ext = if settings.format == "mp3" { "mp3" } else { "m4a" };
        let target_url = if !it.sc.is_empty() {
            it.sc.clone()
        } else {
            format!("https://music.youtube.com/watch?v={}", it.id)
        };
        let fmt_sel = if !it.sc.is_empty() {
            format!(
                "{}bestaudio[ext=m4a]/bestaudio[ext=mp3]/bestaudio",
                if settings.original { "download/" } else { "" }
            )
        } else if out_ext == "m4a" {
            "bestaudio[ext=m4a]/bestaudio".to_string()
        } else {
            "bestaudio".to_string()
        };

        let mut attempts = 0;
        let meta = loop {
            attempts += 1;
            self.emit(json!({
                "type": "song",
                "job": job_id,
                "i": idx,
                "state": "downloading",
                "pct": 0,
            }));
            match self
                .run_ytdlp(job_id, idx, job, &target_url, &fmt_sel, tmp_dir, cookie_file)
                .await
            {
                Ok(m) => break m,
                Err(e)
                    if attempts == 1
                        && !it.sc.is_empty()
                        && (e.to_string().contains("429")
                            || e.to_string().to_ascii_lowercase().contains("too many requests")) =>
                {
                    self.emit(json!({
                        "type": "song",
                        "job": job_id,
                        "i": idx,
                        "state": "waiting",
                        "note": "SoundCloud asked to slow down",
                    }));
                    for _ in 0..30 {
                        if job.cancelled.load(Ordering::SeqCst) {
                            return Err(CoreError::Cancelled);
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                }
                Err(e) => return Err(e),
            }
        };

        let src_path = PathBuf::from(
            meta.get("filepath")
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
        if !src_path.is_file() {
            return Err(CoreError::upstream("yt-dlp did not produce an audio file"));
        }

        let fmt_id = meta.get("format_id").and_then(Value::as_str).unwrap_or("");
        let fmt_note = meta.get("format_note").and_then(Value::as_str).unwrap_or("");
        if Regex::new(r"(?i)preview")
            .unwrap()
            .is_match(&format!("{fmt_id} {fmt_note}"))
        {
            return Err(CoreError::auth("Go+ preview only - skipped"));
        }

        let src_ext = meta
            .get("ext")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_original = fmt_id == "download";
        let base = base_of(it);
        let taggable_orig = matches!(src_ext.as_str(), "mp3" | "m4a" | "flac");
        if is_original && !taggable_orig {
            let final_ext = if src_ext.is_empty() { "bin" } else { &src_ext };
            let dest = dir.join(format!("{base}.{final_ext}"));
            fs::copy(&src_path, &dest)?;
            self.emit(json!({
                "type": "song",
                "job": job_id,
                "i": idx,
                "state": "done",
                "file": dest.to_string_lossy().to_string(),
            }));
            return Ok(Some(dest));
        }

        let final_ext = if is_original && taggable_orig {
            src_ext.as_str()
        } else {
            out_ext
        };
        let dest = dir.join(format!("{base}.{final_ext}"));

        self.emit(json!({
            "type": "song",
            "job": job_id,
            "i": idx,
            "state": "tagging",
        }));

        let cover_path = self.fetch_cover(it, tmp_dir).await;
        let ffmpeg = self
            .find_ffmpeg()
            .ok_or_else(|| CoreError::internal("ffmpeg missing"))?;

        let mut args: Vec<String> = vec![
            "-y".into(),
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-i".into(),
            src_path.to_string_lossy().to_string(),
        ];
        if let Some(ref cov) = cover_path {
            args.push("-i".into());
            args.push(cov.to_string_lossy().to_string());
        }
        args.push("-map".into());
        args.push("0:a:0".into());
        if cover_path.is_some() {
            args.extend([
                "-map".into(),
                "1:v:0".into(),
                "-vf".into(),
                "crop=min(iw\\,ih):min(iw\\,ih),scale=600:600".into(),
                "-c:v".into(),
                "mjpeg".into(),
                "-q:v".into(),
                "3".into(),
                "-disposition:v:0".into(),
                "attached_pic".into(),
            ]);
        }

        if src_ext == final_ext || (final_ext == "m4a" && src_ext == "mp4") {
            args.extend(["-c:a".into(), "copy".into()]);
        } else if final_ext == "mp3" {
            args.extend(["-c:a".into(), "libmp3lame".into(), "-q:a".into(), "0".into()]);
        } else if final_ext == "flac" {
            args.extend(["-c:a".into(), "flac".into()]);
        } else {
            args.extend(["-c:a".into(), "aac".into(), "-b:a".into(), "256k".into()]);
        }

        if final_ext == "mp3" {
            args.extend(["-id3v2_version".into(), "3".into()]);
        } else if final_ext == "m4a" {
            args.extend(["-movflags".into(), "+faststart".into()]);
        }

        let year = if Regex::new(r"^\d{4}$").unwrap().is_match(&it.year) {
            it.year.clone()
        } else {
            meta.get("upload_date")
                .and_then(Value::as_str)
                .map(|d| d.chars().take(4).collect())
                .unwrap_or_default()
        };
        let genre = if !it.genre.is_empty() {
            it.genre.clone()
        } else {
            meta.get("genre")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let comment = if !it.sc.is_empty() {
            it.sc.clone()
        } else {
            format!("https://music.youtube.com/watch?v={}", it.id)
        };

        let meta_pairs: [(&str, String); 8] = [
            ("title", clean_str(&it.title, 500)),
            ("artist", clean_str(&it.artist, 500)),
            ("album_artist", clean_str(&it.album_artist, 500)),
            ("album", clean_str(&it.album, 500)),
            (
                "track",
                if it.track > 0 {
                    it.track.to_string()
                } else {
                    String::new()
                },
            ),
            ("genre", clean_str(&genre, 500)),
            ("date", year),
            ("comment", comment),
        ];
        for (k, v) in meta_pairs {
            if !v.is_empty() {
                args.push("-metadata".into());
                args.push(format!("{k}={v}"));
            }
        }
        let tmp_out = tmp_dir.join(format!("out.{final_ext}"));
        args.push(tmp_out.to_string_lossy().to_string());

        let mut cmd = Command::new(&ffmpeg);
        cmd.args(&args).stdout(Stdio::null()).stderr(Stdio::piped());
        #[cfg(windows)]
        {
            cmd.creation_flags(0x0800_0000);
        }
        let out = cmd.output().await?;
        if job.cancelled.load(Ordering::SeqCst) {
            return Err(CoreError::Cancelled);
        }
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(CoreError::upstream(if err.is_empty() {
                "ffmpeg failed".to_string()
            } else {
                err
            }));
        }
        fs::rename(&tmp_out, &dest)?;
        self.emit(json!({
            "type": "song",
            "job": job_id,
            "i": idx,
            "state": "done",
            "file": dest.to_string_lossy().to_string(),
        }));
        Ok(Some(dest))
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_ytdlp(
        &self,
        job_id: u64,
        idx: usize,
        job: &Arc<ActiveJob>,
        url: &str,
        fmt_sel: &str,
        tmp_dir: &Path,
        cookie_file: Option<&Path>,
    ) -> CoreResult<Value> {
        let mut args = vec![
            "--ignore-config".to_string(),
            "--no-playlist".to_string(),
            "--no-warnings".to_string(),
            "--no-mtime".to_string(),
            "--no-part".to_string(),
            "-f".to_string(),
            fmt_sel.to_string(),
            "-o".to_string(),
            tmp_dir.join("raw.%(ext)s").to_string_lossy().to_string(),
            "--newline".to_string(),
            "--progress-template".to_string(),
            "SXP %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s".to_string(),
            "--print".to_string(),
            "after_move:SXJ {\"filepath\":%(filepath)j,\"format_id\":%(format_id)j,\"format_note\":%(format_note)j,\"abr\":%(abr)j,\"ext\":%(ext)j,\"genre\":%(genre)j,\"upload_date\":%(upload_date)j}".to_string(),
        ];
        if let Some(cf) = cookie_file {
            args.push("--cookies".to_string());
            args.push(cf.to_string_lossy().to_string());
        }
        args.push(url.to_string());

        let mut cmd = Command::new(self.ytdlp_path());
        cmd.args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            cmd.creation_flags(0x0800_0000);
        }

        let mut child = cmd.spawn()?;
        let pid = child.id();
        if let Some(p) = pid {
            job.child_pids.lock().unwrap().push(p);
        }

        let stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();

        let err_buf = Arc::new(Mutex::new(String::new()));
        let err_clone = Arc::clone(&err_buf);
        let stderr_task = tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(ln)) = lines.next_line().await {
                let mut g = err_clone.lock().unwrap();
                if g.len() < 2000 {
                    g.push_str(&ln);
                    g.push('\n');
                }
            }
        });

        let mut meta_json = None;
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(ln)) = lines.next_line().await {
            if let Some(rest) = ln.strip_prefix("SXP ") {
                let parts: Vec<&str> = rest.split_whitespace().collect();
                let dl: f64 = parts.first().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let tot: f64 = parts
                    .get(1)
                    .and_then(|s| s.parse().ok())
                    .or_else(|| parts.get(2).and_then(|s| s.parse().ok()))
                    .unwrap_or(0.0);
                if tot > 0.0 {
                    let pct = ((dl * 100.0) / tot).clamp(0.0, 100.0).round() as i64;
                    self.emit(json!({
                        "type": "song",
                        "job": job_id,
                        "i": idx,
                        "state": "downloading",
                        "pct": pct,
                    }));
                }
            } else if let Some(rest) = ln.strip_prefix("SXJ ") {
                if let Ok(v) = serde_json::from_str::<Value>(rest) {
                    meta_json = Some(v);
                }
            }
        }

        let status = child.wait().await?;
        let _ = stderr_task.await;
        if let Some(p) = pid {
            job.child_pids.lock().unwrap().retain(|&x| x != p);
        }
        if job.cancelled.load(Ordering::SeqCst) {
            return Err(CoreError::Cancelled);
        }
        if !status.success() {
            let err = err_buf.lock().unwrap().trim().to_string();
            return Err(CoreError::upstream(if err.is_empty() {
                "yt-dlp failed".to_string()
            } else {
                err
            }));
        }
        meta_json.ok_or_else(|| CoreError::upstream("yt-dlp did not print metadata"))
    }

    async fn fetch_cover(&self, it: &DownloadItem, tmp_dir: &Path) -> Option<PathBuf> {
        let mut urls = Vec::new();
        if it.cover.starts_with("https://") {
            urls.push(it.cover.clone());
            if it.cover.contains("-original.") {
                urls.push(it.cover.replace("-original.", "-t500x500."));
            }
        }
        if !it.id.is_empty() && it.sc.is_empty() {
            urls.push(format!("https://i.ytimg.com/vi/{}/maxresdefault.jpg", it.id));
            urls.push(format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", it.id));
        }

        for u in urls {
            let Ok(resp) = self
                .client
                .get(&u)
                .timeout(Duration::from_secs(15))
                .send()
                .await
            else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let is_img = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|ct| ct.starts_with("image/"));
            if !is_img {
                continue;
            }
            let Ok(bytes) = resp.bytes().await else {
                continue;
            };
            if bytes.len() >= 500 && bytes.len() <= 15 * 1024 * 1024 {
                let p = tmp_dir.join("cover.img");
                if fs::write(&p, &bytes).is_ok() {
                    return Some(p);
                }
            }
        }
        None
    }
}

fn verify_ffmpeg(path: &Path) -> bool {
    std::process::Command::new(path)
        .args(["-hide_banner", "-version"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| {
            String::from_utf8_lossy(&o.stdout)
                .to_ascii_lowercase()
                .contains("ffmpeg version")
        })
}

fn load_settings(paths: &AppPaths) -> DownloadSettings {
    let mut def = DownloadSettings::default_for(paths);
    if let Ok(raw) = fs::read_to_string(paths.user_data.join("downloads.json")) {
        if let Ok(saved) = serde_json::from_str::<DownloadSettings>(&raw) {
            if !saved.folder.trim().is_empty() {
                def.folder = saved.folder;
            }
            if matches!(saved.format.as_str(), "m4a" | "mp3") {
                def.format = saved.format;
            }
            def.m3u = saved.m3u;
            def.original = saved.original;
        }
    }
    def
}

fn save_settings(paths: &AppPaths, s: &DownloadSettings) -> CoreResult<()> {
    write_private_file(
        &paths.user_data.join("downloads.json"),
        serde_json::to_string_pretty(s)?.as_bytes(),
    )
}

pub fn safe_name(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let ws = Regex::new(r"\s+").unwrap();
    s = ws.replace_all(&s, " ").trim().to_string();
    s = s.trim_end_matches(['.', ' ']).to_string();
    if s.chars().count() > 150 {
        s = s.chars().take(150).collect();
    }
    let reserved = Regex::new(r"(?i)^(con|prn|aux|nul|com\d|lpt\d)$").unwrap();
    if reserved.is_match(&s) {
        s = format!("_{s}");
    }
    s
}

fn clean_str(raw: &str, max: usize) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

fn base_of(it: &DownloadItem) -> String {
    let artist = clean_str(&it.artist, 300);
    let title = clean_str(&it.title, 300);
    let a = if artist.is_empty() {
        "Unknown artist"
    } else {
        &artist
    };
    let t = if title.is_empty() {
        if !it.id.is_empty() {
            &it.id
        } else {
            "Untitled"
        }
    } else {
        &title
    };
    safe_name(&format!("{a} - {t}"))
}

fn same_name(a: &str, b: &str) -> bool {
    let na: String = a.nfc().flat_map(|c| c.to_lowercase()).collect();
    let nb: String = b.nfc().flat_map(|c| c.to_lowercase()).collect();
    na == nb
}

fn write_m3u8(
    dir: &Path,
    name: &str,
    items: &[DownloadItem],
    list: &[DownloadItem],
    files: &HashMap<usize, PathBuf>,
) -> Option<PathBuf> {
    let audio_prio = ["flac", "wav", "aiff", "aif", "m4a", "mp3", "ogg", "opus"];
    let not_songs = ["m3u8", "m3u", "jpg", "jpeg", "png", "lrc", "part"];
    let mut disk_files: HashMap<String, (usize, String)> = HashMap::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            if !e.path().is_file() {
                continue;
            }
            let fname = e.file_name().to_string_lossy().to_string();
            let Some((stem, ext)) = fname.rsplit_once('.') else {
                continue;
            };
            let ext_l = ext.to_ascii_lowercase();
            if not_songs.contains(&ext_l.as_str()) {
                continue;
            }
            let prio = audio_prio
                .iter()
                .position(|&x| x == ext_l)
                .unwrap_or(audio_prio.len());
            let key: String = stem.nfc().flat_map(|c| c.to_lowercase()).collect();
            let replace = disk_files
                .get(&key)
                .is_none_or(|(old_p, _)| prio < *old_p);
            if replace {
                disk_files.insert(key, (prio, fname));
            }
        }
    }

    let order = if list.is_empty() { items } else { list };
    let mut lines = vec!["#EXTM3U".to_string()];
    let mut used = HashSet::new();

    for it in order {
        let base = base_of(it);
        let key: String = base.nfc().flat_map(|c| c.to_lowercase()).collect();
        let fname = disk_files
            .get(&key)
            .map(|(_, f)| f.clone())
            .or_else(|| {
                items.iter().enumerate().find_map(|(i, x)| {
                    if same_name(&base_of(x), &base) {
                        files
                            .get(&i)
                            .and_then(|p| p.file_name())
                            .map(|f| f.to_string_lossy().to_string())
                    } else {
                        None
                    }
                })
            });
        if let Some(f) = fname {
            if used.insert(f.clone()) {
                let sec = if it.dur > 0 {
                    (it.dur as f64 / 1000.0).round() as i64
                } else {
                    -1
                };
                let label = format!(
                    "{} - {}",
                    clean_str(&it.artist, 300),
                    clean_str(&it.title, 300)
                );
                lines.push(format!("#EXTINF:{sec},{label}"));
                lines.push(f);
            }
        }
    }

    if lines.len() <= 1 {
        return None;
    }
    let m3u_name = safe_name(name);
    if m3u_name.is_empty() {
        return None;
    }
    let out_path = dir.join(format!("{m3u_name}.m3u8"));
    fs::write(&out_path, format!("{}\n", lines.join("\n"))).ok()?;
    Some(out_path)
}

fn kill_pid(pid: u32) {
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status();
    }
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .status();
    }
}
