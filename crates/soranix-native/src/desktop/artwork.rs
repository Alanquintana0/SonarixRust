// Only send music tags to public catalogs. Keep server URLs, IDs and paths local.
use super::*;
use url::Url;

#[derive(Clone, Copy)]
enum Catalog {
    Deezer,
    Apple,
}

fn key(value: &str) -> String {
    value
        .to_lowercase()
        .replace('я', "r")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

// Catalogs credit collaborators in different fields. Keep the original
// metadata for display and only simplify it for artwork lookup.
fn lead_artist(value: &str) -> &str {
    let value = value.trim();
    [", ", " & ", " feat. ", " ft. ", " featuring "]
        .iter()
        .filter_map(|separator| value.find(separator))
        .min()
        .map_or(value, |i| &value[..i])
}

fn song_title(value: &str) -> &str {
    let value = value.trim();
    if let Some((base, credit)) = value.rsplit_once(" (").or_else(|| value.rsplit_once(" [")) {
        let credit = credit.to_ascii_lowercase();
        if credit.ends_with([')', ']'])
            && ["feat. ", "ft. ", "featuring "]
                .iter()
                .any(|prefix| credit.starts_with(prefix))
        {
            return base;
        }
    }
    value
}

fn select(source: Catalog, rows: &[Value], t: &Track) -> Option<Url> {
    let artist = key(&t.artist);
    let lead = key(lead_artist(&t.artist));
    let album = key(&t.album);
    let title = key(song_title(&t.title));
    rows.iter()
        .filter_map(|row| {
            let (who, record, song, duration, image) = match source {
                Catalog::Deezer => (
                    &row["artist"]["name"],
                    &row["album"]["title"],
                    &row["title"],
                    row["duration"].as_u64()?.saturating_mul(1000),
                    &row["album"]["cover_big"],
                ),
                Catalog::Apple => (
                    &row["artistName"],
                    &row["collectionName"],
                    &row["trackName"],
                    row["trackTimeMillis"].as_u64()?,
                    &row["artworkUrl100"],
                ),
            };
            let who = who.as_str()?;
            let exact_artist = key(who) == artist;
            if artist.is_empty()
                || (!exact_artist && (lead.is_empty() || key(lead_artist(who)) != lead))
            {
                return None;
            }
            let same_album = !album.is_empty() && key(record.as_str()?) == album;
            let same_song = !title.is_empty() && key(song_title(song.as_str()?)) == title;
            let delta = if t.dur == 0 {
                0
            } else {
                duration.abs_diff(t.dur)
            };
            if !same_album && (!same_song || delta > 5000 || (!exact_artist && t.dur == 0)) {
                return None;
            }
            let url = Url::parse(image.as_str()?).ok()?;
            let domain = match source {
                Catalog::Deezer => ".dzcdn.net",
                Catalog::Apple => ".mzstatic.com",
            };
            if url.scheme() != "https"
                || !url.host_str()?.ends_with(domain)
                || url.port().is_some()
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return None;
            }
            Some(((!same_album, !same_song, !exact_artist, delta), url))
        })
        .min_by_key(|(score, _)| *score)
        .map(|(_, url)| url)
}

