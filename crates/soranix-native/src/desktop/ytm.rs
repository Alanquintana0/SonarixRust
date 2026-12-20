// Signed-out YouTube Music catalog and playback.
// Only renderer fields are read. No scripts, page cookies or user session.
use super::*;
use url::Url;
type Result<T> = std::result::Result<T, &'static str>;
pub type Shelves = Vec<(String, Vec<Track>)>;
pub const FILTERS: [(&str, &str); 6] = [
    ("All", ""),
    ("Songs", "EgWKAQIIAWoMEA4QChADEAQQCRAF"),
    ("Videos", "EgWKAQIQAWoMEA4QChADEAQQCRAF"),
    ("Albums", "EgWKAQIYAWoMEA4QChADEAQQCRAF"),
    ("Artists", "EgWKAQIgAWoMEA4QChADEAQQCRAF"),
    ("Playlists", "EgeKAQQoAEABagwQDhAKEAMQBBAJEAU="),
];
fn walk<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            if let Some(x) = m.get(key) {
                out.push(x)
            } else {
                for x in m.values() {
                    walk(x, key, out)
                }
            }
        }
        Value::Array(a) => {
            for x in a {
                walk(x, key, out)
            }
        }
        _ => {}
    }
}
fn all<'a>(v: &'a Value, key: &str) -> Vec<&'a Value> {
    let mut out = vec![];
    walk(v, key, &mut out);
    out
}
fn first<'a>(v: &'a Value, key: &str) -> &'a Value {
    all(v, key).first().copied().unwrap_or(&Value::Null)
}
fn text(v: &Value) -> String {
    if let Some(s) = v["simpleText"].as_str() {
        return s.into();
    }
    v["runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["text"].as_str())
        .collect()
}
fn page(v: &Value) -> &str {
    v.pointer("/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        .and_then(Value::as_str)
        .unwrap_or_default()
}
fn ms(s: &str) -> Option<u64> {
    let n = s.trim().split(':').collect::<Vec<_>>();
    if !(2..=3).contains(&n.len()) {
        return None;
    }
    n.iter()
        .try_fold(0u64, |t, s| Some(t * 60 + s.parse::<u16>().ok()? as u64))
        .map(|t| t * 1000)
}
fn picture(v: &Value) -> String {
    first(v, "thumbnails")
        .as_array()
        .and_then(|a| {
            a.iter()
                .find(|t| t["width"].as_u64().unwrap_or(0) >= 144)
                .or_else(|| a.last())
        })
        .and_then(|t| t["url"].as_str())
        .filter(|s| {
            Url::parse(s).is_ok_and(|u| {
                u.scheme() == "https"
                    && u.port().is_none()
                    && u.host_str().is_some_and(|h| {
                        [".ytimg.com", ".googleusercontent.com", ".ggpht.com"]
                            .iter()
                            .any(|end| h.ends_with(end))
                    })
            })
        })
        .unwrap_or("")
        .to_owned()
}
fn is_stat(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    value.starts_with(|c: char| c.is_ascii_digit())
        && [
            " play",
            " plays",
            " view",
            " views",
            " likes",
            " subscribers",
            " songs",
        ]
        .iter()
        .any(|suffix| value.ends_with(suffix))
}

pub(super) fn missing_artist(t: &Track) -> bool {
    t.artist.trim().is_empty() || is_stat(&t.artist)
}

fn item(v: &Value) -> Option<Track> {
    let cols = all(
        &v["flexColumns"],
        "musicResponsiveListItemFlexColumnRenderer",
    );
    let title = cols
        .first()
        .map(|col| text(&col["text"]))
        .unwrap_or_else(|| text(&v["title"]));
    if title.is_empty() {
        return None;
    }
    let nav = &v["navigationEndpoint"];
    let be = &nav["browseEndpoint"];
    let mut t = if let Some(id) = be["browseId"].as_str() {
        let kind = if page(be).contains("ARTIST") {
            "artist"
        } else if page(be).contains("ALBUM") {
            "album"
        } else {
            "playlist"
        };
        Track {
            service: YT,
            id: id.into(),
            kind: kind.into(),
            ..Track::empty()
        }
    } else {
        let id = v["playlistItemData"]["videoId"]
            .as_str()
            .or_else(|| nav["watchEndpoint"]["videoId"].as_str())
            .or_else(|| first(&v["overlay"], "watchEndpoint")["videoId"].as_str())
            .or_else(|| first(&v["flexColumns"], "watchEndpoint")["videoId"].as_str())?;
        catalog::track(YT, id)?
    };
    t.title = title;
    t.cover = picture(if cols.is_empty() {
        &v["thumbnailRenderer"]
    } else {
        &v["thumbnail"]
    });
    let mut who = vec![];
    let mut sub = String::new();
    for field in std::iter::once(&v["subtitle"]).chain(cols.iter().skip(1).map(|col| &col["text"]))
    {
        if !sub.is_empty() {
            sub.push_str(" • ")
        }
        sub.push_str(&text(field));
        for r in field["runs"].as_array().into_iter().flatten() {
            let typ = page(&r["navigationEndpoint"]["browseEndpoint"]);
            let s = r["text"].as_str().unwrap_or("");
            if typ.contains("ARTIST") || typ.contains("USER_CHANNEL") {
                who.push(s)
            }
            if typ.contains("ALBUM") {
                t.album = s.into();
            }
        }
    }
    t.dur = ms(&text(
        &first(
            &v["fixedColumns"],
            "musicResponsiveListItemFixedColumnRenderer",
        )["text"],
    ))
    .or_else(|| sub.split('•').find_map(ms))
    .unwrap_or(0);
    t.artist = if who.is_empty() {
        sub.split('•')
            .map(str::trim)
            .find(|s| {
                !s.is_empty()
                    && !matches!(
                        s.to_lowercase().as_str(),
                        "song" | "video" | "album" | "artist" | "playlist" | "single" | "ep"
                    )
                    && ms(s).is_none()
                    && !is_stat(s)
            })
            .unwrap_or("")
            .into()
    } else {
        who.join(", ")
    };
    Some(t)
}
fn rows(v: &Value) -> Vec<Track> {
    let mut seen = std::collections::HashSet::new();
    all(v, "musicResponsiveListItemRenderer")
        .into_iter()
        .chain(all(v, "musicTwoRowItemRenderer"))
        .filter_map(item)
        .filter(|t| seen.insert(t.id.clone()))
        .take(160)
        .collect()
}
fn shelves(v: &Value) -> Shelves {
    all(v, "musicCarouselShelfRenderer")
        .into_iter()
        .filter_map(|s| {
            let title =
                text(&first(&s["header"], "musicCarouselShelfBasicHeaderRenderer")["title"]);
            let list = rows(&s["contents"]);
            (!list.is_empty() && !title.is_empty()).then_some((title, list))
        })
        .collect()
}
pub async fn api(op: &str, mut body: Value) -> Result<Value> {
    body["context"] =
        json!({"client":{"clientName":"WEB_REMIX","clientVersion":"1.20261213.16.00","hl":"en"}});
    let c = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "Network unavailable")?;
    catalog::request(
        c.post(format!(
            "https://music.youtube.com/youtubei/v1/{op}?prettyPrint=false"
        ))
        .header("Origin", "https://music.youtube.com")
        .json(&body),
    )
    .await
}
pub async fn discover() -> Result<Shelves> {
    let (home, new) = tokio::join!(
        api("browse", json!({"browseId":"FEmusic_home"})),
        api("browse", json!({"browseId":"FEmusic_new_releases_albums"}))
    );
    let mut list = home.as_ref().map(shelves).unwrap_or_default();
    if !list
        .iter()
        .any(|(n, _)| n.eq_ignore_ascii_case("New releases"))
    {
        if let Ok(data) = new {
            let mut latest = rows(&data);
            latest.truncate(24);
            if !latest.is_empty() {
                list.insert(0, ("New releases".into(), latest));
            }
        }
    }
    if list.is_empty() {
        return Err(home.err().unwrap_or("No public Discover shelves available"));
    }
    Ok(list)
}
pub async fn search(
    query: String,
    filter: usize,
    next: Option<String>,
) -> Result<(Vec<Track>, Option<String>)> {
    let mut body = json!({"query":query});
    if let Some(token) = next {
        body = json!({"continuation":token})
    } else if filter != 0 {
        body["params"] = json!(FILTERS[filter].1);
    }
    let v = api("search", body).await?;
    let token = first(&v, "continuationCommand")["token"]
        .as_str()
        .or_else(|| first(&v, "nextContinuationData")["continuation"].as_str())
        .map(String::from);
    let mut out = rows(&v);
    enrich(&mut out).await;
    Ok((out, token))
}

fn apply_detail(t: &mut Track, p: &Value) {
    if t.title == format!("{} · {}", NAMES[YT], t.id) {
        let title = text(&p["title"]);
        if !title.is_empty() {
            t.title = title;
        }
    }
    if t.dur == 0 {
        t.dur = ms(&text(&p["lengthText"])).unwrap_or(0);
    }
    let mut artists = Vec::new();
    for run in p["longBylineText"]["runs"].as_array().into_iter().flatten() {
        let typ = page(&run["navigationEndpoint"]["browseEndpoint"]);
        if let Some(name) = run["text"].as_str() {
            if typ.contains("ALBUM") {
                t.album = name.into();
            } else if typ.contains("ARTIST") && !is_stat(name) {
                artists.push(name);
            }
        }
    }
    if missing_artist(t) {
        t.artist = artists.join(", ");
        if t.artist.is_empty() {
            let byline = text(&p["shortBylineText"]);
            if !is_stat(&byline) {
                t.artist = byline.trim().trim_end_matches(" - Topic").into();
            }
        }
    }
}

pub(super) async fn enrich(out: &mut [Track]) {
    let ids = out
        .iter()
        .filter(|t| t.kind == "track" && (missing_artist(t) || t.dur == 0 || t.album.is_empty()))
        .take(60)
        .map(|t| &t.id)
        .collect::<Vec<_>>();
    if ids.is_empty() {
        return;
    }
    if let Ok(detail) = api("music/get_queue", json!({"videoIds":ids})).await {
        for p in all(&detail, "playlistPanelVideoRenderer") {
            if let Some(t) = out.iter_mut().find(|t| p["videoId"] == t.id) {
                apply_detail(t, p);
            }
        }
    }
}

pub async fn browse(id: String) -> Result<Vec<Track>> {
    let mut tracks = rows(&api("browse", json!({"browseId":id})).await?);
    if tracks
        .iter()
        .any(|t| t.kind == "track" && missing_artist(t))
    {
        enrich(&mut tracks).await;
    }
    Ok(tracks)
}
fn audio_url(s: &str) -> Option<Url> {
    let url = Url::parse(s).ok()?;
    (url.scheme() == "https"
        && url.port().is_none()
        && url.host_str()?.ends_with(".googlevideo.com")
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}
const STREAM_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const CACHE_TTL: Duration = Duration::from_secs(900);

fn stream_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, (Url, std::time::Instant)>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, (Url, std::time::Instant)>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

fn cache_get(id: &str) -> Option<Url> {
    let mut map = stream_cache().lock().ok()?;
    let now = std::time::Instant::now();
    if let Some((url, at)) = map.get(id) {
        if now.duration_since(*at) < CACHE_TTL {
            return Some(url.clone());
        }
        map.remove(id);
    }
    None
}

fn cache_put(id: &str, url: &Url) {
    if let Ok(mut map) = stream_cache().lock() {
        if map.len() > 256 {
            let now = std::time::Instant::now();
            map.retain(|_, (_, at)| now.duration_since(*at) < CACHE_TTL);
        }
        map.insert(id.to_owned(), (url.clone(), std::time::Instant::now()));
    }
}

pub fn invalidate_cache(id: &str) {
    if let Ok(mut map) = stream_cache().lock() {
        map.remove(id);
    }
}

fn compatible_audio_mime(mime: &str) -> bool {
    let m = mime.to_ascii_lowercase();
    if !m.starts_with("audio/") {
        return false;
    }
    if ["ec-3", "ac-3", "iamf", "dtsc", "flac", "drc"]
        .iter()
        .any(|bad| m.contains(bad))
    {
        return false;
    }
    if m.starts_with("audio/mp4") {
        return m.contains("mp4a");
    }
    if m.starts_with("audio/webm") {
        return m.contains("opus") || m.contains("vorbis");
    }
    false
}

async fn probe_stream(url: &Url) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(1500))
        .build()
    else {
        return false;
    };
    let Ok(resp) = client
        .get(url.clone())
        .header(reqwest::header::RANGE, "bytes=0-0")
        .header(reqwest::header::USER_AGENT, STREAM_USER_AGENT)
        .send()
        .await
    else {
        return false;
    };
    matches!(resp.status().as_u16(), 200 | 206)
}

