use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use blowfish::Blowfish;
use cipher::generic_array::GenericArray;
use cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::error::{CoreError, CoreResult};
use crate::http_server::StreamProxyRegistry;
use crate::models::{Account, PageResult, Playlist, Shelf, Track};
use crate::storage::{load_locked_json, save_locked_json, SecretLocker};

const PARTNER_USER: &str = "android";
const PARTNER_PASS: &str = "AC7IBG09A3DTSYM4R41UJWL07VLN8JI7";
const PARTNER_MODEL: &str = "android-generic";
const PARTNER_VERSION: &str = "5";
const PARTNER_ENCRYPT: &str = "6#26FRL$ZWD";
const PARTNER_DECRYPT: &str = "R=U!LH$O2B#";

const TRACK_CAP: usize = 400;
const TRACK_TTL: Duration = Duration::from_secs(3 * 3600);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PandoraCreds {
    user: String,
    pass: String,
}

#[derive(Clone)]
struct PandoraSession {
    partner_id: String,
    user_id: String,
    user_token: String,
    sync_offset: i64,
}

impl PandoraSession {
    fn sync_time(&self) -> i64 {
        chrono::Utc::now().timestamp() - self.sync_offset
    }
}

#[derive(Clone)]
struct CachedTrack {
    url: String,
    track: Track,
    station: String,
    at: Instant,
}

pub fn blowfish_ecb_encrypt_hex(key: &[u8], plaintext: &str) -> CoreResult<String> {
    let cipher: Blowfish = Blowfish::new_from_slice(key)
        .map_err(|_| CoreError::internal("Invalid Blowfish key"))?;
    let raw = plaintext.as_bytes();
    let padded_len = raw.len().div_ceil(8) * 8;
    let mut buf = vec![0u8; padded_len.max(8)];
    buf[..raw.len()].copy_from_slice(raw);
    for chunk in buf.as_chunks_mut::<8>().0 {
        let block = GenericArray::from_mut_slice(chunk);
        cipher.encrypt_block(block);
    }
    Ok(hex::encode(buf))
}

pub fn blowfish_ecb_decrypt(key: &[u8], hex_str: &str) -> CoreResult<Vec<u8>> {
    let cipher: Blowfish = Blowfish::new_from_slice(key)
        .map_err(|_| CoreError::internal("Invalid Blowfish key"))?;
    let mut bytes = hex::decode(hex_str.trim())
        .map_err(|_| CoreError::upstream("Invalid Pandora encrypted response"))?;
    if bytes.len() % 8 != 0 {
        return Err(CoreError::upstream("Invalid Pandora encrypted block length"));
    }
    for chunk in bytes.as_chunks_mut::<8>().0 {
        let block = GenericArray::from_mut_slice(chunk);
        cipher.decrypt_block(block);
    }
    Ok(bytes)
}

