// Public catalog and OAuth requests stay separate from the media proxy.
// Provider links are never sent to GStreamer as audio URLs.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;
pub const YT: usize = 7;
pub const SP: usize = 8;
const REDIRECT: &str = "http://127.0.0.1:8888/";
const SP_SCOPES: &str = "user-library-read user-read-recently-played user-top-read playlist-read-private playlist-read-collaborative user-follow-read user-read-private playlist-modify-private user-read-playback-state user-modify-playback-state user-read-currently-playing";
const SP_WEB_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";
const SP_SECRETS_URL: &str =
    "https://raw.githubusercontent.com/Thereallo1026/spotify-secrets/main/secrets/secretBytes.json";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Default)]
pub struct Catalog {
    key: RefCell<String>,
    spotify: RefCell<Option<Token>>,
    sp_product: RefCell<Option<String>>,
    sp_connect_device: RefCell<Option<String>>,
    sp_ytm_cache: RefCell<std::collections::HashMap<String, String>>,
    login: Cell<u64>,
}
impl Catalog {
    pub(super) fn ytm_id(&self, spotify_id: &str) -> Option<String> {
        self.sp_ytm_cache.borrow().get(spotify_id).cloned()
    }
    pub(super) fn clear_connect_device(&self) {
        self.sp_connect_device.take();
    }
    pub(super) fn has_connect_device(&self) -> bool {
        self.sp_connect_device.borrow().is_some()
    }
}
#[derive(Clone)]
pub(super) enum SpotifyAuth {
    OAuth {
        client_id: String,
        refresh: String,
    },
    WebSession {
        sp_dc: String,
        client_token: Option<String>,
    },
}
#[derive(Clone)]
struct Token {
    access: String,
    auth: SpotifyAuth,
    until: std::time::Instant,
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [
        0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity((data.len() + 9 + 63) & !63);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn hmac_sha1(key: &[u8], msg: &[u8]) -> [u8; 20] {
    let mut k_block = [0u8; 64];
    if key.len() > 64 {
        let digest = sha1(key);
        k_block[..20].copy_from_slice(&digest);
    } else {
        k_block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Vec::with_capacity(64 + msg.len());
    for &b in &k_block {
        inner.push(b ^ 0x36);
    }
    inner.extend_from_slice(msg);
    let inner_hash = sha1(&inner);
    let mut outer = [0u8; 64 + 20];
    for i in 0..64 {
        outer[i] = k_block[i] ^ 0x5c;
    }
    outer[64..].copy_from_slice(&inner_hash);
    sha1(&outer)
}

fn spotify_totp(cipher_bytes: &[u8], unix_secs: u64) -> String {
    let mut joined = String::new();
    for (i, &b) in cipher_bytes.iter().enumerate() {
        let x = b ^ (((i % 33) + 9) as u8);
        joined.push_str(&x.to_string());
    }
    let counter = (unix_secs / 30).to_be_bytes();
    let digest = hmac_sha1(joined.as_bytes(), &counter);
    let offset = (digest[19] & 0x0f) as usize;
    let bin = ((digest[offset] as u32 & 0x7f) << 24)
        | ((digest[offset + 1] as u32) << 16)
        | ((digest[offset + 2] as u32) << 8)
        | (digest[offset + 3] as u32);
    format!("{:06}", bin % 1_000_000)
}

fn clean_sp_dc(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if s.len() >= 6 && s[..6].eq_ignore_ascii_case("sp_dc=") {
        s = &s[6..];
    }
    if let Some((before, _)) = s.split_once(';') {
        s = before;
    }
    let s = s.trim().trim_matches('"').trim_matches('\'').trim();
    if s.is_empty()
        || s.bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return None;
    }
    Some(s.to_owned())
}

fn parse_session_script(html: &str) -> Option<(String, u64, String)> {
    let marker = r#"<script id="session" type="application/json">"#;
    let start = html.find(marker)? + marker.len();
    let rest = &html[start..];
    let end = rest.find("</script>")?;
    let v: Value = serde_json::from_str(rest[..end].trim()).ok()?;
    if v["isAnonymous"].as_bool() == Some(true) {
        return None;
    }
    let access = v["accessToken"].as_str()?.trim();
    if access.is_empty() {
        return None;
    }
    let client_id = v["clientId"].as_str().unwrap_or("").to_owned();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let expires_in = v["accessTokenExpirationTimestampMs"]
        .as_u64()
        .and_then(|exp| exp.checked_sub(now_ms))
        .map(|ms| (ms / 1000).clamp(60, 86400))
        .unwrap_or(3600);
    Some((access.to_owned(), expires_in, client_id))
}

fn parse_totp_secrets(v: &Value) -> Vec<(u32, Vec<u8>)> {
    let mut out = Vec::new();
    let to_bytes = |arr: &Value| -> Option<Vec<u8>> {
        let items = arr.as_array()?;
        let mut bytes = Vec::with_capacity(items.len());
        for item in items {
            let n = item.as_u64()?;
            if n > 255 {
                return None;
            }
            bytes.push(n as u8);
        }
        (!bytes.is_empty()).then_some(bytes)
    };
    if let Some(arr) = v.as_array() {
        for entry in arr {
            let Some(ver) = entry["version"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
            else {
                continue;
            };
            if let Some(bytes) = to_bytes(&entry["secret"]) {
                out.push((ver, bytes));
            }
        }
    } else if let Some(map) = v.as_object() {
        for (k, val) in map {
            let Ok(ver) = k.parse::<u32>() else {
                continue;
            };
            if let Some(bytes) = to_bytes(val) {
                out.push((ver, bytes));
            }
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}

async fn read_bounded(mut resp: reqwest::Response, max: usize) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        if data.len() + chunk.len() > max {
            return None;
        }
        data.extend_from_slice(&chunk);
    }
    Some(data)
}

async fn fetch_client_token(c: &reqwest::Client, client_id: &str) -> Option<String> {
    if client_id.is_empty() {
        return None;
    }
    let body = json!({
        "client_data": {
            "client_version": "1.2.59.354.g892d4f01",
            "client_id": client_id,
            "js_sdk_data": {
                "device_brand": "unknown",
                "device_model": "unknown",
                "os": "linux",
                "os_version": "unknown",
                "device_id": format!("{:032x}", rand::random::<u128>()),
                "device_type": "computer"
            }
        }
    });
    let resp = c
        .post("https://clienttoken.spotify.com/v1/clienttoken")
        .header("User-Agent", SP_WEB_UA)
        .header("Accept", "application/json")
        .json(&body)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let data = read_bounded(resp, 256 * 1024).await?;
    let v: Value = serde_json::from_slice(&data).ok()?;
    v.pointer("/granted_token/token")
        .and_then(Value::as_str)
        .map(String::from)
}

async fn spotify_web_token(sp_dc: &str) -> Result<Token> {
    let c = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::limited(5))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "Network unavailable")?;
    let cookie = format!("sp_dc={sp_dc}");

    // Strategy A: parse embedded session JSON from open.spotify.com.
    if let Ok(resp) = c
        .get("https://open.spotify.com/")
        .header("User-Agent", SP_WEB_UA)
        .header("Cookie", &cookie)
        .header("Accept", "text/html,application/xhtml+xml")
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Some(bytes) = read_bounded(resp, 4 * 1024 * 1024).await {
                if let Ok(html) = String::from_utf8(bytes) {
                    if let Some((access, expires_in, cid)) = parse_session_script(&html) {
                        let client_token = fetch_client_token(&c, &cid).await;
                        return Ok(Token {
                            access,
                            auth: SpotifyAuth::WebSession {
                                sp_dc: sp_dc.to_owned(),
                                client_token,
                            },
                            until: std::time::Instant::now()
                                + Duration::from_secs(expires_in.saturating_sub(60)),
                        });
                    }
                }
            }
        }
    }

    // Strategy B: TOTP token exchange using server-time and secretBytes.
    let local_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let server_secs = match c
        .get("https://open.spotify.com/api/server-time")
        .header("User-Agent", SP_WEB_UA)
        .timeout(Duration::from_secs(6))
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => read_bounded(resp, 64 * 1024)
            .await
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|v| v["serverTime"].as_u64())
            .unwrap_or(local_secs),
        _ => local_secs,
    };

    let mut candidates: Vec<(u32, Vec<u8>)> = Vec::new();
    if let Ok(resp) = c
        .get(SP_SECRETS_URL)
        .header("User-Agent", SP_WEB_UA)
        .timeout(Duration::from_secs(4))
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Some(bytes) = read_bounded(resp, 256 * 1024).await {
                if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                    candidates = parse_totp_secrets(&v);
                }
            }
        }
    }
    // Small built-in fallback list of known TOTP secret versions.
    let fallback: &[(u32, &[u8])] = &[
        (
            61,
            &[
                44, 55, 47, 42, 70, 40, 34, 114, 76, 74, 50, 111, 120, 97, 75, 76, 94, 102, 43, 69,
                49, 120, 118, 80, 64, 78,
            ],
        ),
        (
            60,
            &[
                79, 109, 69, 123, 90, 65, 46, 74, 94, 34, 58, 48, 70, 71, 92, 85, 122, 63, 91, 64,
                87, 87,
            ],
        ),
        (
            59,
            &[
                123, 105, 79, 70, 110, 59, 52, 125, 60, 49, 80, 70, 89, 75, 80, 86, 63, 53, 123,
                37, 117, 49, 52, 93, 77, 62, 47, 86, 48, 104, 68, 72,
            ],
        ),
    ];
    for &(ver, secret) in fallback {
        if !candidates.iter().any(|(v, _)| *v == ver) {
            candidates.push((ver, secret.to_vec()));
        }
    }

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    for (ver, secret) in candidates.into_iter().take(6) {
        let totp = spotify_totp(&secret, local_secs);
        let totp_server = spotify_totp(&secret, server_secs);
        let ver_str = ver.to_string();
        for reason in ["init", "transport"] {
            let Ok(resp) = c
                .get("https://open.spotify.com/api/token")
                .header("User-Agent", SP_WEB_UA)
                .header("Cookie", &cookie)
                .header("Accept", "application/json")
                .header("Referer", "https://open.spotify.com/")
                .query(&[
                    ("reason", reason),
                    ("productType", "web-player"),
                    ("totp", totp.as_str()),
                    ("totpServer", totp_server.as_str()),
                    ("totpVer", ver_str.as_str()),
                ])
                .timeout(Duration::from_secs(8))
                .send()
                .await
            else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Some(bytes) = read_bounded(resp, 256 * 1024).await else {
                continue;
            };
            let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            if v["isAnonymous"].as_bool() == Some(true) {
                return Err(
                    "Spotify rejected this sp_dc cookie. Sign in on open.spotify.com and copy sp_dc again.",
                );
            }
            if let Some(access) = v["accessToken"].as_str().filter(|s| !s.is_empty()) {
                let cid = v["clientId"].as_str().unwrap_or("");
                let client_token = fetch_client_token(&c, cid).await;
                let expires_in = v["accessTokenExpirationTimestampMs"]
                    .as_u64()
                    .and_then(|exp| exp.checked_sub(now_ms))
                    .map(|ms| (ms / 1000).clamp(60, 86400))
                    .unwrap_or(3600);
                return Ok(Token {
                    access: access.to_owned(),
                    auth: SpotifyAuth::WebSession {
                        sp_dc: sp_dc.to_owned(),
                        client_token,
                    },
                    until: std::time::Instant::now()
                        + Duration::from_secs(expires_in.saturating_sub(60)),
                });
            }
        }
    }
    Err("Could not start Spotify web session. Check your sp_dc cookie or use Spotify Premium (Client ID).")
}
fn valid_id(svc: usize, id: &str) -> bool {
    id.len() == if svc == YT { 11 } else { 22 }
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || svc == YT && matches!(b, b'-' | b'_'))
}
pub(super) fn track(svc: usize, id: &str) -> Option<Track> {
    if !matches!(svc, YT | SP) || !valid_id(svc, id) {
        return None;
    }
    let link = if svc == YT {
        format!("https://music.youtube.com/watch?v={id}")
    } else {
        format!("https://open.spotify.com/track/{id}")
    };
    Some(Track {
        service: svc,
        id: id.into(),
        title: format!("{} · {id}", NAMES[svc]),
        uri: Url::parse(&link).ok()?,
        ..Track::empty()
    })
}
pub fn link(s: &str) -> Option<Track> {
    if let Some(id) = s.trim().strip_prefix("spotify:track:") {
        return track(SP, id);
    }
    let u = Url::parse(s.trim()).ok()?;
    if u.scheme() != "https"
        || !u.username().is_empty()
        || u.password().is_some()
        || u.port().is_some()
    {
        return None;
    }
    match u.host_str()? {
        "open.spotify.com" => track(SP, u.path().strip_prefix("/track/")?),
        "youtu.be" => track(YT, u.path().strip_prefix('/')?),
        "youtube.com" | "www.youtube.com" | "music.youtube.com" | "m.youtube.com"
            if u.path() == "/watch" =>
        {
            track(YT, &u.query_pairs().find(|(k, _)| k == "v")?.1)
        }
        _ => None,
    }
}
fn spotify_cover(images: &Value) -> String {
    images
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|img| {
                    let w = img["width"].as_u64().unwrap_or(0);
                    (200..=640).contains(&w)
                })
                .or_else(|| arr.first())
        })
        .and_then(|img| img["url"].as_str())
        .filter(|s| {
            Url::parse(s).is_ok_and(|u| {
                u.scheme() == "https"
                    && u.port().is_none()
                    && u.host_str().is_some_and(|h| {
                        h.ends_with(".scdn.co")
                            || h == "scdn.co"
                            || h.ends_with(".spotifycdn.com")
                            || h == "spotifycdn.com"
                    })
            })
        })
        .unwrap_or("")
        .to_owned()
}