fn is_drc(format: &Value) -> bool {
    let mime = format["mimeType"].as_str().unwrap_or("");
    let track_id = format
        .pointer("/audioTrack/id")
        .and_then(Value::as_str)
        .unwrap_or("");
    mime.to_ascii_lowercase().contains("drc") || track_id.to_ascii_lowercase().contains("drc")
}

async fn player_direct(
    id: &str,
    client_ctx: Value,
    user_agent: &str,
) -> Option<Url> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(6))
        .build()
        .ok()?;
    let body = json!({
        "videoId": id,
        "contentCheckOk": true,
        "racyCheckOk": true,
        "context": { "client": client_ctx }
    });
    let v = catalog::request(
        client
            .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .header(reqwest::header::USER_AGENT, user_agent)
            .json(&body),
    )
    .await
    .ok()?;
    let mut formats: Vec<&Value> = v
        .pointer("/streamingData/adaptiveFormats")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| {
            f["mimeType"]
                .as_str()
                .is_some_and(compatible_audio_mime)
                && f["url"].as_str().and_then(audio_url).is_some()
        })
        .collect();
    if formats.iter().any(|f| !is_drc(f)) {
        formats.retain(|f| !is_drc(f));
    }
    formats.sort_by_key(|f| std::cmp::Reverse(f["bitrate"].as_u64().unwrap_or(0)));
    for f in formats.into_iter().take(2) {
        if let Some(url) = f["url"].as_str().and_then(audio_url) {
            if probe_stream(&url).await {
                return Some(url);
            }
        }
    }
    None
}