pub fn top_genres(stations: &[Value], categories: &[Value], n: usize) -> Vec<Value> {
    let skip: HashSet<&str> = ["and", "the", "of", "in", "music", "new", "today"]
        .into_iter()
        .collect();
    let tokenize = |s: &str| -> HashSet<String> {
        let lowered = s.to_ascii_lowercase().replace("r&b", "rnb");
        let mut out = HashSet::new();
        for tok in lowered.split(|c: char| !c.is_ascii_alphanumeric()) {
            let trimmed = tok.strip_suffix('a').unwrap_or(tok);
            if trimmed.len() > 1 && !skip.contains(trimmed) {
                out.insert(trimmed.to_string());
            }
        }
        out
    };

    let mut counts: HashMap<String, usize> = HashMap::new();
    for st in stations {
        if st.get("isQuickMix").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        if let Some(genres) = st.get("genre").and_then(Value::as_array) {
            for g in genres {
                if let Some(gs) = g.as_str() {
                    *counts.entry(gs.to_string()).or_insert(0) += 1;
                }
            }
        }
    }

    let station_tokens: Vec<(HashSet<String>, usize)> = counts
        .into_iter()
        .map(|(g, cnt)| (tokenize(&g), cnt))
        .collect();

    let mut scored: Vec<(usize, usize, Value)> = categories
        .iter()
        .enumerate()
        .filter_map(|(idx, cat)| {
            let cname = cat.get("categoryName").and_then(Value::as_str).unwrap_or("");
            let ctoks = tokenize(cname);
            let mut score = 0usize;
            for (stoks, cnt) in &station_tokens {
                if ctoks.iter().any(|t| stoks.contains(t)) {
                    score += *cnt;
                }
            }
            if score > 0 {
                Some((score, idx, cat.clone()))
            } else {
                None
            }
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().take(n).map(|(_, _, c)| c).collect()
}

pub struct PandoraClient {
    file_path: PathBuf,
    locker: Arc<dyn SecretLocker>,
    client: reqwest::Client,
    base_url: String,
    creds: Mutex<Option<PandoraCreds>>,
    session: tokio::sync::Mutex<Option<PandoraSession>>,
    login_lock: tokio::sync::Mutex<()>,
    tracks: Mutex<(HashMap<String, CachedTrack>, VecDeque<String>)>,
    pub on_stream: Arc<dyn Fn() + Send + Sync>,
    proxy: Option<(Arc<StreamProxyRegistry>, u16)>,
}

impl PandoraClient {
    pub fn new(
        user_data: PathBuf,
        locker: Arc<dyn SecretLocker>,
        client: reqwest::Client,
        on_stream: Arc<dyn Fn() + Send + Sync>,
        proxy: Option<(Arc<StreamProxyRegistry>, u16)>,
    ) -> Arc<Self> {
        Self::with_base(
            user_data,
            locker,
            client,
            "https://tuner.pandora.com/services/json/",
            on_stream,
            proxy,
        )
    }

    pub fn with_base(
        user_data: PathBuf,
        locker: Arc<dyn SecretLocker>,
        client: reqwest::Client,
        base_url: &str,
        on_stream: Arc<dyn Fn() + Send + Sync>,
        proxy: Option<(Arc<StreamProxyRegistry>, u16)>,
    ) -> Arc<Self> {
        let file_path = user_data.join("pandora.json");
        let loaded = load_locked_json::<PandoraCreds>(&file_path, &locker);
        Arc::new(Self {
            file_path,
            locker,
            client,
            base_url: base_url.to_string(),
            creds: Mutex::new(loaded),
            session: tokio::sync::Mutex::new(None),
            login_lock: tokio::sync::Mutex::new(()),
            tracks: Mutex::new((HashMap::new(), VecDeque::new())),
            on_stream,
            proxy,
        })
    }

    pub fn signed_in(&self) -> bool {
        self.creds.lock().unwrap().is_some()
    }

    pub fn account(&self) -> Option<Account> {
        let c = self.creds.lock().unwrap().clone()?;
        Some(Account {
            name: c.user.clone(),
            handle: c.user,
            base: None,
            server_name: None,
            kept: None,
        })
    }

    pub async fn logout(&self) -> bool {
        *self.creds.lock().unwrap() = None;
        *self.session.lock().await = None;
        {
            let mut t = self.tracks.lock().unwrap();
            t.0.clear();
            t.1.clear();
        }
        let _ = fs::remove_file(&self.file_path);
        true
    }

    async fn raw_rpc(
        &self,
        method: &str,
        qs: &[(&str, &str)],
        body: &Value,
        encrypt: bool,
    ) -> Result<Value, (i64, CoreError)> {
        let qs_str = {
            let mut ser = url::form_urlencoded::Serializer::new(String::new());
            ser.append_pair("method", method);
            for (k, v) in qs {
                ser.append_pair(k, v);
            }
            ser.finish()
        };
        let url = format!("{}?{}", self.base_url, qs_str);
        let payload = if encrypt {
            blowfish_ecb_encrypt_hex(PARTNER_ENCRYPT.as_bytes(), &body.to_string())
                .map_err(|e| (0, e))?
        } else {
            body.to_string()
        };

        let resp = self
            .client
            .post(&url)
            .header("Content-Type", "text/plain")
            .body(payload)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|_| (0, CoreError::upstream("Could not reach Pandora.")))?;

        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        let j: Value = serde_json::from_str(&text).map_err(|_| {
            (
                0,
                CoreError::upstream(format!("Pandora answered {status}, not an API answer.")),
            )
        })?;

        if j.get("stat").and_then(Value::as_str) != Some("ok") {
            let code = j.get("code").and_then(Value::as_i64).unwrap_or(0);
            let err = match code {
                1002 => CoreError::auth("Wrong e-mail or password."),
                12 => CoreError::auth("Pandora is only available in the United States."),
                1039 => CoreError::upstream("Pandora had too many station requests."),
                1006 => CoreError::not_found("Pandora station not found."),
                1005 => CoreError::validation("Maximum number of Pandora stations reached."),
                13 => CoreError::not_found("Pandora found nothing."),
                _ => {
                    let msg = j
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Pandora refused this request.");
                    CoreError::upstream(msg)
                }
            };
            return Err((code, err));
        }

        Ok(j.get("result").cloned().unwrap_or(Value::Null))
    }

    async fn login_with(&self, user: &str, pass: &str) -> CoreResult<PandoraSession> {
        let partner = self
            .raw_rpc(
                "auth.partnerLogin",
                &[],
                &json!({
                    "username": PARTNER_USER,
                    "password": PARTNER_PASS,
                    "deviceModel": PARTNER_MODEL,
                    "version": PARTNER_VERSION,
                    "includeUrls": true,
                }),
                false,
            )
            .await
            .map_err(|(_, e)| e)?;

        let partner_id = partner
            .get("partnerId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let partner_token = partner
            .get("partnerAuthToken")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let sync_enc = partner
            .get("syncTime")
            .and_then(Value::as_str)
            .unwrap_or("");
        let dec = blowfish_ecb_decrypt(PARTNER_DECRYPT.as_bytes(), sync_enc)?;
        let dec_str = String::from_utf8_lossy(dec.get(4..).unwrap_or(&[]));
        let theirs: i64 = dec_str
            .trim_end_matches('\0')
            .trim()
            .parse()
            .map_err(|_| CoreError::upstream("Invalid Pandora syncTime"))?;
        let sync_offset = chrono::Utc::now().timestamp() - theirs;
        let sync_now = chrono::Utc::now().timestamp() - sync_offset;

        let ures = self
            .raw_rpc(
                "auth.userLogin",
                &[
                    ("auth_token", partner_token.as_str()),
                    ("partner_id", partner_id.as_str()),
                ],
                &json!({
                    "loginType": "user",
                    "username": user,
                    "password": pass,
                    "partnerAuthToken": partner_token,
                    "syncTime": sync_now,
                }),
                true,
            )
            .await
            .map_err(|(code, e)| {
                if code == 1001 || code == 1002 {
                    CoreError::auth("Wrong e-mail or password.")
                } else {
                    e
                }
            })?;

        let user_id = ures
            .get("userId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let user_token = ures
            .get("userAuthToken")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let ses = PandoraSession {
            partner_id,
            user_id,
            user_token,
            sync_offset,
        };
        *self.session.lock().await = Some(ses.clone());
        Ok(ses)
    }

    async fn ensure_session(&self) -> CoreResult<PandoraSession> {
        let _guard = self.login_lock.lock().await;
        if let Some(s) = self.session.lock().await.clone() {
            return Ok(s);
        }
        let creds = self
            .creds
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| CoreError::auth("Sign in to Pandora first (library)."))?;
        self.login_with(&creds.user, &creds.pass).await
    }

    async fn call(&self, method: &str, body: Value, encrypt: bool) -> CoreResult<Value> {
        let mut ses = self.ensure_session().await?;
        for attempt in 0..2 {
            let mut payload = body.clone();
            if let Some(obj) = payload.as_object_mut() {
                obj.insert("userAuthToken".to_string(), json!(ses.user_token));
                obj.insert("syncTime".to_string(), json!(ses.sync_time()));
            }
            match self
                .raw_rpc(
                    method,
                    &[
                        ("auth_token", ses.user_token.as_str()),
                        ("partner_id", ses.partner_id.as_str()),
                        ("user_id", ses.user_id.as_str()),
                    ],
                    &payload,
                    encrypt,
                )
                .await
            {
                Ok(v) => return Ok(v),
                Err((1001, _)) if attempt == 0 => {
                    *self.session.lock().await = None;
                    ses = self.ensure_session().await?;
                }
                Err((_, e)) => return Err(e),
            }
        }
        Err(CoreError::auth("Pandora session expired"))
    }

    pub async fn set_login(&self, user: &str, pass: &str) -> CoreResult<Account> {
        let u = user.trim().to_string();
        if u.is_empty() || pass.is_empty() {
            return Err(CoreError::validation(
                "give your Pandora e-mail and password",
            ));
        }
        {
            let _guard = self.login_lock.lock().await;
            self.login_with(&u, pass).await?;
        }
        let creds = PandoraCreds {
            user: u.clone(),
            pass: pass.to_string(),
        };
        *self.creds.lock().unwrap() = Some(creds.clone());
        let kept = save_locked_json(&self.file_path, &creds, &self.locker, true)?;
        Ok(Account {
            name: u.clone(),
            handle: u,
            base: None,
            server_name: None,
            kept: Some(kept),
        })
    }

    pub async fn ping(&self) -> CoreResult<bool> {
        self.ensure_session().await?;
        Ok(true)
    }

    fn map_station(&self, st: &Value) -> Playlist {
        let qm = st.get("isQuickMix").and_then(Value::as_bool).unwrap_or(false);
        Playlist {
            id: st
                .get("stationToken")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            name: st
                .get("stationName")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            sub: if qm {
                "Shuffle • all your stations".to_string()
            } else {
                "Station".to_string()
            },
            img: st
                .get("artUrl")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            own: false,
            item_type: None,
            sharing: None,
            description: None,
            quick_mix: Some(qm),
            kind: None,
            num: None,
            owner_id: None,
            link: None,
        }
    }

    fn keep_track(&self, it: &Value, station_token: &str) -> Option<Track> {
        let map = it.get("audioUrlMap")?;
        let audio = ["highQuality", "mediumQuality", "lowQuality"]
            .iter()
            .find_map(|q| map.get(*q))
            .filter(|a| a.get("audioUrl").and_then(Value::as_str).is_some())?;
        let url = audio.get("audioUrl")?.as_str()?.to_string();
        let tid = it.get("trackToken")?.as_str()?.to_string();
        let artist = it
            .get("artistName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let art = it
            .get("albumArtUrl")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mut t = Track::new(
            tid.clone(),
            it.get("songName").and_then(Value::as_str).unwrap_or(""),
        );
        if !artist.is_empty() {
            t.artists = vec![artist];
        }
        t.album = it
            .get("albumName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        t.dur = it.get("trackLength").and_then(Value::as_u64).unwrap_or(0) * 1000;
        t.img = art.clone();
        t.img_large = art;
        t.station = Some(station_token.to_string());
        t.rating = Some(it.get("songRating").and_then(Value::as_i64).unwrap_or(0) as i32);
        t.kbps = Some(audio.get("bitrate").and_then(Value::as_u64).unwrap_or(0) as u32);

        let mut g = self.tracks.lock().unwrap();
        if !g.0.contains_key(&tid) {
            while g.1.len() >= TRACK_CAP {
                if let Some(old) = g.1.pop_front() {
                    g.0.remove(&old);
                }
            }
            g.1.push_back(tid.clone());
        }
        g.0.insert(
            tid,
            CachedTrack {
                url,
                track: t.clone(),
                station: station_token.to_string(),
                at: Instant::now(),
            },
        );
        Some(t)
    }

    pub async fn playlists(&self) -> CoreResult<Vec<Playlist>> {
        let res = self
            .call(
                "user.getStationList",
                json!({ "returnAllStations": true, "includeStationArtUrl": true }),
                true,
            )
            .await?;
        let mut stations: Vec<Playlist> = res
            .get("stations")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(|s| self.map_station(s)).collect())
            .unwrap_or_default();
        stations.sort_by_key(|p| !p.quick_mix.unwrap_or(false));
        Ok(stations)
    }

    pub async fn next_songs(&self, station_token: &str) -> CoreResult<Vec<Track>> {
        let res = self
            .call(
                "station.getPlaylist",
                json!({ "stationToken": station_token, "includeTrackLength": true }),
                true,
            )
            .await?;
        Ok(res
            .get("items")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter(|it| {
                        it.get("adToken").is_none_or(Value::is_null)
                            && it
                                .get("songName")
                                .and_then(Value::as_str)
                                .is_some_and(|s| !s.is_empty())
                    })
                    .filter_map(|it| self.keep_track(it, station_token))
                    .collect()
            })
            .unwrap_or_default())
    }

    pub async fn playlist(&self, id: &str) -> CoreResult<Vec<Track>> {
        if let Some(music_token) = id.strip_prefix("new:") {
            let created = self
                .call(
                    "station.createStation",
                    json!({ "musicToken": music_token }),
                    true,
                )
                .await?;
            let st_tok = created
                .get("stationToken")
                .and_then(Value::as_str)
                .ok_or_else(|| CoreError::upstream("Pandora did not make the station."))?;
            return self.next_songs(st_tok).await;
        }
        self.next_songs(id).await
    }

    pub async fn liked(&self) -> CoreResult<Vec<Track>> {
        let pls = self.playlists().await?;
        let qm = pls
            .into_iter()
            .find(|p| p.quick_mix.unwrap_or(false))
            .ok_or_else(|| {
                CoreError::not_found(
                    "Pandora has no Shuffle station for you yet: make a station first.",
                )
            })?;
        self.next_songs(&qm.id).await
    }

    pub async fn find_page(&self, q: &str) -> CoreResult<PageResult> {
        let res = self
            .call(
                "music.search",
                json!({ "searchText": q, "includeGenreStations": true }),
                true,
            )
            .await?;
        let mut items = Vec::new();
        let push_group = |arr: Option<&Value>, label: &str, name_key: &str, out: &mut Vec<Value>| {
            if let Some(list) = arr.and_then(Value::as_array) {
                for item in list {
                    let tok = item.get("musicToken").and_then(Value::as_str).unwrap_or("");
                    let name = item.get(name_key).and_then(Value::as_str).unwrap_or("");
                    if !tok.is_empty() && !name.is_empty() {
                        out.push(json!({
                            "type": "playlist",
                            "id": format!("new:{tok}"),
                            "name": name,
                            "sub": label,
                        }));
                    }
                }
            }
        };
        push_group(
            res.get("artists"),
            "New station • from the artist",
            "artistName",
            &mut items,
        );
        push_group(
            res.get("songs"),
            "New station • from the song",
            "songName",
            &mut items,
        );
        push_group(
            res.get("genreStations"),
            "New station • genre",
            "stationName",
            &mut items,
        );
        Ok(PageResult { items, next: None })
    }

    pub async fn home(&self) -> CoreResult<Vec<Shelf>> {
        let (st_res, gen_res) = tokio::join!(
            self.call(
                "user.getStationList",
                json!({ "returnAllStations": true, "includeStationArtUrl": true }),
                true,
            ),
            self.call("station.getGenreStations", json!({}), true),
        );
        let raw_stations = st_res?
            .get("stations")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut mapped_stations: Vec<Playlist> =
            raw_stations.iter().map(|s| self.map_station(s)).collect();
        mapped_stations.sort_by_key(|p| !p.quick_mix.unwrap_or(false));

        let mut shelves = Vec::new();
        if !mapped_stations.is_empty() {
            shelves.push(Shelf {
                title: "Your stations".to_string(),
                items: mapped_stations.into_iter().map(|p| json!(p)).collect(),
                more: None,
            });
        }

        if let Ok(gr) = gen_res {
            let cats = gr
                .get("categories")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for cat in top_genres(&raw_stations, &cats, 9) {
                let title = cat
                    .get("categoryName")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let items: Vec<Value> = cat
                    .get("stations")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|g| {
                                let tok = g.get("stationToken").and_then(Value::as_str)?;
                                let name = g.get("stationName").and_then(Value::as_str)?;
                                Some(json!({
                                    "type": "playlist",
                                    "id": format!("new:{tok}"),
                                    "name": name,
                                    "sub": "New station • genre",
                                }))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if !title.is_empty() && !items.is_empty() {
                    shelves.push(Shelf {
                        title,
                        items,
                        more: None,
                    });
                }
            }
        }
        Ok(shelves)
    }

    pub async fn delete_station(&self, id: &str) -> CoreResult<bool> {
        self.call("station.deleteStation", json!({ "stationToken": id }), true)
            .await?;
        Ok(true)
    }

    pub async fn rate(&self, id: &str, up: bool) -> CoreResult<bool> {
        let station = {
            let g = self.tracks.lock().unwrap();
            g.0.get(id).map(|t| t.station.clone())
        }
        .ok_or_else(|| {
            CoreError::validation("Pandora only rates songs it played in this session.")
        })?;
        self.call(
            "station.addFeedback",
            json!({
                "stationToken": station,
                "trackToken": id,
                "isPositive": up,
            }),
            true,
        )
        .await?;
        if let Some(entry) = self.tracks.lock().unwrap().0.get_mut(id) {
            entry.track.rating = Some(if up { 1 } else { -1 });
        }
        Ok(true)
    }

    pub async fn tired(&self, id: &str) -> CoreResult<bool> {
        self.call("user.sleepSong", json!({ "trackToken": id }), true)
            .await?;
        Ok(true)
    }

    pub fn stream(&self, id: &str) -> Value {
        let entry = {
            let mut g = self.tracks.lock().unwrap();
            let found = g.0.get(id).cloned();
            if let Some(ref e) = found {
                if e.at.elapsed() > TRACK_TTL {
                    let st = e.station.clone();
                    g.0.remove(id);
                    return json!({ "expired": true, "station": st });
                }
            }
            found
        };
        let Some(e) = entry else {
            return json!({ "expired": true });
        };
        (self.on_stream)();
        let final_url = match &self.proxy {
            Some((reg, port)) if *port > 0 => reg.proxied_url(*port, &e.url),
            _ => e.url,
        };
        json!({
            "url": final_url,
            "hls": false,
            "track": e.track,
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
            "signedIn" => Ok(json!(self.signed_in())),
            "setLogin" => Ok(serde_json::to_value(
                self.set_login(&str_arg(0), &str_arg(1)).await?,
            )?),
            "logout" => Ok(json!(self.logout().await)),
            "account" => Ok(serde_json::to_value(self.account())?),
            "ping" => Ok(json!(self.ping().await?)),
            "playlists" => Ok(serde_json::to_value(self.playlists().await?)?),
            "playlist" => Ok(serde_json::to_value(self.playlist(&str_arg(0)).await?)?),
            "more" => Ok(serde_json::to_value(self.next_songs(&str_arg(0)).await?)?),
            "liked" => Ok(serde_json::to_value(self.liked().await?)?),
            "findPage" => Ok(serde_json::to_value(self.find_page(&str_arg(0)).await?)?),
            "home" => Ok(serde_json::to_value(self.home().await?)?),
            "deleteStation" => Ok(json!(self.delete_station(&str_arg(0)).await?)),
            "rate" => {
                let up = args.get(1).and_then(Value::as_bool).unwrap_or(false);
                Ok(json!(self.rate(&str_arg(0), up).await?))
            }
            "like" => {
                for id in str_vec(0) {
                    self.rate(&id, true).await?;
                }
                Ok(json!(true))
            }
            "unlike" => {
                for id in str_vec(0) {
                    self.rate(&id, false).await?;
                }
                Ok(json!(true))
            }
            "tired" => Ok(json!(self.tired(&str_arg(0)).await?)),
            "stream" => Ok(self.stream(&str_arg(0))),
            _ => Err(CoreError::validation("unknown Pandora call")),
        }
    }
}