async fn lookup(client: &reqwest::Client, source: Catalog, t: &Track) -> Option<Vec<u8>> {
    let clean = |v: &str| v.replace('"', " ").trim().to_owned();
    let artist = clean(lead_artist(&t.artist));
    let title = clean(song_title(&t.title));
    let album = clean(&t.album);
    let (request, field) = match source {
        Catalog::Deezer => {
            let by = if !title.is_empty() {
                format!("track:\"{title}\"")
            } else {
                format!("album:\"{album}\"")
            };
            (
                client.get("https://api.deezer.com/search").query(&[
                    ("q", format!("artist:\"{artist}\" {by}")),
                    ("limit", "10".into()),
                ]),
                "data",
            )
        }
        Catalog::Apple => {
            let term = format!(
                "{artist} {}",
                if title.is_empty() { &album } else { &title }
            );
            (
                client.get("https://itunes.apple.com/search").query(&[
                    ("term", term.as_str()),
                    ("entity", "song"),
                    ("limit", "12"),
                ]),
                "results",
            )
        }
    };
    let data = catalog::request(request).await.ok()?;
    let url = select(source, data[field].as_array()?, t)?;
    let mut response = client.get(url).send().await.ok()?.error_for_status().ok()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > 4 * 1024 * 1024 {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    image::guess_format(&bytes).ok()?;
    Some(bytes)
}

impl App {
    pub(super) fn missing_cover(self: &Rc<Self>, t: Track) {
        if !self.windows[6].is_visible()
            || t.kind != "track"
            || ytm::missing_artist(&t)
            || (t.title.trim().is_empty() && t.album.trim().is_empty())
            || [&t.artist, &t.album, &t.title]
                .iter()
                .any(|s| s.len() > 300 || s.contains("://") || s.contains('\\'))
        {
            return;
        }
        let id = self.play_id.get();
        let weak = Rc::downgrade(self);
        self.services.task(
            async move {
                let client = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(5))
                    .build()
                    .ok()?;
                for source in [Catalog::Deezer, Catalog::Apple] {
                    if let Some(bytes) = lookup(&client, source, &t).await {
                        return Some(bytes);
                    }
                }
                None
            },
            move |bytes| {
                if let Some(app) = weak.upgrade() {
                    if app.play_id.get() == id && app.now.picture.borrow().is_none() {
                        app.now
                            .picture
                            .replace(bytes.and_then(|b| skin::decode(&b, 2048)));
                        app.cover.queue_draw();
                    }
                }
            },
        );
    }
}

#[test]
fn cover_requires_matching_music_and_trusted_image_host() {
    let t = Track {
        artist: "Korn".into(),
        album: "Korn".into(),
        title: "Ball Tongue".into(),
        dur: 269000,
        ..Track::empty()
    };
    let mut row = json!({"artist":{"name":"KoЯn"},"album":{"title":"Korn","cover_big":"https://cdn-images.dzcdn.net/images/cover/test.jpg"},"title":"Ball Tongue","duration":269});
    let matches = |r: &Value| select(Catalog::Deezer, std::slice::from_ref(r), &t).is_some();
    assert!(matches(&row));
    row["artist"]["name"] = json!("Other");
    assert!(!matches(&row));
    row["artist"]["name"] = json!("Korn");
    row["album"]["cover_big"] = json!("https://cdn-images.dzcdn.net.example.org/test.jpg");
    assert!(!matches(&row));
}

#[test]
fn collaborator_credits_can_move_between_artist_and_title() {
    let mut t = Track {
        artist: "Justice, Djo, Grand Theft Auto VI".into(),
        title: "The Night's Coming (feat. Djo)".into(),
        album: "Grand Theft Auto VI: Original Score".into(),
        dur: 259000,
        ..Track::empty()
    };
    let deezer = json!({"artist":{"name":"Justice"},"album":{"title":t.album,"cover_big":"https://cdn-images.dzcdn.net/images/cover/test.jpg"},"title":t.title,"duration":258});
    assert!(select(Catalog::Deezer, &[deezer], &t).is_some());
    let apple = json!({"artistName":"Justice & Djo","trackName":"The Night's Coming","collectionName":t.album,"trackTimeMillis":258701,"artworkUrl100":"https://is1-ssl.mzstatic.com/image.jpg"});
    let matches = |t: &Track| select(Catalog::Apple, std::slice::from_ref(&apple), t).is_some();
    t.album.clear();
    assert!(matches(&t));
    t.dur = 190000;
    assert!(!matches(&t));
    t.dur = 259000;
    t.title = "The Night's Coming (Live)".into();
    assert!(!matches(&t));
}
