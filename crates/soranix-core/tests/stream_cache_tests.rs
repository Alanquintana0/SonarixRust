use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use futures_util::stream;
use soranix_core::http_server::{start_http_server, HttpServerState, StreamProxyRegistry};
use soranix_core::local_music::LocalMusicManager;
use soranix_core::storage::AppPaths;
use tokio::net::TcpListener;

struct UpstreamState {
    payload: Vec<u8>,
    ignore_range: bool,
    get_count: AtomicUsize,
    head_count: AtomicUsize,
}

async fn mock_audio_handler(
    State(st): State<Arc<UpstreamState>>,
    method: Method,
    req_headers: HeaderMap,
) -> Response {
    if method == Method::HEAD {
        st.head_count.fetch_add(1, Ordering::SeqCst);
        let mut h = HeaderMap::new();
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/mpeg"));
        h.insert(
            header::CONTENT_LENGTH,
            HeaderValue::from_str(&st.payload.len().to_string()).unwrap(),
        );
        if !st.ignore_range {
            h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
        }
        return (StatusCode::OK, h, Body::empty()).into_response();
    }

    st.get_count.fetch_add(1, Ordering::SeqCst);

    if !st.ignore_range {
        if let Some(range) = req_headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
            if let Some((start, end)) =
                soranix_core::local_music::parse_byte_range(range, st.payload.len() as u64)
            {
                let slice = st.payload[start as usize..=end as usize].to_vec();
                let mut h = HeaderMap::new();
                h.insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/mpeg"));
                h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
                h.insert(
                    header::CONTENT_LENGTH,
                    HeaderValue::from_str(&slice.len().to_string()).unwrap(),
                );
                h.insert(
                    header::CONTENT_RANGE,
                    HeaderValue::from_str(&format!(
                        "bytes {start}-{end}/{}",
                        st.payload.len()
                    ))
                    .unwrap(),
                );
                return (StatusCode::PARTIAL_CONTENT, h, slice).into_response();
            }
        }
    }

    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/mpeg"));
    h.insert(
        header::CONTENT_LENGTH,
        HeaderValue::from_str(&st.payload.len().to_string()).unwrap(),
    );
    if !st.ignore_range {
        h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    }
    (StatusCode::OK, h, st.payload.clone()).into_response()
}

async fn mock_live_handler() -> Response {
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/mpeg"));
    h.insert("icy-metaint", HeaderValue::from_static("16000"));
    let s = stream::iter(vec![
        Ok::<Bytes, std::io::Error>(Bytes::from_static(b"LIVE-CHUNK-1")),
        Ok::<Bytes, std::io::Error>(Bytes::from_static(b"LIVE-CHUNK-2")),
    ]);
    (StatusCode::OK, h, Body::from_stream(s)).into_response()
}