fn decode_sp_track(item: &Value, fallback_album: &str, fallback_cover: &str) -> Option<Track> {
    let mut t = track(SP, item["id"].as_str()?)?;
    t.title = item["name"].as_str()?.into();
    t.artist = item["artists"]
        .as_array()?
        .iter()
        .filter_map(|a| a["name"].as_str())
        .collect::<Vec<_>>()
        .join(", ");
    t.dur = item["duration_ms"].as_u64().unwrap_or_default();
    t.album = item["album"]["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_album)
        .into();
    let cov = spotify_cover(&item["album"]["images"]);
    t.cover = if cov.is_empty() {
        fallback_cover.into()
    } else {
        cov
    };
    Some(t)
}

fn decode_sp_album(item: &Value) -> Option<Track> {
    let id = item["id"].as_str()?;
    let title = item["name"].as_str()?;
    if !valid_id(SP, id) {
        return None;
    }
    let artists = item["artists"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x["name"].as_str())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let year = item["release_date"]
        .as_str()
        .and_then(|s| s.get(..4))
        .unwrap_or("");
    let sub = if !artists.is_empty() && !year.is_empty() {
        format!("{artists} • {year}")
    } else if !artists.is_empty() {
        artists
    } else {
        year.into()
    };
    Some(Track {
        service: SP,
        id: id.into(),
        kind: "album".into(),
        title: title.into(),
        artist: sub,
        cover: spotify_cover(&item["images"]),
        uri: Url::parse(&format!("https://open.spotify.com/album/{id}")).ok()?,
        ..Track::empty()
    })
}

fn decode_sp_artist(item: &Value) -> Option<Track> {
    let id = item["id"].as_str()?;
    let title = item["name"].as_str()?;
    if !valid_id(SP, id) {
        return None;
    }
    let genres = item["genres"]
        .as_array()
        .map(|g| {
            g.iter()
                .filter_map(Value::as_str)
                .take(3)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    Some(Track {
        service: SP,
        id: id.into(),
        kind: "artist".into(),
        title: title.into(),
        artist: genres,
        cover: spotify_cover(&item["images"]),
        uri: Url::parse(&format!("https://open.spotify.com/artist/{id}")).ok()?,
        ..Track::empty()
    })
}

fn decode_sp_playlist(item: &Value) -> Option<Track> {
    let id = item["id"].as_str()?;
    let title = item["name"].as_str()?;
    if !valid_id(SP, id) {
        return None;
    }
    let owner = item["owner"]["display_name"].as_str().unwrap_or("");
    Some(Track {
        service: SP,
        id: id.into(),
        kind: "playlist".into(),
        title: title.into(),
        artist: owner.into(),
        cover: spotify_cover(&item["images"]),
        uri: Url::parse(&format!("https://open.spotify.com/playlist/{id}")).ok()?,
        ..Track::empty()
    })
}

fn decode_sp_show(item: &Value) -> Option<Track> {
    let id = item["id"].as_str()?;
    let title = item["name"].as_str()?;
    if !valid_id(SP, id) {
        return None;
    }
    let publisher = item["publisher"].as_str().unwrap_or("");
    Some(Track {
        service: SP,
        id: id.into(),
        kind: "show".into(),
        title: title.into(),
        artist: publisher.into(),
        cover: spotify_cover(&item["images"]),
        uri: Url::parse(&format!("https://open.spotify.com/show/{id}")).ok()?,
        ..Track::empty()
    })
}

fn decode_sp_episode(item: &Value, show_name: &str, show_cover: &str) -> Option<Track> {
    let id = item["id"].as_str()?;
    let title = item["name"].as_str()?;
    if !valid_id(SP, id) {
        return None;
    }
    let cov = spotify_cover(&item["images"]);
    Some(Track {
        service: SP,
        id: id.into(),
        kind: "track".into(),
        title: title.into(),
        artist: show_name.into(),
        album: item["release_date"].as_str().unwrap_or("").into(),
        dur: item["duration_ms"].as_u64().unwrap_or_default(),
        cover: if cov.is_empty() {
            show_cover.into()
        } else {
            cov
        },
        uri: Url::parse(&format!("https://open.spotify.com/episode/{id}")).ok()?,
        ..Track::empty()
    })
}

fn decode(svc: usize, data: &Value) -> Vec<Track> {
    data.pointer("/tracks/items")
        .or_else(|| data.get("items"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let item = row.get("track").unwrap_or(row);
            if svc == YT {
                let mut t = track(YT, item.pointer("/id/videoId")?.as_str()?)?;
                let s = &item["snippet"];
                t.title = s["title"]
                    .as_str()?
                    .replace("&quot;", "\"")
                    .replace("&#39;", "'")
                    .replace("&amp;", "&");
                t.artist = s["channelTitle"].as_str().unwrap_or_default().into();
                Some(t)
            } else {
                decode_sp_track(item, "", "")
            }
        })
        .collect()
}

async fn ensure_active_token(tok: &Token) -> Result<(Token, Option<Token>)> {
    if std::time::Instant::now() < tok.until {
        return Ok((tok.clone(), None));
    }
    let next = match &tok.auth {
        SpotifyAuth::OAuth { client_id, refresh } => {
            token(
                client_id.clone(),
                &[
                    ("grant_type", "refresh_token"),
                    ("refresh_token", refresh),
                    ("client_id", client_id),
                ],
                refresh,
            )
            .await?
        }
        SpotifyAuth::WebSession { sp_dc, .. } => spotify_web_token(sp_dc).await?,
    };
    Ok((next.clone(), Some(next)))
}

fn apply_sp_headers(mut req: reqwest::RequestBuilder, tok: &Token) -> reqwest::RequestBuilder {
    req = req.bearer_auth(&tok.access);
    if let SpotifyAuth::WebSession { client_token, .. } = &tok.auth {
        req = req
            .header("App-Platform", "WebPlayer")
            .header("User-Agent", SP_WEB_UA);
        if let Some(ct) = client_token {
            req = req.header("client-token", ct);
        }
    }
    req
}

async fn spotify_get(
    tok: &Token,
    url: &str,
    query: &[(&str, &str)],
) -> Result<(Value, Option<Token>)> {
    let c = client()?;
    let (active, refreshed) = ensure_active_token(tok).await?;
    let req = apply_sp_headers(c.get(url).query(query), &active);
    Ok((request(req).await?, refreshed))
}
fn client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "Network unavailable")
}
pub(super) async fn request(r: reqwest::RequestBuilder) -> Result<Value> {
    let mut resp = r
        .send()
        .await
        .map_err(|_| "Unable to contact the music service")?;
    match resp.status().as_u16() {
        200 => {}
        400 | 401 | 403 => {
            return Err("Access denied. Check your developer app, sign-in and API quota.")
        }
        429 => return Err("Rate limit reached. Please try again later."),
        _ => return Err("The music service could not complete the request"),
    }
    let mut data = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|_| "Incomplete reply")? {
        if data.len() + chunk.len() > 4 * 1024 * 1024 {
            return Err("Response too large");
        }
        data.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&data).map_err(|_| "Unexpected response from the service")
}
async fn token(client_id: String, form: &[(&str, &str)], previous: &str) -> Result<Token> {
    let v = request(
        client()?
            .post("https://accounts.spotify.com/api/token")
            .form(form),
    )
    .await?;
    Ok(Token {
        access: v["access_token"].as_str().ok_or("Sign-in failed")?.into(),
        auth: SpotifyAuth::OAuth {
            client_id,
            refresh: v["refresh_token"].as_str().unwrap_or(previous).into(),
        },
        until: std::time::Instant::now()
            + Duration::from_secs(
                v["expires_in"]
                    .as_u64()
                    .unwrap_or(3600)
                    .min(86400)
                    .saturating_sub(60),
            ),
    })
}
fn callback(line: &str, state: &str) -> Option<Result<String>> {
    let path = line.strip_prefix("GET ")?.split_whitespace().next()?;
    if !path.starts_with("/?") {
        return None;
    }
    let u = Url::parse(&format!("http://127.0.0.1:8888{path}")).ok()?;
    if !u.query_pairs().any(|(k, v)| k == "state" && v == state) {
        return None;
    }
    if let Some((_, err)) = u.query_pairs().find(|(k, _)| k == "error") {
        return Some(Err(if err == "access_denied" {
            "Spotify sign-in was cancelled."
        } else {
            "Spotify sign-in failed."
        }));
    }
    Some(
        u.query_pairs()
            .find(|(k, v)| k == "code" && !v.is_empty())
            .map(|(_, v)| v.into_owned())
            .ok_or("Spotify sign-in cancelled"),
    )
}
async fn authorize(
    listener: std::net::TcpListener,
    client_id: String,
    verifier: String,
    state: String,
) -> Result<Token> {
    let server = tokio::net::TcpListener::from_std(listener)
        .map_err(|_| "Unable to start Spotify sign-in")?;
    loop {
        let (mut socket, _) = server
            .accept()
            .await
            .map_err(|_| "Unable to receive Spotify reply")?;
        let mut buf = [0; 8192];
        let mut n = 0;
        let read = async {
            while n < buf.len() {
                let count = socket.read(&mut buf[n..]).await.ok()?;
                if count == 0 {
                    return None;
                }
                n += count;
                if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            let text = std::str::from_utf8(&buf[..n]).ok()?;
            if !text
                .lines()
                .any(|l| l.eq_ignore_ascii_case("Host: 127.0.0.1:8888"))
            {
                return None;
            }
            callback(text.lines().next()?, &state)
        };
        let Ok(Some(code)) = tokio::time::timeout(Duration::from_secs(2), read).await else {
            continue;
        };
        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nSigned in to Spotify! You can close this tab and return to Soranix.").await;
        drop(socket);
        drop(server);
        return token(
            client_id.clone(),
            &[
                ("client_id", &client_id),
                ("grant_type", "authorization_code"),
                ("code", &code?),
                ("redirect_uri", REDIRECT),
                ("code_verifier", &verifier),
            ],
            "",
        )
        .await;
    }
}
pub fn open(url: &str) -> bool {
    gtk::gio::AppInfo::launch_default_for_uri(url, None::<&gtk::gio::AppLaunchContext>).is_ok()
}
fn normalize_match_text(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn pick_best_ytm_match<'a>(target: &Track, candidates: &'a [Track]) -> Option<&'a Track> {
    let t_title = normalize_match_text(&target.title);
    let t_artist = normalize_match_text(&target.artist);
    let artist_words: Vec<&str> = t_artist
        .split_whitespace()
        .filter(|w| w.len() >= 2)
        .collect();
    candidates
        .iter()
        .filter(|c| c.kind == "track" && c.service == YT)
        .max_by_key(|c| {
            let mut score: i32 = 0;
            let c_title = normalize_match_text(&c.title);
            let c_artist = normalize_match_text(&c.artist);
            if !t_title.is_empty() {
                if c_title == t_title {
                    score += 60;
                } else if c_title.contains(&t_title) || t_title.contains(&c_title) {
                    score += 30;
                }
            }
            if !artist_words.is_empty() {
                let hits = artist_words
                    .iter()
                    .filter(|w| c_artist.contains(**w) || c_title.contains(**w))
                    .count() as i32;
                score += hits * 15;
            }
            if target.dur > 0 && c.dur > 0 {
                let diff_ms = target.dur.abs_diff(c.dur);
                if diff_ms <= 5_000 {
                    score += 30;
                } else if diff_ms <= 10_000 {
                    score += 20;
                } else if diff_ms <= 25_000 {
                    score += 5;
                } else if diff_ms > 60_000 {
                    score -= 35;
                }
            }
            score
        })
}

