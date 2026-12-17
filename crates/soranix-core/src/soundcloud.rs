use std::collections::{HashMap, HashSet};
use std::fs;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use regex::Regex;
use reqwest::header::{ACCEPT, CONTENT_TYPE, COOKIE, ORIGIN, REFERER, USER_AGENT};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::error::{CoreError, CoreResult};
use crate::models::{reorder_ids, Account, MoveTarget, PageResult, Shelf, StreamInfo, Track};
use crate::storage::write_private_file;

pub const SC_WEB: &str = "https://soundcloud.com";
pub const SC_API: &str = "https://api-v2.soundcloud.com";
pub const SC_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";
pub const SC_VERIFY: &str =
    "SoundCloud wants to check that you are human: open Verify SoundCloud in the library and pass its check.";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ScCookies {
    pub oauth_token: Option<String>,
    pub oauth_exp: Option<i64>,
    pub datadome: Option<String>,
    pub extra: HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct ScWriteResponse {
    pub status: u16,
    pub text: String,
}

pub type ScWriteFuture<'a> = Pin<Box<dyn Future<Output = CoreResult<ScWriteResponse>> + Send + 'a>>;

pub trait ScWriteDelegate: Send + Sync {
    fn write_request<'a>(
        &'a self,
        method: &'a str,
        url: &'a str,
        oauth_token: &'a str,
        body: Option<Value>,
    ) -> ScWriteFuture<'a>;
}

#[derive(Debug, Clone)]
struct PlMeta {
    num: String,
    secret: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ClientIdFile {
    id: String,
}

pub fn sc_token_exp(token: &str) -> i64 {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() < 2 {
        return 0;
    }
    let decoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(parts[1])
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(parts[1]));
    let Ok(bytes) = decoded else {
        return 0;
    };
    let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
        return 0;
    };
    v.get("exp").and_then(Value::as_i64).unwrap_or(0)
}

pub fn sc_path(raw_url: &str) -> String {
    Url::parse(raw_url)
        .ok()
        .map(|u| u.path().trim_end_matches('/').to_string())
        .unwrap_or_default()
}

pub fn sc_art(u: &str, size: &str) -> String {
    let re = Regex::new(r"-(large|t\d+x\d+|crop|original)\.(jpg|png)").unwrap();
    re.replace(u, format!("-{size}.$2")).to_string()
}