pub async fn stream(id: &str) -> Option<Url> {
    let track = catalog::track(YT, id)?;
    if let Some(cached) = cache_get(id) {
        return Some(cached);
    }
    let vr = player_direct(
        id,
        json!({
            "clientName": "ANDROID_VR",
            "clientVersion": "1.60.19",
            "deviceMake": "Oculus",
            "deviceModel": "Quest 3",
            "osName": "Android",
            "osVersion": "12L",
            "androidSdkVersion": 32,
            "hl": "en"
        }),
        "com.google.android.apps.youtube.vr.oculus/1.60.19 (Linux; U; Android 12L; eureka-user Build/SQ3A.220605.009.A1) gzip",
    );
    let ios = player_direct(
        id,
        json!({
            "clientName": "IOS",
            "clientVersion": "20.10.4",
            "deviceMake": "Apple",
            "deviceModel": "iPhone16,2",
            "osName": "iPhone",
            "osVersion": "18.3.2.22D82",
            "hl": "en"
        }),
        "com.google.ios.youtube/20.10.4 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
    );
    let (r_vr, r_ios) = tokio::join!(vr, ios);
    if let Some(url) = r_vr.or(r_ios) {
        cache_put(id, &url);
        return Some(url);
    }
    let url = resolve_format(
        &track,
        "bestaudio[protocol=https][acodec^=mp4a]/bestaudio[protocol=https][acodec=opus]/bestaudio[protocol=https]",
    )
    .await?;
    cache_put(id, &url);
    Some(url)
}

