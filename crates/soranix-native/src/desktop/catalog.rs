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

type Creds = (String, String, String, std::time::Instant);

async fn spotify_get(
    creds: &Creds,
    url: &str,
    query: &[(&str, &str)],
) -> Result<(Value, Option<Token>)> {
    let c = client()?;
    let (id, access, refresh, until) = creds;
    let mut active_access = access.clone();
    let mut refreshed = None;
    if std::time::Instant::now() >= *until {
        let t = token(
            id.clone(),
            &[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh),
                ("client_id", id),
            ],
            refresh,
        )
        .await?;
        active_access = t.access.clone();
        refreshed = Some(t);
    }
    let req = c.get(url).query(query).bearer_auth(active_access);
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
    fn sp_creds(&self) -> Option<Creds> {
        self.catalog.spotify.borrow().as_ref().map(|t| {
            (
                t.client.clone(),
                t.access.clone(),
                t.refresh.clone(),
                t.until,
            )
        })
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
            ("scope", "user-library-read user-read-recently-played user-top-read playlist-read-private playlist-read-collaborative user-follow-read user-read-private playlist-modify-private"),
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
                            app.status("Spotify connected. Loading your library…");
                            app.spotify_bootstrap();
                            app.spotify_liked(None);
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
                let name = me_res.ok().and_then(|(v, t)| {
                    if t.is_some() {
                        refreshed = t;
                    }
                    v["display_name"]
                        .as_str()
                        .or_else(|| v["id"].as_str())
                        .map(String::from)
                });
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
                (name, pls, refreshed)
            },
            move |(name, pls, tok)| {
                if app.catalog.login.get() != login {
                    return;
                }
                if let Some(t) = tok {
                    app.catalog.spotify.replace(Some(t));
                }
                if name.is_some() {
                    app.lib.sp_account.replace(name);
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
    fn sign_in_state() {
        assert!(callback("GET /?code=a&state=b HTTP/1.1", "c").is_none());
        assert_eq!(
            callback("GET /?code=a&state=b HTTP/1.1", "b"),
            Some(Ok("a".into()))
        );
    }
}
