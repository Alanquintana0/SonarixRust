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
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Default)]
pub struct Catalog {
    key: RefCell<String>,
    spotify: RefCell<Option<Token>>,
    login: Cell<u64>,
}
struct Token {
    access: String,
    refresh: String,
    client: String,
    until: std::time::Instant,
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
                let mut t = track(SP, item["id"].as_str()?)?;
                t.title = item["name"].as_str()?.into();
                t.artist = item["artists"]
                    .as_array()?
                    .iter()
                    .filter_map(|a| a["name"].as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                t.dur = item["duration_ms"].as_u64().unwrap_or_default();
                t.album = item["album"]["name"].as_str().unwrap_or_default().into();
                Some(t)
            }
        })
        .collect()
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
        refresh: v["refresh_token"].as_str().unwrap_or(previous).into(),
        client: client_id,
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
        let _=socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nReturn to Soranix to check your sign-in.").await;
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
impl App {
    pub fn disconnect_catalog(&self) {
        if self.svc() == YT {
            self.catalog.key.take();
        } else {
            self.catalog.login.set(self.catalog.login.get() + 1);
            self.catalog.spotify.take();
        }
        self.status("Disconnected from catalog");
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
        let Some(v) = self.prompt(
            "Spotify · Register http://127.0.0.1:8888/ as redirect URI",
            &["Client ID"],
            false,
        ) else {
            return;
        };
        let id = v[0].as_str().unwrap_or_default().trim().to_owned();
        if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            self.status("Check your Spotify client ID");
            return;
        }
        let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", 8888)) else {
            self.status("Port 8888 is in use. Close the other player and retry.");
            return;
        };
        if listener.set_nonblocking(true).is_err() {
            self.status("Unable to start sign-in");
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
            ("scope", "user-library-read"),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ]);
        if !open(url.as_str()) {
            self.status("Could not open sign-in in your browser");
            return;
        }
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
                match result {
                    Ok(token) => {
                        app.catalog.spotify.replace(Some(token));
                        if app.svc() == SP {
                            app.status("Spotify connected. Search or choose Liked Songs")
                        }
                    }
                    Err(e) => {
                        if app.svc() == SP {
                            app.status(e)
                        }
                    }
                }
            },
        );
    }
    pub fn catalog_search(self: &Rc<Self>, query: String, liked: bool) {
        let svc = self.svc();
        if svc == YT && self.catalog.key.borrow().is_empty()
            || svc == SP && self.catalog.spotify.borrow().is_none()
        {
            self.status("Connect for catalog search, or paste a track link without signing in");
            return;
        }
        let key = if svc == YT {
            self.catalog.key.borrow().clone()
        } else {
            String::new()
        };
        let credentials = if svc == SP {
            self.catalog.spotify.borrow().as_ref().map(|t| {
                (
                    t.client.clone(),
                    t.access.clone(),
                    t.refresh.clone(),
                    t.until,
                )
            })
        } else {
            None
        };
        let app = self.clone();
        let serial = self.lib.request_id();
        let login = self.catalog.login.get();
        self.status("Searching…");
        self.services.task(
            async move {
                let c = client()?;
                let mut refreshed = None;
                let r = if let Some((id, mut access, refresh, until)) = credentials {
                    if std::time::Instant::now() >= until {
                        let t = token(
                            id.clone(),
                            &[
                                ("grant_type", "refresh_token"),
                                ("refresh_token", &refresh),
                                ("client_id", &id),
                            ],
                            &refresh,
                        )
                        .await?;
                        access = t.access.clone();
                        refreshed = Some(t);
                    }
                    if liked {
                        c.get("https://api.spotify.com/v1/me/tracks")
                            .query(&[("limit", "50")])
                    } else {
                        c.get("https://api.spotify.com/v1/search").query(&[
                            ("q", query.as_str()),
                            ("type", "track"),
                            ("limit", "10"),
                        ])
                    }
                    .bearer_auth(access)
                } else {
                    c.get("https://youtube.googleapis.com/youtube/v3/search")
                        .header("X-Goog-Api-Key", key)
                        .query(&[
                            ("part", "snippet"),
                            ("q", query.as_str()),
                            ("type", "video"),
                            ("videoCategoryId", "10"),
                            ("maxResults", "25"),
                        ])
                };
                Ok::<_, &'static str>((decode(svc, &request(r).await?), refreshed))
            },
            move |result| {
                if !app.lib.is_current(serial)
                    || app.svc() != svc
                    || app.catalog.login.get() != login
                {
                    return;
                }
                match result {
                    Ok((rows, token)) => {
                        if let Some(t) = token {
                            app.catalog.spotify.replace(Some(t));
                        }
                        app.lib.show(
                            rows,
                            if liked {
                                "Liked Songs"
                            } else {
                                "Search results"
                            },
                        );
                    }
                    Err(msg) => app.status(msg),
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
    fn provider_rows() {
        let v = json!({"items":[{"id":{"videoId":"abcdefghijk"},"snippet":{"title":"A &amp; B","channelTitle":"Band"}}]});
        assert_eq!(decode(YT, &v)[0].title, "A & B");
        let v = json!({"items":[{"track":{"id":"1234567890123456789012","name":"Test","artists":[{"name":"One"}],"duration_ms":1234}}]});
        assert_eq!(decode(SP, &v)[0].artist, "One");
    }
    #[test]
    fn sign_in_state() {
        assert!(callback("GET /?code=a&state=b HTTP/1.1", "c").is_none());
        assert_eq!(
            callback("GET /?code=a&state=b HTTP/1.1", "b"),
            Some(Ok("a".into()))
        );
    }
}