pub async fn prefetch(id: String) {
    if cache_get(&id).is_none() {
        let _ = stream(&id).await;
    }
}

pub async fn stream_fallback(id: &str, attempt: u8) -> Option<Url> {
    invalidate_cache(id);
    let track = catalog::track(YT, id)?;
    let format = if attempt <= 1 {
        "bestaudio[protocol=https][ext=m4a]/bestaudio[protocol=https][acodec^=mp4a]/bestaudio[protocol=https]"
    } else {
        "bestaudio[protocol=https][ext=webm]/bestaudio[protocol=https]"
    };
    let url = resolve_format(&track, format).await?;
    cache_put(id, &url);
    Some(url)
}
pub(super) async fn resolve_format(track: &Track, format: &str) -> Option<Url> {
    let track = catalog::track(YT, &track.id)?;
    // Optional local resolver. Never read user configuration, browser cookies or playlists.
    let exe_dir = std::env::current_exe().ok()?;
    let bundled = exe_dir.with_file_name("soranix-yt.pyz");
    #[cfg(not(target_os = "windows"))]
    let mut cmd = if bundled.is_file() && Path::new("/usr/bin/python3").is_file() {
        let mut c = tokio::process::Command::new("/usr/bin/python3");
        c.arg("-I").arg(bundled);
        c
    } else {
        let helper = ["/usr/bin/yt-dlp", "/usr/local/bin/yt-dlp"]
            .into_iter()
            .find(|s| Path::new(s).is_file())?;
        tokio::process::Command::new(helper)
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let bundled_exe = exe_dir.with_file_name("yt-dlp.exe");
        let mut c = if bundled_exe.is_file() {
            tokio::process::Command::new(bundled_exe)
        } else if bundled.is_file() {
            let mut p = tokio::process::Command::new("python");
            p.arg("-I").arg(bundled);
            p
        } else {
            tokio::process::Command::new("yt-dlp")
        };
        c.creation_flags(CREATE_NO_WINDOW);
        c
    };
    cmd.kill_on_drop(true).env_remove("LD_LIBRARY_PATH").args([
        "--ignore-config",
        "--no-plugin-dirs",
        "--no-cache-dir",
        "--no-playlist",
        "--no-warnings",
        "--socket-timeout",
        "8",
        "--extractor-args",
        "youtube:player_client=android_vr,ios,tv,web",
        "-f",
        format,
        "--get-url",
        "--",
        track.uri.as_str(),
    ]);
    let out = tokio::time::timeout(Duration::from_secs(24), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    audio_url(std::str::from_utf8(&out.stdout).ok()?.trim())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn album_play_count_is_not_an_artist() {
        let mut song = item(&json!({"playlistItemData":{"videoId":"abcdefghijk"},
            "title":{"simpleText":"Ball Tongue"},"subtitle":{"simpleText":"18M plays • 4:29"}}))
        .unwrap();
        assert_eq!(song.artist, "");
        assert_eq!(song.dur, 269000);
        song.artist = "18M plays".into();
        apply_detail(
            &mut song,
            &json!({"shortBylineText":{"runs":[{"text":"Korn"}]}}),
        );
        assert_eq!(song.artist, "Korn");
        assert!(!is_stat("21 Savage"));
    }
    #[test]
    fn stream_url_cache_roundtrip() {
        let u = Url::parse("https://rr1---sn.googlevideo.com/videoplayback").unwrap();
        cache_put("cachetest01", &u);
        assert_eq!(cache_get("cachetest01"), Some(u));
        invalidate_cache("cachetest01");
        assert!(cache_get("cachetest01").is_none());
    }
    #[test]
    fn compatible_audio_codecs() {
        assert!(compatible_audio_mime(r#"audio/mp4; codecs="mp4a.40.2""#));
        assert!(compatible_audio_mime(r#"audio/webm; codecs="opus""#));
        assert!(!compatible_audio_mime(r#"audio/mp4; codecs="ec-3""#));
        assert!(!compatible_audio_mime(r#"audio/mp4; codecs="ac-3""#));
        assert!(!compatible_audio_mime(r#"audio/mp4; codecs="iamf""#));
    }
    #[test]
    fn parse_catalog() {
        let v = json!({"musicResponsiveListItemRenderer":{"playlistItemData":{"videoId":"abcdefghijk"},"flexColumns":[{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Song name"}]}}},{"musicResponsiveListItemFlexColumnRenderer":{"text":{"runs":[{"text":"Artist name • 3:46"}]}}}]}});
        let songs = rows(&v);
        assert_eq!(songs[0].artist, "Artist name");
        assert_eq!(songs[0].dur, 226000);
        assert_eq!(songs[0].service, YT);
        assert!(audio_url("https://googlevideo.com.example.com/file").is_none());
    }
    #[tokio::test]
    #[ignore = "requires live public YouTube Music"]
    async fn public_catalog() {
        let tabs = discover().await.unwrap();
        assert!(!tabs.is_empty());
        let (r, _) = search("bby wow".into(), 0, None).await.unwrap();
        assert!(r.iter().any(|t| t.kind == "track" && !t.cover.is_empty()));
        println!(
            "{} shelves, {} rows, {} durations",
            tabs.len(),
            r.len(),
            r.iter().filter(|t| t.dur > 0).count()
        );
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Bookmark {
    id: String,
    title: String,
    artist: String,
    album: String,
    dur: u64,
}
impl Bookmark {
    pub fn repair(list: &mut [Self], track: &Track) {
        for b in list.iter_mut().filter(|b| b.id == track.id) {
            b.title.clone_from(&track.title);
            b.artist.clone_from(&track.artist);
            b.album.clone_from(&track.album);
            b.dur = track.dur;
        }
    }
    pub fn update(list: &mut Vec<Self>, t: &Track, on: bool) {
        if t.service != YT || t.kind != "track" {
            return;
        }
        list.retain(|b| b.id != t.id);
        if on {
            list.insert(
                0,
                Self {
                    id: t.id.clone(),
                    title: t.title.clone(),
                    artist: t.artist.clone(),
                    album: t.album.clone(),
                    dur: t.dur,
                },
            )
        }
    }
    pub fn track(&self) -> Option<Track> {
        Some(Track {
            title: self.title.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            dur: self.dur,
            ..catalog::track(YT, &self.id)?
        })
    }
}

pub(super) async fn related(id: String) -> Result<Vec<Track>> {
    let v = api(
        "next",
        json!({"videoId":id,"playlistId":format!("RDAMVM{id}"),"isAudioOnly":true}),
    )
    .await?;
    let mut seen = std::collections::HashSet::from([id]);
    Ok(all(&v, "playlistPanelVideoRenderer")
        .into_iter()
        .filter_map(|v| {
            let id = v["videoId"].as_str()?;
            if !seen.insert(id.to_string()) {
                return None;
            }
            Some(Track {
                title: text(&v["title"]),
                artist: text(&v["shortBylineText"]),
                dur: ms(&text(&v["lengthText"])).unwrap_or_default(),
                cover: picture(v),
                ..catalog::track(YT, id)?
            })
        })
        .take(25)
        .collect())
}

pub async fn lyrics(id: &str) -> Option<String> {
    let v = api("next", json!({"videoId":id,"isAudioOnly":true}))
        .await
        .ok()?;
    let tab = all(&v, "tabRenderer")
        .into_iter()
        .find(|t| t["title"] == "Lyrics")?;
    let page = tab.pointer("/endpoint/browseEndpoint/browseId")?.as_str()?;
    let v = api("browse", json!({"browseId":page})).await.ok()?;
    Some(text(
        &first(&v, "musicDescriptionShelfRenderer")["description"],
    ))
}