async fn spawn_mock_upstream(st: Arc<UpstreamState>) -> std::net::SocketAddr {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new()
        .route("/audio.mp3", get(mock_audio_handler))
        .route("/live", get(mock_live_handler))
        .with_state(st);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

async fn spawn_soranix_http(
    dir: &tempfile::TempDir,
) -> (
    u16,
    Arc<StreamProxyRegistry>,
    Arc<LocalMusicManager>,
    soranix_core::http_server::RunningHttpServer,
) {
    let frontend = dir.path().join("frontend");
    fs::create_dir_all(&frontend).unwrap();
    fs::write(frontend.join("index.html"), "<html></html>").unwrap();
    let paths = AppPaths::for_testing(dir.path().to_path_buf(), dir.path().join("ud"));
    let lf = LocalMusicManager::new(paths);
    let reg = StreamProxyRegistry::new();
    let srv = start_http_server(
        0,
        HttpServerState {
            frontend_dir: frontend,
            local_music: lf.clone(),
            proxy_registry: Arc::clone(&reg),
            client: reqwest::Client::new(),
        },
    )
    .await
    .unwrap();
    (srv.addr.port(), reg, lf, srv)
}

#[tokio::test]
async fn proxy_stream_caches_for_rapid_seeks_with_single_upstream_get() {
    let payload: Vec<u8> = (0..(256 * 1024)).map(|i| (i % 251) as u8).collect();
    let upstream_state = Arc::new(UpstreamState {
        payload: payload.clone(),
        ignore_range: false,
        get_count: AtomicUsize::new(0),
        head_count: AtomicUsize::new(0),
    });
    let up_addr = spawn_mock_upstream(Arc::clone(&upstream_state)).await;

    let dir = tempfile::tempdir().unwrap();
    let (port, reg, _lf, _srv) = spawn_soranix_http(&dir).await;
    let proxied = reg.proxied_url(port, &format!("http://{up_addr}/audio.mp3"));
    let client = reqwest::Client::new();

    // Initial bytes=0-1 probe triggers background buffering of the full stream in one GET.
    let probe = client
        .get(&proxied)
        .header("Range", "bytes=0-1")
        .send()
        .await
        .unwrap();
    assert_eq!(probe.status().as_u16(), 206);
    assert_eq!(probe.bytes().await.unwrap().as_ref(), &payload[0..=1]);

    // Rapidly seek across 6 different ranges (forward & backward).
    let ranges = [
        (10_000usize, 14_999usize),
        (200_000, 210_000),
        (5_000, 9_999),
        (150_000, 160_000),
        (0, 4_095),
        (250_000, 262_143),
    ];
    for (start, end) in ranges {
        let r = client
            .get(&proxied)
            .header("Range", format!("bytes={start}-{end}"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 206);
        assert_eq!(
            r.headers().get("content-range").unwrap().to_str().unwrap(),
            format!("bytes {start}-{end}/{}", payload.len())
        );
        assert_eq!(r.bytes().await.unwrap().as_ref(), &payload[start..=end]);
    }

    assert_eq!(
        upstream_state.get_count.load(Ordering::SeqCst),
        1,
        "upstream should only receive a single GET across all rapid seeks"
    );
}

#[tokio::test]
async fn proxy_stream_serves_exact_ranges_when_upstream_ignores_range() {
    let payload: Vec<u8> = (0..(64 * 1024)).map(|i| ((i * 7) % 256) as u8).collect();
    let upstream_state = Arc::new(UpstreamState {
        payload: payload.clone(),
        ignore_range: true,
        get_count: AtomicUsize::new(0),
        head_count: AtomicUsize::new(0),
    });
    let up_addr = spawn_mock_upstream(Arc::clone(&upstream_state)).await;

    let dir = tempfile::tempdir().unwrap();
    let (port, reg, _lf, _srv) = spawn_soranix_http(&dir).await;
    let proxied = reg.proxied_url(port, &format!("http://{up_addr}/audio.mp3"));
    let client = reqwest::Client::new();

    // First request populates cache even though upstream ignores Range.
    let first = client
        .get(&proxied)
        .header("Range", "bytes=0-1023")
        .send()
        .await
        .unwrap();
    assert_eq!(first.status().as_u16(), 206);
    assert_eq!(first.bytes().await.unwrap().as_ref(), &payload[0..=1023]);

    // Subsequent arbitrary seeks still return exact 206 slices from the Rust buffer.
    let seek_mid = client
        .get(&proxied)
        .header("Range", "bytes=32000-40000")
        .send()
        .await
        .unwrap();
    assert_eq!(seek_mid.status().as_u16(), 206);
    assert_eq!(
        seek_mid.bytes().await.unwrap().as_ref(),
        &payload[32000..=40000]
    );
    assert_eq!(upstream_state.get_count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn proxy_stream_forwards_head_on_miss_and_serves_from_cache_on_hit() {
    let payload = vec![42u8; 32 * 1024];
    let upstream_state = Arc::new(UpstreamState {
        payload: payload.clone(),
        ignore_range: false,
        get_count: AtomicUsize::new(0),
        head_count: AtomicUsize::new(0),
    });
    let up_addr = spawn_mock_upstream(Arc::clone(&upstream_state)).await;

    let dir = tempfile::tempdir().unwrap();
    let (port, reg, _lf, _srv) = spawn_soranix_http(&dir).await;
    let proxied = reg.proxied_url(port, &format!("http://{up_addr}/audio.mp3"));
    let client = reqwest::Client::new();

    // HEAD before cache population must send HEAD (not GET) to upstream.
    let h1 = client.head(&proxied).send().await.unwrap();
    assert_eq!(h1.status().as_u16(), 200);
    assert_eq!(
        h1.headers().get("content-length").unwrap().to_str().unwrap(),
        payload.len().to_string()
    );
    assert_eq!(upstream_state.head_count.load(Ordering::SeqCst), 1);
    assert_eq!(upstream_state.get_count.load(Ordering::SeqCst), 0);

    // Populate cache via GET.
    let g1 = client.get(&proxied).send().await.unwrap();
    assert_eq!(g1.status().as_u16(), 200);
    assert_eq!(g1.bytes().await.unwrap().len(), payload.len());
    assert_eq!(upstream_state.get_count.load(Ordering::SeqCst), 1);

    // HEAD after cache population must be served from cache without hitting upstream again.
    let h2 = client.head(&proxied).send().await.unwrap();
    assert_eq!(h2.status().as_u16(), 200);
    assert!(h2.headers().get("etag").is_some());
    assert_eq!(upstream_state.head_count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn local_file_supports_head_etag_cache_control_and_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let (port, _reg, lf, _srv) = spawn_soranix_http(&dir).await;
    let music_dir = dir.path().join("music");
    fs::create_dir_all(&music_dir).unwrap();
    let wav = music_dir.join("Track.wav");
    fs::write(&wav, b"0123456789ABCDEF").unwrap();

    let list = lf.add_folders(&[PathBuf::from(&music_dir)]);
    let id = list.tracks[0].id;
    let client = reqwest::Client::new();
    let url = format!("http://127.0.0.1:{port}/lf/{id}");

    let h = client.head(&url).send().await.unwrap();
    assert_eq!(h.status().as_u16(), 200);
    assert_eq!(h.headers().get("content-length").unwrap(), "16");
    assert_eq!(h.headers().get("accept-ranges").unwrap(), "bytes");
    assert_eq!(
        h.headers().get("cache-control").unwrap(),
        "private, max-age=3600"
    );
    assert!(h.headers().get("etag").is_some());
    assert!(h.bytes().await.unwrap().is_empty());

    let r_206 = client
        .get(&url)
        .header("Range", "bytes=4-7")
        .send()
        .await
        .unwrap();
    assert_eq!(r_206.status().as_u16(), 206);
    assert_eq!(r_206.bytes().await.unwrap().as_ref(), b"4567");

    let r_416 = client
        .get(&url)
        .header("Range", "bytes=99-120")
        .send()
        .await
        .unwrap();
    assert_eq!(r_416.status().as_u16(), 416);
}

#[tokio::test]
async fn proxy_stream_passes_through_live_unknown_length_streams() {
    let upstream_state = Arc::new(UpstreamState {
        payload: Vec::new(),
        ignore_range: true,
        get_count: AtomicUsize::new(0),
        head_count: AtomicUsize::new(0),
    });
    let up_addr = spawn_mock_upstream(upstream_state).await;

    let dir = tempfile::tempdir().unwrap();
    let (port, reg, _lf, _srv) = spawn_soranix_http(&dir).await;
    let proxied = reg.proxied_url(port, &format!("http://{up_addr}/live"));
    let client = reqwest::Client::new();

    let resp = client.get(&proxied).send().await.unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let body = resp.bytes().await.unwrap();
    assert_eq!(body.as_ref(), b"LIVE-CHUNK-1LIVE-CHUNK-2");
}
