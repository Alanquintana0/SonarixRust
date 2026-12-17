use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use regex::Regex;
use reqwest::header::{ACCEPT, USER_AGENT};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;

use crate::error::{CoreError, CoreResult};
use crate::http_server::StreamProxyRegistry;
use crate::models::{Account, NowPlayingInfo, PageResult, Shelf, ShelfMore, StreamInfo, Track};
use crate::storage::write_private_file;

const FALLBACK_SERVERS: &[&str] = &[
    "https://de1.api.radio-browser.info",
    "https://at1.api.radio-browser.info",
    "https://nl1.api.radio-browser.info",
];
const PAGE_SIZE: usize = 40;
const HOME_PAGE_SIZE: usize = 60;

const SHELVES: &[(&str, &str, Option<&str>)] = &[
    ("topvote", "Top Voted", None),
    ("topclick", "Most Played", None),
    ("lastclick", "Recently Played", None),
    ("lofi", "Lo-Fi & Chill", Some("lofi")),
    ("jazz", "Jazz", Some("jazz")),
    ("rock", "Rock", Some("rock")),
    ("pop", "Pop", Some("pop")),
    ("news", "News & Talk", Some("news")),
];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct RadioStore {
    favorites: Vec<Track>,
}

#[derive(Clone)]
struct CachedStation {
    raw: Value,
    track: Track,
}

#[derive(Clone)]
pub struct StreamEntry {
    pub url: String,
    pub hls: bool,
    pub name: String,
}

pub fn song_on_air(raw: &str, station_name: &str) -> Option<NowPlayingInfo> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let clean = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(|c| c.to_lowercase())
            .collect()
    };
    let c_raw = clean(trimmed);
    if c_raw.is_empty() {
        return None;
    }
    let c_st = clean(station_name);
    if !c_st.is_empty() && (c_raw.contains(&c_st) || c_st.contains(&c_raw)) {
        return None;
    }
    let ad_prefix = Regex::new(r"(?i)^(advert|commercial|spot)\b").unwrap();
    let ad_break = Regex::new(r"(?i)ad[ _-]?break").unwrap();
    if ad_prefix.is_match(trimmed) || ad_break.is_match(trimmed) {
        return None;
    }
    let split_re = Regex::new(r"^(.+?)\s+[-–—]\s+(.+)$").unwrap();
    if let Some(caps) = split_re.captures(trimmed) {
        Some(NowPlayingInfo {
            kind: None,
            artist: caps[1].trim().to_string(),
            title: caps[2].trim().to_string(),
            img: None,
        })
    } else {
        Some(NowPlayingInfo {
            kind: None,
            artist: String::new(),
            title: trimmed.to_string(),
            img: None,
        })
    }
}

pub async fn icy_title_fetch(client: &reqwest::Client, url: &str, ua: &str) -> Option<String> {
    let resp = client
        .get(url)
        .header("Icy-MetaData", "1")
        .header(USER_AGENT, ua)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .ok()?;
    let every: usize = resp
        .headers()
        .get("icy-metaint")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse().ok())
        .filter(|&n| n > 0 && n <= 256_000)?;

    let mut stream = resp.bytes_stream();
    let mut buf = Vec::with_capacity(every + 1024);
    while let Some(chunk_res) = stream.next().await {
        let Ok(chunk) = chunk_res else {
            break;
        };
        buf.extend_from_slice(&chunk);
        if buf.len() > every {
            let meta_len = (buf[every] as usize) * 16;
            if buf.len() >= every + 1 + meta_len {
                let meta = &buf[every + 1..every + 1 + meta_len];
                let text = String::from_utf8_lossy(meta);
                let re = Regex::new(r"(?s)StreamTitle='(.*?)';").unwrap();
                return re.captures(&text).map(|c| c[1].trim().to_string());
            }
            if buf.len() > every + 5000 {
                break;
            }
        }
    }
    None
}