pub fn sc_song(a: &Value) -> Option<Track> {
    if a.get("kind").and_then(Value::as_str) != Some("track")
        || a.get("policy").and_then(Value::as_str) == Some("BLOCK")
    {
        return None;
    }
    let pm = a.get("publisher_metadata").unwrap_or(&Value::Null);
    let user = a.get("user").unwrap_or(&Value::Null);
    let cover = a
        .get("artwork_url")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| user.get("avatar_url").and_then(Value::as_str))
        .unwrap_or("");
    let artist = pm
        .get("artist")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| user.get("username").and_then(Value::as_str))
        .unwrap_or("")
        .to_string();
    let mut t = Track::new(
        val_str(a.get("id")),
        a.get("title").and_then(Value::as_str).unwrap_or(""),
    );
    t.url = sc_path(a.get("permalink_url").and_then(Value::as_str).unwrap_or(""));
    t.track_type = if a.get("policy").and_then(Value::as_str) == Some("SNIP") {
        "SNIP".to_string()
    } else {
        String::new()
    };
    if !artist.is_empty() {
        t.artists = vec![artist];
    }
    t.album = pm
        .get("album_title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    t.dur = a
        .get("full_duration")
        .or_else(|| a.get("duration"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    t.img = sc_art(cover, "t67x67");
    t.img_large = sc_art(cover, "t500x500");
    Some(t)
}

pub fn sc_card(a: &Value) -> Option<Value> {
    if a.is_null() {
        return None;
    }
    let kind = a.get("kind").and_then(Value::as_str).unwrap_or("");
    if kind == "track" {
        return sc_song(a).map(|t| json!(t));
    }
    let pic = a
        .get("artwork_url")
        .or_else(|| a.get("avatar_url"))
        .or_else(|| a.get("calculated_artwork_url"))
        .or_else(|| a.get("user").and_then(|u| u.get("avatar_url")))
        .and_then(Value::as_str)
        .unwrap_or("");
    let img = sc_art(pic, "t200x200");
    let img_large = sc_art(pic, "t500x500");
    if kind == "user" {
        let city = a.get("city").and_then(Value::as_str).unwrap_or("");
        let followers = a
            .get("followers_count")
            .and_then(Value::as_u64)
            .map(|n| format!("{n} followers"))
            .unwrap_or_default();
        let sub = [city, followers.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" • ");
        let name = a
            .get("username")
            .or_else(|| a.get("full_name"))
            .and_then(Value::as_str)
            .unwrap_or("");
        return Some(json!({
            "type": "artist",
            "id": sc_path(a.get("permalink_url").and_then(Value::as_str).unwrap_or("")),
            "name": name,
            "sub": sub,
            "img": img,
            "imgLarge": img_large,
        }));
    }
    if kind.contains("playlist") {
        let set_type = a.get("set_type").and_then(Value::as_str).unwrap_or("");
        let is_album = Regex::new(r"(?i)album|ep|single|compilation")
            .unwrap()
            .is_match(set_type);
        let is_sys = kind == "system-playlist";
        let id = if is_sys {
            a.get("urn")
                .and_then(Value::as_str)
                .map(|u| format!("urn:{u}"))
                .unwrap_or_default()
        } else {
            sc_path(a.get("permalink_url").and_then(Value::as_str).unwrap_or(""))
        };
        let owner = a
            .get("user")
            .and_then(|u| u.get("username"))
            .or_else(|| a.get("made_for").and_then(|m| m.get("username")))
            .and_then(Value::as_str)
            .unwrap_or("");
        let extra = if let Some(rd) = a.get("release_date").and_then(Value::as_str) {
            rd.chars().take(4).collect::<String>()
        } else if let Some(tc) = a.get("track_count").and_then(Value::as_u64) {
            if tc > 0 {
                format!("{tc} songs")
            } else {
                String::new()
            }
        } else {
            String::new()
        };
        let sub = [
            if is_album { "Album" } else { "Playlist" },
            owner,
            extra.as_str(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" • ");

        return Some(json!({
            "type": if is_album { "album" } else { "playlist" },
            "id": id,
            "name": a.get("title").or_else(|| a.get("short_title")).and_then(Value::as_str).unwrap_or(""),
            "num": if is_sys { Value::Null } else { a.get("id").cloned().unwrap_or(Value::Null) },
            "ownerId": a.get("user_id").or_else(|| a.get("user").and_then(|u| u.get("id"))).cloned().unwrap_or(Value::Null),
            "sharing": a.get("sharing").cloned().unwrap_or(Value::Null),
            "description": a.get("description").and_then(Value::as_str).unwrap_or(""),
            "link": a.get("permalink_url").and_then(Value::as_str).unwrap_or(""),
            "sub": sub,
            "img": img,
            "imgLarge": img_large,
        }));
    }
    None
}

pub fn extract_client_id_from_js(js: &str) -> Option<String> {
    let re = Regex::new(r#"client_id[:=]"?([a-zA-Z0-9]{32})"#).unwrap();
    re.captures(js).map(|c| c[1].to_string())
}

pub struct SoundCloudClient {
    client_id_path: PathBuf,
    cookies_path: PathBuf,
    client: reqwest::Client,
    api_base: String,
    web_base: String,
    client_id: tokio::sync::Mutex<Option<String>>,
    cookies: Mutex<ScCookies>,
    pl_meta: Mutex<HashMap<String, PlMeta>>,
    me_cache: tokio::sync::Mutex<Option<(String, String)>>,
    write_delegate: Mutex<Option<Arc<dyn ScWriteDelegate>>>,
}

impl SoundCloudClient {
    pub fn new(user_data: PathBuf, client: reqwest::Client) -> Arc<Self> {
        Self::with_bases(user_data, client, SC_API, SC_WEB)
    }

    pub fn with_bases(
        user_data: PathBuf,
        client: reqwest::Client,
        api_base: &str,
        web_base: &str,
    ) -> Arc<Self> {
        let client_id_path = user_data.join("soundcloud-client.json");
        let cookies_path = user_data.join("soundcloud-cookies.json");
        let saved_id = fs::read_to_string(&client_id_path)
            .ok()
            .and_then(|s| serde_json::from_str::<ClientIdFile>(&s).ok())
            .map(|c| c.id)
            .filter(|id| !id.is_empty());
        let saved_cookies = fs::read_to_string(&cookies_path)
            .ok()
            .and_then(|s| serde_json::from_str::<ScCookies>(&s).ok())
            .unwrap_or_default();

        Arc::new(Self {
            client_id_path,
            cookies_path,
            client,
            api_base: api_base.trim_end_matches('/').to_string(),
            web_base: web_base.trim_end_matches('/').to_string(),
            client_id: tokio::sync::Mutex::new(saved_id),
            cookies: Mutex::new(saved_cookies),
            pl_meta: Mutex::new(HashMap::new()),
            me_cache: tokio::sync::Mutex::new(None),
            write_delegate: Mutex::new(None),
        })
    }

    pub fn set_write_delegate(&self, del: Arc<dyn ScWriteDelegate>) {
        *self.write_delegate.lock().unwrap() = Some(del);
    }

    pub fn set_cookies(&self, cookies: ScCookies) {
        let _ = write_private_file(
            &self.cookies_path,
            serde_json::to_string(&cookies)
                .unwrap_or_default()
                .as_bytes(),
        );
        *self.cookies.lock().unwrap() = cookies;
    }

    pub fn get_cookies(&self) -> ScCookies {
        self.cookies.lock().unwrap().clone()
    }

    pub fn clear_session(&self) {
        *self.cookies.lock().unwrap() = ScCookies::default();
        let _ = fs::remove_file(&self.cookies_path);
    }

    pub fn signed_in(&self) -> bool {
        self.cookies
            .lock()
            .unwrap()
            .oauth_token
            .as_ref()
            .is_some_and(|t| !t.is_empty())
    }

    pub async fn client_id(&self, fresh: bool) -> CoreResult<String> {
        if !fresh {
            if let Some(id) = self.client_id.lock().await.clone() {
                if !id.is_empty() {
                    return Ok(id);
                }
            }
        }
        let html = self
            .client
            .get(&self.web_base)
            .header(USER_AGENT, SC_UA)
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|_| CoreError::upstream("Could not reach SoundCloud. Please retry."))?
            .text()
            .await
            .unwrap_or_default();

        let script_re = Regex::new(r#"https://a-v2\.sndcdn\.com/assets/[^"]+\.js"#).unwrap();
        let mut urls: Vec<&str> = script_re.find_iter(&html).map(|m| m.as_str()).collect();
        urls.reverse();
        for u in urls {
            if let Ok(resp) = self
                .client
                .get(u)
                .header(USER_AGENT, SC_UA)
                .timeout(Duration::from_secs(15))
                .send()
                .await
            {
                if let Ok(js) = resp.text().await {
                    if let Some(id) = extract_client_id_from_js(&js) {
                        let _ = write_private_file(
                            &self.client_id_path,
                            serde_json::to_string(&ClientIdFile { id: id.clone() })
                                .unwrap_or_default()
                                .as_bytes(),
                        );
                        *self.client_id.lock().await = Some(id.clone());
                        return Ok(id);
                    }
                }
            }
        }
        Err(CoreError::upstream("Could not reach SoundCloud. Please retry."))
    }

    pub async fn refresh_token(&self) -> CoreResult<()> {
        let cookies = self.get_cookies();
        let mut pairs = Vec::new();
        if let Some(t) = &cookies.oauth_token {
            pairs.push(format!("oauth_token={t}"));
        }
        if let Some(d) = &cookies.datadome {
            pairs.push(format!("datadome={d}"));
        }
        for (k, v) in &cookies.extra {
            pairs.push(format!("{k}={v}"));
        }
        let resp = self
            .client
            .post(format!("{}/n/api/refresh-token", self.web_base))
            .header(ORIGIN, &self.web_base)
            .header(REFERER, format!("{}/", self.web_base))
            .header(USER_AGENT, SC_UA)
            .header(COOKIE, pairs.join("; "))
            .timeout(Duration::from_secs(20))
            .send()
            .await?;

        let mut next = cookies;
        for hv in resp.headers().get_all(reqwest::header::SET_COOKIE) {
            if let Ok(s) = hv.to_str() {
                if let Some((nv, _)) = s.split_once(';') {
                    if let Some((k, v)) = nv.split_once('=') {
                        let name = k.trim();
                        let val = v.trim();
                        let expired = s.to_ascii_lowercase().contains("max-age=0") || val.is_empty();
                        if name == "oauth_token" {
                            if expired {
                                next.oauth_token = None;
                            } else {
                                next.oauth_token = Some(val.to_string());
                                next.oauth_exp = Some(sc_token_exp(val));
                            }
                        } else if name == "datadome" {
                            if expired {
                                next.datadome = None;
                            } else {
                                next.datadome = Some(val.to_string());
                            }
                        } else if expired {
                            next.extra.remove(name);
                        } else {
                            next.extra.insert(name.to_string(), val.to_string());
                        }
                    }
                }
            }
        }
        self.set_cookies(next);
        Ok(())
    }

    pub async fn req(
        &self,
        method: &str,
        path_or_url: &str,
        body: Option<Value>,
        retry: bool,
        anon: bool,
    ) -> CoreResult<Value> {
        let full = if path_or_url.starts_with("http://") || path_or_url.starts_with("https://") {
            path_or_url.to_string()
        } else {
            format!("{}{path_or_url}", self.api_base)
        };
        let mut parsed = Url::parse(&full)
            .map_err(|_| CoreError::validation("not a SoundCloud address"))?;
        let expected_origin = Url::parse(&self.api_base)
            .map(|u| u.origin().ascii_serialization())
            .unwrap_or_default();
        if parsed.origin().ascii_serialization() != expected_origin {
            return Err(CoreError::validation("not a SoundCloud address"));
        }

        let cid = self.client_id(retry).await?;
        let pairs: Vec<(String, String)> = parsed
            .query_pairs()
            .filter(|(k, _)| k != "client_id")
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        {
            let mut qp = parsed.query_pairs_mut();
            qp.clear();
            for (k, v) in pairs {
                qp.append_pair(&k, &v);
            }
            qp.append_pair("client_id", &cid);
        }

        let mut c = self.get_cookies();
        if anon {
            c.oauth_token = None;
        } else if let Some(ref tok) = c.oauth_token {
            let exp = sc_token_exp(tok);
            let now = chrono::Utc::now().timestamp();
            if exp > 0 && exp - now < 300 {
                let _ = self.refresh_token().await;
                c = self.get_cookies();
            }
        }

        let (status, text) = if method != "GET" && c.oauth_token.is_some() {
            let del = self.write_delegate.lock().unwrap().clone();
            if let Some(delegate) = del {
                let res = delegate
                    .write_request(
                        method,
                        parsed.as_str(),
                        c.oauth_token.as_deref().unwrap_or(""),
                        body.clone(),
                    )
                    .await?;
                (res.status, res.text)
            } else {
                self.http_req(method, parsed.as_str(), &c, body.clone()).await?
            }
        } else {
            self.http_req(method, parsed.as_str(), &c, body.clone()).await?
        };

        if status == 403 && text.contains("captcha-delivery.com") {
            return Err(CoreError::auth(SC_VERIFY));
        }
        if (status == 401 || status == 403) && !retry {
            if status == 401 && c.oauth_token.is_some() {
                let _ = self.refresh_token().await;
            }
            return Box::pin(self.req(method, path_or_url, body, true, anon)).await;
        }
        if status == 401 {
            return Err(CoreError::auth(if c.oauth_token.is_some() {
                "Your SoundCloud login ran out: sign in again from the library."
            } else {
                "Sign in to SoundCloud to do this."
            }));
        }
        if status == 403 {
            return Err(CoreError::auth(
                "SoundCloud did not allow this request. Please try again.",
            ));
        }
        if status == 404 {
            return Err(CoreError::not_found("SoundCloud could not find this."));
        }
        if status == 400 && !text.is_empty() {
            let mut msg = String::new();
            if let Ok(j) = serde_json::from_str::<Value>(&text) {
                if let Some(s) = j
                    .get("error")
                    .or_else(|| j.get("message"))
                    .and_then(Value::as_str)
                {
                    msg = s.to_string();
                } else if let Some(errs) = j.get("errors").and_then(Value::as_array) {
                    msg = errs
                        .iter()
                        .filter_map(|e| {
                            e.get("error_message")
                                .or_else(|| e.get("message"))
                                .and_then(Value::as_str)
                                .or_else(|| e.as_str())
                        })
                        .collect::<Vec<_>>()
                        .join("; ");
                }
            }
            let detail = if msg.is_empty() {
                String::new()
            } else {
                format!(": {msg}")
            };
            return Err(CoreError::validation(format!(
                "SoundCloud rejected request (400{detail})."
            )));
        }
        if !(200..300).contains(&status) {
            return Err(CoreError::upstream(format!(
                "SoundCloud request failed ({status}). Try again later."
            )));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&text)?)
    }

    async fn http_req(
        &self,
        method: &str,
        url: &str,
        c: &ScCookies,
        body: Option<Value>,
    ) -> CoreResult<(u16, String)> {
        let m = reqwest::Method::from_bytes(method.as_bytes())
            .map_err(|_| CoreError::validation("bad method"))?;
        let mut builder = self
            .client
            .request(m, url)
            .header(ACCEPT, "application/json")
            .header(ORIGIN, &self.web_base)
            .header(REFERER, format!("{}/", self.web_base))
            .header(USER_AGENT, SC_UA)
            .timeout(Duration::from_secs(30));
        if let Some(ref tok) = c.oauth_token {
            builder = builder.header("Authorization", format!("OAuth {tok}"));
        }
        if let Some(ref dd) = c.datadome {
            builder = builder.header(COOKIE, format!("datadome={dd}"));
        }
        if let Some(b) = body {
            builder = builder
                .header(CONTENT_TYPE, "application/json")
                .body(b.to_string());
        }
        let resp = builder
            .send()
            .await
            .map_err(|_| CoreError::upstream("Could not connect to SoundCloud. Please retry."))?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        Ok((status, text))
    }

    async fn get(&self, path_or_url: &str) -> CoreResult<Value> {
        self.req("GET", path_or_url, None, false, false).await
    }

    async fn me_id(&self) -> CoreResult<String> {
        let tok = self.get_cookies().oauth_token.unwrap_or_default();
        if !tok.is_empty() {
            if let Some((cached_tok, cached_id)) = self.me_cache.lock().await.clone() {
                if cached_tok == tok && !cached_id.is_empty() {
                    return Ok(cached_id);
                }
            }
        }
        let me = self.get("/me").await?;
        let id = val_str(me.get("id"));
        *self.me_cache.lock().await = Some((tok, id.clone()));
        Ok(id)
    }

    pub async fn set_login(&self, value: &str) -> CoreResult<Account> {
        let prefix_re = Regex::new(r"(?i)^oauth_token\s*[=:]\s*").unwrap();
        let cleaned = prefix_re
            .replace(value.trim(), "")
            .trim_matches(|c| c == '"' || c == '\'')
            .to_string();
        let tok_re = Regex::new(r"^[\w.\-~+/=]{20,4096}$").unwrap();
        if !tok_re.is_match(&cleaned) {
            return Err(CoreError::validation(
                "That doesn't look like the oauth_token value. Copy only its Value.",
            ));
        }

        let prev = self.get_cookies();
        let mut next = prev.clone();
        next.oauth_token = Some(cleaned.clone());
        next.oauth_exp = Some(sc_token_exp(&cleaned));
        self.set_cookies(next);

        match self.get("/me").await {
            Ok(me) => {
                let name = me
                    .get("username")
                    .or_else(|| me.get("full_name"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let handle = me
                    .get("permalink")
                    .and_then(Value::as_str)
                    .map(|p| format!("@{p}"))
                    .unwrap_or_default();
                Ok(Account {
                    name,
                    handle,
                    base: None,
                    server_name: None,
                    kept: None,
                })
            }
            Err(e) => {
                self.set_cookies(prev);
                let msg = e.to_string();
                if msg.contains("ran out") || msg.contains("Sign in") {
                    Err(CoreError::auth(
                        "SoundCloud didn't accept that login (it may have run out): copy it again from your browser.",
                    ))
                } else {
                    Err(e)
                }
            }
        }
    }

    pub async fn account(&self) -> CoreResult<Option<Account>> {
        if !self.signed_in() {
            return Ok(None);
        }
        let me = self.get("/me").await?;
        let name = me
            .get("username")
            .or_else(|| me.get("full_name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let handle = me
            .get("permalink")
            .and_then(Value::as_str)
            .map(|p| format!("@{p}"))
            .unwrap_or_default();
        Ok(Some(Account {
            name,
            handle,
            base: None,
            server_name: None,
            kept: None,
        }))
    }

    pub async fn ping(&self) -> CoreResult<bool> {
        self.get("/search/tracks?q=a&limit=1").await?;
        Ok(true)
    }

    fn search_endpoint(filter: &str) -> &'static str {
        match filter {
            "songs" => "/search/tracks",
            "artists" => "/search/users",
            "albums" => "/search/albums",
            "playlists" => "/search/playlists_without_albums",
            _ => "/search",
        }
    }

    pub async fn find(&self, q: &str, filter: &str) -> CoreResult<Vec<Value>> {
        let ep = Self::search_endpoint(filter);
        let j = self
            .get(&format!("{ep}?q={}&limit=40", urlencoding::encode(q)))
            .await?;
        Ok(sc_list(&j)
            .iter()
            .filter_map(sc_card)
            .take(60)
            .collect())
    }

    pub async fn find_page(&self, q: &str, filter: &str, next: Option<&str>) -> CoreResult<PageResult> {
        let ep = Self::search_endpoint(filter);
        let target = match next {
            Some(n) if !n.is_empty() => n.to_string(),
            _ => format!("{ep}?q={}&limit=40", urlencoding::encode(q)),
        };
        let j = self.get(&target).await?;
        Ok(PageResult {
            items: sc_list(&j).iter().filter_map(sc_card).collect(),
            next: j
                .get("next_href")
                .and_then(Value::as_str)
                .map(String::from),
        })
    }

    pub async fn home(&self) -> CoreResult<Vec<Shelf>> {
        let j = self.get("/mixed-selections?limit=12").await?;
        let mut out = Vec::new();
        for s in sc_list(&j) {
            let title = s
                .get("title")
                .or_else(|| s.get("short_title"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let items: Vec<Value> = sc_list(s.get("items").unwrap_or(&Value::Null))
                .iter()
                .filter_map(sc_card)
                .collect();
            if !title.is_empty() && !items.is_empty() {
                out.push(Shelf {
                    title,
                    items,
                    more: None,
                });
            }
        }
        Ok(out)
    }

    async fn full_tracks(&self, tracks: &[Value]) -> CoreResult<Vec<Track>> {
        let mut have: HashMap<String, Value> = HashMap::new();
        let mut need = Vec::new();
        for t in tracks {
            let id = val_str(t.get("id"));
            if id.is_empty() {
                continue;
            }
            if t.get("title")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
            {
                have.insert(id, t.clone());
            } else {
                need.push(id);
            }
        }
        for chunk in need.chunks(50).take(10) {
            let j = self
                .get(&format!("/tracks?ids={}", chunk.join(",")))
                .await?;
            for item in sc_list(&j) {
                let id = val_str(item.get("id"));
                if !id.is_empty() {
                    have.insert(id, item.clone());
                }
            }
        }
        Ok(tracks
            .iter()
            .filter_map(|t| have.get(&val_str(t.get("id"))))
            .filter_map(sc_song)
            .collect())
    }

    fn remember_pl(&self, raw: &Value, card: &Value) {
        if raw.get("kind").and_then(Value::as_str) == Some("system-playlist") {
            return;
        }
        let cid = card.get("id").and_then(Value::as_str).unwrap_or("");
        let num = val_str(raw.get("id"));
        if !cid.is_empty() && !num.is_empty() {
            let secret = raw
                .get("secret_token")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            self.pl_meta
                .lock()
                .unwrap()
                .insert(cid.to_string(), PlMeta { num, secret });
        }
    }

    async fn resolve(&self, p: &str) -> CoreResult<Value> {
        let full = format!("{}{p}", self.web_base);
        self.get(&format!("/resolve?url={}", urlencoding::encode(&full)))
            .await
    }

    async fn fetch_playlist(&self, id: &str) -> CoreResult<Value> {
        if let Some(urn) = id.strip_prefix("urn:") {
            return self
                .get(&format!("/system-playlists/{}", urlencoding::encode(urn)))
                .await;
        }
        let mut meta = self.pl_meta.lock().unwrap().get(id).cloned();
        if meta.is_none() && id.chars().all(|c| c.is_ascii_digit()) && !id.is_empty() {
            meta = Some(PlMeta {
                num: id.to_string(),
                secret: String::new(),
            });
        }
        if let Some(ref m) = meta {
            let path = if m.secret.is_empty() {
                format!("/playlists/{}", m.num)
            } else {
                format!(
                    "/playlists/{}?secret_token={}",
                    m.num,
                    urlencoding::encode(&m.secret)
                )
            };
            if let Ok(v) = self.get(&path).await {
                return Ok(v);
            }
        }
        match self.resolve(id).await {
            Ok(v) => Ok(v),
            Err(e) => {
                if e.to_string().contains("could not find") && meta.is_none() {
                    let _ = self.playlists().await;
                    let refreshed = { self.pl_meta.lock().unwrap().get(id).cloned() };
                    if let Some(m) = refreshed {
                        let path = if m.secret.is_empty() {
                            format!("/playlists/{}", m.num)
                        } else {
                            format!(
                                "/playlists/{}?secret_token={}",
                                m.num,
                                urlencoding::encode(&m.secret)
                            )
                        };
                        return self.get(&path).await;
                    }
                }
                Err(e)
            }
        }
    }

    async fn own_playlist(&self, id: &str) -> CoreResult<Value> {
        if id.starts_with("urn:") {
            return Err(CoreError::validation(
                "SoundCloud's own mixes can't be changed",
            ));
        }
        let (pl, me) = tokio::join!(self.fetch_playlist(id), self.me_id());
        let pl = pl?;
        let me = me?;
        if val_str(pl.get("id")).is_empty() {
            return Err(CoreError::not_found(
                "SoundCloud could not find this playlist",
            ));
        }
        let owner = val_str(
            pl.get("user_id")
                .or_else(|| pl.get("user").and_then(|u| u.get("id"))),
        );
        if owner != me {
            return Err(CoreError::auth("this isn't your playlist"));
        }
        Ok(pl)
    }

    pub async fn playlist(&self, id: &str) -> CoreResult<Vec<Track>> {
        let pl = self.fetch_playlist(id).await?;
        let tracks = pl
            .get("tracks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        self.full_tracks(&tracks).await
    }

    pub async fn link(&self, raw_url: &str) -> CoreResult<Value> {
        let u = Url::parse(raw_url).map_err(|_| CoreError::validation("not a SoundCloud link"))?;
        let host = u.host_str().unwrap_or("");
        if !host.eq_ignore_ascii_case("soundcloud.com") && !host.to_ascii_lowercase().ends_with(".soundcloud.com") {
            return Err(CoreError::validation("not a SoundCloud link"));
        }
        let x = self.resolve(u.path()).await?;
        let kind = x.get("kind").and_then(Value::as_str).unwrap_or("");
        match kind {
            "track" => {
                let s = sc_song(&x)
                    .ok_or_else(|| CoreError::not_found("SoundCloud doesn't play this song here"))?;
                Ok(json!({
                    "kind": "song",
                    "title": s.title,
                    "sub": s.artists.join(", "),
                    "songs": [s],
                }))
            }
            "playlist" | "system-playlist" => {
                let tracks = x
                    .get("tracks")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let songs = self.full_tracks(&tracks).await?;
                Ok(json!({
                    "kind": "playlist",
                    "title": x.get("title").and_then(Value::as_str).unwrap_or(""),
                    "sub": x.get("user").and_then(|u| u.get("username")).and_then(Value::as_str).unwrap_or("SoundCloud"),
                    "img": sc_art(x.get("artwork_url").and_then(Value::as_str).unwrap_or(""), "t67x67"),
                    "songs": songs,
                }))
            }
            "user" => {
                let uid = val_str(x.get("id"));
                let j = self.get(&format!("/users/{uid}/toptracks?limit=50")).await?;
                let songs: Vec<Track> = sc_list(&j).iter().filter_map(sc_song).collect();
                Ok(json!({
                    "kind": "artist",
                    "title": x.get("username").and_then(Value::as_str).unwrap_or(""),
                    "sub": "Popular songs",
                    "img": sc_art(x.get("avatar_url").and_then(Value::as_str).unwrap_or(""), "t67x67"),
                    "songs": songs,
                }))
            }
            _ => Err(CoreError::validation(
                "Soranix can't play this kind of SoundCloud link",
            )),
        }
    }

    pub async fn dl_link(&self, raw_url: &str) -> CoreResult<Value> {
        let mut u = Url::parse(raw_url.trim())
            .map_err(|_| CoreError::validation("that isn't a SoundCloud link"))?;
        if u.host_str().is_some_and(|h| h.eq_ignore_ascii_case("on.soundcloud.com")) {
            let resp = self
                .client
                .get(u.as_str())
                .header(USER_AGENT, SC_UA)
                .timeout(Duration::from_secs(15))
                .send()
                .await?;
            u = resp.url().clone();
        }
        let host = u.host_str().unwrap_or("").to_ascii_lowercase();
        if u.scheme() != "https" || !matches!(host.as_str(), "soundcloud.com" | "www.soundcloud.com" | "m.soundcloud.com") {
            return Err(CoreError::validation("that isn't a SoundCloud link"));
        }
        let parts: Vec<&str> = u.path().split('/').filter(|s| !s.is_empty()).collect();
        if parts.is_empty() {
            return Err(CoreError::validation(
                "that link is SoundCloud's home page, not a song, playlist or person",
            ));
        }

        let sc_get_anon_fb = |path: String| async move {
            match self.req("GET", &path, None, false, false).await {
                Ok(v) => Ok(v),
                Err(e) if e.to_string().contains("login ran out") => {
                    self.req("GET", &path, None, true, true).await
                }
                Err(e) => Err(e),
            }
        };

        let map_dl_song = |a: &Value| -> Option<Value> {
            let mut s = sc_song(a)?;
            if let Some(sec) = a.get("secret_token").and_then(Value::as_str) {
                if !sec.is_empty() && !s.url.contains("/s-") {
                    s.url.push('/');
                    s.url.push_str(sec);
                }
            }
            let mut val = serde_json::to_value(&s).ok()?;
            let user = a
                .get("user")
                .and_then(|u| u.get("username"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let genre: String = a
                .get("genre")
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(80)
                .collect();
            let year: String = a
                .get("release_date")
                .or_else(|| a.get("display_date"))
                .or_else(|| a.get("created_at"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .chars()
                .take(4)
                .collect();
            let orig = a.get("downloadable").and_then(Value::as_bool).unwrap_or(false)
                && a.get("has_downloads_left").and_then(Value::as_bool).unwrap_or(false);
            let cover = a
                .get("artwork_url")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| a.get("user").and_then(|u| u.get("avatar_url")).and_then(Value::as_str))
                .unwrap_or("");
            val["user"] = json!(user);
            val["genre"] = json!(genre);
            val["year"] = json!(year);
            val["original"] = json!(orig);
            val["art"] = json!(sc_art(cover, "original"));
            Some(val)
        };

        let second = parts.get(1).copied().unwrap_or("");
        if parts.len() <= 2 && matches!(second, "likes" | "tracks" | "popular-tracks" | "") {
            let who = sc_get_anon_fb(format!(
                "/resolve?url={}",
                urlencoding::encode(&format!("{}/{}", self.web_base, parts[0]))
            ))
            .await?;
            if who.get("kind").and_then(Value::as_str) == Some("user") {
                let uid = val_str(who.get("id"));
                let name = who
                    .get("username")
                    .and_then(Value::as_str)
                    .unwrap_or(parts[0]);
                if second == "popular-tracks" {
                    let j = sc_get_anon_fb(format!("/users/{uid}/toptracks?limit=50")).await?;
                    let songs: Vec<Value> = sc_list(&j).iter().filter_map(&map_dl_song).collect();
                    return Ok(json!({
                        "kind": "popular",
                        "title": format!("{name} - Popular tracks"),
                        "songs": songs,
                    }));
                }
                let is_likes = second == "likes";
                let mut next = Some(if is_likes {
                    format!("/users/{uid}/track_likes?limit=50")
                } else {
                    format!("/users/{uid}/tracks?limit=50")
                });
                let mut out = Vec::new();
                for _ in 0..25 {
                    let Some(url) = next.take() else { break };
                    let j = sc_get_anon_fb(url).await?;
                    for item in sc_list(&j) {
                        let raw = if is_likes {
                            item.get("track").unwrap_or(&Value::Null)
                        } else {
                            item
                        };
                        if let Some(s) = map_dl_song(raw) {
                            out.push(s);
                            if out.len() >= 500 {
                                break;
                            }
                        }
                    }
                    if out.len() >= 500 {
                        break;
                    }
                    next = j.get("next_href").and_then(Value::as_str).map(String::from);
                }
                return Ok(json!({
                    "kind": if is_likes { "likes" } else { "tracks" },
                    "title": if is_likes { format!("{name} - Likes") } else { name.to_string() },
                    "songs": out,
                }));
            }
        }

        let x = sc_get_anon_fb(format!(
            "/resolve?url={}",
            urlencoding::encode(&format!("{}{}", self.web_base, u.path()))
        ))
        .await?;
        match x.get("kind").and_then(Value::as_str).unwrap_or("") {
            "track" => {
                let one = map_dl_song(&x)
                    .ok_or_else(|| CoreError::not_found("SoundCloud doesn't allow this song here"))?;
                Ok(json!({ "kind": "song", "title": "", "songs": [one] }))
            }
            "playlist" | "system-playlist" => {
                let tracks = x
                    .get("tracks")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut have: HashMap<String, Value> = HashMap::new();
                let mut need = Vec::new();
                for t in &tracks {
                    let id = val_str(t.get("id"));
                    if id.is_empty() {
                        continue;
                    }
                    if t.get("title")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                    {
                        have.insert(id, t.clone());
                    } else {
                        need.push(id);
                    }
                }
                for chunk in need.chunks(50).take(10) {
                    let j = sc_get_anon_fb(format!("/tracks?ids={}", chunk.join(","))).await?;
                    for item in sc_list(&j) {
                        let id = val_str(item.get("id"));
                        if !id.is_empty() {
                            have.insert(id, item.clone());
                        }
                    }
                }
                let songs: Vec<Value> = tracks
                    .iter()
                    .filter_map(|t| have.get(&val_str(t.get("id"))))
                    .filter_map(map_dl_song)
                    .take(500)
                    .collect();
                let title = x
                    .get("title")
                    .or_else(|| x.get("short_title"))
                    .and_then(Value::as_str)
                    .unwrap_or("SoundCloud playlist");
                Ok(json!({ "kind": "playlist", "title": title, "songs": songs }))
            }
            "user" => {
                let uid = val_str(x.get("id"));
                let mut next = Some(format!("/users/{uid}/tracks?limit=50"));
                let mut out = Vec::new();
                for _ in 0..25 {
                    let Some(url) = next.take() else { break };
                    let j = sc_get_anon_fb(url).await?;
                    for item in sc_list(&j) {
                        if let Some(s) = map_dl_song(item) {
                            out.push(s);
                            if out.len() >= 500 {
                                break;
                            }
                        }
                    }
                    if out.len() >= 500 {
                        break;
                    }
                    next = j.get("next_href").and_then(Value::as_str).map(String::from);
                }
                Ok(json!({
                    "kind": "tracks",
                    "title": x.get("username").and_then(Value::as_str).unwrap_or(""),
                    "songs": out,
                }))
            }
            _ => Err(CoreError::validation(
                "Soranix can't download this kind of SoundCloud link",
            )),
        }
    }

    pub async fn artist(&self, p: &str) -> CoreResult<Vec<Track>> {
        let u = self.resolve(p).await?;
        let uid = val_str(u.get("id"));
        let j = self.get(&format!("/users/{uid}/toptracks?limit=50")).await?;
        Ok(sc_list(&j).iter().filter_map(sc_song).collect())
    }

    pub async fn liked(&self) -> CoreResult<Vec<Track>> {
        let me = self.get("/me").await?;
        let uid = val_str(me.get("id"));
        let j = self
            .get(&format!("/users/{uid}/track_likes?limit=200"))
            .await?;
        Ok(sc_list(&j)
            .iter()
            .filter_map(|x| x.get("track").and_then(sc_song))
            .collect())
    }

    pub async fn playlists(&self) -> CoreResult<Vec<Value>> {
        let mut out = Vec::new();
        let mut next = Some("/me/library/all?limit=50".to_string());
        for _ in 0..10 {
            let Some(url) = next.take() else { break };
            let j = self.get(&url).await?;
            for x in sc_list(&j) {
                let raw = x.get("playlist").or_else(|| x.get("system_playlist"));
                if let Some(r) = raw {
                    if let Some(c) = sc_card(r) {
                        self.remember_pl(r, &c);
                        let kind_s = x.get("type").and_then(Value::as_str).unwrap_or("");
                        let own = !kind_s.to_ascii_lowercase().contains("like")
                            && x.get("system_playlist").is_none_or(Value::is_null);
                        out.push(json!({
                            "id": c["id"],
                            "name": c["name"],
                            "sub": c["sub"],
                            "img": c["img"],
                            "own": own,
                            "kind": kind_s,
                            "num": c["num"],
                            "sharing": c["sharing"],
                            "description": c["description"],
                            "link": c["link"],
                        }));
                    }
                }
            }
            next = j
                .get("next_href")
                .and_then(Value::as_str)
                .map(String::from);
        }
        Ok(out)
    }

    pub async fn new_playlist(&self, title: &str, ids: &[String]) -> CoreResult<Value> {
        let name: String = title.trim().chars().take(100).collect();
        if name.is_empty() {
            return Err(CoreError::validation("give the playlist a name"));
        }
        let tracks: Vec<u64> = ids
            .iter()
            .filter_map(|s| s.parse::<u64>().ok())
            .filter(|&n| n > 0)
            .collect();
        let pl = self
            .req(
                "POST",
                "/playlists",
                Some(json!({
                    "playlist": { "title": name, "sharing": "private", "tracks": tracks }
                })),
                false,
                false,
            )
            .await?;
        let c = sc_card(&pl)
            .ok_or_else(|| CoreError::upstream("SoundCloud did not make the playlist"))?;
        self.remember_pl(&pl, &c);
        Ok(c)
    }

    pub async fn like_playlist(
        &self,
        id: &str,
        on: bool,
        num: Option<u64>,
        owner_id: Option<u64>,
    ) -> CoreResult<bool> {
        if id.starts_with("urn:") {
            return Err(CoreError::validation(
                "SoundCloud's own mixes can't be liked here",
            ));
        }
        let (pl_id, pl_owner) = if let Some(n) = num.filter(|&x| x > 0) {
            (n.to_string(), owner_id.map(|o| o.to_string()).unwrap_or_default())
        } else {
            let pl = self.resolve(id).await?;
            let owner = val_str(
                pl.get("user_id")
                    .or_else(|| pl.get("user").and_then(|u| u.get("id"))),
            );
            (val_str(pl.get("id")), owner)
        };
        let me = self.me_id().await?;
        if pl_id.is_empty() {
            return Err(CoreError::not_found(
                "SoundCloud could not find this playlist",
            ));
        }
        if pl_owner == me {
            return Err(CoreError::validation("this is your own playlist"));
        }
        self.req(
            if on { "PUT" } else { "DELETE" },
            &format!("/users/{me}/playlist_likes/{pl_id}"),
            None,
            false,
            false,
        )
        .await?;
        Ok(true)
    }

    pub async fn like(&self, ids: &[String]) -> CoreResult<bool> {
        let me = self.me_id().await?;
        for id in ids {
            self.req(
                "PUT",
                &format!("/users/{me}/track_likes/{}", urlencoding::encode(id)),
                None,
                false,
                false,
            )
            .await?;
        }
        Ok(true)
    }

    pub async fn unlike(&self, ids: &[String]) -> CoreResult<bool> {
        let me = self.me_id().await?;
        for id in ids {
            self.req(
                "DELETE",
                &format!("/users/{me}/track_likes/{}", urlencoding::encode(id)),
                None,
                false,
                false,
            )
            .await?;
        }
        Ok(true)
    }

    pub async fn add_to_playlist(&self, id: &str, ids: &[String]) -> CoreResult<bool> {
        if id.starts_with("urn:") {
            return Err(CoreError::validation(
                "SoundCloud's own mixes can't be changed",
            ));
        }
        let (pl, me) = tokio::join!(self.fetch_playlist(id), self.get("/me"));
        let pl = pl?;
        let me = me?;
        let owner = val_str(
            pl.get("user_id")
                .or_else(|| pl.get("user").and_then(|u| u.get("id"))),
        );
        if owner != val_str(me.get("id")) {
            return Err(CoreError::auth(
                "you can only add songs to your own playlists",
            ));
        }
        let have: Vec<u64> = pl
            .get("tracks")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| t.get("id").and_then(Value::as_u64))
                    .collect()
            })
            .unwrap_or_default();
        let add: Vec<u64> = ids
            .iter()
            .filter_map(|s| s.parse::<u64>().ok())
            .filter(|n| *n > 0 && !have.contains(n))
            .collect();
        if !add.is_empty() {
            let mut merged = have;
            merged.extend(add);
            self.req(
                "PUT",
                &format!("/playlists/{}", val_str(pl.get("id"))),
                Some(json!({ "playlist": { "tracks": merged } })),
                false,
                false,
            )
            .await?;
        }
        Ok(true)
    }

    pub async fn edit_playlist(&self, id: &str, change: &Value) -> CoreResult<Value> {
        let mut pl = self.own_playlist(id).await?;
        let mut body = serde_json::Map::new();
        if let Some(t) = change.get("title").and_then(Value::as_str) {
            let name: String = t.trim().chars().take(100).collect();
            if name.is_empty() {
                return Err(CoreError::validation("give the playlist a name"));
            }
            body.insert("title".to_string(), json!(name));
        }
        if let Some(d) = change.get("description").and_then(Value::as_str) {
            body.insert(
                "description".to_string(),
                json!(d.chars().take(4000).collect::<String>()),
            );
        }
        if let Some(sh) = change.get("sharing").and_then(Value::as_str) {
            if !matches!(sh, "public" | "private") {
                return Err(CoreError::validation("bad sharing"));
            }
            body.insert("sharing".to_string(), json!(sh));
        }
        let j = self
            .req(
                "PUT",
                &format!("/playlists/{}", val_str(pl.get("id"))),
                Some(json!({ "playlist": body })),
                false,
                false,
            )
            .await?;
        if j.is_object() {
            Ok(sc_card(&j).unwrap_or(Value::Null))
        } else {
            if let Some(obj) = pl.as_object_mut() {
                for (k, v) in body {
                    obj.insert(k, v);
                }
            }
            Ok(sc_card(&pl).unwrap_or(Value::Null))
        }
    }

    pub async fn track_link(&self, id: &str) -> CoreResult<String> {
        let t = self.get(&format!("/tracks/{}", urlencoding::encode(id))).await?;
        Ok(t.get("permalink_url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string())
    }

    pub async fn delete_playlist(&self, id: &str) -> CoreResult<bool> {
        let pl = self.own_playlist(id).await?;
        self.req(
            "DELETE",
            &format!("/playlists/{}", val_str(pl.get("id"))),
            None,
            false,
            false,
        )
        .await?;
        Ok(true)
    }

    pub async fn remove_from_playlist(&self, id: &str, ids: &[String]) -> CoreResult<usize> {
        let pl = self.own_playlist(id).await?;
        let gone: HashSet<&str> = ids.iter().map(String::as_str).collect();
        let now: Vec<u64> = pl
            .get("tracks")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| t.get("id").and_then(Value::as_u64))
                    .collect()
            })
            .unwrap_or_default();
        let keep: Vec<u64> = now
            .iter()
            .copied()
            .filter(|n| !gone.contains(n.to_string().as_str()))
            .collect();
        if keep.len() != now.len() {
            self.req(
                "PUT",
                &format!("/playlists/{}", val_str(pl.get("id"))),
                Some(json!({ "playlist": { "tracks": keep } })),
                false,
                false,
            )
            .await?;
        }
        Ok(now.len() - keep.len())
    }

    pub async fn move_in_playlist(
        &self,
        id: &str,
        ids: &[String],
        where_val: &Value,
    ) -> CoreResult<Vec<String>> {
        let pl = self.own_playlist(id).await?;
        let target: MoveTarget =
            serde_json::from_value(where_val.clone()).map_err(|_| CoreError::validation("bad move"))?;
        let now: Vec<String> = pl
            .get("tracks")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().map(|t| val_str(t.get("id"))).collect())
            .unwrap_or_default();
        let order = reorder_ids(&now, ids, &target).map_err(CoreError::validation)?;
        if order != now {
            let nums: Vec<u64> = order.iter().filter_map(|s| s.parse().ok()).collect();
            self.req(
                "PUT",
                &format!("/playlists/{}", val_str(pl.get("id"))),
                Some(json!({ "playlist": { "tracks": nums } })),
                false,
                false,
            )
            .await?;
        }
        Ok(order)
    }

    pub async fn stream(&self, id: &str) -> CoreResult<StreamInfo> {
        let t = self
            .get(&format!("/tracks/{}", urlencoding::encode(id)))
            .await?;
        let all = t
            .get("media")
            .and_then(|m| m.get("transcodings"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let ogg_re = Regex::new(r"(?i)ogg|opus").unwrap();
        let ok: Vec<&Value> = all
            .iter()
            .filter(|x| {
                !x.get("snipped").and_then(Value::as_bool).unwrap_or(false)
                    && x.get("url").and_then(Value::as_str).is_some_and(|u| !u.is_empty())
                    && x.get("format")
                        .and_then(|f| f.get("protocol"))
                        .and_then(Value::as_str)
                        .is_some_and(|p| matches!(p, "hls" | "progressive"))
                    && !ogg_re.is_match(
                        x.get("format")
                            .and_then(|f| f.get("mime_type"))
                            .and_then(Value::as_str)
                            .unwrap_or(""),
                    )
            })
            .collect();
        let pick = ok
            .iter()
            .find(|x| {
                x.get("format")
                    .and_then(|f| f.get("protocol"))
                    .and_then(Value::as_str)
                    == Some("progressive")
            })
            .or_else(|| ok.first())
            .copied();

        let Some(picked) = pick else {
            let is_snip = all
                .iter()
                .any(|x| x.get("snipped").and_then(Value::as_bool).unwrap_or(false))
                || t.get("policy").and_then(Value::as_str) == Some("SNIP");
            return Err(CoreError::auth(if is_snip {
                "Go+ only - skipped"
            } else {
                "SoundCloud only streams this song encrypted (Go+) - skipped"
            }));
        };

        let pick_url = picked.get("url").and_then(Value::as_str).unwrap();
        let sep = if pick_url.contains('?') { '&' } else { '?' };
        let auth = t
            .get("track_authorization")
            .and_then(Value::as_str)
            .unwrap_or("");
        let s = self
            .get(&format!(
                "{pick_url}{sep}track_authorization={}",
                urlencoding::encode(auth)
            ))
            .await?;
        let final_url = s.get("url").and_then(Value::as_str).unwrap_or("");
        if !final_url.starts_with("https://") {
            return Err(CoreError::upstream(
                "SoundCloud gave no stream for this song",
            ));
        }
        let proto = picked
            .get("format")
            .and_then(|f| f.get("protocol"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let mime = picked
            .get("format")
            .and_then(|f| f.get("mime_type"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let track = sc_song(&t).unwrap_or_else(|| Track::new(id, ""));
        Ok(StreamInfo {
            url: final_url.to_string(),
            hls: proto == "hls",
            kbps: None,
            mime: Some(mime),
            track,
        })
    }

    pub async fn comments(&self, id: &str) -> CoreResult<Value> {
        let sid = id.trim();
        let id_re = Regex::new(r"^\d{1,15}$").unwrap();
        if !id_re.is_match(sid) {
            return Ok(json!({ "disabled": false, "timed": true, "items": [] }));
        }
        let mut items = Vec::new();
        let mut seen = HashSet::new();
        let mut next = Some(format!(
            "/tracks/{sid}/comments?limit=200&linked_partitioning=1&threaded=0"
        ));
        let mut guest = false;
        for _page in 0..4 {
            let Some(url) = next.take() else { break };
            if items.len() >= 500 {
                break;
            }
            let j = match self.req("GET", &url, None, false, guest).await {
                Ok(v) => v,
                Err(e) => {
                    let msg = e.to_string();
                    if !guest && (msg.contains("ran out") || msg.contains("Sign in")) {
                        guest = true;
                        self.req("GET", &url, None, false, true).await?
                    } else if msg.contains("not allow") || msg.contains("could not find") {
                        return Ok(json!({ "disabled": true, "timed": true, "items": [] }));
                    } else {
                        return Err(e);
                    }
                }
            };
            for x in sc_list(&j) {
                let cid = val_str(x.get("id"));
                let text = x
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if text.is_empty() || (!cid.is_empty() && !seen.insert(cid.clone())) {
                    continue;
                }
                let ts = x
                    .get("timestamp")
                    .and_then(Value::as_f64)
                    .filter(|n| n.is_finite())
                    .map(|n| n.round().max(0.0) as i64);
                let user = x
                    .get("user")
                    .and_then(|u| u.get("username").or_else(|| u.get("permalink")))
                    .and_then(Value::as_str)
                    .unwrap_or("listener")
                    .trim()
                    .to_string();
                items.push(json!({
                    "id": if cid.is_empty() { items.len().to_string() } else { cid },
                    "ts": ts,
                    "user": user,
                    "text": text,
                    "at": x.get("created_at").and_then(Value::as_str).unwrap_or(""),
                }));
                if items.len() >= 500 {
                    break;
                }
            }
            next = j.get("next_href").and_then(Value::as_str).map(String::from);
        }
        if items.is_empty() {
            if let Ok(t) = self
                .req("GET", &format!("/tracks/{sid}"), None, false, guest)
                .await
            {
                if t.get("commentable").and_then(Value::as_bool) == Some(false) {
                    return Ok(json!({ "disabled": true, "timed": true, "items": [] }));
                }
            }
        }
        Ok(json!({ "disabled": false, "timed": true, "items": items }))
    }

    pub async fn post_comment(
        &self,
        id: &str,
        body: &str,
        timestamp_ms: f64,
    ) -> CoreResult<Value> {
        let sid = id.trim();
        let id_re = Regex::new(r"^\d{1,15}$").unwrap();
        if !id_re.is_match(sid) {
            return Err(CoreError::validation("bad track id"));
        }
        let text: String = body.trim().chars().take(500).collect();
        if text.is_empty() {
            return Err(CoreError::validation("empty comment"));
        }
        let ts = timestamp_ms.round().max(0.0) as i64;
        let qs = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("body", &text)
            .append_pair("timestamp", &ts.to_string())
            .append_pair("threaded", "1")
            .append_pair("app_locale", "en")
            .finish();
        let j = self
            .req(
                "POST",
                &format!("/tracks/{sid}/comments?{qs}"),
                Some(json!({ "body": text, "timestamp": ts })),
                false,
                false,
            )
            .await?;
        let cid = val_str(j.get("id"));
        let user = j
            .get("user")
            .and_then(|u| u.get("username"))
            .and_then(Value::as_str)
            .unwrap_or("you")
            .to_string();
        Ok(json!({
            "id": if cid.is_empty() { chrono::Utc::now().timestamp_millis().to_string() } else { cid },
            "ts": ts,
            "user": user,
            "text": text,
        }))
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
            "setLogin" => Ok(serde_json::to_value(self.set_login(&str_arg(0)).await?)?),
            "ping" => Ok(json!(self.ping().await?)),
            "find" => Ok(json!(self.find(&str_arg(0), &str_arg(1)).await?)),
            "findPage" => {
                let next = args.get(2).and_then(Value::as_str);
                Ok(serde_json::to_value(
                    self.find_page(&str_arg(0), &str_arg(1), next).await?,
                )?)
            }
            "home" => Ok(serde_json::to_value(self.home().await?)?),
            "playlist" => Ok(serde_json::to_value(self.playlist(&str_arg(0)).await?)?),
            "album" => Ok(serde_json::to_value(self.playlist(&str_arg(0)).await?)?),
            "link" => self.link(&str_arg(0)).await,
            "dlLink" => self.dl_link(&str_arg(0)).await,
            "artist" => Ok(serde_json::to_value(self.artist(&str_arg(0)).await?)?),
            "liked" => Ok(serde_json::to_value(self.liked().await?)?),
            "playlists" => Ok(json!(self.playlists().await?)),
            "newPlaylist" => self.new_playlist(&str_arg(0), &str_vec(1)).await,
            "likePlaylist" => {
                let on = args.get(1).and_then(Value::as_bool).unwrap_or(false);
                let num = args.get(2).and_then(Value::as_u64);
                let oid = args.get(3).and_then(Value::as_u64);
                Ok(json!(self.like_playlist(&str_arg(0), on, num, oid).await?))
            }
            "like" => Ok(json!(self.like(&str_vec(0)).await?)),
            "unlike" => Ok(json!(self.unlike(&str_vec(0)).await?)),
            "addToPlaylist" => Ok(json!(self.add_to_playlist(&str_arg(0), &str_vec(1)).await?)),
            "editPlaylist" => {
                let ch = args.get(1).cloned().unwrap_or_else(|| json!({}));
                self.edit_playlist(&str_arg(0), &ch).await
            }
            "trackLink" => Ok(json!(self.track_link(&str_arg(0)).await?)),
            "deletePlaylist" => Ok(json!(self.delete_playlist(&str_arg(0)).await?)),
            "removeFromPlaylist" => {
                Ok(json!(self.remove_from_playlist(&str_arg(0), &str_vec(1)).await?))
            }
            "moveInPlaylist" => {
                let w = args.get(2).cloned().unwrap_or(Value::Null);
                Ok(serde_json::to_value(
                    self.move_in_playlist(&str_arg(0), &str_vec(1), &w).await?,
                )?)
            }
            "account" => Ok(serde_json::to_value(self.account().await?)?),
            "stream" => Ok(serde_json::to_value(self.stream(&str_arg(0)).await?)?),
            "comments" => self.comments(&str_arg(0)).await,
            "postComment" => {
                let ts = args.get(2).and_then(Value::as_f64).unwrap_or(0.0);
                self.post_comment(&str_arg(0), &str_arg(1), ts).await
            }
            _ => Err(CoreError::validation("unknown SoundCloud call")),
        }
    }
}

fn sc_list(j: &Value) -> &[Value] {
    if let Some(arr) = j.as_array() {
        arr.as_slice()
    } else if let Some(arr) = j.get("collection").and_then(Value::as_array) {
        arr.as_slice()
    } else {
        &[]
    }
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
