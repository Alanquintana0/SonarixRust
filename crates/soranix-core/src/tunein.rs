use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;
use reqwest::header::USER_AGENT;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::error::{CoreError, CoreResult};
use crate::http_server::StreamProxyRegistry;
use crate::models::{Account, NowPlayingInfo, PageResult, Shelf, StreamInfo, Track};
use crate::radio::{icy_title_fetch, song_on_air};
use crate::storage::write_private_file;

const OPML_BASE: &str = "https://opml.radiotime.com";
const FORMATS: &str = "mp3,aac,ogg,hls";
const SEEN_CAP: usize = 5000;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct TuneInStore {
    favorites: Vec<Track>,
}

#[derive(Clone)]
struct StreamState {
    url: String,
    hls: bool,
}

pub fn upgrade_https(u: &str) -> String {
    let re = Regex::new(r"^http://(cdn-[^.]+\.tunein\.com/)").unwrap();
    re.replace(u, "https://$1").to_string()
}

pub fn clean_name(t: &str) -> String {
    let re = Regex::new(r"^[\d.]+\s*\|\s*").unwrap();
    re.replace(t.trim(), "").trim().to_string()
}

pub struct TuneInClient {
    file_path: PathBuf,
    client: reqwest::Client,
    ua: String,
    base_url: String,
    seen: Mutex<(HashMap<String, Track>, VecDeque<String>)>,
    streams: Mutex<HashMap<String, StreamState>>,
    now_at: Mutex<(HashMap<String, Instant>, VecDeque<String>)>,
    pub on_stream: Arc<dyn Fn() + Send + Sync>,
    proxy: Option<(Arc<StreamProxyRegistry>, u16)>,
}

impl TuneInClient {
    pub fn new(
        user_data: PathBuf,
        client: reqwest::Client,
        version: &str,
        on_stream: Arc<dyn Fn() + Send + Sync>,
        proxy: Option<(Arc<StreamProxyRegistry>, u16)>,
    ) -> Arc<Self> {
        Self::with_base(user_data, client, version, OPML_BASE, on_stream, proxy)
    }

    pub fn with_base(
        user_data: PathBuf,
        client: reqwest::Client,
        version: &str,
        base_url: &str,
        on_stream: Arc<dyn Fn() + Send + Sync>,
        proxy: Option<(Arc<StreamProxyRegistry>, u16)>,
    ) -> Arc<Self> {
        Arc::new(Self {
            file_path: user_data.join("tunein.json"),
            client,
            ua: format!("Soranix/{version}"),
            base_url: base_url.trim_end_matches('/').to_string(),
            seen: Mutex::new((HashMap::new(), VecDeque::new())),
            streams: Mutex::new(HashMap::new()),
            now_at: Mutex::new((HashMap::new(), VecDeque::new())),
            on_stream,
            proxy,
        })
    }

    fn load_favs(&self) -> Vec<Track> {
        fs::read_to_string(&self.file_path)
            .ok()
            .and_then(|s| serde_json::from_str::<TuneInStore>(&s).ok())
            .map(|st| st.favorites)
            .unwrap_or_default()
    }

    fn save_favs(&self, favs: &[Track]) -> CoreResult<()> {
        write_private_file(
            &self.file_path,
            serde_json::to_string_pretty(&TuneInStore {
                favorites: favs.to_vec(),
            })?
            .as_bytes(),
        )
    }