pub struct RadioClient {
    file_path: PathBuf,
    client: reqwest::Client,
    ua: String,
    api_base: tokio::sync::Mutex<Option<String>>,
    countries: tokio::sync::Mutex<Option<Vec<(String, String)>>>,
    cache: Mutex<HashMap<String, CachedStation>>,
    streams: Mutex<(HashMap<String, StreamEntry>, VecDeque<String>)>,
    now_at: Mutex<(HashMap<String, Instant>, VecDeque<String>)>,
    pub on_stream: Arc<dyn Fn() + Send + Sync>,
    proxy: Option<(Arc<StreamProxyRegistry>, u16)>,
}

impl RadioClient {
    pub fn new(
        user_data: PathBuf,
        client: reqwest::Client,
        version: &str,
        on_stream: Arc<dyn Fn() + Send + Sync>,
        proxy: Option<(Arc<StreamProxyRegistry>, u16)>,
    ) -> Arc<Self> {
        Arc::new(Self {
            file_path: user_data.join("radio.json"),
            client,
            ua: format!("Soranix/{version} (https://github.com/mixooo/Soranix)"),
            api_base: tokio::sync::Mutex::new(None),
            countries: tokio::sync::Mutex::new(None),
            cache: Mutex::new(HashMap::new()),
            streams: Mutex::new((HashMap::new(), VecDeque::new())),
            now_at: Mutex::new((HashMap::new(), VecDeque::new())),
            on_stream,
            proxy,
        })
    }

    fn load_favs(&self) -> Vec<Track> {
        fs::read_to_string(&self.file_path)
            .ok()
            .and_then(|s| serde_json::from_str::<RadioStore>(&s).ok())
            .map(|st| st.favorites)
            .unwrap_or_default()
    }

    fn save_favs(&self, favs: &[Track]) -> CoreResult<()> {
        let store = RadioStore {
            favorites: favs.to_vec(),
        };
        write_private_file(&self.file_path, serde_json::to_string_pretty(&store)?.as_bytes())
    }

    fn fav_ids(&self) -> std::collections::HashSet<String> {
        self.load_favs().into_iter().map(|t| t.video_id).collect()
    }

    async fn pick_server(&self) -> String {
        if let Some(b) = self.api_base.lock().await.clone() {
            return b;
        }
        FALLBACK_SERVERS[0].to_string()
    }

    async fn api(&self, path: &str) -> CoreResult<Value> {
        let first = self.pick_server().await;
        let mut candidates = vec![first.clone()];
        for &fb in FALLBACK_SERVERS {
            if fb != first {
                candidates.push(fb.to_string());
            }
        }
        let mut last_err = None;
        for base in candidates {
            let url = format!("{base}{path}");
            match self
                .client
                .get(&url)
                .header(ACCEPT, "application/json")
                .header(USER_AGENT, &self.ua)
                .timeout(Duration::from_secs(15))
                .send()
                .await
            {
                Ok(resp) => {
                    if !resp.status().is_success() {
                        last_err = Some(CoreError::upstream(format!(
                            "Radio Browser answered {}",
                            resp.status().as_u16()
                        )));
                        continue;
                    }
                    match resp.json::<Value>().await {
                        Ok(j) => {
                            *self.api_base.lock().await = Some(base);
                            return Ok(j);
                        }
                        Err(e) => {
                            last_err = Some(CoreError::Http(e));
                        }
                    }
                }
                Err(e) => {
                    last_err = Some(CoreError::Http(e));
                }
            }
        }
        Err(last_err.unwrap_or_else(|| CoreError::upstream("Could not reach Radio Browser")))
    }

