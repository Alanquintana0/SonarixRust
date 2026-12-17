use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use regex::Regex;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::models::{
    reorder_ids, Account, Album, Artist, LyricsResult, MoveTarget, PageResult, Playlist, Shelf,
    ShelfMore, StreamInfo, Track,
};
use crate::navidrome::FileDownloadInfo;
use crate::storage::{load_locked_json, save_locked_json, SecretLocker};

const PAGE_SIZE: usize = 40;
const HOME_PAGE_SIZE: usize = 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlexLogin {
    pub base: String,
    pub token: String,
    pub client_id: String,
    pub user: String,
    pub server_name: String,
    #[serde(default)]
    pub machine_id: String,
    #[serde(default)]
    pub section_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlexSection {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct SectionChoice {
    pub section_id: String,
    pub sections: Vec<PlexSection>,
}

pub fn choose_section(dirs: &[Value], saved_id: &str) -> CoreResult<SectionChoice> {
    let sections: Vec<PlexSection> = dirs
        .iter()
        .filter(|d| d.get("type").and_then(Value::as_str) == Some("artist"))
        .map(|d| PlexSection {
            id: val_str(d.get("key")),
            title: val_str(d.get("title")),
            on: None,
        })
        .filter(|s| !s.id.is_empty())
        .collect();
    if sections.is_empty() {
        return Err(CoreError::not_found(
            "No Music library was found on this Plex server.",
        ));
    }
    let picked = if !saved_id.is_empty() && sections.iter().any(|s| s.id == saved_id) {
        saved_id.to_string()
    } else {
        sections[0].id.clone()
    };
    Ok(SectionChoice {
        section_id: picked,
        sections,
    })
}

pub struct PlexClient {
    file_path: PathBuf,
    locker: Arc<dyn SecretLocker>,
    client: reqwest::Client,
    version: String,
    platform_name: String,
    login: Mutex<Option<PlexLogin>>,
    pub open_external: Arc<dyn Fn(&str) + Send + Sync>,
}

impl PlexClient {
    pub fn new(
        user_data: PathBuf,
        locker: Arc<dyn SecretLocker>,
        client: reqwest::Client,
        version: impl Into<String>,
        open_external: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> Arc<Self> {
        let file_path = user_data.join("plex.json");
        let loaded = load_locked_json::<PlexLogin>(&file_path, &locker);
        let platform_name = match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "macOS",
            _ => "Linux",
        }
        .to_string();
        Arc::new(Self {
            file_path,
            locker,
            client,
            version: version.into(),
            platform_name,
            login: Mutex::new(loaded),
            open_external,
        })
    }

    fn load(&self) -> Option<PlexLogin> {
        let mut g = self.login.lock().unwrap();
        if g.is_none() {
            *g = load_locked_json::<PlexLogin>(&self.file_path, &self.locker);
        }
        g.clone()
    }

    fn save(&self, login: &PlexLogin) -> CoreResult<()> {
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
        let srv = if l.server_name.is_empty() {
            l.base.clone()
        } else {
            l.server_name.clone()
        };
        Some(Account {
            name: l.user.clone(),
            handle: format!("{}@{}", l.user, srv),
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

    fn headers(&self, client_id: &str, token: Option<&str>) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(ACCEPT, HeaderValue::from_static("application/json"));
        h.insert("X-Plex-Product", HeaderValue::from_static("Soranix"));
        if let Ok(v) = HeaderValue::from_str(&self.version) {
            h.insert("X-Plex-Version", v);
        }
        let cid = if client_id.is_empty() {
            "soranix-desktop"
        } else {
            client_id
        };
        if let Ok(v) = HeaderValue::from_str(cid) {
            h.insert("X-Plex-Client-Identifier", v);
        }
        if let Ok(v) = HeaderValue::from_str(&self.platform_name) {
            h.insert("X-Plex-Platform", v);
        }
        h.insert("X-Plex-Device", HeaderValue::from_static("Soranix Desktop"));
        if let Some(tok) = token {
            if !tok.is_empty() {
                if let Ok(v) = HeaderValue::from_str(tok) {
                    h.insert("X-Plex-Token", v);
                }
            }
        }
        h
    }

    async fn call_raw(
        &self,
        method: reqwest::Method,
        base: &str,
        token: &str,
        client_id: &str,
        path: &str,
        timeout: Duration,
    ) -> CoreResult<Value> {
        if base.is_empty() || token.is_empty() {
            return Err(CoreError::auth(
                "Connect to your Plex server first (library).",
            ));
        }
        let url = format!("{base}{path}");
        let resp = self
            .client
            .request(method, &url)
            .headers(self.headers(client_id, Some(token)))
            .timeout(timeout)
            .send()
            .await
            .map_err(|_| {
                CoreError::upstream(format!("Could not reach the Plex server at {base}."))
            })?;
        let status = resp.status().as_u16();
        if status == 401 {
            return Err(CoreError::auth("Plex token is invalid or expired."));
        }
        if status == 404 {
            return Err(CoreError::not_found("Plex could not find that item."));
        }
        if !resp.status().is_success() {
            return Err(CoreError::upstream(format!("Plex answered {status}.")));
        }
        let text = resp.text().await.unwrap_or_default();
        if text.trim().is_empty() {
            return Ok(json!({}));
        }
        Ok(serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text })))
    }

    async fn call(&self, path: &str) -> CoreResult<Value> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Plex server first (library)."))?;
        self.call_raw(
            reqwest::Method::GET,
            &l.base,
            &l.token,
            &l.client_id,
            path,
            Duration::from_secs(20),
        )
        .await
    }

    async fn call_method(&self, method: reqwest::Method, path: &str) -> CoreResult<Value> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Plex server first (library)."))?;
        self.call_raw(
            method,
            &l.base,
            &l.token,
            &l.client_id,
            path,
            Duration::from_secs(20),
        )
        .await
    }

    async fn plex_tv(
        &self,
        method: reqwest::Method,
        path: &str,
        client_id: &str,
        token: Option<&str>,
    ) -> CoreResult<Value> {
        let url = format!("https://plex.tv{path}");
        let resp = self
            .client
            .request(method, &url)
            .headers(self.headers(client_id, token))
            .timeout(Duration::from_secs(15))
            .send()
            .await?;
        let status = resp.status().as_u16();
        if !resp.status().is_success() {
            return Err(CoreError::upstream(format!("plex.tv answered {status}")));
        }
        Ok(resp.json().await.unwrap_or_else(|_| json!({})))
    }

    async fn pick_music_section(&self, l: &PlexLogin, saved_id: &str) -> CoreResult<SectionChoice> {
        let j = self
            .call_raw(
                reqwest::Method::GET,
                &l.base,
                &l.token,
                &l.client_id,
                "/library/sections",
                Duration::from_secs(12),
            )
            .await?;
        let dirs = j
            .get("MediaContainer")
            .and_then(|m| m.get("Directory"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        choose_section(&dirs, saved_id)
    }

    async fn machine_id(&self) -> CoreResult<String> {
        let mut l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Plex server first (library)."))?;
        if !l.machine_id.is_empty() {
            return Ok(l.machine_id);
        }
        let id = self.call("/identity").await?;
        let mid = val_str(id.get("MediaContainer").and_then(|m| m.get("machineIdentifier")));
        l.machine_id = mid.clone();
        let _ = self.save(&l);
        Ok(mid)
    }

    pub async fn sections(&self) -> CoreResult<Vec<PlexSection>> {
        let mut l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Plex server first (library)."))?;
        let chosen = self.pick_music_section(&l, &l.section_id).await?;
        if chosen.section_id != l.section_id {
            l.section_id = chosen.section_id.clone();
            let _ = self.save(&l);
        }
        Ok(chosen
            .sections
            .into_iter()
            .map(|mut s| {
                s.on = Some(s.id == chosen.section_id);
                s
            })
            .collect())
    }

    pub async fn set_section(&self, id: &str) -> CoreResult<Vec<PlexSection>> {
        let mut l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Plex server first (library)."))?;
        let chosen = self.pick_music_section(&l, "").await?;
        if !chosen.sections.iter().any(|s| s.id == id) {
            return Err(CoreError::not_found(
                "That music library is not on this Plex server.",
            ));
        }
        l.section_id = id.to_string();
        self.save(&l)?;
        Ok(chosen
            .sections
            .into_iter()
            .map(|mut s| {
                s.on = Some(s.id == l.section_id);
                s
            })
            .collect())
    }

    pub async fn set_login(&self, url: &str, token: &str) -> CoreResult<Account> {
        let base = clean_plex_base(url)?;
        let tok = token.trim().to_string();
        if tok.is_empty() {
            return Err(CoreError::validation("Enter your X-Plex-Token."));
        }
        let prev = self.load();
        let client_id = prev
            .as_ref()
            .map(|p| p.client_id.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let saved_sec = prev
            .as_ref()
            .filter(|p| p.base == base)
            .map(|p| p.section_id.clone())
            .unwrap_or_default();

        let probe = PlexLogin {
            base: base.clone(),
            token: tok.clone(),
            client_id: client_id.clone(),
            user: String::new(),
            server_name: String::new(),
            machine_id: String::new(),
            section_id: saved_sec.clone(),
        };
        let identity = self
            .call_raw(
                reqwest::Method::GET,
                &base,
                &tok,
                &client_id,
                "/identity",
                Duration::from_secs(12),
            )
            .await?;
        let chosen = self.pick_music_section(&probe, &saved_sec).await?;
        let root_info = self
            .call_raw(
                reqwest::Method::GET,
                &base,
                &tok,
                &client_id,
                "/",
                Duration::from_secs(12),
            )
            .await
            .unwrap_or_else(|_| json!({}));
        let tv_user = self
            .plex_tv(reqwest::Method::GET, "/api/v2/user", &client_id, Some(&tok))
            .await
            .ok();

        let user = tv_user
            .as_ref()
            .and_then(|u| {
                u.get("username")
                    .or_else(|| u.get("title"))
                    .and_then(Value::as_str)
            })
            .unwrap_or("Plex")
            .to_string();
        let server_name = val_str(
            root_info
                .get("MediaContainer")
                .and_then(|m| m.get("friendlyName")),
        );
        let srv_disp = if server_name.is_empty() {
            Url::parse(&base)
                .ok()
                .and_then(|u| u.host_str().map(String::from))
                .unwrap_or_else(|| base.clone())
        } else {
            server_name.clone()
        };
        let machine_id = val_str(
            identity
                .get("MediaContainer")
                .and_then(|m| m.get("machineIdentifier")),
        );

        let login = PlexLogin {
            base: base.clone(),
            token: tok,
            client_id,
            user: user.clone(),
            server_name: srv_disp.clone(),
            machine_id,
            section_id: chosen.section_id,
        };
        self.save(&login)?;
        Ok(Account {
            name: user.clone(),
            handle: format!("{user}@{srv_disp}"),
            base: Some(base),
            server_name: Some(srv_disp),
            kept: None,
        })
    }

    pub async fn start_pin_auth(&self) -> CoreResult<Value> {
        let client_id = self
            .load()
            .map(|l| l.client_id)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());
        let pin = self
            .plex_tv(
                reqwest::Method::POST,
                "/api/v2/pins?strong=true",
                &client_id,
                None,
            )
            .await?;
        let pin_id = pin.get("id").cloned().unwrap_or(Value::Null);
        let code = val_str(pin.get("code"));
        let auth_url = format!(
            "https://app.plex.tv/auth#?clientID={}&code={}&context%5Bdevice%5D%5Bproduct%5D=Soranix",
            urlencoding::encode(&client_id),
            urlencoding::encode(&code)
        );
        (self.open_external)(&auth_url);
        Ok(json!({
            "pinId": pin_id,
            "clientId": client_id,
            "authUrl": auth_url,
        }))
    }

    pub async fn poll_pin_auth(&self, pin_id: &str, client_id: &str) -> CoreResult<Value> {
        let pin = self
            .plex_tv(
                reqwest::Method::GET,
                &format!("/api/v2/pins/{pin_id}"),
                client_id,
                None,
            )
            .await?;
        let auth_token = val_str(pin.get("authToken"));
        if auth_token.is_empty() {
            return Ok(json!({ "done": false }));
        }

        let user_obj = self
            .plex_tv(
                reqwest::Method::GET,
                "/api/v2/user",
                client_id,
                Some(&auth_token),
            )
            .await
            .unwrap_or_else(|_| json!({}));
        let resources = self
            .plex_tv(
                reqwest::Method::GET,
                "/api/v2/resources?includeHttps=1&includeRelay=1",
                client_id,
                Some(&auth_token),
            )
            .await?;

        let servers: Vec<Value> = resources
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter(|r| {
                        val_str(r.get("provides"))
                            .split(',')
                            .any(|p| p.trim() == "server")
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        if servers.is_empty() {
            return Err(CoreError::not_found(
                "No Plex Media Servers found on this account.",
            ));
        }

        let user_name = val_str(user_obj.get("username").or_else(|| user_obj.get("title")));
        let user_disp = if user_name.is_empty() {
            "Plex".to_string()
        } else {
            user_name
        };

        for srv in &servers {
            let srv_name = val_str(srv.get("name"));
            let srv_token = val_str(srv.get("accessToken"));
            let tok = if srv_token.is_empty() {
                auth_token.clone()
            } else {
                srv_token
            };
            let machine_id = val_str(srv.get("clientIdentifier"));
            let mut conns: Vec<&Value> = srv
                .get("connections")
                .and_then(Value::as_array)
                .map(|a| a.iter().collect())
                .unwrap_or_default();
            conns.sort_by_key(|c| {
                let relay = c.get("relay").and_then(Value::as_bool).unwrap_or(false) as u8;
                let local = c.get("local").and_then(Value::as_bool).unwrap_or(false);
                (relay, !local)
            });

            for c in conns {
                let uri = val_str(c.get("uri")).trim_end_matches('/').to_string();
                if uri.is_empty() {
                    continue;
                }
                let probe = PlexLogin {
                    base: uri.clone(),
                    token: tok.clone(),
                    client_id: client_id.to_string(),
                    user: user_disp.clone(),
                    server_name: srv_name.clone(),
                    machine_id: machine_id.clone(),
                    section_id: String::new(),
                };
                if let Ok(chosen) = self.pick_music_section(&probe, "").await {
                    let final_srv = if srv_name.is_empty() {
                        uri.clone()
                    } else {
                        srv_name.clone()
                    };
                    let saved = PlexLogin {
                        section_id: chosen.section_id,
                        server_name: final_srv.clone(),
                        ..probe
                    };
                    self.save(&saved)?;
                    return Ok(json!({
                        "done": true,
                        "account": {
                            "name": user_disp,
                            "handle": format!("{user_disp}@{final_srv}"),
                            "base": uri,
                            "serverName": final_srv,
                        }
                    }));
                }
            }
        }

        Err(CoreError::upstream(
            "Found your Plex account, but could not reach any server with a Music library. Try manual Server URL + Token.",
        ))
    }

    pub async fn ping(&self) -> CoreResult<bool> {
        self.call("/identity").await?;
        Ok(true)
    }

    fn img_url(&self, l: &PlexLogin, thumb: &str) -> String {
        if thumb.is_empty() {
            return String::new();
        }
        if thumb.starts_with("http://") || thumb.starts_with("https://") {
            return thumb.to_string();
        }
        let sep = if thumb.contains('?') { '&' } else { '?' };
        format!(
            "{}{}{}X-Plex-Token={}",
            l.base,
            thumb,
            sep,
            urlencoding::encode(&l.token)
        )
    }

    fn map_song(&self, l: &PlexLogin, m: &Value) -> Option<Track> {
        if m.get("type").and_then(Value::as_str) != Some("track") {
            return None;
        }
        let id = val_str(m.get("ratingKey"));
        if id.is_empty() {
            return None;
        }
        let artist = val_str(
            m.get("originalTitle")
                .or_else(|| m.get("grandparentTitle")),
        );
        let artists = if artist.is_empty() {
            Vec::new()
        } else {
            vec![artist]
        };
        let thumb = val_str(m.get("thumb").or_else(|| m.get("parentThumb")));
        let img = self.img_url(l, &thumb);
        let mut t = Track::new(id, val_str(m.get("title")));
        t.artists = artists;
        t.album = val_str(m.get("parentTitle"));
        t.dur = m.get("duration").and_then(Value::as_u64).unwrap_or(0);
        t.img = img.clone();
        t.img_large = img;
        t.album_id = Some(val_str(m.get("parentRatingKey")));
        t.artist_id = Some(val_str(m.get("grandparentRatingKey")));
        t.starred = Some(m.get("userRating").and_then(Value::as_f64).unwrap_or(0.0) >= 8.0);
        t.playlist_item_id = m
            .get("playlistItemID")
            .filter(|v| !v.is_null())
            .map(val_to_string);
        Some(t)
    }

    fn map_songs(&self, l: &PlexLogin, mc: Option<&Value>) -> Vec<Track> {
        mc.and_then(|m| m.get("Metadata"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(|x| self.map_song(l, x)).collect())
            .unwrap_or_default()
    }

    fn map_album(&self, l: &PlexLogin, a: &Value) -> Album {
        let id = val_str(a.get("ratingKey"));
        let name = val_str(a.get("title"));
        let artist = val_str(a.get("parentTitle"));
        let year = a.get("year").and_then(Value::as_i64).map(|y| y.to_string()).unwrap_or_default();
        let sub = ["Album".to_string(), artist, year]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" • ");
        let img = self.img_url(l, &val_str(a.get("thumb")));
        Album {
            item_type: "album".to_string(),
            id,
            name,
            sub,
            img: img.clone(),
            img_large: img,
        }
    }

    fn map_artist(&self, l: &PlexLogin, a: &Value) -> Artist {
        let id = val_str(a.get("ratingKey"));
        let name = val_str(a.get("title"));
        let count = a.get("childCount").and_then(Value::as_u64).unwrap_or(0);
        let sub = if count > 0 {
            format!("{count} album{}", if count == 1 { "" } else { "s" })
        } else {
            String::new()
        };
        let img = self.img_url(l, &val_str(a.get("thumb")));
        Artist {
            item_type: "artist".to_string(),
            id,
            name,
            sub,
            img: img.clone(),
            img_large: img,
        }
    }

    fn map_playlist(&self, l: &PlexLogin, p: &Value) -> Playlist {
        let id = val_str(p.get("ratingKey"));
        let name = val_str(p.get("title"));
        let count = p.get("leafCount").and_then(Value::as_u64).unwrap_or(0);
        let sub = format!(
            "Playlist • {count} song{}",
            if count == 1 { "" } else { "s" }
        );
        let thumb = val_str(p.get("composite").or_else(|| p.get("thumb")));
        let smart = p.get("smart").and_then(Value::as_bool).unwrap_or(false);
        Playlist {
            id,
            name,
            sub,
            img: self.img_url(l, &thumb),
            own: !smart,
            item_type: None,
            sharing: Some("private".to_string()),
            description: Some(val_str(p.get("summary"))),
            quick_mix: None,
            kind: None,
            num: None,
            owner_id: None,
            link: None,
        }
    }

    async fn ensure_section(&self) -> CoreResult<(PlexLogin, String)> {
        let mut l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Plex server first (library)."))?;
        if l.section_id.is_empty() {
            let chosen = self.pick_music_section(&l, "").await?;
            l.section_id = chosen.section_id.clone();
            let _ = self.save(&l);
        }
        let sec = l.section_id.clone();
        Ok((l, sec))
    }

    pub async fn find_page(&self, q: &str, filter: &str, next: Option<&str>) -> CoreResult<PageResult> {
        let (l, sec) = self.ensure_section().await?;
        let off: usize = next.and_then(|s| s.parse().ok()).unwrap_or(0);
        let ptype = match filter {
            "albums" => 9,
            "artists" => 8,
            _ => 10,
        };
        let j = self
            .call(&format!(
                "/library/sections/{sec}/search?type={ptype}&query={}&X-Plex-Container-Start={off}&X-Plex-Container-Size={PAGE_SIZE}",
                urlencoding::encode(q)
            ))
            .await?;
        let mc = j.get("MediaContainer").unwrap_or(&Value::Null);
        let list = mc
            .get("Metadata")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let items: Vec<Value> = match filter {
            "albums" => list.iter().map(|a| json!(self.map_album(&l, a))).collect(),
            "artists" => list.iter().map(|a| json!(self.map_artist(&l, a))).collect(),
            _ => list
                .iter()
                .filter_map(|m| self.map_song(&l, m))
                .map(|t| json!(t))
                .collect(),
        };
        let total = mc.get("totalSize").and_then(Value::as_u64);
        let has_more = match total {
            Some(t) => ((off + list.len()) as u64) < t,
            None => list.len() >= PAGE_SIZE,
        };
        Ok(PageResult {
            items,
            next: if has_more {
                Some((off + PAGE_SIZE).to_string())
            } else {
                None
            },
        })
    }

    fn shelf_path(sec: &str, kind: &str, off: usize) -> Option<String> {
        let s = match kind {
            "recentAlbums" => format!(
                "/library/sections/{sec}/recentlyAdded?type=9&X-Plex-Container-Start={off}&X-Plex-Container-Size={HOME_PAGE_SIZE}"
            ),
            "recentTracks" => format!(
                "/library/sections/{sec}/all?type=10&sort=lastViewedAt:desc&viewCount%3E=1&X-Plex-Container-Start={off}&X-Plex-Container-Size={HOME_PAGE_SIZE}"
            ),
            "frequentTracks" => format!(
                "/library/sections/{sec}/all?type=10&sort=viewCount:desc&viewCount%3E=1&X-Plex-Container-Start={off}&X-Plex-Container-Size={HOME_PAGE_SIZE}"
            ),
            "topAlbums" => format!(
                "/library/sections/{sec}/all?type=9&userRating%3E=8&X-Plex-Container-Start={off}&X-Plex-Container-Size={HOME_PAGE_SIZE}"
            ),
            "randomAlbums" => format!(
                "/library/sections/{sec}/all?type=9&sort=random&X-Plex-Container-Start=0&X-Plex-Container-Size={HOME_PAGE_SIZE}"
            ),
            _ => return None,
        };
        Some(s)
    }

    pub async fn home(&self) -> CoreResult<Vec<Shelf>> {
        let (l, sec) = self.ensure_section().await?;
        let defs = [
            ("recentAlbums", "Recently added albums", false),
            ("recentTracks", "Recently played", true),
            ("frequentTracks", "Most played", true),
            ("topAlbums", "Top rated albums", false),
            ("randomAlbums", "Random albums", false),
        ];
        let p0 = Self::shelf_path(&sec, defs[0].0, 0).unwrap();
        let p1 = Self::shelf_path(&sec, defs[1].0, 0).unwrap();
        let p2 = Self::shelf_path(&sec, defs[2].0, 0).unwrap();
        let p3 = Self::shelf_path(&sec, defs[3].0, 0).unwrap();
        let p4 = Self::shelf_path(&sec, defs[4].0, 0).unwrap();
        let (r0, r1, r2, r3, r4) = tokio::join!(
            self.call(&p0),
            self.call(&p1),
            self.call(&p2),
            self.call(&p3),
            self.call(&p4),
        );
        let results = [r0, r1, r2, r3, r4];
        let mut out = Vec::new();
        for (idx, (id, title, is_track)) in defs.iter().enumerate() {
            let Ok(val) = &results[idx] else {
                continue;
            };
            let mc = val.get("MediaContainer");
            let items: Vec<Value> = if *is_track {
                self.map_songs(&l, mc).into_iter().map(|t| json!(t)).collect()
            } else {
                mc.and_then(|m| m.get("Metadata"))
                    .and_then(Value::as_array)
                    .map(|arr| arr.iter().map(|a| json!(self.map_album(&l, a))).collect())
                    .unwrap_or_default()
            };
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
        Ok(out)
    }

    pub async fn shelf_more(&self, id: &str, next: Option<&str>) -> CoreResult<PageResult> {
        let (l, sec) = self.ensure_section().await?;
        let (kind, off) = match next.and_then(|s| s.split_once(':')) {
            Some((k, o)) => (k, o.parse::<usize>().unwrap_or(HOME_PAGE_SIZE)),
            None => (id, HOME_PAGE_SIZE),
        };
        let path = Self::shelf_path(&sec, kind, off)
            .ok_or_else(|| CoreError::validation("unknown section"))?;
        let val = self.call(&path).await?;
        let mc = val.get("MediaContainer");
        let is_track = matches!(kind, "recentTracks" | "frequentTracks");
        let items: Vec<Value> = if is_track {
            self.map_songs(&l, mc).into_iter().map(|t| json!(t)).collect()
        } else {
            mc.and_then(|m| m.get("Metadata"))
                .and_then(Value::as_array)
                .map(|arr| arr.iter().map(|a| json!(self.map_album(&l, a))).collect())
                .unwrap_or_default()
        };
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
            .ok_or_else(|| CoreError::auth("Connect to your Plex server first (library)."))?;
        let j = self.call(&format!("/library/metadata/{id}/children")).await?;
        Ok(self.map_songs(&l, j.get("MediaContainer")))
    }

    pub async fn artist(&self, id: &str) -> CoreResult<Vec<Track>> {
        let j = self.call(&format!("/library/metadata/{id}/children")).await?;
        let mut albums: Vec<(i64, String)> = j
            .get("MediaContainer")
            .and_then(|m| m.get("Metadata"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .map(|a| {
                        (
                            a.get("year").and_then(Value::as_i64).unwrap_or(0),
                            val_str(a.get("ratingKey")),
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
        Ok(out)
    }

    pub async fn playlist(&self, id: &str) -> CoreResult<Vec<Track>> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Plex server first (library)."))?;
        let j = self.call(&format!("/playlists/{id}/items")).await?;
        Ok(self.map_songs(&l, j.get("MediaContainer")))
    }

    pub async fn liked(&self) -> CoreResult<Vec<Track>> {
        let (l, sec) = self.ensure_section().await?;
        let j = self
            .call(&format!("/library/sections/{sec}/all?type=10&userRating%3E=8"))
            .await?;
        Ok(self.map_songs(&l, j.get("MediaContainer")))
    }

    pub async fn playlists(&self) -> CoreResult<Vec<Playlist>> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Plex server first (library)."))?;
        let j = self.call("/playlists?playlistType=audio").await?;
        Ok(j.get("MediaContainer")
            .and_then(|m| m.get("Metadata"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(|p| self.map_playlist(&l, p)).collect())
            .unwrap_or_default())
    }

    pub async fn starred_more(&self) -> CoreResult<Value> {
        let (l, sec) = self.ensure_section().await?;
        let p9 = format!("/library/sections/{sec}/all?type=9&userRating%3E=8");
        let p8 = format!("/library/sections/{sec}/all?type=8&userRating%3E=8");
        let (ra, rr) = tokio::join!(self.call(&p9), self.call(&p8));
        let albums: Vec<Album> = ra?
            .get("MediaContainer")
            .and_then(|m| m.get("Metadata"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(|a| self.map_album(&l, a)).collect())
            .unwrap_or_default();
        let artists: Vec<Artist> = rr?
            .get("MediaContainer")
            .and_then(|m| m.get("Metadata"))
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(|a| self.map_artist(&l, a)).collect())
            .unwrap_or_default();
        Ok(json!({ "albums": albums, "artists": artists }))
    }

    pub async fn star_item(&self, kind: &str, id: &str, on: bool) -> CoreResult<bool> {
        if !matches!(kind, "album" | "artist") {
            return Err(CoreError::validation("only albums and artists"));
        }
        let rating = if on { 10 } else { -1 };
        self.call_method(
            reqwest::Method::PUT,
            &format!("/:/rate?identifier=com.plexapp.plugins.library&key={id}&rating={rating}"),
        )
        .await?;
        Ok(true)
    }

    pub async fn like(&self, ids: &[String]) -> CoreResult<bool> {
        for id in ids {
            self.call_method(
                reqwest::Method::PUT,
                &format!("/:/rate?identifier=com.plexapp.plugins.library&key={id}&rating=10"),
            )
            .await?;
        }
        Ok(true)
    }

    pub async fn unlike(&self, ids: &[String]) -> CoreResult<bool> {
        for id in ids {
            self.call_method(
                reqwest::Method::PUT,
                &format!("/:/rate?identifier=com.plexapp.plugins.library&key={id}&rating=-1"),
            )
            .await?;
        }
        Ok(true)
    }

    pub async fn new_playlist(&self, title: &str, ids: &[String]) -> CoreResult<Playlist> {
        let (l, sec) = self.ensure_section().await?;
        let name: String = title.trim().chars().take(200).collect();
        if name.is_empty() {
            return Err(CoreError::validation("give the playlist a name"));
        }
        let mid = self.machine_id().await?;
        let mut seed_ids: Vec<String> = ids.iter().filter(|s| !s.is_empty()).cloned().collect();
        let mut used_dummy = false;
        if seed_ids.is_empty() {
            used_dummy = true;
            let one = self
                .call(&format!(
                    "/library/sections/{sec}/all?type=10&X-Plex-Container-Start=0&X-Plex-Container-Size=1"
                ))
                .await?;
            let dummy = one
                .get("MediaContainer")
                .and_then(|m| m.get("Metadata"))
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .map(|m| val_str(m.get("ratingKey")))
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    CoreError::validation("Plex needs at least one song in your library first")
                })?;
            seed_ids.push(dummy);
        }

        let uri = format!(
            "server://{mid}/com.plexapp.plugins.library/library/metadata/{}",
            seed_ids.join(",")
        );
        let j = self
            .call_method(
                reqwest::Method::POST,
                &format!(
                    "/playlists?type=audio&title={}&smart=0&uri={}",
                    urlencoding::encode(&name),
                    urlencoding::encode(&uri)
                ),
            )
            .await?;
        let mut pl = j
            .get("MediaContainer")
            .and_then(|m| m.get("Metadata"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .cloned()
            .ok_or_else(|| CoreError::upstream("Plex did not create the playlist"))?;

        let pid = val_str(pl.get("ratingKey"));
        if used_dummy && !pid.is_empty() {
            let _ = self.remove_from_playlist(&pid, &seed_ids).await;
            pl["leafCount"] = json!(0);
            pl["composite"] = json!("");
            pl["thumb"] = json!("");
        }
        let mut mapped = self.map_playlist(&l, &pl);
        mapped.item_type = Some("playlist".to_string());
        Ok(mapped)
    }

    pub async fn add_to_playlist(&self, id: &str, ids: &[String]) -> CoreResult<bool> {
        let mid = self.machine_id().await?;
        let list: Vec<String> = ids.iter().filter(|s| !s.is_empty()).cloned().collect();
        if !list.is_empty() {
            let uri = format!(
                "server://{mid}/com.plexapp.plugins.library/library/metadata/{}",
                list.join(",")
            );
            self.call_method(
                reqwest::Method::PUT,
                &format!("/playlists/{id}/items?uri={}", urlencoding::encode(&uri)),
            )
            .await?;
        }
        Ok(true)
    }

    pub async fn edit_playlist(&self, id: &str, change: &Value) -> CoreResult<Playlist> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Plex server first (library)."))?;
        let mut qs = Vec::new();
        let mut title_val = String::new();
        if let Some(t) = change.get("title").and_then(Value::as_str) {
            let name: String = t.trim().chars().take(200).collect();
            if name.is_empty() {
                return Err(CoreError::validation("give the playlist a name"));
            }
            title_val = name.clone();
            qs.push(format!("title={}", urlencoding::encode(&name)));
        }
        if let Some(desc) = change.get("description").and_then(Value::as_str) {
            qs.push(format!("summary={}", urlencoding::encode(desc)));
        }
        if !qs.is_empty() {
            self.call_method(
                reqwest::Method::PUT,
                &format!("/library/metadata/{id}?{}", qs.join("&")),
            )
            .await?;
        }
        if let Ok(j) = self.call(&format!("/playlists/{id}")).await {
            if let Some(p) = j
                .get("MediaContainer")
                .and_then(|m| m.get("Metadata"))
                .and_then(Value::as_array)
                .and_then(|a| a.first())
            {
                let mut mapped = self.map_playlist(&l, p);
                mapped.item_type = Some("playlist".to_string());
                return Ok(mapped);
            }
        }
        Ok(Playlist {
            id: id.to_string(),
            name: title_val,
            sub: String::new(),
            img: String::new(),
            own: true,
            item_type: Some("playlist".to_string()),
            sharing: Some("private".to_string()),
            description: None,
            quick_mix: None,
            kind: None,
            num: None,
            owner_id: None,
            link: None,
        })
    }

    pub async fn delete_playlist(&self, id: &str) -> CoreResult<bool> {
        self.call_method(reqwest::Method::DELETE, &format!("/playlists/{id}"))
            .await?;
        Ok(true)
    }

    pub async fn remove_from_playlist(&self, id: &str, ids: &[String]) -> CoreResult<usize> {
        let songs = self.playlist(id).await?;
        let pick: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let mut count = 0usize;
        for s in songs {
            if pick.contains(s.video_id.as_str()) {
                if let Some(item_id) = s.playlist_item_id {
                    self.call_method(
                        reqwest::Method::DELETE,
                        &format!("/playlists/{id}/items/{item_id}"),
                    )
                    .await?;
                    count += 1;
                }
            }
        }
        Ok(count)
    }

    pub async fn move_in_playlist(
        &self,
        id: &str,
        ids: &[String],
        where_val: &Value,
    ) -> CoreResult<Vec<String>> {
        let target: MoveTarget =
            serde_json::from_value(where_val.clone()).map_err(|_| CoreError::validation("bad move"))?;
        let songs = self.playlist(id).await?;
        let current: Vec<String> = songs.iter().map(|s| s.video_id.clone()).collect();
        let target_order = reorder_ids(&current, ids, &target).map_err(CoreError::validation)?;
        if target_order == current {
            return Ok(current);
        }

        // Map each track occurrence by its playlistItemID so duplicates also move cleanly.
        let mut pool: Vec<(String, String)> = songs
            .into_iter()
            .filter_map(|s| s.playlist_item_id.map(|pi| (s.video_id, pi)))
            .collect();

        let mut want_items: Vec<String> = Vec::with_capacity(target_order.len());
        for vid in &target_order {
            if let Some(pos) = pool.iter().position(|(v, _)| v == vid) {
                let (_, pi) = pool.remove(pos);
                want_items.push(pi);
            }
        }

        // Simulate current order of playlistItemIDs and issue minimal /move calls.
        let j = self.call(&format!("/playlists/{id}/items")).await?;
        let l = self.load().unwrap();
        let mut cur_items: Vec<String> = self
            .map_songs(&l, j.get("MediaContainer"))
            .into_iter()
            .filter_map(|s| s.playlist_item_id)
            .collect();

        for (idx, want_pi) in want_items.iter().enumerate() {
            let cur_pos = cur_items.iter().position(|x| x == want_pi);
            if cur_pos == Some(idx) {
                continue;
            }
            if let Some(cp) = cur_pos {
                cur_items.remove(cp);
                cur_items.insert(idx, want_pi.clone());
                let path = if idx == 0 {
                    format!("/playlists/{id}/items/{want_pi}/move")
                } else {
                    format!("/playlists/{id}/items/{want_pi}/move?after={}", want_items[idx - 1])
                };
                self.call_method(reqwest::Method::PUT, &path).await?;
            }
        }

        Ok(target_order)
    }

    pub async fn stream(&self, id: &str) -> CoreResult<StreamInfo> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Connect to your Plex server first (library)."))?;
        let j = self.call(&format!("/library/metadata/{id}")).await?;
        let m = j
            .get("MediaContainer")
            .and_then(|c| c.get("Metadata"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .ok_or_else(|| CoreError::not_found("Plex could not find this song stream."))?;
        let part_key = m
            .get("Media")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|md| md.get("Part"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|p| p.get("key"))
            .and_then(Value::as_str)
            .ok_or_else(|| CoreError::not_found("Plex could not find this song stream."))?;
        let track = self
            .map_song(&l, m)
            .ok_or_else(|| CoreError::not_found("Plex could not find this song stream."))?;
        Ok(StreamInfo {
            url: format!(
                "{}{part_key}?X-Plex-Token={}",
                l.base,
                urlencoding::encode(&l.token)
            ),
            hls: false,
            kbps: None,
            mime: None,
            track,
        })
    }

    pub async fn lyrics(&self, id: &str) -> Option<LyricsResult> {
        let l = self.load()?;
        let j = self.call(&format!("/library/metadata/{id}")).await.ok()?;
        let m = j
            .get("MediaContainer")
            .and_then(|c| c.get("Metadata"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())?;
        let streams = m
            .get("Media")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|md| md.get("Part"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|p| p.get("Stream"))
            .and_then(Value::as_array)?;
        let lyr = streams.iter().find(|st| {
            st.get("streamType").and_then(Value::as_i64) == Some(4)
                && st.get("key").and_then(Value::as_str).is_some_and(|k| !k.is_empty())
        })?;
        let key = lyr.get("key").and_then(Value::as_str)?;
        let url = format!("{}{key}?X-Plex-Token={}", l.base, urlencoding::encode(&l.token));
        let resp = self
            .client
            .get(&url)
            .headers(self.headers(&l.client_id, Some(&l.token)))
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let text = resp.text().await.ok()?;
        if text.trim().is_empty() {
            return None;
        }
        let lrc_re = Regex::new(r"\[\d{1,2}:\d{2}(?:\.\d{1,3})?\]").unwrap();
        let is_synced = lrc_re.is_match(&text);
        Some(LyricsResult {
            source: "plex".to_string(),
            track_name: val_str(m.get("title")),
            artist_name: val_str(m.get("originalTitle").or_else(|| m.get("grandparentTitle"))),
            instrumental: false,
            plain_lyrics: if is_synced { String::new() } else { text.clone() },
            synced_lyrics: if is_synced { text } else { String::new() },
        })
    }

    pub async fn scrobble(&self, id: &str, submission: bool, dur_ms: u64) -> CoreResult<bool> {
        let path = if submission {
            format!("/:/scrobble?identifier=com.plexapp.plugins.library&key={id}")
        } else {
            format!(
                "/:/timeline?ratingKey={id}&key=/library/metadata/{id}&state=playing&time=0&duration={dur_ms}"
            )
        };
        self.call(&path).await?;
        Ok(true)
    }

    pub async fn file_for(&self, id: &str) -> CoreResult<FileDownloadInfo> {
        let l = self
            .load()
            .ok_or_else(|| CoreError::auth("Plex is not connected"))?;
        let j = self.call(&format!("/library/metadata/{id}")).await?;
        let part = j
            .get("MediaContainer")
            .and_then(|c| c.get("Metadata"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|m| m.get("Media"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|md| md.get("Part"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .ok_or_else(|| CoreError::not_found("Plex could not find this song."))?;
        let key = part
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| CoreError::not_found("Plex could not find this song."))?;
        let file = val_str(part.get("file"));
        let ext = file
            .rsplit_once('.')
            .map(|(_, e)| e.to_ascii_lowercase())
            .filter(|e| !e.is_empty() && e.len() <= 8)
            .unwrap_or_else(|| {
                let c = val_str(part.get("container")).to_ascii_lowercase();
                if c.is_empty() { "mp3".to_string() } else { c }
            });
        Ok(FileDownloadInfo {
            url: format!(
                "{}{key}?X-Plex-Token={}&download=1",
                l.base,
                urlencoding::encode(&l.token)
            ),
            suffix: ext,
            size: part.get("size").and_then(Value::as_u64).unwrap_or(0),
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
            "sections" => Ok(serde_json::to_value(self.sections().await?)?),
            "setSection" => Ok(serde_json::to_value(self.set_section(&str_arg(0)).await?)?),
            "base" => Ok(json!(self.base())),
            "setLogin" => Ok(serde_json::to_value(
                self.set_login(&str_arg(0), &str_arg(1)).await?,
            )?),
            "startPinAuth" => self.start_pin_auth().await,
            "pollPinAuth" => self.poll_pin_auth(&str_arg(0), &str_arg(1)).await,
            "logout" => Ok(json!(self.logout())),
            "account" => Ok(serde_json::to_value(self.account())?),
            "ping" => Ok(json!(self.ping().await?)),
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
                let dur = args.get(2).and_then(Value::as_u64).unwrap_or(0);
                Ok(json!(self.scrobble(&str_arg(0), sub, dur).await?))
            }
            _ => Err(CoreError::validation("unknown Plex call")),
        }
    }
}

pub fn clean_plex_base(url: &str) -> CoreResult<String> {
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
    Ok(format!("{origin}{path}"))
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
