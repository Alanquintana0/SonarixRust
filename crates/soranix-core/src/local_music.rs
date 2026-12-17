use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use walkdir::WalkDir;

use crate::error::{CoreError, CoreResult};
use crate::local_tags::{is_supported_or_known_ext, read_tags, AudioTags, TAGS_V};
use crate::storage::{write_private_file, AppPaths};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedEntry {
    pub id: u64,
    #[serde(flatten)]
    pub tags: AudioTags,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LocalMusicStore {
    pub folders: Vec<String>,
    pub files: Vec<String>,
    #[serde(default = "default_next_id")]
    pub next_id: u64,
    #[serde(default)]
    pub cache: HashMap<String, CachedEntry>,
}

fn default_next_id() -> u64 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalTrackRow {
    pub id: u64,
    pub path: String,
    pub dir: String,
    pub file: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub disc: u32,
    pub comp: bool,
    pub track: u32,
    pub year: u32,
    pub dur: u64,
    pub kbps: u32,
    pub khz: u32,
    pub fmt: String,
    pub playable: bool,
    pub has_cover: bool,
    pub has_lyrics: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalListResult {
    pub folders: Vec<String>,
    pub tracks: Vec<LocalTrackRow>,
    pub dl_folder: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picked: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalLyricsResponse {
    pub source: String,
    pub text: String,
}

pub type LfEventCallback = Arc<dyn Fn(Value) + Send + Sync>;

struct Inner {
    store: LocalMusicStore,
    by_id: HashMap<String, String>,
    started: bool,
    dirty: bool,
    watchers: Vec<RecommendedWatcher>,
}

pub struct LocalMusicManager {
    paths: AppPaths,
    inner: Mutex<Inner>,
    on_event: Mutex<Option<LfEventCallback>>,
}

impl LocalMusicManager {
    pub fn new(paths: AppPaths) -> Arc<Self> {
        let store = load_store(&paths.user_data.join("local-music.json"));
        let mut by_id = HashMap::new();
        for (fp, c) in &store.cache {
            by_id.insert(c.id.to_string(), fp.clone());
        }
        Arc::new(Self {
            paths,
            inner: Mutex::new(Inner {
                store,
                by_id,
                started: false,
                dirty: false,
                watchers: Vec::new(),
            }),
            on_event: Mutex::new(None),
        })
    }

    pub fn set_event_callback(&self, cb: LfEventCallback) {
        *self.on_event.lock().unwrap() = Some(cb);
    }

    pub fn dl_folder(&self) -> String {
        let dl_json = self.paths.user_data.join("downloads.json");
        if let Ok(raw) = fs::read_to_string(&dl_json) {
            if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                if let Some(folder) = val.get("folder").and_then(Value::as_str) {
                    if !folder.trim().is_empty() {
                        return folder.to_string();
                    }
                }
            }
        }
        if self.paths.portable {
            self.paths
                .user_data
                .join("Downloads")
                .to_string_lossy()
                .to_string()
        } else {
            self.paths
                .music_dir
                .join("Soranix Downloads")
                .to_string_lossy()
                .to_string()
        }
    }

    pub fn path_for_id(&self, id: &str) -> Option<String> {
        self.inner.lock().unwrap().by_id.get(id).cloned()
    }

    pub fn start(self: &Arc<Self>) {
        let mut need_watch = false;
        {
            let mut g = self.inner.lock().unwrap();
            if !g.started {
                g.started = true;
                need_watch = true;
            }
        }
        if need_watch {
            self.sync_watchers();
        }
    }

    pub fn scan_all(self: &Arc<Self>, force: bool) -> Vec<LocalTrackRow> {
        let (folders, files) = {
            let g = self.inner.lock().unwrap();
            (g.store.folders.clone(), g.store.files.clone())
        };

        let mut seen_paths = Vec::new();
        let mut seen_set = HashSet::new();

        for dir in &folders {
            let p = Path::new(dir);
            if !p.is_dir() {
                continue;
            }
            for entry in WalkDir::new(p)
                .into_iter()
                .filter_entry(|e| !is_dot_entry(e.path(), p))
                .flatten()
            {
                if entry.file_type().is_file() {
                    if let Some(ext) = entry.path().extension() {
                        let dot_ext = format!(".{}", ext.to_string_lossy());
                        if is_supported_or_known_ext(&dot_ext) {
                            let resolved = normalize_path(entry.path());
                            if seen_set.insert(resolved.clone()) {
                                seen_paths.push(resolved);
                            }
                        }
                    }
                }
            }
        }

        let mut live_files = Vec::new();
        for f in files {
            let p = Path::new(&f);
            if p.is_file() {
                let resolved = normalize_path(p);
                live_files.push(resolved.clone());
                if seen_set.insert(resolved.clone()) {
                    seen_paths.push(resolved);
                }
            }
        }

        let existing_cache = {
            let mut g = self.inner.lock().unwrap();
            g.store.files = live_files;
            g.store.cache.clone()
        };

        let mut new_cache = HashMap::new();
        let mut next_id = { self.inner.lock().unwrap().store.next_id.max(1) };
        let mut rows = Vec::with_capacity(seen_paths.len());
        let mut by_id = HashMap::with_capacity(seen_paths.len());
        let mut changed = false;

        for fp in &seen_paths {
            let path = Path::new(fp);
            let Ok(meta) = fs::metadata(path) else {
                continue;
            };
            let size = meta.len();
            let mtime_ms = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs_f64() * 1000.0)
                .unwrap_or(0.0);

            let cached = existing_cache.get(fp);
            let entry = if !force
                && cached.is_some_and(|c| {
                    c.tags.v == TAGS_V
                        && (c.tags.mtime_ms - mtime_ms).abs() < 1.0
                        && c.tags.size == size
                }) {
                cached.unwrap().clone()
            } else {
                changed = true;
                let id = cached.map(|c| c.id).unwrap_or_else(|| {
                    let v = next_id;
                    next_id += 1;
                    v
                });
                let Ok(tags) = read_tags(path, false) else {
                    continue;
                };
                CachedEntry { id, tags }
            };

            by_id.insert(entry.id.to_string(), fp.clone());
            rows.push(public_row(fp, &entry));
            new_cache.insert(fp.clone(), entry);
        }

        if new_cache.len() != existing_cache.len() {
            changed = true;
        }

        rows.sort_by_key(|a| a.title.to_lowercase());

        {
            let mut g = self.inner.lock().unwrap();
            g.store.next_id = next_id;
            g.store.cache = new_cache;
            g.by_id = by_id;
            g.dirty |= changed;
        }
        if changed {
            self.save_now();
        }
        rows
    }

    pub fn list(self: &Arc<Self>, rescan: bool) -> LocalListResult {
        self.start();
        let tracks = self.scan_all(rescan);
        let folders = self.inner.lock().unwrap().store.folders.clone();
        LocalListResult {
            folders,
            tracks,
            dl_folder: self.dl_folder(),
            added: None,
            picked: None,
        }
    }

    pub fn add_files(self: &Arc<Self>, paths: &[PathBuf]) -> LocalListResult {
        self.start();
        let mut added = 0usize;
        {
            let mut g = self.inner.lock().unwrap();
            for p in paths {
                let norm = normalize_path(p);
                if !g.store.files.contains(&norm) {
                    g.store.files.push(norm);
                    added += 1;
                }
            }
        }
        let tracks = self.scan_all(false);
        self.save_now();
        let folders = self.inner.lock().unwrap().store.folders.clone();
        LocalListResult {
            folders,
            tracks,
            dl_folder: self.dl_folder(),
            added: Some(added),
            picked: None,
        }
    }

    pub fn add_folders(self: &Arc<Self>, dirs: &[PathBuf]) -> LocalListResult {
        self.start();
        let mut picked = 0usize;
        {
            let mut g = self.inner.lock().unwrap();
            for d in dirs {
                if !d.is_dir() {
                    continue;
                }
                let norm = normalize_path(d);
                if !g.store.folders.contains(&norm) {
                    g.store.folders.push(norm);
                    picked += 1;
                }
            }
        }
        let tracks = self.scan_all(false);
        self.sync_watchers();
        self.save_now();
        let folders = self.inner.lock().unwrap().store.folders.clone();
        LocalListResult {
            folders,
            tracks,
            dl_folder: self.dl_folder(),
            added: None,
            picked: Some(picked),
        }
    }

    pub fn add_dl_folder(self: &Arc<Self>) -> CoreResult<LocalListResult> {
        self.start();
        let dir = PathBuf::from(self.dl_folder());
        fs::create_dir_all(&dir)?;
        let norm = normalize_path(&dir);
        {
            let mut g = self.inner.lock().unwrap();
            if !g.store.folders.contains(&norm) {
                g.store.folders.push(norm);
            }
        }
        let tracks = self.scan_all(false);
        self.sync_watchers();
        self.save_now();
        let folders = self.inner.lock().unwrap().store.folders.clone();
        Ok(LocalListResult {
            folders,
            tracks,
            dl_folder: self.dl_folder(),
            added: None,
            picked: None,
        })
    }

    pub fn add_paths(self: &Arc<Self>, paths: &[String]) -> Option<LocalListResult> {
        self.start();
        let mut added = 0usize;
        let mut picked_folder = false;
        {
            let mut g = self.inner.lock().unwrap();
            for raw in paths {
                let p = Path::new(raw);
                if p.is_dir() {
                    let norm = normalize_path(p);
                    if !g.store.folders.contains(&norm) {
                        g.store.folders.push(norm);
                        picked_folder = true;
                        added += 1;
                    }
                } else if p.is_file() {
                    if let Some(ext) = p.extension() {
                        if is_supported_or_known_ext(&format!(".{}", ext.to_string_lossy())) {
                            let norm = normalize_path(p);
                            if !g.store.files.contains(&norm) {
                                g.store.files.push(norm);
                                added += 1;
                            }
                        }
                    }
                }
            }
        }
        if added == 0 && !picked_folder {
            return None;
        }
        let tracks = self.scan_all(false);
        if picked_folder {
            self.sync_watchers();
        }
        self.save_now();
        let folders = self.inner.lock().unwrap().store.folders.clone();
        Some(LocalListResult {
            folders,
            tracks,
            dl_folder: self.dl_folder(),
            added: Some(added),
            picked: None,
        })
    }

    pub fn remove_folder(self: &Arc<Self>, dir: &str) -> LocalListResult {
        self.start();
        let norm = normalize_path(Path::new(dir));
        {
            let mut g = self.inner.lock().unwrap();
            g.store.folders.retain(|f| f != &norm && f != dir);
        }
        let tracks = self.scan_all(false);
        self.sync_watchers();
        self.save_now();
        let folders = self.inner.lock().unwrap().store.folders.clone();
        LocalListResult {
            folders,
            tracks,
            dl_folder: self.dl_folder(),
            added: None,
            picked: None,
        }
    }

    pub fn lyrics(&self, id: &str) -> Option<LocalLyricsResponse> {
        let fp = self.path_for_id(id)?;
        let p = Path::new(&fp);
        let lrc_path = p.with_extension("lrc");
        if lrc_path.is_file() {
            if let Ok(text) = fs::read_to_string(&lrc_path) {
                if !text.trim().is_empty() {
                    return Some(LocalLyricsResponse {
                        source: "lrc".to_string(),
                        text,
                    });
                }
            }
        }
        let tags = read_tags(p, true).ok()?;
        if !tags.lyrics.trim().is_empty() {
            Some(LocalLyricsResponse {
                source: "embedded".to_string(),
                text: tags.lyrics,
            })
        } else {
            None
        }
    }

    pub fn save_now(&self) {
        let store = self.inner.lock().unwrap().store.clone();
        if let Ok(bytes) = serde_json::to_vec(&store) {
            let _ = write_private_file(&self.paths.user_data.join("local-music.json"), &bytes);
        }
    }

    pub fn stop_watchers(&self) {
        self.inner.lock().unwrap().watchers.clear();
    }

    fn sync_watchers(self: &Arc<Self>) {
        let folders = self.inner.lock().unwrap().store.folders.clone();
        let mut watchers = Vec::new();
        let debounce_flag = Arc::new(Mutex::new(false));

        for dir in folders {
            let path = PathBuf::from(&dir);
            if !path.is_dir() {
                continue;
            }
            let mgr = Arc::clone(self);
            let flag = Arc::clone(&debounce_flag);
            let res = notify::recommended_watcher(move |res: Result<notify::Event, _>| {
                if let Ok(ev) = res {
                    if matches!(
                        ev.kind,
                        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
                    ) {
                        let mut armed = flag.lock().unwrap();
                        if !*armed {
                            *armed = true;
                            let mgr2 = Arc::clone(&mgr);
                            let flag2 = Arc::clone(&flag);
                            std::thread::spawn(move || {
                                std::thread::sleep(Duration::from_millis(1500));
                                *flag2.lock().unwrap() = false;
                                let tracks = mgr2.scan_all(false);
                                let folders = mgr2.inner.lock().unwrap().store.folders.clone();
                                if let Some(cb) = mgr2.on_event.lock().unwrap().clone() {
                                    cb(json!({
                                        "type": "changed",
                                        "folders": folders,
                                        "tracks": tracks,
                                    }));
                                }
                            });
                        }
                    }
                }
            });
            if let Ok(mut w) = res {
                let mode = if cfg!(target_os = "linux") {
                    RecursiveMode::NonRecursive
                } else {
                    RecursiveMode::Recursive
                };
                if w.watch(&path, mode).is_ok() {
                    watchers.push(w);
                }
            }
        }
        self.inner.lock().unwrap().watchers = watchers;
    }
}

pub fn handle_lf_call(
    mgr: &Arc<LocalMusicManager>,
    fn_name: &str,
    arg: Option<Value>,
) -> CoreResult<Value> {
    match fn_name {
        "list" => Ok(serde_json::to_value(mgr.list(false))?),
        "rescan" => Ok(serde_json::to_value(mgr.list(true))?),
        "add-dl-folder" => Ok(serde_json::to_value(mgr.add_dl_folder()?)?),
        "add-paths" => {
            let paths: Vec<String> = arg
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            Ok(serde_json::to_value(mgr.add_paths(&paths))?)
        }
        "remove-folder" => {
            let dir = arg
                .as_ref()
                .and_then(Value::as_str)
                .unwrap_or_default();
            Ok(serde_json::to_value(mgr.remove_folder(dir))?)
        }
        "lyrics" => {
            let id = arg
                .as_ref()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => String::new(),
                })
                .unwrap_or_default();
            Ok(serde_json::to_value(mgr.lyrics(&id))?)
        }
        _ => Err(CoreError::validation("unknown local music call")),
    }
}