    fn map_station(&self, st: &Value, favs: &std::collections::HashSet<String>) -> Option<Track> {
        let id = st.get("stationuuid").and_then(Value::as_str)?.trim();
        if id.is_empty() {
            return None;
        }
        let stream_url = st
            .get("url_resolved")
            .or_else(|| st.get("url"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !stream_url.starts_with("http://") && !stream_url.starts_with("https://") {
            return None;
        }
        let title = st.get("name").and_then(Value::as_str).unwrap_or("").trim();
        let country = st
            .get("country")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| st.get("countrycode").and_then(Value::as_str))
            .unwrap_or("Radio");
        let codec = st.get("codec").and_then(Value::as_str).unwrap_or("").trim();
        let bitrate = st.get("bitrate").and_then(Value::as_u64).unwrap_or(0);
        let first_tag = st
            .get("tags")
            .and_then(Value::as_str)
            .and_then(|t| t.split(',').next())
            .unwrap_or("")
            .trim();
        let mut meta_parts = Vec::new();
        if !codec.is_empty() {
            meta_parts.push(codec.to_string());
        }
        if bitrate > 0 {
            meta_parts.push(format!("{bitrate} kbps"));
        }
        if !first_tag.is_empty() {
            meta_parts.push(first_tag.to_string());
        }
        let album = if meta_parts.is_empty() {
            "Live Radio".to_string()
        } else {
            meta_parts.join(" • ")
        };
        let fav_icon = st
            .get("favicon")
            .and_then(Value::as_str)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
            .unwrap_or("")
            .to_string();
        let homepage = st
            .get("homepage")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| format!("https://www.radio-browser.info/history/{id}"));

        let mut t = Track::new(id, title);
        t.artists = vec![country.to_string()];
        t.album = album;
        t.img = fav_icon.clone();
        t.img_large = fav_icon;
        t.starred = Some(favs.contains(id));
        t.link = Some(homepage);

        self.cache.lock().unwrap().insert(
            id.to_string(),
            CachedStation {
                raw: st.clone(),
                track: t.clone(),
            },
        );
        Some(t)
    }

    async fn country_code(&self, q: &str) -> Option<String> {
        let norm = normalize_country(q);
        if norm.is_empty() {
            return None;
        }
        let alias = match norm.as_str() {
            "uk" | "england" | "britain" => Some("GB"),
            "usa" | "america" => Some("US"),
            "uae" => Some("AE"),
            "holland" => Some("NL"),
            "turkey" => Some("TR"),
            _ => None,
        };
        if let Some(code) = alias {
            return Some(code.to_string());
        }
        if norm.len() == 2 && norm.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Some(norm.to_ascii_uppercase());
        }

