use std::path::PathBuf;
use std::time::Duration;

use regex::Regex;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;

#[cfg(unix)]
type IpcStream = tokio::net::UnixStream;

#[cfg(windows)]
type IpcStream = tokio::fs::File;

struct ConnState {
    stream: Option<IpcStream>,
    app_id: String,
    ready: bool,
}

pub struct DiscordRpcClient {
    state: Mutex<ConnState>,
    custom_pipe_dir: Option<PathBuf>,
}

impl DiscordRpcClient {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(ConnState {
                stream: None,
                app_id: String::new(),
                ready: false,
            }),
            custom_pipe_dir: None,
        }
    }

    pub fn with_pipe_dir(dir: PathBuf) -> Self {
        Self {
            state: Mutex::new(ConnState {
                stream: None,
                app_id: String::new(),
                ready: false,
            }),
            custom_pipe_dir: Some(dir),
        }
    }

    pub async fn set_activity(&self, app_id: &str, activity: Option<Value>) -> String {
        let mut st = self.state.lock().await;
        if app_id.is_empty() {
            if st.ready {
                if let Some(ref mut s) = st.stream {
                    let frame = encode_frame(
                        1,
                        &json!({
                            "cmd": "SET_ACTIVITY",
                            "args": { "pid": std::process::id(), "activity": Value::Null },
                            "nonce": chrono::Utc::now().timestamp_millis().to_string(),
                        }),
                    );
                    let _ = s.write_all(&frame).await;
                }
            }
            st.stream = None;
            st.ready = false;
            st.app_id.clear();
            return "off".to_string();
        }

        let id_re = Regex::new(r"^\d{15,22}$").unwrap();
        if !id_re.is_match(app_id) {
            return "bad-id".to_string();
        }

        if !st.ready || st.app_id != app_id || st.stream.is_none() {
            st.stream = None;
            st.ready = false;
            st.app_id.clear();

            let mut connected = None;
            for i in 0..10 {
                if let Some(s) = self.connect_pipe(i).await {
                    connected = Some(s);
                    break;
                }
            }
            let Some(mut stream) = connected else {
                return "no-discord".to_string();
            };

            let hs = encode_frame(0, &json!({ "v": 1, "client_id": app_id }));
            if stream.write_all(&hs).await.is_err() {
                return "no-discord".to_string();
            }

            let ok = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let Some((op, msg)) = read_frame(&mut stream).await else {
                        return false;
                    };
                    if op == 1
                        && msg.get("evt").and_then(Value::as_str) == Some("READY")
                    {
                        return true;
                    }
                    if op == 2 {
                        return false;
                    }
                    if op == 3 {
                        let pong = encode_frame(4, &msg);
                        if stream.write_all(&pong).await.is_err() {
                            return false;
                        }
                    }
                }
            })
            .await
            .unwrap_or(false);

            if !ok {
                return "refused".to_string();
            }

            st.stream = Some(stream);
            st.ready = true;
            st.app_id = app_id.to_string();
        }

        let frame = encode_frame(
            1,
            &json!({
                "cmd": "SET_ACTIVITY",
                "args": {
                    "pid": std::process::id(),
                    "activity": activity.unwrap_or(Value::Null),
                },
                "nonce": chrono::Utc::now().timestamp_millis().to_string(),
            }),
        );
        if let Some(ref mut stream) = st.stream {
            if stream.write_all(&frame).await.is_err() {
                st.stream = None;
                st.ready = false;
                st.app_id.clear();
                return "no-discord".to_string();
            }
        }
        "ok".to_string()
    }

    async fn connect_pipe(&self, index: u8) -> Option<IpcStream> {
        #[cfg(unix)]
        {
            let dir = self.custom_pipe_dir.clone().unwrap_or_else(|| {
                std::env::var_os("XDG_RUNTIME_DIR")
                    .or_else(|| std::env::var_os("TMPDIR"))
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("/tmp"))
            });
            let path = dir.join(format!("discord-ipc-{index}"));
            tokio::net::UnixStream::connect(path).await.ok()
        }
        #[cfg(windows)]
        {
            let _ = &self.custom_pipe_dir;
            let path = format!(r"\\?\pipe\discord-ipc-{index}");
            tokio::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
                .await
                .ok()
        }
    }
}

impl Default for DiscordRpcClient {
    fn default() -> Self {
        Self::new()
    }
}

pub fn encode_frame(op: i32, obj: &Value) -> Vec<u8> {
    let payload = obj.to_string();
    let bytes = payload.as_bytes();
    let mut out = Vec::with_capacity(8 + bytes.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(bytes.len() as i32).to_le_bytes());
    out.extend_from_slice(bytes);
    out
}

pub async fn read_frame<R: AsyncReadExt + Unpin>(reader: &mut R) -> Option<(i32, Value)> {
    let mut hdr = [0u8; 8];
    reader.read_exact(&mut hdr).await.ok()?;
    let op = i32::from_le_bytes(hdr[0..4].try_into().unwrap());
    let len = i32::from_le_bytes(hdr[4..8].try_into().unwrap());
    if !(0..=1_048_576).contains(&len) {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    reader.read_exact(&mut buf).await.ok()?;
    let val = serde_json::from_slice(&buf).unwrap_or(Value::Null);
    Some((op, val))
}
