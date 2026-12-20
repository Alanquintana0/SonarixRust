use super::queue::Track;
use gtk::glib;
use serde_json::{json, Value};
use soranix_core::{
    error::CoreResult,
    http_server::{self, RunningHttpServer, StreamProxyRegistry},
    navidrome::NavidromeClient,
    pandora::PandoraClient,
    plex::PlexClient,
    radio::RadioClient,
    soundcloud::SoundCloudClient,
    storage::SecretLocker,
    tunein::TuneInClient,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};
pub const NAMES: [&str; 9] = [
    "Local player",
    "Navidrome",
    "Plex",
    "Radio",
    "TuneIn",
    "SoundCloud",
    "Pandora",
    "YouTube Music",
    "Spotify",
];
pub const COLORS: [&str; 9] = [
    "#4cc9f0", "#b07cff", "#e5a00d", "#2ee6a8", "#14d8cc", "#ff9f27", "#4f7bff", "#ff0033",
    "#00e000",
];

// The existing providers expect a locker. The native preview keeps logins
// in process memory and writes only random handles into its private session.
#[derive(Default)]
struct Session(Mutex<HashMap<Vec<u8>, Vec<u8>>>);
impl SecretLocker for Session {
    fn is_available(&self) -> bool {
        true
    }
    fn encrypt(&self, plain: &[u8]) -> CoreResult<Vec<u8>> {
        let key = rand::random::<[u8; 32]>().to_vec();
        self.0.lock().unwrap().insert(key.clone(), plain.to_vec());
        Ok(key)
    }
    fn decrypt(&self, key: &[u8]) -> CoreResult<Vec<u8>> {
        self.0
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or_else(|| soranix_core::error::CoreError::auth("Session expired"))
    }
}
pub struct Services {
    pub rt: tokio::runtime::Runtime,
    nd: Arc<NavidromeClient>,
    px: Arc<PlexClient>,
    rb: Arc<RadioClient>,
    ti: Arc<TuneInClient>,
    sc: Arc<SoundCloudClient>,
    pd: Arc<PandoraClient>,
    registry: Arc<StreamProxyRegistry>,
    server: tokio::sync::OnceCell<RunningHttpServer>,
    pub client: reqwest::Client,
    session: Mutex<Option<tempfile::TempDir>>,
}
impl Services {
    pub fn new(root: PathBuf) -> Result<Arc<Self>, Box<dyn std::error::Error>> {
        std::fs::create_dir_all(&root)?;
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let dir = tempfile::tempdir()?;
        let session = dir.path().to_owned();
        let c = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()?;
        let reg = StreamProxyRegistry::new();
        let version = env!("CARGO_PKG_VERSION");
        let locker = Arc::new(Session::default());
        Ok(Arc::new(Self {
            nd: NavidromeClient::new(session.clone(), locker.clone(), c.clone(), reg.clone()),
            px: PlexClient::new(
                session.clone(),
                locker.clone(),
                c.clone(),
                version,
                Arc::new(|_| {}),
            ),
            rb: RadioClient::new(root.clone(), c.clone(), version, Arc::new(|| {}), None),
            ti: TuneInClient::new(root, c.clone(), version, Arc::new(|| {}), None),
            sc: SoundCloudClient::new(session.clone(), c.clone()),
            pd: PandoraClient::new(session, locker, c.clone(), Arc::new(|| {}), None),
            registry: reg,
            client: c,
            rt,
            server: Default::default(),
            session: Mutex::new(Some(dir)),
        }))
    }
    pub fn clear_session_files(&self) {
        self.session.lock().unwrap().take();
    }
    pub async fn dispatch(&self, svc: usize, op: &str, args: Vec<Value>) -> CoreResult<Value> {
        match svc {
            1 => self.nd.dispatch(op, args).await,
            2 => self.px.dispatch(op, args).await,
            3 => self.rb.dispatch(op, args).await,
            4 => self.ti.dispatch(op, args).await,
            5 if op == "logout" => {
                self.sc.clear_session();
                Ok(json!(true))
            }
            5 => self.sc.dispatch(op, args).await,
            6 => self.pd.dispatch(op, args).await,
            _ => Err(soranix_core::error::CoreError::validation(
                "Select a music service",
            )),
        }
    }
    pub async fn resolve(&self, track: &mut Track) -> Option<url::Url> {
        if track.service == super::YT {
            return super::ytm::stream(&track.id).await;
        }
        if track.service == 1 {
            let stream = self.nd.stream(&track.id).await.ok()?;
            let tags = stream.track;
            if !tags.title.is_empty() {
                track.title = tags.title;
            }
            if !tags.artists.is_empty() {
                track.artist = tags.artists.join(", ");
            }
            if !tags.album.is_empty() {
                track.album = tags.album;
            }
            if tags.dur > 0 {
                track.dur = tags.dur;
            }
            if !tags.img_large.is_empty() {
                track.cover = tags.img_large;
            }
            return self.media_uri(1, &stream.url).await;
        }
        let v = self
            .dispatch(track.service, "stream", vec![json!(track.id)])
            .await
            .ok()?;
        self.media_uri(track.service, v["url"].as_str()?).await
    }
    async fn media_uri(&self, service: usize, url: &str) -> Option<url::Url> {
        let mut uri = Track::stream(url)?.uri;
        if service == 1
            && uri.host_str() == Some("127.0.0.1")
            && uri.path().starts_with("/proxy/stream/")
        {
            let token = uri.path().strip_prefix("/proxy/stream/")?;
            self.registry.lookup(token)?;
            let server = self
                .server
                .get_or_try_init(|| {
                    http_server::start_media_server(self.registry.clone(), self.client.clone())
                })
                .await
                .ok()?;
            uri.set_port(Some(server.addr.port())).ok()?;
        }
        Some(uri)
    }
    pub async fn cover(&self, t: &Track) -> Option<Vec<u8>> {
        if t.service == 1 && !t.cover.is_empty() {
            if let Some(bytes) = self.nd.fetch_cover(&t.cover).await {
                return Some(bytes);
            }
        }
        let uri = self.media_uri(t.service, &t.cover).await?;
        let mut resp = self
            .client
            .get(uri)
            .header(reqwest::header::ACCEPT, "image/jpeg, image/png, image/*;q=0.5")
            .timeout(std::time::Duration::from_secs(15))
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?;
        let mut bytes = vec![];
        while let Some(chunk) = resp.chunk().await.ok()? {
            if bytes.len() + chunk.len() > 8 * 1024 * 1024 {
                return None;
            }
            bytes.extend_from_slice(&chunk)
        }
        Some(bytes)
    }
    pub async fn download(&self, t: &Track, folder: PathBuf) -> Option<PathBuf> {
        let file = match t.service {
            1 => self.nd.file_for(&t.id).await.ok()?,
            2 => self.px.file_for(&t.id).await.ok()?,
            _ => return None,
        };
        let uri = self.media_uri(t.service, &file.url).await?;
        let ext = file.suffix.to_ascii_lowercase();
        if !soranix_core::local_tags::is_supported_or_known_ext(&format!(".{ext}")) {
            return None;
        }
        let title = t
            .label()
            .chars()
            .take(52)
            .map(|c| {
                if c.is_control() || r"/\:<>|?*".contains(c) {
                    '_'
                } else {
                    c
                }
            })
            .collect::<String>();
        let dst = folder.join(format!("{title}.{ext}"));
        let mut resp = self
            .client
            .get(uri)
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?;
        let mut tmp = tempfile::NamedTempFile::new_in(folder).ok()?;
        let mut len = 0u64;
        while let Some(bytes) = resp.chunk().await.ok()? {
            len += bytes.len() as u64;
            if len > 2_147_483_648 {
                return None;
            }
            std::io::Write::write_all(&mut tmp, &bytes).ok()?;
        }
        if len == 0 || file.size > 0 && file.size != len {
            return None;
        }
        tmp.persist_noclobber(&dst).ok()?;
        Some(dst)
    }
    pub fn task<T: Send + 'static>(
        self: &Arc<Self>,
        future: impl std::future::Future<Output = T> + Send + 'static,
        done: impl FnOnce(T) + 'static,
    ) {
        let job = self.rt.spawn(future);
        glib::MainContext::default().spawn_local(async move {
            if let Ok(value) = job.await {
                done(value)
            }
        });
    }
}
pub fn items(svc: usize, v: &Value) -> Vec<Track> {
    let mut rows = vec![];
    for item in v.get("items").unwrap_or(v).as_array().into_iter().flatten() {
        if item.get("items").is_some() {
            rows.extend(items(svc, item));
            continue;
        }
        let text = |k: &str| item.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        let mut id = text("videoId");
        let mut kind = "track".to_owned();
        if id.is_empty() {
            id = text("id");
            kind = match text("type").as_str() {
                "album" => "album",
                "artist" => "artist",
                _ => "playlist",
            }
            .into()
        }
        if id.is_empty() {
            continue;
        }
        let artists = item["artists"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_else(|| text("sub"));
        let title = if text("title").is_empty() {
            text("name")
        } else {
            text("title")
        };
        rows.push(Track {
            cover: if text("imgLarge").is_empty() {
                text("img")
            } else {
                text("imgLarge")
            },
            service: svc,
            id,
            kind,
            title,
            artist: artists,
            album: text("album"),
            dur: item["dur"].as_u64().unwrap_or(0),
            ..Track::empty()
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shelf_tracks_and_albums() {
        let rows = items(
            1,
            &json!([{"items":[{"videoId":"abc","title":"River","artists":["A","B"],"dur":142000},{"id":"z","type":"album","name":"Sea"}]}]),
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label(), "A, B – River");
        assert_eq!(rows[1].kind, "album");
    }
    #[test]
    #[ignore = "requires the local private CA test server"]
    fn private_subsonic_stream() {
        let dir = tempfile::tempdir().unwrap();
        let services = Services::new(dir.path().to_owned()).unwrap();
        let url = format!(
            "https://127.0.0.1:{}",
            std::env::var("TEST_HTTPS_PORT").unwrap()
        );
        let pem = std::fs::read_to_string(std::env::var("TEST_CA_PEM").unwrap()).unwrap();
        services.rt.block_on(async {
            let args = vec![json!(url), json!("test"), json!("test"), json!(pem)];
            services.dispatch(1, "setLogin", args).await.unwrap();
            let v = services
                .dispatch(1, "findPage", vec![json!("River"), json!("all")])
                .await
                .unwrap();
            let mut tracks = items(1, &v);
            let server_tags = tracks[0].label();
            tracks[0].artist.clear();
            tracks[0].title.clear();
            let url = services.resolve(&mut tracks[0]).await.unwrap();
            assert_eq!(tracks[0].label(), server_tags);
            assert_eq!(url.host_str(), Some("127.0.0.1"));
            assert!(url.query().is_none());
            let resp = services.client.get(url.clone()).send().await.unwrap();
            assert!(resp.status().is_success());
            assert!(resp.bytes().await.unwrap().starts_with(b"RIFF"));
            let file = services
                .download(&tracks[0], dir.path().to_owned())
                .await
                .unwrap();
            assert!(std::fs::read(&file).unwrap().starts_with(b"RIFF"));
            std::fs::write(&file, b"existing recording").unwrap();
            assert!(services
                .download(&tracks[0], dir.path().to_owned())
                .await
                .is_none());
            assert_eq!(std::fs::read(file).unwrap(), b"existing recording");
            services.dispatch(1, "logout", vec![]).await.unwrap();
            assert_eq!(services.client.get(url).send().await.unwrap().status(), 410);
        });
    }
}
