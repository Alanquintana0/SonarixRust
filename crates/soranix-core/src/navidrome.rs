use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use md5::{Digest, Md5};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::error::{CoreError, CoreResult};
use crate::models::{
    reorder_ids, Account, Album, Artist, LyricsResult, MoveTarget, PageResult, Playlist, Shelf,
    ShelfMore, StreamInfo, Track,
};
use crate::storage::{load_locked_json, save_locked_json, SecretLocker};

const API_VERSION: &str = "1.16.1";
const CLIENT_NAME: &str = "Soranix";
const PAGE_SIZE: usize = 40;
const HOME_PAGE_SIZE: usize = 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NavidromeLogin {
    pub base: String,
    pub user: String,
    pub salt: String,
    pub token: String,
    #[serde(default)]
    pub server: String,
    #[serde(default)]
    pub server_version: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    certificate: String,
    #[serde(skip)]
    trusted_client: Option<Arc<reqwest::Client>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileDownloadInfo {
    pub url: String,
    pub suffix: String,
    pub size: u64,
}

impl NavidromeLogin {
    fn prepare_client(&mut self) -> CoreResult<()> {
        if self.certificate.is_empty() {
            return Ok(());
        }
        if !self.base.starts_with("https://") {
            return Err(CoreError::validation("A trusted certificate requires an HTTPS address."));
        }
        let pem = self.certificate.trim();
        let invalid = || CoreError::validation("Choose one valid PEM certificate without a private key.");
        let body = pem.strip_prefix("-----BEGIN CERTIFICATE-----")
            .and_then(|s| s.strip_suffix("-----END CERTIFICATE-----"))
            .ok_or_else(invalid)?;
        if pem.len() > 65536 || body.contains('-') {
            return Err(invalid());
        }
        let mut certs = reqwest::Certificate::from_pem_bundle(pem.as_bytes())
            .map_err(|_| invalid())?;
        let cert = certs.pop().ok_or_else(invalid)?;
        // Only this login uses the extra root. Never follow a redirect to another origin.
        let client = reqwest::Client::builder()
            .https_only(true)
            .add_root_certificate(cert)
            .redirect(reqwest::redirect::Policy::none())
            .build().map_err(|_| invalid())?;
        self.trusted_client = Some(Arc::new(client));
        Ok(())
    }
}

pub struct NavidromeClient {
    proxy: Arc<crate::http_server::StreamProxyRegistry>,
    file_path: PathBuf,
    locker: Arc<dyn SecretLocker>,
    client: reqwest::Client,
    login: Mutex<Option<NavidromeLogin>>,
}

impl NavidromeClient {
    pub fn new(
        user_data: PathBuf,
        locker: Arc<dyn SecretLocker>,
        client: reqwest::Client,
        proxy: Arc<crate::http_server::StreamProxyRegistry>,
    ) -> Arc<Self> {
        Arc::new(Self {
            proxy,
            file_path: user_data.join("navidrome.json"),
            locker,
            client,
            login: Mutex::new(None),
        })
    }

    fn load(&self) -> Option<NavidromeLogin> {
        let mut g = self.login.lock().unwrap();
        if g.is_none() {
            let mut login = load_locked_json::<NavidromeLogin>(&self.file_path, &self.locker)?;
            login.prepare_client().ok()?;
            *g = Some(login);
        }
        g.clone()
    }

    fn save(&self, login: &NavidromeLogin) -> CoreResult<()> {
        save_locked_json(&self.file_path, login, &self.locker, false)?;
        *self.login.lock().unwrap() = Some(login.clone());
        Ok(())
    }

    pub fn signed_in(&self) -> bool {
        self.load().is_some()
    }

    pub fn base(&self) -> String {
        self.load().map(|l| l.base).unwrap_or_default()
    }

    pub fn account(&self) -> Option<Account> {
        let l = self.load()?;
        let host = Url::parse(&l.base)
            .ok()
            .and_then(|u| u.host_str().map(String::from))
            .unwrap_or_else(|| l.base.clone());
        Some(Account {
            name: l.user.clone(),
            handle: format!("{}@{}", l.user, host),
            base: Some(l.base),
            server_name: None,
            kept: None,
        })
    }

    pub fn logout(&self) -> bool {
        *self.login.lock().unwrap() = None;
        let _ = fs::remove_file(&self.file_path);
        true
    }

    pub async fn set_login(
        &self,
        url: &str,
        user: &str,
        pass: &str,
        certificate: String,
    ) -> CoreResult<Account> {
        let base = clean_base(url)?;
        let u = user.trim().to_string();
        if u.is_empty() || pass.is_empty() {
            return Err(CoreError::validation("give the user name and password"));
        }
        let mut salt_bytes = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut salt_bytes);
        let salt = hex::encode(salt_bytes);
        let token = hex::encode(Md5::digest(format!("{pass}{salt}").as_bytes()));
        let mut login = NavidromeLogin {
            base: base.clone(),
            user: u.clone(),
            salt,
            token,
            server: String::new(),
            server_version: String::new(),
            certificate,
            trusted_client: None,
        };
        login.prepare_client()?;
        let res = self.call_with(&login, "ping", &[]).await?;
        login.server = res
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        login.server_version = res
            .get("serverVersion")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        self.save(&login)?;
        let host = Url::parse(&base)
            .ok()
            .and_then(|u| u.host_str().map(String::from))
            .unwrap_or_else(|| base.clone());
        Ok(Account {
            name: u.clone(),
            handle: format!("{u}@{host}"),
            base: Some(base),
            server_name: None,
            kept: None,
        })
    }

    pub async fn ping(&self) -> CoreResult<bool> {
        self.call("ping", &[]).await?;
        Ok(true)
    }

    async fn call(&self, method: &str, params: &[(&str, String)]) -> CoreResult<Value> {
        let login = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        self.call_with(&login, method, params).await
    }

    async fn call_with(
        &self,
        l: &NavidromeLogin,
        method: &str,
        params: &[(&str, String)],
    ) -> CoreResult<Value> {
        let mut form: Vec<(String, String)> = vec![
            ("u".to_string(), l.user.clone()),
            ("t".to_string(), l.token.clone()),
            ("s".to_string(), l.salt.clone()),
            ("v".to_string(), API_VERSION.to_string()),
            ("c".to_string(), CLIENT_NAME.to_string()),
            ("f".to_string(), "json".to_string()),
        ];
        for (k, v) in params {
            form.push(((*k).to_string(), v.clone()));
        }

        let endpoint = format!("{}/rest/{method}", l.base);
        let resp = l.trusted_client.as_deref().unwrap_or(&self.client)
            .post(&endpoint)
            .form(&form)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .map_err(|err| {
                // Keep request URLs and authentication parameters out of diagnostics.
                let mut cause = std::error::Error::source(&err);
                while let Some(source) = cause {
                    if source.to_string().to_ascii_lowercase().contains("certificate") {
                        return CoreError::upstream(format!(
                            "Could not verify the HTTPS certificate for {}. Check the server certificate chain and trusted issuer.",
                            l.base
                        ));
                    }
                    cause = source.source();
                }
                if err.is_timeout() {
                    return CoreError::upstream(format!("Connection to {} timed out.", l.base));
                }
                CoreError::upstream(format!("Could not reach the server at {}.", l.base))
            })?;

        let status = resp.status();
        if status.as_u16() == 404 {
            return Err(CoreError::not_found(
                "That address has no Subsonic API (is it the Navidrome address?)",
            ));
        }
        let body = resp.text().await.map_err(|_| {
            CoreError::upstream(format!(
                "The server answered {}, not a Subsonic answer.",
                status.as_u16()
            ))
        })?;
        let parsed: Value = serde_json::from_str(&body).map_err(|_| {
            CoreError::upstream(format!(
                "The server answered {}, not a Subsonic answer.",
                status.as_u16()
            ))
        })?;
        let Some(sub) = parsed.get("subsonic-response") else {
            return Err(CoreError::upstream("The server gave no Subsonic answer."));
        };
        if sub.get("status").and_then(Value::as_str) != Some("ok") {
            let err = sub.get("error");
            let code = err.and_then(|e| e.get("code")).and_then(Value::as_i64).unwrap_or(0);
            let msg = err
                .and_then(|e| e.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("The server refused this request.");
            return Err(match code {
                40 | 41 => CoreError::auth("Wrong user name or password."),
                70 => CoreError::not_found("The server could not find this."),
                _ => CoreError::upstream(msg),
            });
        }
        Ok(sub.clone())
    }

    fn link(&self, l: &NavidromeLogin, method: &str, extra: &[(&str, String)]) -> String {
        let mut qs = url::form_urlencoded::Serializer::new(String::new());
        qs.append_pair("u", &l.user)
            .append_pair("t", &l.token)
            .append_pair("s", &l.salt)
            .append_pair("v", API_VERSION)
            .append_pair("c", CLIENT_NAME);
        for (k, v) in extra {
            qs.append_pair(k, v);
        }
        let url = format!("{}/rest/{method}?{}", l.base, qs.finish());
        // GStreamer does not share the Rust client's private trust store.
        if let Some(client) = &l.trusted_client {
            if let Some(token) = self.proxy.register_with_client(&url, Some(Arc::downgrade(client))) {
                let port = crate::http_server::MAIN_PORT;
                return format!("http://127.0.0.1:{port}/proxy/stream/{token}");
            }
        }
        url
    }

    fn cover_url(&self, l: &NavidromeLogin, id: &str, size: u32) -> String {
        if id.is_empty() {
            String::new()
        } else {
            self.link(l, "getCoverArt", &[("id", id.to_string()), ("size", size.to_string())])
        }
    }

    pub async fn fetch_cover(&self, url: &str) -> Option<Vec<u8>> {
        let l = self.load()?;
        let upstream = if let Ok(parsed) = Url::parse(url) {
            if parsed.host_str() == Some("127.0.0.1")
                && parsed.path().starts_with("/proxy/stream/")
            {
                let token = parsed.path().strip_prefix("/proxy/stream/")?;
                self.proxy.lookup(token)?
            } else {
                url.to_string()
            }
        } else {
            return None;
        };
        let http = l.trusted_client.as_deref().unwrap_or(&self.client);
        let fetch_bytes = |target: String| async move {
            let mut resp = http
                .get(&target)
                .header(reqwest::header::ACCEPT, "image/jpeg, image/png, image/*;q=0.5")
                .timeout(Duration::from_secs(15))
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?;
            let mut bytes = Vec::new();
            while let Some(chunk) = resp.chunk().await.ok()? {
                if bytes.len() + chunk.len() > 8 * 1024 * 1024 {
                    return None;
                }
                bytes.extend_from_slice(&chunk);
            }
            (!bytes.is_empty()).then_some(bytes)
        };
        let bytes = fetch_bytes(upstream.clone()).await?;
        let is_webp = bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP";
        if is_webp {
            if let Ok(mut parsed) = Url::parse(&upstream) {
                let pairs: Vec<(String, String)> = parsed
                    .query_pairs()
                    .filter(|(k, _)| k != "size")
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                parsed.query_pairs_mut().clear().extend_pairs(pairs);
                if let Some(orig) = fetch_bytes(parsed.to_string()).await {
                    return Some(orig);
                }
            }
        }
        Some(bytes)
    }

    fn map_song(&self, l: &NavidromeLogin, s: &Value) -> Option<Track> {
        if s.get("isDir").and_then(Value::as_bool).unwrap_or(false)
            || s.get("isVideo").and_then(Value::as_bool).unwrap_or(false)
        {
            return None;
        }
        let id = val_str(s.get("id"));
        if id.is_empty() {
            return None;
        }
        let title = val_str(s.get("title"));
        let mut artists: Vec<String> = s
            .get("artists")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| a.get("name").and_then(Value::as_str).map(String::from))
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        if artists.is_empty() {
            let fallback = ["artist", "displayArtist", "albumArtist", "displayAlbumArtist"]
                .iter()
                .map(|key| val_str(s.get(*key)))
                .find(|value| !value.trim().is_empty())
                .unwrap_or_default();
            if !fallback.is_empty() {
                artists.push(fallback);
            }
        }
        let cover_id = val_str(s.get("coverArt"));
        let dur = s
            .get("duration")
            .and_then(Value::as_f64)
            .map(|d| (d * 1000.0).round() as u64)
            .unwrap_or(0);
        let mut t = Track::new(id, title);
        t.artists = artists;
        t.album = val_str(s.get("album"));
        t.dur = dur;
        t.img = self.cover_url(l, &cover_id, 64);
        t.img_large = self.cover_url(l, &cover_id, 600);
        t.album_id = Some(val_str(s.get("albumId")));
        t.artist_id = Some(val_str(s.get("artistId")));
        t.starred = Some(s.get("starred").is_some_and(|v| !v.is_null() && v != false));
        Some(t)
    }

    fn map_songs(&self, l: &NavidromeLogin, list: Option<&Value>) -> Vec<Track> {
        list.and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(|x| self.map_song(l, x)).collect())
            .unwrap_or_default()
    }

    fn map_album(&self, l: &NavidromeLogin, a: &Value) -> Album {
        let id = val_str(a.get("id"));
        let name = val_str(a.get("name").or_else(|| a.get("title")));
        let artist = val_str(a.get("artist").or_else(|| a.get("displayArtist")));
        let year = a.get("year").and_then(Value::as_i64).map(|y| y.to_string()).unwrap_or_default();
        let sub = ["Album".to_string(), artist, year]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" • ");
        let cover_id = val_str(a.get("coverArt"));
        Album {
            item_type: "album".to_string(),
            id,
            name,
            sub,
            img: self.cover_url(l, &cover_id, 200),
            img_large: self.cover_url(l, &cover_id, 600),
        }
    }

    fn map_artist(&self, l: &NavidromeLogin, a: &Value) -> Artist {
        let id = val_str(a.get("id"));
        let name = val_str(a.get("name"));
        let count = a.get("albumCount").and_then(Value::as_u64).unwrap_or(0);
        let sub = if count > 0 {
            format!("{count} album{}", if count == 1 { "" } else { "s" })
        } else {
            String::new()
        };
        let cov = val_str(a.get("coverArt").or_else(|| a.get("id")));
        Artist {
            item_type: "artist".to_string(),
            id,
            name,
            sub,
            img: self.cover_url(l, &cov, 200),
            img_large: self.cover_url(l, &cov, 600),
        }
    }

    fn map_playlist(&self, l: &NavidromeLogin, p: &Value) -> Playlist {
        let id = val_str(p.get("id"));
        let name = val_str(p.get("name"));
        let owner = val_str(p.get("owner"));
        let own = owner.is_empty() || owner == l.user;
        let owner_part = if !own { owner } else { String::new() };
        let count = p.get("songCount").and_then(Value::as_u64).unwrap_or(0);
        let count_part = format!("{count} song{}", if count == 1 { "" } else { "s" });
        let sub = ["Playlist".to_string(), owner_part, count_part]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" • ");
        let cov = val_str(p.get("coverArt"));
        let is_pub = p.get("public").and_then(Value::as_bool).unwrap_or(false);
        Playlist {
            id,
            name,
            sub,
            img: self.cover_url(l, &cov, 200),
            own,
            item_type: None,
            sharing: Some(if is_pub { "public" } else { "private" }.to_string()),
            description: Some(val_str(p.get("comment"))),
            quick_mix: None,
            kind: None,
            num: None,
            owner_id: None,
            link: None,
        }
    }

    pub async fn find_page(&self, q: &str, filter: &str, next: Option<&str>) -> CoreResult<PageResult> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let off: usize = next.and_then(|s| s.parse().ok()).unwrap_or(0);
        let page_s = PAGE_SIZE.to_string();
        let (sc, ac, rc) = match filter {
            "albums" => ("0", page_s.as_str(), "0"),
            "artists" => ("0", "0", page_s.as_str()),
            _ => (page_s.as_str(), "0", "0"),
        };
        let res = self
            .call_with(
                &l,
                "search3",
                &[
                    ("query", q.to_string()),
                    ("songCount", sc.to_string()),
                    ("songOffset", off.to_string()),
                    ("albumCount", ac.to_string()),
                    ("albumOffset", off.to_string()),
                    ("artistCount", rc.to_string()),
                    ("artistOffset", off.to_string()),
                ],
            )
            .await?;
        let sr = res.get("searchResult3").unwrap_or(&Value::Null);
        let items: Vec<Value> = match filter {
            "albums" => sr
                .get("album")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().map(|a| json!(self.map_album(&l, a))).collect())
                .unwrap_or_default(),
            "artists" => sr
                .get("artist")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().map(|a| json!(self.map_artist(&l, a))).collect())
                .unwrap_or_default(),
            _ => self
                .map_songs(&l, sr.get("song"))
                .into_iter()
                .map(|t| json!(t))
                .collect(),
        };
        let next_tok = if items.len() >= PAGE_SIZE {
            Some((off + PAGE_SIZE).to_string())
        } else {
            None
        };
        Ok(PageResult {
            items,
            next: next_tok,
        })
    }

    pub async fn all_songs(&self, next: Option<&str>) -> CoreResult<PageResult> {
        const ALL_PAGE: usize = 200;
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let off: usize = next.and_then(|s| s.parse().ok()).unwrap_or(0);
        let page_s = ALL_PAGE.to_string();
        let res = self
            .call_with(
                &l,
                "search3",
                &[
                    ("query", String::new()),
                    ("songCount", page_s),
                    ("songOffset", off.to_string()),
                    ("albumCount", "0".to_string()),
                    ("artistCount", "0".to_string()),
                ],
            )
            .await?;
        let sr = res.get("searchResult3").unwrap_or(&Value::Null);
        let items: Vec<Value> = self
            .map_songs(&l, sr.get("song"))
            .into_iter()
            .map(|t| json!(t))
            .collect();
        let next_tok = if items.len() >= ALL_PAGE {
            Some((off + ALL_PAGE).to_string())
        } else {
            None
        };
        Ok(PageResult {
            items,
            next: next_tok,
        })
    }

    pub async fn home(&self) -> CoreResult<Vec<Shelf>> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let types = [
            ("newest", "Recently added"),
            ("recent", "Recently played"),
            ("frequent", "Most played"),
            ("starred", "Starred albums"),
            ("random", "Random albums"),
        ];
        let param_sets: Vec<[(&str, String); 3]> = types
            .iter()
            .map(|(ty, _)| {
                [
                    ("type", (*ty).to_string()),
                    ("size", HOME_PAGE_SIZE.to_string()),
                    ("offset", "0".to_string()),
                ]
            })
            .collect();
        let rand_params = [("size", HOME_PAGE_SIZE.to_string())];
        let mut futs = Vec::new();
        for ps in &param_sets {
            futs.push(self.call_with(&l, "getAlbumList2", ps));
        }
        let rand_fut = self.call_with(&l, "getRandomSongs", &rand_params);

        let (r0, r1, r2, r3, r4, r_rand) = tokio::join!(
            futs.remove(0),
            futs.remove(0),
            futs.remove(0),
            futs.remove(0),
            futs.remove(0),
            rand_fut
        );

        let album_res = [r0?, r1?, r2?, r3?, r4?];
        let mut shelves = Vec::new();
        for (idx, (ty, title)) in types.iter().enumerate() {
            let items: Vec<Value> = album_res[idx]
                .get("albumList2")
                .and_then(|x| x.get("album"))
                .and_then(Value::as_array)
                .map(|arr| arr.iter().map(|a| json!(self.map_album(&l, a))).collect())
                .unwrap_or_default();
            if !items.is_empty() {
                shelves.push(Shelf {
                    title: (*title).to_string(),
                    items,
                    more: Some(ShelfMore {
                        id: (*ty).to_string(),
                        params: None,
                    }),
                });
            }
            if idx == 0 {
                if let Ok(rr) = &r_rand {
                    let songs: Vec<Value> = self
                        .map_songs(&l, rr.get("randomSongs").and_then(|x| x.get("song")))
                        .into_iter()
                        .map(|t| json!(t))
                        .collect();
                    if !songs.is_empty() {
                        shelves.push(Shelf {
                            title: "Random songs".to_string(),
                            items: songs,
                            more: Some(ShelfMore {
                                id: "randomSongs".to_string(),
                                params: None,
                            }),
                        });
                    }
                }
            }
        }
        Ok(shelves)
    }

    pub async fn shelf_more(&self, id: &str, next: Option<&str>) -> CoreResult<PageResult> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let (kind, off) = match next.and_then(|s| s.split_once(':')) {
            Some((k, o)) => (k, o.parse::<usize>().unwrap_or(HOME_PAGE_SIZE)),
            None => (id, HOME_PAGE_SIZE),
        };
        if kind == "randomSongs" {
            let r = self
                .call_with(&l, "getRandomSongs", &[("size", HOME_PAGE_SIZE.to_string())])
                .await?;
            let items: Vec<Value> = self
                .map_songs(&l, r.get("randomSongs").and_then(|x| x.get("song")))
                .into_iter()
                .map(|t| json!(t))
                .collect();
            return Ok(PageResult {
                items,
                next: Some("randomSongs:0".to_string()),
            });
        }
        if !matches!(kind, "newest" | "recent" | "frequent" | "starred" | "random") {
            return Err(CoreError::validation("unknown section"));
        }
        let api_off = if kind == "random" { 0 } else { off };
        let r = self
            .call_with(
                &l,
                "getAlbumList2",
                &[
                    ("type", kind.to_string()),
                    ("size", HOME_PAGE_SIZE.to_string()),
                    ("offset", api_off.to_string()),
                ],
            )
            .await?;
        let items: Vec<Value> = r
            .get("albumList2")
            .and_then(|x| x.get("album"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(|a| json!(self.map_album(&l, a))).collect())
            .unwrap_or_default();
        let next_tok = if items.len() >= HOME_PAGE_SIZE {
            Some(format!("{kind}:{}", off + HOME_PAGE_SIZE))
        } else {
            None
        };
        Ok(PageResult {
            items,
            next: next_tok,
        })
    }

    pub async fn album(&self, id: &str) -> CoreResult<Vec<Track>> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let r = self.call_with(&l, "getAlbum", &[("id", id.to_string())]).await?;
        Ok(self.map_songs(&l, r.get("album").and_then(|a| a.get("song"))))
    }

    pub async fn artist(&self, id: &str) -> CoreResult<Vec<Track>> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let r = self.call_with(&l, "getArtist", &[("id", id.to_string())]).await?;
        let art = r.get("artist").unwrap_or(&Value::Null);
        let mut albums: Vec<(i64, String)> = art
            .get("album")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|a| {
                        (
                            a.get("year").and_then(Value::as_i64).unwrap_or(0),
                            val_str(a.get("id")),
                        )
                    })
                    .filter(|(_, aid)| !aid.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        albums.sort_by_key(|a| std::cmp::Reverse(a.0));
        albums.truncate(40);

        let mut out = Vec::new();
        for chunk in albums.chunks(6) {
            let mut batch = Vec::new();
            for (_, aid) in chunk {
                batch.push(self.album(aid));
            }
            for songs in futures_util::future::join_all(batch).await.into_iter().flatten() {
                out.extend(songs);
            }
        }

        if out.is_empty() {
            let name = val_str(art.get("name"));
            if !name.is_empty() {
                let sr = self
                    .call_with(
                        &l,
                        "search3",
                        &[
                            ("query", name.clone()),
                            ("songCount", "300".to_string()),
                            ("albumCount", "0".to_string()),
                            ("artistCount", "0".to_string()),
                        ],
                    )
                    .await?;
                let lower_name = name.to_ascii_lowercase();
                let all = self.map_songs(&l, sr.get("searchResult3").and_then(|x| x.get("song")));
                out = all
                    .into_iter()
                    .filter(|s| {
                        s.artist_id.as_deref() == Some(id)
                            || s.artists
                                .iter()
                                .any(|a| a.to_ascii_lowercase() == lower_name)
                    })
                    .collect();
            }
        }
        Ok(out)
    }

    pub async fn playlist(&self, id: &str) -> CoreResult<Vec<Track>> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let r = self
            .call_with(&l, "getPlaylist", &[("id", id.to_string())])
            .await?;
        Ok(self.map_songs(&l, r.get("playlist").and_then(|p| p.get("entry"))))
    }

    pub async fn liked(&self) -> CoreResult<Vec<Track>> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let r = self.call_with(&l, "getStarred2", &[]).await?;
        let mut songs = self.map_songs(&l, r.get("starred2").and_then(|x| x.get("song")));
        if songs.is_empty() {
            if let Ok(r1) = self.call_with(&l, "getStarred", &[]).await {
                songs = self.map_songs(&l, r1.get("starred").and_then(|x| x.get("song")));
            }
        }
        Ok(songs)
    }

    pub async fn playlists(&self) -> CoreResult<Vec<Playlist>> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let r = self.call_with(&l, "getPlaylists", &[]).await?;
        Ok(r.get("playlists")
            .and_then(|x| x.get("playlist"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(|p| self.map_playlist(&l, p)).collect())
            .unwrap_or_default())
    }

    pub async fn starred_more(&self) -> CoreResult<Value> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let r = self.call_with(&l, "getStarred2", &[]).await?;
        let st = r.get("starred2").unwrap_or(&Value::Null);

        let mut albums_raw: Vec<&Value> = st
            .get("album")
            .and_then(Value::as_array)
            .map(|a| a.iter().collect())
            .unwrap_or_default();
        let mut artists_raw: Vec<&Value> = st
            .get("artist")
            .and_then(Value::as_array)
            .map(|a| a.iter().collect())
            .unwrap_or_default();

        let fallback = if albums_raw.is_empty() || artists_raw.is_empty() {
            self.call_with(&l, "getStarred", &[]).await.ok()
        } else {
            None
        };
        if let Some(ref r1) = fallback {
            let st1 = r1.get("starred").unwrap_or(&Value::Null);
            if albums_raw.is_empty() {
                albums_raw = st1
                    .get("album")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().collect())
                    .unwrap_or_default();
            }
            if artists_raw.is_empty() {
                artists_raw = st1
                    .get("artist")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().collect())
                    .unwrap_or_default();
            }
        }

        albums_raw.sort_by_key(|a| std::cmp::Reverse(val_str(a.get("starred"))));
        let albums: Vec<Album> = albums_raw.into_iter().map(|a| self.map_album(&l, a)).collect();

        artists_raw.sort_by_key(|a| std::cmp::Reverse(val_str(a.get("starred"))));
        let artists: Vec<Artist> = artists_raw
            .into_iter()
            .map(|a| self.map_artist(&l, a))
            .collect();

        Ok(json!({ "albums": albums, "artists": artists }))
    }

    pub async fn star_item(&self, kind: &str, id: &str, on: bool) -> CoreResult<bool> {
        let key = match kind {
            "album" => "albumId",
            "artist" => "artistId",
            _ => return Err(CoreError::validation("only albums and artists")),
        };
        let method = if on { "star" } else { "unstar" };
        self.call(method, &[(key, id.to_string())]).await?;
        Ok(true)
    }

    pub async fn like(&self, ids: &[String]) -> CoreResult<bool> {
        let params: Vec<(&str, String)> = ids.iter().map(|id| ("id", id.clone())).collect();
        self.call("star", &params).await?;
        Ok(true)
    }

    pub async fn unlike(&self, ids: &[String]) -> CoreResult<bool> {
        let params: Vec<(&str, String)> = ids.iter().map(|id| ("id", id.clone())).collect();
        self.call("unstar", &params).await?;
        Ok(true)
    }

    async fn own_playlist(&self, l: &NavidromeLogin, id: &str) -> CoreResult<Value> {
        let r = self
            .call_with(l, "getPlaylist", &[("id", id.to_string())])
            .await?;
        let pl = r
            .get("playlist")
            .cloned()
            .ok_or_else(|| CoreError::not_found("The server could not find this."))?;
        let owner = val_str(pl.get("owner"));
        if !owner.is_empty() && owner != l.user {
            return Err(CoreError::auth("this isn't your playlist"));
        }
        Ok(pl)
    }

    pub async fn new_playlist(&self, title: &str, ids: &[String]) -> CoreResult<Playlist> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let name: String = title.trim().chars().take(200).collect();
        if name.is_empty() {
            return Err(CoreError::validation("give the playlist a name"));
        }
        let mut params = vec![("name", name.clone())];
        for id in ids {
            params.push(("songId", id.clone()));
        }
        let r = self.call_with(&l, "createPlaylist", &params).await?;
        let pl = if let Some(p) = r.get("playlist").cloned() {
            p
        } else {
            let list = self.call_with(&l, "getPlaylists", &[]).await?;
            list.get("playlists")
                .and_then(|x| x.get("playlist"))
                .and_then(Value::as_array)
                .and_then(|arr| arr.iter().find(|p| val_str(p.get("name")) == name).cloned())
                .ok_or_else(|| CoreError::upstream("the server did not make the playlist"))?
        };
        let mut mapped = self.map_playlist(&l, &pl);
        mapped.item_type = Some("playlist".to_string());
        Ok(mapped)
    }

    pub async fn add_to_playlist(&self, id: &str, ids: &[String]) -> CoreResult<bool> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let pl = self.own_playlist(&l, id).await?;
        let have: HashSet<String> = pl
            .get("entry")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(|s| val_str(s.get("id"))).collect())
            .unwrap_or_default();
        let add: Vec<String> = ids
            .iter()
            .filter(|x| !have.contains(x.as_str()))
            .cloned()
            .collect();
        if !add.is_empty() {
            let mut params = vec![("playlistId", id.to_string())];
            for s in add {
                params.push(("songIdToAdd", s));
            }
            self.call_with(&l, "updatePlaylist", &params).await?;
        }
        Ok(true)
    }

    pub async fn edit_playlist(&self, id: &str, change: &Value) -> CoreResult<Playlist> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let mut pl = self.own_playlist(&l, id).await?;
        let mut params = vec![("playlistId", id.to_string())];
        if let Some(t) = change.get("title").and_then(Value::as_str) {
            let name: String = t.trim().chars().take(200).collect();
            if name.is_empty() {
                return Err(CoreError::validation("give the playlist a name"));
            }
            params.push(("name", name.clone()));
            pl["name"] = json!(name);
        }
        if let Some(desc) = change.get("description").and_then(Value::as_str) {
            params.push(("comment", desc.to_string()));
            pl["comment"] = json!(desc);
        }
        if let Some(sharing) = change.get("sharing").and_then(Value::as_str) {
            let is_pub = sharing == "public";
            params.push(("public", is_pub.to_string()));
            pl["public"] = json!(is_pub);
        }
        self.call_with(&l, "updatePlaylist", &params).await?;
        let mut mapped = self.map_playlist(&l, &pl);
        mapped.item_type = Some("playlist".to_string());
        Ok(mapped)
    }

    pub async fn delete_playlist(&self, id: &str) -> CoreResult<bool> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        self.own_playlist(&l, id).await?;
        self.call_with(&l, "deletePlaylist", &[("id", id.to_string())])
            .await?;
        Ok(true)
    }

    pub async fn remove_from_playlist(&self, id: &str, ids: &[String]) -> CoreResult<usize> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let pl = self.own_playlist(&l, id).await?;
        let pick: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut at = Vec::new();
        if let Some(entries) = pl.get("entry").and_then(Value::as_array) {
            for (idx, e) in entries.iter().enumerate() {
                if pick.contains(val_str(e.get("id")).as_str()) {
                    at.push(idx);
                }
            }
        }
        let count = at.len();
        if count > 0 {
            let mut params = vec![("playlistId", id.to_string())];
            for idx in at {
                params.push(("songIndexToRemove", idx.to_string()));
            }
            self.call_with(&l, "updatePlaylist", &params).await?;
        }
        Ok(count)
    }

    pub async fn move_in_playlist(
        &self,
        id: &str,
        ids: &[String],
        where_val: &Value,
    ) -> CoreResult<Vec<String>> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let target: MoveTarget =
            serde_json::from_value(where_val.clone()).map_err(|_| CoreError::validation("bad move"))?;
        let pl = self.own_playlist(&l, id).await?;
        let current: Vec<String> = pl
            .get("entry")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(|s| val_str(s.get("id"))).collect())
            .unwrap_or_default();
        let next = reorder_ids(&current, ids, &target).map_err(CoreError::validation)?;
        if next != current {
            let mut params = vec![("playlistId", id.to_string())];
            for s in &next {
                params.push(("songId", s.clone()));
            }
            self.call_with(&l, "createPlaylist", &params).await?;
        }
        Ok(next)
    }

    pub async fn stream(&self, id: &str) -> CoreResult<StreamInfo> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Navidrome server first (library)."))?;
        let r = self.call_with(&l, "getSong", &[("id", id.to_string())]).await?;
        let song_val = r
            .get("song")
            .ok_or_else(|| CoreError::not_found("the server could not find this song"))?;
        let track = self
            .map_song(&l, song_val)
            .ok_or_else(|| CoreError::not_found("the server could not find this song"))?;
        Ok(StreamInfo {
            url: self.link(&l, "stream", &[("id", id.to_string())]),
            hls: false,
            kbps: None,
            mime: None,
            track,
        })
    }

    pub async fn lyrics(&self, id: &str) -> Option<LyricsResult> {
        let l = self.load()?;
        let r = self
            .call_with(&l, "getLyricsBySongId", &[("id", id.to_string())])
            .await
            .ok()?;
        let list = r
            .get("lyricsList")
            .and_then(|x| x.get("structuredLyrics"))
            .and_then(Value::as_array)?;
        let picked = list
            .iter()
            .find(|x| {
                x.get("synced").and_then(Value::as_bool).unwrap_or(false)
                    && x.get("line").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
            })
            .or_else(|| {
                list.iter().find(|x| {
                    x.get("line").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
                })
            })?;

        let lines = picked.get("line").and_then(Value::as_array)?;
        let synced = picked.get("synced").and_then(Value::as_bool).unwrap_or(false);
        let offset = picked.get("offset").and_then(Value::as_i64).unwrap_or(0);

        let mut plain_parts = Vec::with_capacity(lines.len());
        let mut synced_parts = Vec::new();
        for ln in lines {
            let txt = val_str(ln.get("value"));
            plain_parts.push(txt.clone());
            if synced {
                if let Some(start) = ln.get("start").and_then(Value::as_i64) {
                    let ms = (start - offset).max(0) as u64;
                    let mins = ms / 60_000;
                    let secs = (ms % 60_000) / 1000;
                    let cs = (ms % 1000) / 10;
                    synced_parts.push(format!("[{mins:02}:{secs:02}.{cs:02}] {txt}"));
                }
            }
        }

        Some(LyricsResult {
            source: "navidrome".to_string(),
            track_name: val_str(picked.get("displayTitle")),
            artist_name: val_str(picked.get("displayArtist")),
            instrumental: false,
            plain_lyrics: plain_parts.join("\n"),
            synced_lyrics: synced_parts.join("\n"),
        })
    }

    pub async fn scrobble(&self, id: &str, submission: bool) -> CoreResult<bool> {
        let mut params = vec![
            ("id", id.to_string()),
            ("submission", submission.to_string()),
        ];
        if submission {
            params.push(("time", chrono::Utc::now().timestamp_millis().to_string()));
        }
        self.call("scrobble", &params).await?;
        Ok(true)
    }

    pub async fn file_for(&self, id: &str) -> CoreResult<FileDownloadInfo> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Navidrome is not connected"))?;
        let r = self.call_with(&l, "getSong", &[("id", id.to_string())]).await?;
        let s = r
            .get("song")
            .ok_or_else(|| CoreError::not_found("the server could not find this song"))?;
        Ok(FileDownloadInfo {
            url: self.link(&l, "download", &[("id", id.to_string())]),
            suffix: val_str(s.get("suffix")).to_ascii_lowercase(),
            size: s.get("size").and_then(Value::as_u64).unwrap_or(0),
        })
    }

    pub async fn dispatch(&self, fn_name: &str, args: Vec<Value>) -> CoreResult<Value> {
        let str_arg = |i: usize| -> String {
            args.get(i).map(val_to_string).unwrap_or_default()
        };
        let str_vec = |i: usize| -> Vec<String> {
            args.get(i)
                .and_then(Value::as_array)
                .map(|a| a.iter().map(val_to_string).collect())
                .unwrap_or_default()
        };
        match fn_name {
            "signedIn" => Ok(json!(self.signed_in())),
            "base" => Ok(json!(self.base())),
            "setLogin" => Ok(serde_json::to_value(
                self.set_login(&str_arg(0), &str_arg(1), &str_arg(2), str_arg(3))
                    .await?,
            )?),
            "logout" => Ok(json!(self.logout())),
            "account" => Ok(serde_json::to_value(self.account())?),
            "ping" => Ok(json!(self.ping().await?)),
            "findPage" => {
                let next = args.get(2).and_then(Value::as_str);
                Ok(serde_json::to_value(
                    self.find_page(&str_arg(0), &str_arg(1), next).await?,
                )?)
            }
            "allSongs" => {
                let next = args.get(0).and_then(Value::as_str);
                Ok(serde_json::to_value(self.all_songs(next).await?)?)
            }
            "home" => Ok(serde_json::to_value(self.home().await?)?),
            "shelfMore" => {
                let next = args.get(2).and_then(Value::as_str);
                Ok(serde_json::to_value(
                    self.shelf_more(&str_arg(0), next).await?,
                )?)
            }
            "album" => Ok(serde_json::to_value(self.album(&str_arg(0)).await?)?),
            "artist" => Ok(serde_json::to_value(self.artist(&str_arg(0)).await?)?),
            "playlist" => Ok(serde_json::to_value(self.playlist(&str_arg(0)).await?)?),
            "liked" => Ok(serde_json::to_value(self.liked().await?)?),
            "playlists" => Ok(serde_json::to_value(self.playlists().await?)?),
            "starredMore" => self.starred_more().await,
            "starItem" => {
                let on = args.get(2).and_then(Value::as_bool).unwrap_or(false);
                Ok(json!(self.star_item(&str_arg(0), &str_arg(1), on).await?))
            }
            "like" => Ok(json!(self.like(&str_vec(0)).await?)),
            "unlike" => Ok(json!(self.unlike(&str_vec(0)).await?)),
            "newPlaylist" => Ok(serde_json::to_value(
                self.new_playlist(&str_arg(0), &str_vec(1)).await?,
            )?),
            "addToPlaylist" => Ok(json!(self.add_to_playlist(&str_arg(0), &str_vec(1)).await?)),
            "editPlaylist" => {
                let change = args.get(1).cloned().unwrap_or_else(|| json!({}));
                Ok(serde_json::to_value(
                    self.edit_playlist(&str_arg(0), &change).await?,
                )?)
            }
            "deletePlaylist" => Ok(json!(self.delete_playlist(&str_arg(0)).await?)),
            "removeFromPlaylist" => {
                Ok(json!(self.remove_from_playlist(&str_arg(0), &str_vec(1)).await?))
            }
            "moveInPlaylist" => {
                let where_val = args.get(2).cloned().unwrap_or(Value::Null);
                Ok(serde_json::to_value(
                    self.move_in_playlist(&str_arg(0), &str_vec(1), &where_val)
                        .await?,
                )?)
            }
            "stream" => Ok(serde_json::to_value(self.stream(&str_arg(0)).await?)?),
            "lyrics" => Ok(serde_json::to_value(self.lyrics(&str_arg(0)).await)?),
            "scrobble" => {
                let sub = args.get(1).and_then(Value::as_bool).unwrap_or(false);
                Ok(json!(self.scrobble(&str_arg(0), sub).await?))
            }
            _ => Err(CoreError::validation("unknown Navidrome call")),
        }
    }
}

pub fn clean_base(url: &str) -> CoreResult<String> {
    let raw = url.trim();
    if raw.is_empty() {
        return Err(CoreError::validation(
            "the server address must start with http:// or https://",
        ));
    }
    let with_scheme = if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else {
        format!("http://{raw}")
    };
    let parsed = Url::parse(&with_scheme).map_err(|_| {
        CoreError::validation("the server address must start with http:// or https://")
    })?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(CoreError::validation(
            "the server address must start with http:// or https://",
        ));
    }
    let origin = parsed.origin().ascii_serialization();
    let path = parsed.path().trim_end_matches('/');
    let stripped_app = if let Some(idx) = path.find("/app") {
        if path[idx..] == *"/app" || path[idx..].starts_with("/app/") {
            &path[..idx]
        } else {
            path
        }
    } else {
        path
    };
    let stripped_rest = stripped_app
        .trim_end_matches('/')
        .strip_suffix("/rest")
        .unwrap_or(stripped_app.trim_end_matches('/'));
    Ok(format!("{origin}{stripped_rest}"))
}

fn val_str(v: Option<&Value>) -> String {
    v.map(val_to_string).unwrap_or_default()
}

fn val_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}