    async fn call(&self, path: &str, query: &[(&str, &str)]) -> CoreResult<(Vec<Value>, String)> {
        let qs_str = {
            let mut ser = url::form_urlencoded::Serializer::new(String::new());
            for (k, v) in query {
                if !v.is_empty() {
                    ser.append_pair(k, v);
                }
            }
            ser.append_pair("render", "json");
            ser.finish()
        };
        let url = format!("{}/{path}?{qs_str}", self.base_url);
        let resp = self
            .client
            .get(&url)
            .header(USER_AGENT, &self.ua)
            .timeout(Duration::from_secs(15))
            .send()
            .await
            .map_err(|_| {
                CoreError::upstream("Could not reach TuneIn. Check your internet.")
            })?;
        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            return Err(CoreError::upstream(format!("TuneIn answered {status}.")));
        }
        let j: Value = resp
            .json()
            .await
            .map_err(|_| CoreError::upstream("TuneIn sent an answer Soranix could not read."))?;
        let head = j.get("head").unwrap_or(&Value::Null);
        let st = head.get("status").and_then(Value::as_str).unwrap_or("");
        if st != "200" {
            let fault = head
                .get("fault")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| format!("TuneIn answered {st}."));
            return Err(CoreError::upstream(fault));
        }
        let body = j
            .get("body")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let title = head
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Ok((body, title))
    }

    fn cache_track(&self, t: &Track) {
        let mut g = self.seen.lock().unwrap();
        if !g.0.contains_key(&t.video_id) {
            while g.1.len() >= SEEN_CAP {
                if let Some(old) = g.1.pop_front() {
                    g.0.remove(&old);
                }
            }
            g.1.push_back(t.video_id.clone());
        }
        g.0.insert(t.video_id.clone(), t.clone());
    }

    fn map_song(&self, o: &Value, show: &str) -> Option<Track> {
        if o.get("type").and_then(Value::as_str) != Some("audio") {
            return None;
        }
        let gid = o.get("guide_id").and_then(Value::as_str)?.trim();
        if gid.is_empty() {
            return None;
        }
        let topic = o.get("item").and_then(Value::as_str) == Some("topic");
        let raw_text = o.get("text").and_then(Value::as_str).unwrap_or("");
        let title = if topic {
            let dur_re = Regex::new(r"\s*\(?(\d+h,?\s*)?(\d+m)\)?$").unwrap();
            dur_re.replace(raw_text, "").trim().to_string()
        } else {
            clean_name(raw_text)
        };
        let subtext = o.get("subtext").and_then(Value::as_str).unwrap_or("");
        let artist = if topic { show } else { subtext };
        let img = upgrade_https(o.get("image").and_then(Value::as_str).unwrap_or(""));
        let mut t = Track::new(gid, title);
        if !artist.is_empty() {
            t.artists = vec![artist.to_string()];
        }
        t.album = if topic {
            show.to_string()
        } else {
            "Live radio".to_string()
        };
        t.dur = if topic {
            o.get("topic_duration").and_then(Value::as_u64).unwrap_or(0) * 1000
        } else {
            0
        };
        t.img = img.clone();
        t.img_large = img;
        t.live = Some(!topic);
        self.cache_track(&t);
        Some(t)
    }

    fn map_show(&self, o: &Value) -> Option<Value> {
        let id = o.get("guide_id").and_then(Value::as_str)?.trim();
        if id.is_empty() {
            return None;
        }
        let subtext = o.get("subtext").and_then(Value::as_str).unwrap_or("");
        let sub = ["Podcast", subtext]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" • ");
        let img = upgrade_https(o.get("image").and_then(Value::as_str).unwrap_or(""));
        Some(json!({
            "type": "album",
            "id": id,
            "name": o.get("text").and_then(Value::as_str).unwrap_or(""),
            "sub": sub,
            "img": img,
            "imgLarge": img,
        }))
    }

    fn map_folder(&self, o: &Value) -> Option<Value> {
        let raw_url = o.get("URL").and_then(Value::as_str)?;
        let parsed = Url::parse(raw_url).ok()?;
        if !parsed.path().to_ascii_lowercase().ends_with("browse.ashx") {
            return None;
        }
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in parsed.query_pairs() {
            if k != "render" && k != "formats" {
                ser.append_pair(&k, &v);
            }
        }
        let id = ser.finish();
        if id.is_empty() {
            return None;
        }
        let artist_re = Regex::new(r"(^|&)id=m\d").unwrap();
        if artist_re.is_match(&id) {
            return None;
        }
        let img = upgrade_https(o.get("image").and_then(Value::as_str).unwrap_or(""));
        Some(json!({
            "type": "playlist",
            "id": id,
            "name": o.get("text").and_then(Value::as_str).unwrap_or(""),
            "sub": "TuneIn",
            "img": img,
        }))
    }

    fn extract_items(&self, body: &[Value], show_name: &str) -> Vec<Value> {
        let mut flat = Vec::new();
        fn walk(nodes: &[Value], out: &mut Vec<Value>) {
            for n in nodes {
                if let Some(ch) = n.get("children").and_then(Value::as_array) {
                    walk(ch, out);
                } else {
                    out.push(n.clone());
                }
            }
        }
        walk(body, &mut flat);

        let mut out = Vec::new();
        let mut dedup = HashSet::new();
        for o in &flat {
            let ty = o.get("type").and_then(Value::as_str).unwrap_or("");
            let item = o.get("item").and_then(Value::as_str).unwrap_or("");
            let mapped = if ty == "audio" {
                self.map_song(o, show_name).map(|t| json!(t))
            } else if ty == "link" && item == "show" {
                self.map_show(o)
            } else if ty == "link" && item.is_empty() {
                self.map_folder(o)
            } else {
                None
            };
            if let Some(val) = mapped {
                let key = val
                    .get("videoId")
                    .or_else(|| val.get("id"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if !key.is_empty() && dedup.insert(key) {
                    out.push(val);
                }
            }
        }
        out
    }

    async fn describe(&self, id: &str) -> Track {
        if let Some(t) = self.seen.lock().unwrap().0.get(id).cloned() {
            return t;
        }
        let body = self
            .call("Describe.ashx", &[("id", id)])
            .await
            .map(|(b, _)| b)
            .unwrap_or_default();
        let items = self.extract_items(&body, "");
        if let Some(first) = items.into_iter().next() {
            if let Ok(t) = serde_json::from_value::<Track>(first) {
                return t;
            }
        }
        let mut t = Track::new(id, id);
        t.live = Some(id.starts_with('s'));
        t
    }

    pub async fn ping(&self) -> CoreResult<bool> {
        self.call("Browse.ashx", &[]).await?;
        Ok(true)
    }

    pub async fn find_page(&self, q: &str, filter: &str) -> CoreResult<PageResult> {
        let (body, _) = self
            .call("Search.ashx", &[("query", q.trim()), ("formats", FORMATS)])
            .await?;
        let items = self.extract_items(&body, "");
        let filtered: Vec<Value> = if filter == "albums" {
            items
                .into_iter()
                .filter(|x| x.get("type").and_then(Value::as_str) == Some("album"))
                .collect()
        } else {
            items
                .into_iter()
                .filter(|x| {
                    x.get("kind").and_then(Value::as_str) == Some("track")
                        && x.get("live").and_then(Value::as_bool).unwrap_or(false)
                })
                .collect()
        };
        Ok(PageResult {
            items: filtered,
            next: None,
        })
    }

    pub async fn home(&self) -> CoreResult<Vec<Shelf>> {
        let defs = [
            ("Trending", ("c", "trending")),
            ("Local radio", ("c", "local")),
            ("Music", ("c", "music")),
            ("News & talk", ("c", "talk")),
            ("Sports", ("c", "sports")),
            ("By location", ("id", "r0")),
            ("By language", ("c", "lang")),
            ("Podcasts", ("c", "podcast")),
        ];
        let queries: Vec<[(&str, &str); 2]> = defs
            .iter()
            .map(|(_, (k, v))| [(*k, *v), ("formats", FORMATS)])
            .collect();
        let futs: Vec<_> = queries
            .iter()
            .map(|q| self.call("Browse.ashx", q))
            .collect();
        let results = futures_util::future::join_all(futs).await;
        let mut out = Vec::new();
        for (idx, (title, _)) in defs.iter().enumerate() {
            if let Ok((body, _)) = &results[idx] {
                let mut items = self.extract_items(body, "");
                items.truncate(200);
                if !items.is_empty() {
                    out.push(Shelf {
                        title: (*title).to_string(),
                        items,
                        more: None,
                    });
                }
            }
        }
        Ok(out)
    }

    pub async fn browse(&self, id: &str) -> CoreResult<Vec<Value>> {
        let mut pairs: Vec<(String, String)> = url::form_urlencoded::parse(id.as_bytes())
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        pairs.push(("formats".to_string(), FORMATS.to_string()));
        let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let (body, _) = self.call("Browse.ashx", &refs).await?;
        let list = self.extract_items(&body, "");
        let has_tracks = list
            .iter()
            .any(|x| x.get("kind").and_then(Value::as_str) == Some("track"));
        if has_tracks {
            return Ok(list);
        }

        let folder_ids: Vec<String> = list
            .iter()
            .filter(|x| x.get("type").and_then(Value::as_str) == Some("playlist"))
            .filter_map(|x| x.get("id").and_then(Value::as_str).map(String::from))
            .take(6)
            .collect();
        if folder_ids.is_empty() {
            return Ok(list);
        }

        let mut futs = Vec::new();
        for fid in &folder_ids {
            futs.push(self.browse_flat_tracks(fid));
        }
        let sub_results = futures_util::future::join_all(futs).await;
        let mut tracks = Vec::new();
        let mut seen_ids = HashSet::new();
        for res in sub_results {
            for t in res {
                let vid = t.get("videoId").and_then(Value::as_str).unwrap_or("").to_string();
                if !vid.is_empty() && seen_ids.insert(vid) {
                    tracks.push(t);
                }
            }
        }
        tracks.extend(list);
        Ok(tracks)
    }

    async fn browse_flat_tracks(&self, id: &str) -> Vec<Value> {
        let mut pairs: Vec<(String, String)> = url::form_urlencoded::parse(id.as_bytes())
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        pairs.push(("formats".to_string(), FORMATS.to_string()));
        let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let Ok((body, _)) = self.call("Browse.ashx", &refs).await else {
            return Vec::new();
        };
        self.extract_items(&body, "")
            .into_iter()
            .filter(|x| x.get("kind").and_then(Value::as_str) == Some("track"))
            .collect()
    }

    pub async fn playlist(&self, id: &str) -> CoreResult<Vec<Value>> {
        let items = self.browse(id).await?;
        Ok(items
            .into_iter()
            .filter(|x| x.get("kind").and_then(Value::as_str) == Some("track"))
            .collect())
    }

    pub async fn album(&self, id: &str) -> CoreResult<Vec<Value>> {
        let (body, raw_title) = self
            .call(
                "Tune.ashx",
                &[("c", "pbrowse"), ("id", id), ("formats", FORMATS)],
            )
            .await?;
        let show_name = raw_title
            .strip_suffix(" Listening Options")
            .unwrap_or(&raw_title)
            .trim()
            .to_string();
        let tracks: Vec<Value> = self
            .extract_items(&body, &show_name)
            .into_iter()
            .filter(|x| x.get("kind").and_then(Value::as_str) == Some("track"))
            .collect();
        if tracks.is_empty() {
            return Err(CoreError::not_found(
                "TuneIn has no episodes of this podcast to play here.",
            ));
        }
        Ok(tracks)
    }

    pub async fn like(&self, ids: &[String]) -> CoreResult<bool> {
        let mut favs = self.load_favs();
        for id in ids.iter().rev() {
            if favs.iter().any(|f| f.video_id == *id) {
                continue;
            }
            let tr = self.describe(id).await;
            favs.insert(0, tr);
        }
        self.save_favs(&favs)?;
        Ok(true)
    }

    pub fn unlike(&self, ids: &[String]) -> CoreResult<bool> {
        let remove: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut favs = self.load_favs();
        favs.retain(|f| !remove.contains(f.video_id.as_str()));
        self.save_favs(&favs)?;
        Ok(true)
    }

    pub async fn stream(&self, id: &str) -> CoreResult<StreamInfo> {
        let id_re = Regex::new(r"^[st]\d+$").unwrap();
        if !id_re.is_match(id) {
            return Err(CoreError::validation("not a TuneIn station or episode"));
        }
        let (body, _) = self
            .call("Tune.ashx", &[("id", id), ("formats", FORMATS)])
            .await?;
        let not_compat = Regex::new(r"(?i)notcompatible").unwrap();
        let mut candidates: Vec<&Value> = body
            .iter()
            .filter(|o| {
                o.get("element").and_then(Value::as_str) == Some("audio")
                    && o.get("url")
                        .and_then(Value::as_str)
                        .is_some_and(|u| {
                            (u.starts_with("http://") || u.starts_with("https://"))
                                && !not_compat.is_match(u)
                        })
            })
            .collect();
        if candidates.is_empty() {
            return Err(CoreError::not_found(
                "TuneIn has no stream of this station that plays here (it may be limited to some countries).",
            ));
        }
        candidates.sort_by(|a, b| {
            let ra = a.get("reliability").and_then(Value::as_i64).unwrap_or(0);
            let rb = b.get("reliability").and_then(Value::as_i64).unwrap_or(0);
            let ha = a
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .starts_with("https:");
            let hb = b
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or("")
                .starts_with("https:");
            let ba = a.get("bitrate").and_then(Value::as_i64).unwrap_or(0);
            let bb = b.get("bitrate").and_then(Value::as_i64).unwrap_or(0);
            rb.cmp(&ra).then_with(|| hb.cmp(&ha)).then_with(|| bb.cmp(&ba))
        });

        let picked = candidates[0];
        let mut stream_url = picked.get("url").and_then(Value::as_str).unwrap().to_string();
        let media_type = picked
            .get("media_type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let pls_re = Regex::new(r"(?i)\.(pls|m3u)(\?|$)").unwrap();
        if media_type != "hls" && pls_re.is_match(&stream_url) {
            if let Ok(resp) = self
                .client
                .get(&stream_url)
                .timeout(Duration::from_secs(10))
                .send()
                .await
            {
                if let Ok(text) = resp.text().await {
                    let url_re = Regex::new(r#"https?://[^\s"'<>]+"#).unwrap();
                    if let Some(m) = url_re.find(&text) {
                        stream_url = m.as_str().to_string();
                    }
                }
            }
        }
        let hls = media_type == "hls"
            || Regex::new(r"(?i)\.m3u8(\?|$)")
                .unwrap()
                .is_match(&stream_url);
        self.streams.lock().unwrap().insert(
            id.to_string(),
            StreamState {
                url: stream_url.clone(),
                hls,
            },
        );
        (self.on_stream)();
        let track = self.describe(id).await;
        let final_url = match &self.proxy {
            Some((reg, port)) if !hls && *port > 0 => reg.proxied_url(*port, &stream_url),
            _ => stream_url,
        };
        Ok(StreamInfo {
            url: final_url,
            hls,
            kbps: Some(picked.get("bitrate").and_then(Value::as_u64).unwrap_or(0) as u32),
            mime: Some(media_type),
            track,
        })
    }

    pub async fn now_playing(&self, id: &str) -> Option<NowPlayingInfo> {
        if !Regex::new(r"^s\d+$").unwrap().is_match(id) {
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

        let st_opt = { self.streams.lock().unwrap().get(id).cloned() };
        if let Some(st) = st_opt {
            if !st.hls {
                if let Some(raw) = icy_title_fetch(&self.client, &st.url, &self.ua).await {
                    let desc = self.describe(id).await;
                    if let Some(mut info) = song_on_air(&raw, &desc.title) {
                        info.kind = Some("song".to_string());
                        return Some(info);
                    }
                }
            }
        }

        let feed_url = format!("https://feed.tunein.com/profiles/{id}/nowPlaying");
        let resp = self
            .client
            .get(&feed_url)
            .header(USER_AGENT, &self.ua)
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .ok()?;
        let j: Value = resp.json().await.ok()?;
        let sec = j.get("Secondary")?;
        let title = sec.get("Title").and_then(Value::as_str)?.trim();
        if title.is_empty() {
            return None;
        }
        Some(NowPlayingInfo {
            kind: Some("show".to_string()),
            artist: String::new(),
            title: title.to_string(),
            img: sec
                .get("Image")
                .and_then(Value::as_str)
                .map(upgrade_https),
        })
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
                name: "TuneIn".to_string(),
                handle: "TuneIn".to_string(),
                base: None,
                server_name: None,
                kept: None,
            })?),
            "logout" => Ok(json!(true)),
            "ping" => Ok(json!(self.ping().await?)),
            "findPage" => Ok(serde_json::to_value(
                self.find_page(&str_arg(0), &str_arg(1)).await?,
            )?),
            "home" => Ok(serde_json::to_value(self.home().await?)?),
            "browse" => Ok(json!(self.browse(&str_arg(0)).await?)),
            "playlist" => Ok(json!(self.playlist(&str_arg(0)).await?)),
            "playlists" => Ok(json!([])),
            "album" => Ok(json!(self.album(&str_arg(0)).await?)),
            "artist" => Ok(json!([])),
            "liked" => Ok(serde_json::to_value(self.load_favs())?),
            "like" => Ok(json!(self.like(&str_vec(0)).await?)),
            "unlike" => Ok(json!(self.unlike(&str_vec(0))?)),
            "stream" => Ok(serde_json::to_value(self.stream(&str_arg(0)).await?)?),
            "nowPlaying" => Ok(serde_json::to_value(self.now_playing(&str_arg(0)).await)?),
            _ => Err(CoreError::validation("unknown TuneIn call")),
        }
    }
}