async fn spotify_api_send(
    tok: &Token,
    method: reqwest::Method,
    url: &str,
    query: &[(&str, &str)],
    body: Option<Value>,
) -> Result<(u16, Option<Value>, Option<Token>)> {
    let c = client()?;
    let (active, refreshed) = ensure_active_token(tok).await?;
    let mut req = apply_sp_headers(c.request(method, url).query(query), &active);
    if let Some(b) = body {
        req = req.json(&b);
    }
    let resp = req
        .send()
        .await
        .map_err(|_| "Unable to contact Spotify")?;
    let code = resp.status().as_u16();
    if code == 204 {
        return Ok((code, None, refreshed));
    }
    let bytes = read_bounded(resp, 2 * 1024 * 1024).await.unwrap_or_default();
    let val = if bytes.is_empty() {
        None
    } else {
        serde_json::from_slice(&bytes).ok()
    };
    Ok((code, val, refreshed))
}

impl App {
    pub fn disconnect_catalog(&self) {
        if self.svc() == YT {
            self.catalog.key.take();
        } else {
            self.catalog.login.set(self.catalog.login.get() + 1);
            self.catalog.spotify.take();
            self.catalog.sp_product.take();
            self.catalog.clear_connect_device();
            self.lib.sp_account.take();
            self.lib.sp_playlists.borrow_mut().clear();
            self.lib.sp_albums.take();
            self.lib.sp_artists.take();
            self.lib.sp_shows.take();
            self.lib.sp_filter.take();
        }
        self.status("Disconnected from catalog");
    }
    pub(super) fn spotify_connected(&self) -> bool {
        self.catalog.spotify.borrow().is_some()
    }
    pub(super) fn spotify_is_free_mode(&self) -> bool {
        match self.catalog.spotify.borrow().as_ref().map(|t| &t.auth) {
            Some(SpotifyAuth::WebSession { .. }) => true,
            Some(SpotifyAuth::OAuth { .. }) => false,
            None => self.cfg.borrow().spotify_free,
        }
    }
    pub(super) fn spotify_auth_label(&self) -> &'static str {
        match self.catalog.spotify.borrow().as_ref().map(|t| &t.auth) {
            Some(SpotifyAuth::WebSession { .. }) => "Spotify Free",
            Some(SpotifyAuth::OAuth { .. }) => "Spotify Premium",
            None => {
                if self.cfg.borrow().spotify_free {
                    "Spotify Free"
                } else {
                    "Spotify Premium"
                }
            }
        }
    }
    fn sp_creds(&self) -> Option<Token> {
        self.catalog.spotify.borrow().clone()
    }
    pub fn connect_catalog(self: &Rc<Self>) {
        if self.svc() == YT {
            if let Some(v) = self.prompt(
                "YouTube Data API · Search this session",
                &["API key"],
                false,
            ) {
                let key = v[0].as_str().unwrap_or_default().trim();
                if key.is_empty() {
                    return;
                }
                self.catalog.key.replace(key.into());
                self.status("Search YouTube Music or paste a track link");
            }
            return;
        }
        self.show_sp_login(None);
        self.windows[3].present();
    }
    pub(super) fn connect_spotify_free(self: &Rc<Self>, raw_sp_dc: String) {
        let Some(sp_dc) = clean_sp_dc(&raw_sp_dc) else {
            self.set_sp_login_error("Paste the sp_dc cookie value from open.spotify.com.");
            return;
        };
        self.set_sp_login_busy(true);
        self.set_sp_login_error("");
        self.status("Checking Spotify session…");
        let n = self.catalog.login.get() + 1;
        self.catalog.login.set(n);
        let app = self.clone();
        self.services.task(
            async move {
                let tok = spotify_web_token(&sp_dc).await?;
                let (me, refreshed) =
                    spotify_get(&tok, "https://api.spotify.com/v1/me", &[]).await?;
                let final_tok = refreshed.unwrap_or(tok);
                let name = me["display_name"]
                    .as_str()
                    .or_else(|| me["id"].as_str())
                    .map(String::from);
                let product = me["product"].as_str().map(String::from);
                Ok::<_, &'static str>((final_tok, name, product))
            },
            move |res| {
                if app.catalog.login.get() != n {
                    return;
                }
                app.set_sp_login_busy(false);
                match res {
                    Ok((tok, name, product)) => {
                        app.catalog.spotify.replace(Some(tok));
                        app.catalog.sp_product.replace(product);
                        app.lib.sp_account.replace(name);
                        app.cfg.borrow_mut().spotify_free = true;
                        app.set_sp_login_visible(false);
                        if app.svc() == SP {
                            app.status("Spotify Free connected. Loading your library…");
                            app.spotify_bootstrap();
                            app.spotify_liked(None);
                        }
                    }
                    Err(e) => {
                        app.set_sp_login_error(e);
                        app.status(e);
                    }
                }
            },
        );
    }
    pub(super) fn connect_spotify_premium(self: &Rc<Self>, raw_id: String) {
        let id = raw_id.trim().to_owned();
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            self.set_sp_login_error(
                "That does not look like a Client ID (32 letters/numbers).",
            );
            return;
        }
        {
            let mut cfg = self.cfg.borrow_mut();
            cfg.spotify_client_id = id.clone();
            cfg.spotify_free = false;
        }
        let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", 8888)) else {
            let msg = "Port 8888 is in use. Close the other player and retry.";
            self.set_sp_login_error(msg);
            self.status(msg);
            return;
        };
        if listener.set_nonblocking(true).is_err() {
            let msg = "Unable to start sign-in";
            self.set_sp_login_error(msg);
            self.status(msg);
            return;
        }
        let verifier = B64.encode(rand::random::<[u8; 32]>());
        let challenge = B64.encode(Sha256::digest(verifier.as_bytes()));
        let state = B64.encode(rand::random::<[u8; 32]>());
        let mut url = Url::parse("https://accounts.spotify.com/authorize").unwrap();
        url.query_pairs_mut().extend_pairs([
            ("client_id", id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", REDIRECT),
            ("state", &state),
            ("scope", SP_SCOPES),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ]);
        if !open(url.as_str()) {
            let msg = "Could not open sign-in in your browser";
            self.set_sp_login_error(msg);
            self.status(msg);
            return;
        }
        self.set_sp_login_busy(true);
        self.set_sp_login_error("Finish Spotify sign-in in your browser…");
        self.status("Finish Spotify sign-in in your browser");
        let app = self.clone();
        let n = self.catalog.login.get() + 1;
        self.catalog.login.set(n);
        self.services.task(
            async move {
                tokio::time::timeout(
                    Duration::from_secs(180),
                    authorize(listener, id, verifier, state),
                )
                .await
                .unwrap_or(Err("Spotify sign-in timed out"))
            },
            move |result| {
                if app.catalog.login.get() != n {
                    return;
                }
                app.set_sp_login_busy(false);
                match result {
                    Ok(token) => {
                        app.catalog.spotify.replace(Some(token));
                        app.set_sp_login_visible(false);
                        if app.svc() == SP {
                            app.status("Spotify connected. Loading your library…");
                            app.spotify_bootstrap();
                            app.spotify_liked(None);
                        }
                    }
                    Err(e) => {
                        app.set_sp_login_error(e);
                        if app.svc() == SP {
                            app.status(e);
                        }
                    }
                }
            },
        );
    }
    pub(super) fn play_spotify_via_ytm(self: &Rc<Self>, track: Track) {
        if track.uri.as_str().contains("/episode/") {
            self.status("Podcast episodes cannot play via YouTube Music");
            return;
        }
        let id = self.play_id.get();
        let cached = self.catalog.ytm_id(&track.id);
        let sp_id = track.id.clone();
        let target = track.clone();
        self.status(&format!("Finding on YouTube Music: {}…", track.title));
        let app = self.clone();
        self.services.task(
            async move {
                let vid = if let Some(v) = cached {
                    v
                } else {
                    let q = format!("{} {}", target.artist, target.title);
                    let found = match ytm::search(q.clone(), 1, None).await {
                        Ok((rows, _)) if pick_best_ytm_match(&target, &rows).is_some() => {
                            pick_best_ytm_match(&target, &rows).map(|t| t.id.clone())
                        }
                        _ => ytm::search(q, 0, None)
                            .await
                            .ok()
                            .and_then(|(rows, _)| {
                                pick_best_ytm_match(&target, &rows).map(|t| t.id.clone())
                            }),
                    };
                    found?
                };
                let url = ytm::stream(&vid).await?;
                Some((vid, url))
            },
            move |res| {
                if app.play_id.get() != id {
                    return;
                }
                match res {
                    Some((vid, url)) => {
                        app.catalog.sp_ytm_cache.borrow_mut().insert(sp_id, vid);
                        let mut playable = track;
                        playable.uri = url;
                        app.start(playable);
                    }
                    None => app.status("Not found on YouTube Music"),
                }
            },
        );
    }
    pub(super) fn play_spotify(self: &Rc<Self>, track: Track) {
        if self.spotify_is_free_mode() {
            self.play_spotify_via_ytm(track);
            return;
        }
        let tok = self
            .sp_creds()
            .filter(|t| matches!(t.auth, SpotifyAuth::OAuth { .. }));
        let id = self.play_id.get();
        let app = self.clone();
        glib::MainContext::default().spawn_local(async move {
            if let Some(tok) = tok {
                let track_uri = if track.uri.as_str().contains("/episode/") {
                    format!("spotify:episode:{}", track.id)
                } else {
                    format!("spotify:track:{}", track.id)
                };
                let job = app.services.rt.spawn(async move {
                    let (devs, refreshed) = spotify_get(
                        &tok,
                        "https://api.spotify.com/v1/me/player/devices",
                        &[],
                    )
                    .await
                    .ok()?;
                    let active_tok = refreshed.clone().unwrap_or(tok);
                    let list = devs["devices"].as_array()?;
                    let chosen = list
                        .iter()
                        .find(|d| d["is_active"].as_bool() == Some(true))
                        .or_else(|| list.first())?;
                    let dev_id = chosen["id"].as_str()?.to_owned();
                    let dev_name = chosen["name"].as_str().unwrap_or("Spotify").to_owned();
                    let (code, _, r2) = spotify_api_send(
                        &active_tok,
                        reqwest::Method::PUT,
                        "https://api.spotify.com/v1/me/player/play",
                        &[("device_id", dev_id.as_str())],
                        Some(json!({ "uris": [track_uri] })),
                    )
                    .await
                    .ok()?;
                    let final_ref = r2.or(refreshed);
                    matches!(code, 200 | 204).then_some((dev_id, dev_name, final_ref))
                });
                if let Ok(Some((dev_id, dev_name, refreshed))) = job.await {
                    if app.play_id.get() != id {
                        return;
                    }
                    if let Some(t) = refreshed {
                        app.catalog.spotify.replace(Some(t));
                    }
                    app.catalog.sp_connect_device.replace(Some(dev_id));
                    app.status(&format!("Playing on Spotify ({dev_name})"));
                    app.attach_external_mpris(track);
                    return;
                }
            }
            if app.play_id.get() != id {
                return;
            }
            if media::has_mpris_spotify().await {
                app.open_external(track);
                return;
            }
            if app.play_id.get() != id {
                return;
            }
            app.status("No Spotify app open — playing via YouTube Music…");
            app.play_spotify_via_ytm(track);
        });
    }
    pub(super) fn spotify_web_command(
        self: &Rc<Self>,
        action: &'static str,
        value: Option<f64>,
    ) -> bool {
        let Some(dev_id) = self.catalog.sp_connect_device.borrow().clone() else {
            return false;
        };
        let Some(tok) = self
            .sp_creds()
            .filter(|t| matches!(t.auth, SpotifyAuth::OAuth { .. }))
        else {
            return false;
        };
        let dur_ms = self.p.borrow().queue.current().map(|t| t.dur).unwrap_or(0);
        let app = self.clone();
        let id = self.play_id.get();
        self.services.task(
            async move {
                let (method, path, extra): (reqwest::Method, &str, Vec<(&str, String)>) =
                    match action {
                        "PlayPause" | "Stop" => (
                            reqwest::Method::PUT,
                            "https://api.spotify.com/v1/me/player/pause",
                            vec![],
                        ),
                        "Play" => (
                            reqwest::Method::PUT,
                            "https://api.spotify.com/v1/me/player/play",
                            vec![],
                        ),
                        "Next" => (
                            reqwest::Method::POST,
                            "https://api.spotify.com/v1/me/player/next",
                            vec![],
                        ),
                        "Previous" => (
                            reqwest::Method::POST,
                            "https://api.spotify.com/v1/me/player/previous",
                            vec![],
                        ),
                        "Volume" => {
                            let pct = (value.unwrap_or(0.7).clamp(0., 1.) * 100.).round() as u32;
                            (
                                reqwest::Method::PUT,
                                "https://api.spotify.com/v1/me/player/volume",
                                vec![("volume_percent", pct.to_string())],
                            )
                        }
                        "Seek" => {
                            if dur_ms == 0 {
                                return None;
                            }
                            let ms =
                                (dur_ms as f64 * value.unwrap_or(0.).clamp(0., 1.)).round() as u64;
                            (
                                reqwest::Method::PUT,
                                "https://api.spotify.com/v1/me/player/seek",
                                vec![("position_ms", ms.to_string())],
                            )
                        }
                        _ => return None,
                    };
                let mut q: Vec<(&str, &str)> = vec![("device_id", dev_id.as_str())];
                for (k, v) in &extra {
                    q.push((k, v.as_str()));
                }
                spotify_api_send(&tok, method, path, &q, None)
                    .await
                    .ok()
                    .and_then(|(_, _, r)| r)
            },
            move |refreshed| {
                if app.play_id.get() == id {
                    if let Some(t) = refreshed {
                        app.catalog.spotify.replace(Some(t));
                    }
                }
            },
        );
        true
    }
    pub(super) fn spotify_bootstrap(self: &Rc<Self>) {
        let Some(creds) = self.sp_creds() else {
            return;
        };
        let app = self.clone();
        let login = self.catalog.login.get();
        self.services.task(
            async move {
                let (me_res, pl_res) = tokio::join!(
                    spotify_get(&creds, "https://api.spotify.com/v1/me", &[]),
                    spotify_get(
                        &creds,
                        "https://api.spotify.com/v1/me/playlists",
                        &[("limit", "50")],
                    ),
                );
                let mut refreshed = None;
                let mut product = None;
                let mut me_err = None;
                let name = match me_res {
                    Ok((v, t)) => {
                        if t.is_some() {
                            refreshed = t;
                        }
                        product = v["product"].as_str().map(String::from);
                        v["display_name"]
                            .as_str()
                            .or_else(|| v["id"].as_str())
                            .map(String::from)
                    }
                    Err(e) => {
                        me_err = Some(e);
                        None
                    }
                };
                let pls = pl_res
                    .ok()
                    .map(|(v, t)| {
                        if t.is_some() {
                            refreshed = t;
                        }
                        v["items"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(decode_sp_playlist)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                (name, product, pls, refreshed, me_err)
            },
            move |(name, product, pls, tok, me_err)| {
                if app.catalog.login.get() != login {
                    return;
                }
                if let Some(t) = tok {
                    app.catalog.spotify.replace(Some(t));
                }
                if product.is_some() {
                    app.catalog.sp_product.replace(product);
                }
                if name.is_some() {
                    app.lib.sp_account.replace(name);
                } else if let Some(e) = me_err {
                    app.set_sp_login_error(e);
                }
                app.lib.sp_playlists.replace(pls);
                if app.svc() == SP {
                    app.render_sp_sidebar();
                }
            },
        );
    }
    pub(super) fn spotify_liked(self: &Rc<Self>, next: Option<String>) {
        let Some(creds) = self.sp_creds() else {
            self.status("Connect to Spotify to view Liked Songs");
            return;
        };
        let append = next.is_some();
        let url = next.unwrap_or_else(|| "https://api.spotify.com/v1/me/tracks?limit=50".into());
        let app = self.clone();
        let serial = self.lib.request_id();
        let login = self.catalog.login.get();
        if !append {
            self.lib.show(vec![], "Liked Songs");
        }
        self.lib.count.set_text("Spotify");
        self.status("Loading Liked Songs…");
        self.services.task(
            async move { spotify_get(&creds, &url, &[]).await },
            move |res| {
                if !app.lib.is_current(serial)
                    || app.svc() != SP
                    || app.catalog.login.get() != login
                {
                    return;
                }
                match res {
                    Ok((v, tok)) => {
                        if let Some(t) = tok {
                            app.catalog.spotify.replace(Some(t));
                        }
                        let mut rows = if append {
                            app.lib.rows.take()
                        } else {
                            vec![]
                        };
                        rows.extend(decode(SP, &v));
                        let next_url = v["next"].as_str().map(String::from);
                        app.lib.show(rows, "Liked Songs");
                        app.lib.count.set_text("Spotify");
                        app.lib.next.replace(next_url);
                    }
                    Err(msg) => app.status(msg),
                }
            },
        );
    }
    pub(super) fn spotify_recent(self: &Rc<Self>) {
        let Some(creds) = self.sp_creds() else {
            self.status("Connect to Spotify to view Recently Played");
            return;
        };
        let app = self.clone();
        let serial = self.lib.request_id();
        let login = self.catalog.login.get();
        self.lib.show(vec![], "Recently Played");
        self.lib.count.set_text("Spotify");
        self.status("Loading Recently Played…");
        self.services.task(
            async move {
                spotify_get(
                    &creds,
                    "https://api.spotify.com/v1/me/player/recently-played",
                    &[("limit", "50")],
                )
                .await
            },
            move |res| {
                if !app.lib.is_current(serial)
                    || app.svc() != SP
                    || app.catalog.login.get() != login
                {
                    return;
                }
                match res {
                    Ok((v, tok)) => {
                        if let Some(t) = tok {
                            app.catalog.spotify.replace(Some(t));
                        }
                        app.lib.show(decode(SP, &v), "Recently Played");
                        app.lib.count.set_text("Spotify");
                    }
                    Err(msg) => app.status(msg),
                }
            },
        );
    }
    pub(super) fn spotify_top(self: &Rc<Self>, is_artists: bool, range: &'static str) {
        let Some(creds) = self.sp_creds() else {
            self.status("Connect to Spotify to view your top items");
            return;
        };
        let kind_path = if is_artists { "artists" } else { "tracks" };
        let heading = if is_artists {
            "Your Top Artists"
        } else {
            "Your Top Songs"
        };
        let active_idx = match range {
            "short_term" => 0,
            "long_term" => 2,
            _ => 1,
        };
        let app = self.clone();
        let serial = self.lib.request_id();
        let login = self.catalog.login.get();
        self.lib.show(vec![], heading);
        self.lib.count.set_text("Spotify");
        self.status("Loading…");
        let url = format!("https://api.spotify.com/v1/me/top/{kind_path}");
        self.services.task(
            async move {
                spotify_get(&creds, &url, &[("limit", "50"), ("time_range", range)]).await
            },
            move |res| {
                if !app.lib.is_current(serial)
                    || app.svc() != SP
                    || app.catalog.login.get() != login
                {
                    return;
                }
                match res {
                    Ok((v, tok)) => {
                        if let Some(t) = tok {
                            app.catalog.spotify.replace(Some(t));
                        }
                        if is_artists {
                            let rows: Vec<Track> = v["items"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(decode_sp_artist)
                                .collect();
                            app.show_cards(rows, heading, "Spotify");
                        } else {
                            app.lib.show(decode(SP, &v), heading);
                            app.lib.count.set_text("Spotify");
                        }
                        let a = app.clone();
                        app.show_tabs(
                            vec![
                                "Last 4 weeks".into(),
                                "Last 6 months".into(),
                                "All time".into(),
                            ],
                            active_idx,
                            move |i| {
                                let r = ["short_term", "medium_term", "long_term"][i];
                                a.spotify_top(is_artists, r);
                            },
                        );
                    }
                    Err(msg) => app.status(msg),
                }
            },
        );
    }
    pub(super) fn spotify_saved_albums(self: &Rc<Self>, next: Option<String>) {
        let Some(creds) = self.sp_creds() else {
            self.status("Connect to Spotify to view Saved Albums");
            return;
        };
        let append = next.is_some();
        let url = next.unwrap_or_else(|| "https://api.spotify.com/v1/me/albums?limit=50".into());
        let app = self.clone();
        let serial = self.lib.request_id();
        let login = self.catalog.login.get();
        if !append {
            self.lib.show(vec![], "Saved Albums");
        }
        self.lib.count.set_text("Spotify");
        self.status("Loading Saved Albums…");
        self.services.task(
            async move { spotify_get(&creds, &url, &[]).await },
            move |res| {
                if !app.lib.is_current(serial)
                    || app.svc() != SP
                    || app.catalog.login.get() != login
                {
                    return;
                }
                match res {
                    Ok((v, tok)) => {
                        if let Some(t) = tok {
                            app.catalog.spotify.replace(Some(t));
                        }
                        let mut rows = if append {
                            app.lib.rows.take()
                        } else {
                            vec![]
                        };
                        rows.extend(
                            v["items"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|row| decode_sp_album(&row["album"])),
                        );
                        let next_url = v["next"].as_str().map(String::from);
                        app.show_cards(rows, "Saved Albums", "Spotify");
                        app.lib.next.replace(next_url);
                    }
                    Err(msg) => app.status(msg),
                }
            },
        );
    }
    pub(super) fn spotify_discover(self: &Rc<Self>) {
        let Some(creds) = self.sp_creds() else {
            self.status("Connect to Spotify to discover new music");
            return;
        };
        let app = self.clone();
        let serial = self.lib.request_id();
        let login = self.catalog.login.get();
        self.lib.show(vec![], "Discover new music");
        self.lib.count.set_text("Spotify");
        self.status("Loading Discover…");
        self.services.task(
            async move {
                let fallback_genres = ["indie", "rock", "electronic", "hip hop", "jazz", "soul"];
                let mut genre = fallback_genres[rand::random::<usize>() % fallback_genres.len()]
                    .to_string();
                let mut refreshed = None;
                if let Ok((top, t)) = spotify_get(
                    &creds,
                    "https://api.spotify.com/v1/me/top/artists",
                    &[("limit", "20"), ("time_range", "medium_term")],
                )
                .await
                {
                    if t.is_some() {
                        refreshed = t;
                    }
                    let genres: Vec<String> = top["items"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .flat_map(|a| {
                            a["genres"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Value::as_str)
                                .map(String::from)
                                .collect::<Vec<_>>()
                        })
                        .collect();
                    if !genres.is_empty() {
                        genre = genres[rand::random::<usize>() % genres.len()].clone();
                    }
                }
                let q = format!("genre:\"{genre}\"");
                let (v, t2) = spotify_get(
                    &creds,
                    "https://api.spotify.com/v1/search",
                    &[("q", q.as_str()), ("type", "track"), ("limit", "25")],
                )
                .await?;
                if t2.is_some() {
                    refreshed = t2;
                }
                let mut rows = decode(SP, &v);
                if rows.is_empty() {
                    let (v2, t3) = spotify_get(
                        &creds,
                        "https://api.spotify.com/v1/search",
                        &[("q", genre.as_str()), ("type", "track"), ("limit", "25")],
                    )
                    .await?;
                    if t3.is_some() {
                        refreshed = t3;
                    }
                    rows = decode(SP, &v2);
                }
                Ok::<_, &'static str>((genre, rows, refreshed))
            },
            move |res| {
                if !app.lib.is_current(serial)
                    || app.svc() != SP
                    || app.catalog.login.get() != login
                {
                    return;
                }
                match res {
                    Ok((genre, rows, tok)) => {
                        if let Some(t) = tok {
                            app.catalog.spotify.replace(Some(t));
                        }
                        app.show_cards(rows, &format!("Discover: {genre}"), "Spotify");
                    }
                    Err(msg) => app.status(msg),
                }
            },
        );
    }
    pub(super) fn spotify_discover_podcasts(self: &Rc<Self>, topic: &'static str) {
        let Some(creds) = self.sp_creds() else {
            self.status("Connect to Spotify to discover podcasts");
            return;
        };
        const TOPICS: [(&str, &str); 10] = [
            ("podcast", "Popular"),
            ("comedy", "Comedy"),
            ("true crime", "True crime"),
            ("news", "News"),
            ("sports", "Sports"),
            ("business", "Business"),
            ("health", "Health"),
            ("technology", "Technology"),
            ("history", "History"),
            ("music", "Music"),
        ];
        let active_idx = TOPICS.iter().position(|(k, _)| *k == topic).unwrap_or(0);
        let app = self.clone();
        let serial = self.lib.request_id();
        let login = self.catalog.login.get();
        self.lib.show(vec![], "Discover podcasts");
        self.lib.count.set_text("Spotify");
        self.status("Loading podcasts…");
        self.services.task(
            async move {
                spotify_get(
                    &creds,
                    "https://api.spotify.com/v1/search",
                    &[("q", topic), ("type", "show"), ("limit", "20")],
                )
                .await
            },
            move |res| {
                if !app.lib.is_current(serial)
                    || app.svc() != SP
                    || app.catalog.login.get() != login
                {
                    return;
                }
                match res {
                    Ok((v, tok)) => {
                        if let Some(t) = tok {
                            app.catalog.spotify.replace(Some(t));
                        }
                        let rows: Vec<Track> = v
                            .pointer("/shows/items")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(decode_sp_show)
                            .collect();
                        app.show_cards(rows, "Discover podcasts", "Spotify");
                        let a = app.clone();
                        app.show_tabs(
                            TOPICS.iter().map(|(_, lbl)| (*lbl).into()).collect(),
                            active_idx,
                            move |i| {
                                a.spotify_discover_podcasts(TOPICS[i].0);
                            },
                        );
                    }
                    Err(msg) => app.status(msg),
                }
            },
        );
    }
    pub(super) fn spotify_search(
        self: &Rc<Self>,
        query: String,
        tab: &'static str,
        next: Option<String>,
    ) {
        let Some(creds) = self.sp_creds() else {
            self.status("Connect for catalog search, or paste a track link without signing in");
            return;
        };
        const TABS: [(&str, &str); 5] = [
            ("track", "Songs"),
            ("album", "Albums"),
            ("artist", "Artists"),
            ("playlist", "Playlists"),
            ("show", "Podcasts"),
        ];
        let active_idx = TABS.iter().position(|(k, _)| *k == tab).unwrap_or(0);
        let append = next.is_some();
        let heading = format!("Search: {query}");
        self.lib.filter.replace(tab.into());
        let app = self.clone();
        let serial = self.lib.request_id();
        let login = self.catalog.login.get();
        if !append {
            self.lib.show(vec![], &heading);
        }
        self.lib.count.set_text("Spotify");
        self.status("Searching…");
        let q_req = query.clone();
        self.services.task(
            async move {
                if let Some(url) = next {
                    spotify_get(&creds, &url, &[]).await
                } else {
                    spotify_get(
                        &creds,
                        "https://api.spotify.com/v1/search",
                        &[("q", q_req.as_str()), ("type", tab), ("limit", "25")],
                    )
                    .await
                }
            },
            move |res| {
                if !app.lib.is_current(serial)
                    || app.svc() != SP
                    || app.catalog.login.get() != login
                {
                    return;
                }
                match res {
                    Ok((v, tok)) => {
                        if let Some(t) = tok {
                            app.catalog.spotify.replace(Some(t));
                        }
                        let mut rows = if append {
                            app.lib.rows.take()
                        } else {
                            vec![]
                        };
                        let section = match tab {
                            "album" => &v["albums"],
                            "artist" => &v["artists"],
                            "playlist" => &v["playlists"],
                            "show" => &v["shows"],
                            _ => &v["tracks"],
                        };
                        let next_url = section["next"].as_str().map(String::from);
                        rows.extend(
                            section["items"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|item| match tab {
                                    "album" => decode_sp_album(item),
                                    "artist" => decode_sp_artist(item),
                                    "playlist" => decode_sp_playlist(item),
                                    "show" => decode_sp_show(item),
                                    _ => decode_sp_track(item, "", ""),
                                }),
                        );
                        if tab == "track" {
                            app.lib.show(rows, &heading);
                            app.lib.count.set_text("Spotify");
                        } else {
                            app.show_cards(rows, &heading, "Spotify");
                        }
                        app.lib.next.replace(next_url);
                        let a = app.clone();
                        let q = query.clone();
                        app.show_tabs(
                            TABS.iter().map(|(_, lbl)| (*lbl).into()).collect(),
                            active_idx,
                            move |i| {
                                a.spotify_search(q.clone(), TABS[i].0, None);
                            },
                        );
                    }
                    Err(msg) => app.status(msg),
                }
            },
        );
    }
    pub(super) fn spotify_browse(self: &Rc<Self>, item: &Track) {
        let Some(creds) = self.sp_creds() else {
            self.status("Connect to Spotify first");
            return;
        };
        let kind = item.kind.clone();
        let id = item.id.clone();
        let title = item.title.clone();
        let cover = item.cover.clone();
        let url = match kind.as_str() {
            "album" => format!("https://api.spotify.com/v1/albums/{id}/tracks"),
            "artist" => format!("https://api.spotify.com/v1/artists/{id}/albums"),
            "playlist" => format!("https://api.spotify.com/v1/playlists/{id}/tracks"),
            "show" => format!("https://api.spotify.com/v1/shows/{id}/episodes"),
            _ => return,
        };
        let app = self.clone();
        let serial = self.lib.request_id();
        let login = self.catalog.login.get();
        self.lib.show(vec![], &title);
        self.lib.count.set_text("Spotify");
        self.status("Loading…");
        self.services.task(
            async move { spotify_get(&creds, &url, &[("limit", "50")]).await },
            move |res| {
                if !app.lib.is_current(serial)
                    || app.svc() != SP
                    || app.catalog.login.get() != login
                {
                    return;
                }
                match res {
                    Ok((v, tok)) => {
                        if let Some(t) = tok {
                            app.catalog.spotify.replace(Some(t));
                        }
                        if kind == "artist" {
                            let rows: Vec<Track> = v["items"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(decode_sp_album)
                                .collect();
                            app.show_cards(rows, &title, "Spotify");
                        } else {
                            let rows: Vec<Track> = v["items"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|row| match kind.as_str() {
                                    "album" => decode_sp_track(row, &title, &cover),
                                    "playlist" => {
                                        decode_sp_track(row.get("track").unwrap_or(row), "", "")
                                    }
                                    "show" => decode_sp_episode(row, &title, &cover),
                                    _ => None,
                                })
                                .collect();
                            app.lib.show(rows, &title);
                            app.lib.count.set_text("Spotify");
                        }
                    }
                    Err(msg) => app.status(msg),
                }
            },
        );
    }
    pub(super) fn spotify_load_chip(self: &Rc<Self>, chip: &'static str) {
        if chip == "playlists" {
            return;
        }
        let Some(creds) = self.sp_creds() else {
            return;
        };
        let app = self.clone();
        let login = self.catalog.login.get();
        let (url, query): (&str, &[(&str, &str)]) = match chip {
            "podcasts" => ("https://api.spotify.com/v1/me/shows", &[("limit", "50")]),
            "albums" => ("https://api.spotify.com/v1/me/albums", &[("limit", "50")]),
            "artists" => (
                "https://api.spotify.com/v1/me/following",
                &[("type", "artist"), ("limit", "50")],
            ),
            _ => return,
        };
        self.services.task(
            async move { spotify_get(&creds, url, query).await },
            move |res| {
                if app.catalog.login.get() != login {
                    return;
                }
                if let Ok((v, tok)) = res {
                    if let Some(t) = tok {
                        app.catalog.spotify.replace(Some(t));
                    }
                    match chip {
                        "podcasts" => {
                            let items: Vec<Track> = v["items"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|row| decode_sp_show(&row["show"]))
                                .collect();
                            app.lib.sp_shows.replace(Some(items));
                        }
                        "albums" => {
                            let items: Vec<Track> = v["items"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(|row| decode_sp_album(&row["album"]))
                                .collect();
                            app.lib.sp_albums.replace(Some(items));
                        }
                        "artists" => {
                            let items: Vec<Track> = v
                                .pointer("/artists/items")
                                .and_then(Value::as_array)
                                .into_iter()
                                .flatten()
                                .filter_map(decode_sp_artist)
                                .collect();
                            app.lib.sp_artists.replace(Some(items));
                        }
                        _ => {}
                    }
                    if app.svc() == SP {
                        app.render_sp_sidebar();
                    }
                }
            },
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_tracks_only() {
        assert_eq!(
            link("https://youtu.be/abcdefghijk?t=2")
                .unwrap()
                .uri
                .as_str(),
            "https://music.youtube.com/watch?v=abcdefghijk"
        );
        assert!(link("spotify:track:1234567890123456789012").is_some());
        for s in [
            "https://youtube.com.fake/watch?v=abcdefghijk",
            "https://open.spotify.com/track/abc",
            "https://user@youtu.be/abcdefghijk",
            "https://youtu.be/abc%2Fdefghij",
        ] {
            assert!(link(s).is_none());
        }
    }
    #[test]
    fn spotify_decoders() {
        let img = json!([{"url":"https://i.scdn.co/image/abc123","width":300,"height":300}]);
        assert_eq!(spotify_cover(&img), "https://i.scdn.co/image/abc123");
        let bad_img = json!([{"url":"https://example.com/evil.jpg","width":300}]);
        assert_eq!(spotify_cover(&bad_img), "");
        let al = decode_sp_album(&json!({
            "id":"1234567890123456789012","name":"Night Drive",
            "artists":[{"name":"Demo Tapes"}],"release_date":"2024-05-01","images":img
        }))
        .unwrap();
        assert_eq!(al.kind, "album");
        assert_eq!(al.artist, "Demo Tapes • 2024");
        assert_eq!(al.cover, "https://i.scdn.co/image/abc123");
        let ar = decode_sp_artist(&json!({
            "id":"1234567890123456789012","name":"Paper Satellites",
            "genres":["indie","dreampop"],"images":img
        }))
        .unwrap();
        assert_eq!(ar.kind, "artist");
        assert_eq!(ar.artist, "indie, dreampop");
        let pl = decode_sp_playlist(&json!({
            "id":"1234567890123456789012","name":"Evening drive",
            "owner":{"display_name":"demo"},"images":img
        }))
        .unwrap();
        assert_eq!(pl.kind, "playlist");
        assert_eq!(pl.artist, "demo");
        let sh = decode_sp_show(&json!({
            "id":"1234567890123456789012","name":"Late Radio",
            "publisher":"Studio X","images":img
        }))
        .unwrap();
        assert_eq!(sh.kind, "show");
        assert_eq!(sh.artist, "Studio X");
    }
    #[test]
    fn provider_rows() {
        let v = json!({"items":[{"id":{"videoId":"abcdefghijk"},"snippet":{"title":"A &amp; B","channelTitle":"Band"}}]});
        assert_eq!(decode(YT, &v)[0].title, "A & B");
        let v = json!({"items":[{"track":{"id":"1234567890123456789012","name":"Test","artists":[{"name":"One"}],"duration_ms":1234}}]});
        assert_eq!(decode(SP, &v)[0].artist, "One");
    }
    #[test]
    fn sha1_and_hmac_vectors() {
        let hex = |bytes: [u8; 20]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(hex(sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(
            hex(sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        // RFC 2202 test case 2
        assert_eq!(
            hex(hmac_sha1(b"Jefe", b"what do ya want for nothing?")),
            "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"
        );
    }
    #[test]
    fn spotify_totp_derivation() {
        let secret = [44u8, 55, 47, 42, 70, 40, 34, 114];
        let code1 = spotify_totp(&secret, 1_700_000_000);
        let code2 = spotify_totp(&secret, 1_700_000_000);
        assert_eq!(code1.len(), 6);
        assert!(code1.bytes().all(|b| b.is_ascii_digit()));
        assert_eq!(code1, code2);
        // Same 30s window produces same code.
        assert_eq!(
            spotify_totp(&secret, 1_700_000_010),
            spotify_totp(&secret, 1_700_000_015)
        );
    }
    #[test]
    fn clean_sp_dc_variants() {
        assert_eq!(clean_sp_dc("abc123").as_deref(), Some("abc123"));
        assert_eq!(
            clean_sp_dc("  sp_dc=AQD_token_val; Path=/; HttpOnly ").as_deref(),
            Some("AQD_token_val")
        );
        assert_eq!(clean_sp_dc("SP_DC=\"quoted\"").as_deref(), Some("quoted"));
        assert!(clean_sp_dc("").is_none());
        assert!(clean_sp_dc("sp_dc=;").is_none());
        assert!(clean_sp_dc("bad\r\ntoken").is_none());
        assert!(clean_sp_dc("has space").is_none());
    }
    #[test]
    fn parse_session_and_secrets() {
        let html = r#"<html><script id="session" type="application/json">{"accessToken":"tok123","accessTokenExpirationTimestampMs":9999999999999,"isAnonymous":false,"clientId":"cid1"}</script></html>"#;
        let (tok, exp, cid) = parse_session_script(html).unwrap();
        assert_eq!(tok, "tok123");
        assert!(exp >= 60);
        assert_eq!(cid, "cid1");

        let anon = r#"<script id="session" type="application/json">{"accessToken":"tok123","isAnonymous":true}</script>"#;
        assert!(parse_session_script(anon).is_none());

        let arr = parse_totp_secrets(&json!([
            {"version": 59, "secret": [1, 2, 3]},
            {"version": 61, "secret": [4, 5]}
        ]));
        assert_eq!(arr[0], (61, vec![4, 5]));
        assert_eq!(arr[1], (59, vec![1, 2, 3]));

        let map = parse_totp_secrets(&json!({
            "58": [9, 8],
            "62": [7, 6]
        }));
        assert_eq!(map[0], (62, vec![7, 6]));
        assert_eq!(map[1], (58, vec![9, 8]));
    }
    #[test]
    fn ytm_match_scoring() {
        let target = Track {
            service: SP,
            id: "1234567890123456789012".into(),
            title: "Midnight City".into(),
            artist: "M83".into(),
            dur: 243_000,
            ..Track::empty()
        };
        let wrong_cover = Track {
            service: YT,
            id: "aaaaaaaaaaa".into(),
            title: "Midnight City (Acoustic Piano Cover)".into(),
            artist: "Random Pianist".into(),
            dur: 320_000,
            ..Track::empty()
        };
        let exact = Track {
            service: YT,
            id: "bbbbbbbbbbb".into(),
            title: "Midnight City".into(),
            artist: "M83".into(),
            dur: 244_000,
            ..Track::empty()
        };
        let candidates = [wrong_cover, exact];
        let picked = pick_best_ytm_match(&target, &candidates).unwrap();
        assert_eq!(picked.id, "bbbbbbbbbbb");
    }
    #[test]
    fn sign_in_state() {
        assert!(callback("GET /?code=a&state=b HTTP/1.1", "c").is_none());
        assert_eq!(
            callback("GET /?code=a&state=b HTTP/1.1", "b"),
            Some(Ok("a".into()))
        );
        assert_eq!(
            callback("GET /?error=access_denied&state=b HTTP/1.1", "b"),
            Some(Err("Spotify sign-in was cancelled."))
        );
    }
}
