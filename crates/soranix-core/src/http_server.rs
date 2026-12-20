use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::Path as AxumPath;
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use futures_util::TryStreamExt;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use url::Url;
use uuid::Uuid;

use crate::error::CoreResult;
pub const MAIN_PORT: u16 = 8888;
const MAX_PROXY_URLS: usize = 4096;

#[derive(Default)]
pub struct StreamProxyRegistry {
    by_token: Mutex<HashMap<String, (String, Option<std::sync::Weak<reqwest::Client>>)>>,
    order: Mutex<VecDeque<String>>,
}

impl StreamProxyRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn register_url(&self, upstream_url: &str) -> Option<String> {
        self.register_with_client(upstream_url, None)
    }

    pub(crate) fn register_with_client(
        &self,
        upstream_url: &str,
        client: Option<std::sync::Weak<reqwest::Client>>,
    ) -> Option<String> {
        let parsed = Url::parse(upstream_url).ok()?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return None;
        }
        let token = Uuid::new_v4().simple().to_string();
        let mut map = self.by_token.lock().unwrap();
        let mut order = self.order.lock().unwrap();
        let has_client = client.is_some();
        if let Some((existing_token, _)) = map
            .iter()
            .find(|(_, (url, c))| url == upstream_url && c.is_some() == has_client)
        {
            return Some(existing_token.clone());
        }
        while order.len() >= MAX_PROXY_URLS {
            if let Some(old) = order.pop_front() {
                map.remove(&old);
            }
        }
        map.insert(token.clone(), (upstream_url.to_string(), client));
        order.push_back(token.clone());
        Some(token)
    }

    pub fn proxied_url(&self, port: u16, upstream_url: &str) -> String {
        match self.register_url(upstream_url) {
            Some(tok) => format!("http://127.0.0.1:{port}/proxy/stream/{tok}"),
            None => upstream_url.to_string(),
        }
    }

    pub fn lookup(&self, token: &str) -> Option<String> {
        self.by_token
            .lock()
            .unwrap()
            .get(token)
            .map(|v| v.0.clone())
    }
}

pub struct RunningHttpServer {
    pub addr: SocketAddr,
    shutdown: Option<oneshot::Sender<()>>,
}

impl RunningHttpServer {
    pub fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for RunningHttpServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Native playback only. Exposes no UI, filesystem, or general purpose proxy.
/// Only tokens registered by this process can resolve to a media resource.
pub async fn start_media_server(
    registry: Arc<StreamProxyRegistry>,
    client: reqwest::Client,
) -> CoreResult<RunningHttpServer> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let app = Router::new().route("/proxy/stream/{token}", get(
        move |AxumPath(token): AxumPath<String>, method: Method, headers: HeaderMap| async move {
            if headers.get(header::HOST).and_then(|v| v.to_str().ok()) != Some(addr.to_string().as_str()) {
                return StatusCode::BAD_REQUEST.into_response();
            }
            proxy_stream(&registry, &client, token, method, headers).await
        }
    ));
    serve(listener, addr, app)
}

fn serve(listener: TcpListener, addr: SocketAddr, app: Router) -> CoreResult<RunningHttpServer> {
    let (tx, rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = rx.await;
            })
            .await;
    });
    Ok(RunningHttpServer {
        addr,
        shutdown: Some(tx),
    })
}

async fn proxy_stream(
    registry: &StreamProxyRegistry,
    default_client: &reqwest::Client,
    token: String,
    method: Method,
    req_headers: HeaderMap,
) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return (StatusCode::METHOD_NOT_ALLOWED, "Method not allowed").into_response();
    }
    let Some((upstream, client)) = registry.by_token.lock().unwrap().get(&token).cloned() else {
        return (StatusCode::NOT_FOUND, "Unknown stream token").into_response();
    };

    // A proxy token must not keep a signed-out account's trust alive.
    let client = match client {
        Some(weak) => match weak.upgrade() {
            Some(client) => client,
            None => return (StatusCode::GONE, "Session ended").into_response(),
        },
        None => Arc::new(default_client.clone()),
    };
    let mut builder = client
        .get(&upstream)
        .header(header::USER_AGENT, "Soranix/1.0");
    if let Some(accept) = req_headers.get(header::ACCEPT).and_then(|v| v.to_str().ok()) {
        builder = builder.header(header::ACCEPT, accept);
    }
    if let Some(range) = req_headers.get(header::RANGE).and_then(|v| v.to_str().ok()) {
        builder = builder.header(header::RANGE, range);
    }

    let Ok(resp) = builder.send().await else {
        return (StatusCode::BAD_GATEWAY, "Upstream stream unreachable").into_response();
    };

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
    let mut headers = HeaderMap::new();
    for key in [
        header::CONTENT_TYPE,
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
    ] {
        if let Some(val) = resp.headers().get(&key) {
            headers.insert(key, val.clone());
        }
    }

    let stream = resp.bytes_stream().map_err(std::io::Error::other);
    (status, headers, Body::from_stream(stream)).into_response()
}