        let mut guard = self.countries.lock().await;
        if guard.is_none() {
            if let Ok(val) = self
                .api("/json/countries?order=stationcount&reverse=true")
                .await
            {
                if let Some(arr) = val.as_array() {
                    let mut list = Vec::new();
                    for c in arr {
                        let code = c
                            .get("iso_3166_1")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_ascii_uppercase();
                        let name = c.get("name").and_then(Value::as_str).unwrap_or("");
                        if !code.is_empty() && !name.is_empty() {
                            list.push((code, normalize_country(name)));
                        }
                    }
                    *guard = Some(list);
                }
            }
        }
        let list = guard.as_ref()?;
        if let Some((c, _)) = list.iter().find(|(_, n)| n == &norm) {
            return Some(c.clone());
        }
        if let Some((c, _)) = list.iter().find(|(_, n)| n.starts_with(&norm)) {
            return Some(c.clone());
        }
        list.iter()
            .find(|(_, n)| n.contains(&norm))
            .map(|(c, _)| c.clone())
    }

    pub async fn find_page(&self, q: &str, filter: &str, next: Option<&str>) -> CoreResult<PageResult> {
        let off: usize = next.and_then(|s| s.parse().ok()).unwrap_or(0);
        let (param, val) = match filter {
            "tag" => ("tag", q.trim().to_string()),
            "country" => {
                let Some(code) = self.country_code(q).await else {
                    return Ok(PageResult {
                        items: Vec::new(),
                        next: None,
                    });
                };
                ("countrycode", code)
            }
            _ => ("name", q.trim().to_string()),
        };
        let path = format!(
            "/json/stations/search?{param}={}&order=votes&reverse=true&hidebroken=true&limit={PAGE_SIZE}&offset={off}",
            urlencoding::encode(&val)
        );
        let list = self.api(&path).await?;
        let favs = self.fav_ids();
        let arr = list.as_array().cloned().unwrap_or_default();
        let raw_len = arr.len();
        let items: Vec<Value> = arr
            .iter()
            .filter_map(|st| self.map_station(st, &favs))
            .map(|t| json!(t))
            .collect();
        Ok(PageResult {
            items,
            next: if raw_len >= PAGE_SIZE {
                Some((off + PAGE_SIZE).to_string())
            } else {
                None
            },
        })
    }

    fn shelf_path(kind: &str, limit: usize, off: usize) -> Option<String> {
        let (_, _, tag) = SHELVES.iter().find(|(id, _, _)| *id == kind)?;
        Some(match tag {
            Some(t) => format!(
                "/json/stations/search?tag={}&order=votes&reverse=true&hidebroken=true&limit={limit}&offset={off}",
                urlencoding::encode(t)
            ),
            None => format!("/json/stations/{kind}?hidebroken=true&limit={limit}&offset={off}"),
        })
    }

    pub async fn home(&self) -> CoreResult<Vec<Shelf>> {
        let paths: Vec<String> = SHELVES
            .iter()
            .map(|(id, _, _)| Self::shelf_path(id, HOME_PAGE_SIZE, 0).unwrap())
            .collect();
        let futs: Vec<_> = paths.iter().map(|p| self.api(p)).collect();
        let results = futures_util::future::join_all(futs).await;
        let favs = self.fav_ids();
        let mut out = Vec::new();
        for (idx, (id, title, _)) in SHELVES.iter().enumerate() {
            if let Ok(val) = &results[idx] {
                if let Some(arr) = val.as_array() {
                    let items: Vec<Value> = arr
                        .iter()
                        .filter_map(|st| self.map_station(st, &favs))
                        .map(|t| json!(t))
                        .collect();
                    if !items.is_empty() {
                        out.push(Shelf {
                            title: (*title).to_string(),
                            items,
                            more: Some(ShelfMore {
                                id: (*id).to_string(),
                                params: None,
                            }),
                        });
                    }
                }
            }
        }
        Ok(out)
    }

    pub async fn shelf_more(&self, id: &str, next: Option<&str>) -> CoreResult<PageResult> {
        let (kind, off) = match next.and_then(|s| s.split_once(':')) {
            Some((k, o)) => (k, o.parse::<usize>().unwrap_or(HOME_PAGE_SIZE)),
            None => (id, HOME_PAGE_SIZE),
        };
        let path = Self::shelf_path(kind, HOME_PAGE_SIZE, off)
            .ok_or_else(|| CoreError::validation("unknown section"))?;
        let val = self.api(&path).await?;
        let favs = self.fav_ids();
        let arr = val.as_array().cloned().unwrap_or_default();
        let raw_len = arr.len();
        let items: Vec<Value> = arr
            .iter()
            .filter_map(|st| self.map_station(st, &favs))
            .map(|t| json!(t))
            .collect();
        Ok(PageResult {
            items,
            next: if raw_len >= HOME_PAGE_SIZE {
                Some(format!("{kind}:{}", off + HOME_PAGE_SIZE))
            } else {
                None
            },
        })
    }

    async fn fetch_station_by_uuid(&self, id: &str) -> Option<(Value, Track)> {
        if let Some(c) = self.cache.lock().unwrap().get(id).cloned() {
            return Some((c.raw, c.track));
        }
        let val = self
            .api(&format!("/json/stations/byuuid?uuids={}", urlencoding::encode(id)))
            .await
            .ok()?;
        let st = val.as_array()?.first()?.clone();
        let favs = self.fav_ids();
        let track = self.map_station(&st, &favs)?;
        Some((st, track))
    }

    pub async fn like(&self, ids: &[String]) -> CoreResult<bool> {
        let mut favs = self.load_favs();
        for id in ids {
            if favs.iter().any(|f| f.video_id == *id) {
                continue;
            }
            if let Some((_, mut tr)) = self.fetch_station_by_uuid(id).await {
                tr.starred = Some(true);
                favs.insert(0, tr);
            }
        }
        self.save_favs(&favs)?;
        Ok(true)
    }

    pub fn unlike(&self, ids: &[String]) -> CoreResult<bool> {
        let remove: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut favs = self.load_favs();
        favs.retain(|f| !remove.contains(f.video_id.as_str()));
        self.save_favs(&favs)?;
        Ok(true)
    }

    pub async fn stream(&self, id: &str) -> CoreResult<StreamInfo> {
        (self.on_stream)();
        let click = self
            .api(&format!("/json/url/{}", urlencoding::encode(id)))
            .await
            .ok();
        let (st, track) = self
            .fetch_station_by_uuid(id)
            .await
            .ok_or_else(|| CoreError::not_found("Could not resolve radio stream URL."))?;
        let click_url = click
            .as_ref()
            .and_then(|c| c.get("url"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let fallback_url = st
            .get("url_resolved")
            .or_else(|| st.get("url"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let raw_url = if !click_url.is_empty() {
            click_url
        } else {
            fallback_url
        };
        if !raw_url.starts_with("http://") && !raw_url.starts_with("https://") {
            return Err(CoreError::not_found("Could not resolve radio stream URL."));
        }
        let hls = Regex::new(r"(?i)\.m3u8(\?|$)")
            .unwrap()
            .is_match(raw_url)
            || st.get("hls").and_then(Value::as_i64) == Some(1);

        {
            let mut g = self.streams.lock().unwrap();
            if !g.0.contains_key(id) {
                while g.1.len() >= 200 {
                    if let Some(old) = g.1.pop_front() {
                        g.0.remove(&old);
                    }
                }
                g.1.push_back(id.to_string());
            }
            g.0.insert(
                id.to_string(),
                StreamEntry {
                    url: raw_url.to_string(),
                    hls,
                    name: track.title.clone(),
                },
            );
        }

        let final_url = match &self.proxy {
            Some((reg, port)) if !hls && *port > 0 => reg.proxied_url(*port, raw_url),
            _ => raw_url.to_string(),
        };

        Ok(StreamInfo {
            url: final_url,
            hls,
            kbps: None,
            mime: None,
            track,
        })
    }

    pub async fn now_playing(&self, id: &str) -> Option<NowPlayingInfo> {
        let entry = self.streams.lock().unwrap().0.get(id).cloned()?;
        if entry.hls {
            return None;
        }
        {
            let mut na = self.now_at.lock().unwrap();
            if let Some(prev) = na.0.get(id) {
                if prev.elapsed() < Duration::from_secs(15) {
                    return None;
                }
            }
            if !na.0.contains_key(id) {
                while na.1.len() >= 200 {
                    if let Some(old) = na.1.pop_front() {
                        na.0.remove(&old);
                    }
                }
                na.1.push_back(id.to_string());
            }
            na.0.insert(id.to_string(), Instant::now());
        }
        let raw_title = icy_title_fetch(&self.client, &entry.url, &self.ua).await?;
        song_on_air(&raw_title, &entry.name)
    }

    pub async fn dispatch(&self, fn_name: &str, args: Vec<Value>) -> CoreResult<Value> {
        let str_arg = |i: usize| -> String {
            args.get(i)
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_default()
        };
        let str_vec = |i: usize| -> Vec<String> {
            args.get(i)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default()
        };
        match fn_name {
            "signedIn" => Ok(json!(true)),
            "account" => Ok(serde_json::to_value(Account {
                name: "Radio Browser".to_string(),
                handle: "radio-browser.info".to_string(),
                base: None,
                server_name: None,
                kept: None,
            })?),
            "logout" => Ok(json!(true)),
            "playlists" => Ok(json!([])),
            "liked" => Ok(serde_json::to_value(self.load_favs())?),
            "findPage" => {
                let next = args.get(2).and_then(Value::as_str);
                Ok(serde_json::to_value(
                    self.find_page(&str_arg(0), &str_arg(1), next).await?,
                )?)
            }
            "home" => Ok(serde_json::to_value(self.home().await?)?),
            "shelfMore" => {
                let next = args.get(2).and_then(Value::as_str);
                Ok(serde_json::to_value(
                    self.shelf_more(&str_arg(0), next).await?,
                )?)
            }
            "like" => Ok(json!(self.like(&str_vec(0)).await?)),
            "unlike" => Ok(json!(self.unlike(&str_vec(0))?)),
            "stream" => Ok(serde_json::to_value(self.stream(&str_arg(0)).await?)?),
            "nowPlaying" => Ok(serde_json::to_value(self.now_playing(&str_arg(0)).await)?),
            _ => Err(CoreError::validation("unknown Radio Browser call")),
        }
    }
}

fn normalize_country(s: &str) -> String {
    let nfd: String = s
        .trim()
        .nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .collect();
    let lower = nfd.to_ascii_lowercase();
    lower.strip_prefix("the ").unwrap_or(&lower).trim().to_string()
}