fn load_store(path: &Path) -> LocalMusicStore {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn normalize_path(p: &Path) -> String {
    fs::canonicalize(p)
        .unwrap_or_else(|_| p.to_path_buf())
        .to_string_lossy()
        .to_string()
}

fn is_dot_entry(entry: &Path, root: &Path) -> bool {
    if entry == root {
        return false;
    }
    entry
        .file_name()
        .map(|n| n.to_string_lossy().starts_with('.'))
        .unwrap_or(false)
}

fn public_row(fp: &str, c: &CachedEntry) -> LocalTrackRow {
    let p = Path::new(fp);
    let dir = p
        .parent()
        .map(|d| d.to_string_lossy().to_string())
        .unwrap_or_default();
    let file = p
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    LocalTrackRow {
        id: c.id,
        path: fp.to_string(),
        dir,
        file,
        title: c.tags.title.clone(),
        artist: c.tags.artist.clone(),
        album: c.tags.album.clone(),
        album_artist: c.tags.album_artist.clone(),
        disc: c.tags.disc,
        comp: c.tags.comp,
        track: c.tags.track,
        year: c.tags.year,
        dur: c.tags.dur,
        kbps: c.tags.kbps,
        khz: c.tags.khz,
        fmt: c.tags.fmt.clone(),
        playable: c.tags.playable,
        has_cover: c.tags.has_cover,
        has_lyrics: c.tags.has_lyrics,
    }
}

/// Parses HTTP Range header `bytes=start-end`, `bytes=start-`, or `bytes=-suffix`.
pub fn parse_byte_range(range_header: &str, total: u64) -> Option<(u64, u64)> {
    let after = range_header
        .split_once("bytes=")
        .map(|(_, rest)| rest)?
        .split(',')
        .next()?
        .trim();
    let (s_part, e_part) = after.split_once('-')?;
    let s_trim = s_part.trim();
    let e_trim = e_part.trim();

    if s_trim.is_empty() && e_trim.is_empty() {
        return None;
    }
    if total == 0 {
        return None;
    }
    if s_trim.is_empty() {
        let n: u64 = e_trim.parse().ok()?;
        if n == 0 {
            return None;
        }
        return Some((total.saturating_sub(n), total - 1));
    }
    let start: u64 = s_trim.parse().ok()?;
    let end = if e_trim.is_empty() {
        total - 1
    } else {
        e_trim.parse::<u64>().ok()?.min(total - 1)
    };
    if start >= total || start > end {
        return None;
    }
    Some((start, end))
}
