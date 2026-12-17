use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use futures_util::stream::{self, Stream, StreamExt};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

/// Maximum number of remote audio streams retained in the in-memory LRU cache.
pub const MAX_CACHED_STREAMS: usize = 4;

/// Maximum size (64 MiB) of a single remote stream to buffer in memory.
pub const MAX_CACHE_BYTES_PER_STREAM: u64 = 64 * 1024 * 1024;

/// Chunk size (64 KiB) used when streaming cached or local bytes to WebView2.
pub const STREAM_CHUNK_SIZE: usize = 64 * 1024;

/// Threshold (512 KiB) past the current buffered watermark that we still serve from the
/// background reader instead of opening a separate upstream range request.
pub const AHEAD_WAIT_THRESHOLD: u64 = 512 * 1024;

struct BufferInner {
    data: Vec<u8>,
    finished: bool,
    error: Option<String>,
}

/// Progressive in-memory buffer for a single proxied remote audio stream.
pub struct CachedStream {
    pub content_type: String,
    pub total_len: u64,
    pub accept_ranges: bool,
    pub etag: String,
    inner: Mutex<BufferInner>,
    notify: Notify,
    downloader: Mutex<Option<JoinHandle<()>>>,
}

impl Drop for CachedStream {
    fn drop(&mut self) {
        if let Some(handle) = self.downloader.lock().unwrap().take() {
            handle.abort();
        }
    }
}

impl CachedStream {
    /// Returns how many prefix bytes have been buffered so far.
    pub fn buffered_len(&self) -> u64 {
        self.inner.lock().unwrap().data.len() as u64
    }

    /// Returns true once the background download has reached EOF.
    pub fn is_finished(&self) -> bool {
        self.inner.lock().unwrap().finished
    }

    /// Returns true if a byte range starting at `start` should be served from this buffer.
    pub fn should_serve_range(&self, start: u64) -> bool {
        if self.is_finished() || !self.accept_ranges {
            return true;
        }
        start <= self.buffered_len().saturating_add(AHEAD_WAIT_THRESHOLD)
    }

    /// Streams `[start, end_inclusive]` from the progressive buffer, waiting cleanly
    /// for incoming chunks without holding any mutex across `.await`.
    pub fn byte_stream(
        self: Arc<Self>,
        start: u64,
        end_inclusive: u64,
    ) -> impl Stream<Item = Result<Bytes, io::Error>> + Send + 'static {
        struct StreamCursor {
            cached: Arc<CachedStream>,
            cursor: u64,
            end: u64,
        }

        enum ReadAction {
            Chunk(Bytes),
            Eof,
            Err(String),
            Wait,
        }

        let state = StreamCursor {
            cached: self,
            cursor: start,
            end: end_inclusive,
        };

        stream::unfold(state, |mut st| async move {
            if st.cursor > st.end {
                return None;
            }
            loop {
                let out = {
                    // Enable the Notify future before inspecting `inner` so no chunk wakeup is lost.
                    let notified = st.cached.notify.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();

                    let action = {
                        let guard = st.cached.inner.lock().unwrap();
                        let avail = guard.data.len() as u64;
                        if st.cursor < avail {
                            let end_pos = st.end.saturating_add(1).min(avail);
                            let chunk_end =
                                end_pos.min(st.cursor.saturating_add(STREAM_CHUNK_SIZE as u64));
                            let slice = &guard.data[st.cursor as usize..chunk_end as usize];
                            ReadAction::Chunk(Bytes::copy_from_slice(slice))
                        } else if let Some(ref err) = guard.error {
                            ReadAction::Err(err.clone())
                        } else if guard.finished {
                            ReadAction::Eof
                        } else {
                            ReadAction::Wait
                        }
                    };

                    match action {
                        ReadAction::Chunk(bytes) => Some(Ok(bytes)),
                        ReadAction::Eof => return None,
                        ReadAction::Err(err) => Some(Err(io::Error::other(err))),
                        ReadAction::Wait => {
                            notified.await;
                            None
                        }
                    }
                };

                if let Some(res) = out {
                    match &res {
                        Ok(bytes) => st.cursor += bytes.len() as u64,
                        Err(_) => st.cursor = st.end.saturating_add(1),
                    }
                    return Some((res, st));
                }
            }
        })
    }
}

#[derive(Default)]
struct CacheMap {
    entries: HashMap<String, Arc<CachedStream>>,
    order: VecDeque<String>,
}

/// Bounded LRU cache of progressive `CachedStream` buffers keyed by proxy token.
#[derive(Default)]
pub struct StreamBufferCache {
    map: Mutex<CacheMap>,
}

impl StreamBufferCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Looks up a cached stream by proxy token and refreshes its LRU position.
    pub fn get(&self, token: &str) -> Option<Arc<CachedStream>> {
        let mut map = self.map.lock().unwrap();
        let entry = map.entries.get(token)?.clone();
        let has_empty_error = {
            let guard = entry.inner.lock().unwrap();
            guard.error.is_some() && guard.data.is_empty()
        };
        if has_empty_error {
            map.entries.remove(token);
            map.order.retain(|t| t != token);
            return None;
        }
        map.order.retain(|t| t != token);
        map.order.push_back(token.to_string());
        Some(entry)
    }

    /// Starts background buffering of `resp` under `token` and inserts it into the LRU cache.
    pub fn insert_from_response(
        &self,
        token: &str,
        content_type: String,
        total_len: u64,
        accept_ranges: bool,
        resp: reqwest::Response,
    ) -> Arc<CachedStream> {
        let initial_cap = (total_len as usize).min(256 * 1024);
        let cached = Arc::new(CachedStream {
            content_type,
            total_len,
            accept_ranges,
            etag: format!("\"{token}-{total_len}\""),
            inner: Mutex::new(BufferInner {
                data: Vec::with_capacity(initial_cap),
                finished: false,
                error: None,
            }),
            notify: Notify::new(),
            downloader: Mutex::new(None),
        });

        let bg = Arc::clone(&cached);
        let handle = tokio::spawn(async move {
            let mut body = resp.bytes_stream();
            while let Some(item) = body.next().await {
                match item {
                    Ok(chunk) => {
                        let mut exceeded = false;
                        {
                            let mut guard = bg.inner.lock().unwrap();
                            if (guard.data.len() as u64).saturating_add(chunk.len() as u64)
                                > MAX_CACHE_BYTES_PER_STREAM
                            {
                                guard.error = Some("Upstream stream exceeded cache limit".into());
                                exceeded = true;
                            } else {
                                guard.data.extend_from_slice(&chunk);
                            }
                        }
                        bg.notify.notify_waiters();
                        if exceeded {
                            return;
                        }
                    }
                    Err(e) => {
                        {
                            let mut guard = bg.inner.lock().unwrap();
                            guard.error = Some(format!("Upstream stream error: {e}"));
                        }
                        bg.notify.notify_waiters();
                        return;
                    }
                }
            }
            {
                let mut guard = bg.inner.lock().unwrap();
                guard.finished = true;
            }
            bg.notify.notify_waiters();
        });
        *cached.downloader.lock().unwrap() = Some(handle);

        let mut map = self.map.lock().unwrap();
        map.order.retain(|t| t != token);
        while map.order.len() >= MAX_CACHED_STREAMS {
            if let Some(old) = map.order.pop_front() {
                map.entries.remove(&old);
            }
        }
        map.entries.insert(token.to_string(), Arc::clone(&cached));
        map.order.push_back(token.to_string());
        cached
    }
}
