use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use regex::Regex;
use reqwest::header::{CONTENT_TYPE, REFERER, USER_AGENT};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::{CoreError, CoreResult};

const SORANIX_UA: &str = "Soranix (https://github.com/mixooo/Soranix)";
const NETEASE_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";

pub async fn netease_lyrics(client: &reqwest::Client, base_url: &str, fn_name: &str, arg: &str) -> Value {
    let base = base_url.trim_end_matches('/');
    match fn_name {
        "search" => {
            let q: String = arg.trim().chars().take(200).collect();
            if q.is_empty() {
                return json!([]);
            }
            let url = format!("{base}/api/search/get?s={}&type=1&limit=10", urlencoding::encode(&q));
            let resp = match client
                .get(&url)
                .header(USER_AGENT, NETEASE_UA)
                .header(REFERER, "https://music.163.com/")
                .timeout(Duration::from_secs(10))
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => return json!({ "error": e.to_string() }),
            };
            let j: Value = match resp.json().await {
                Ok(v) => v,
                Err(e) => return json!({ "error": e.to_string() }),
            };
            let songs = j
                .pointer("/result/songs")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mapped: Vec<Value> = songs
                .into_iter()
                .map(|s| {
                    let artists: Vec<String> = s
                        .get("artists")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|a| a.get("name").and_then(Value::as_str).map(String::from))
                                .collect()
                        })
                        .unwrap_or_default();
                    json!({
                        "id": s.get("id").cloned().unwrap_or(Value::Null),
                        "name": s.get("name").and_then(Value::as_str).unwrap_or(""),
                        "artists": artists,
                        "album": s.pointer("/album/name").and_then(Value::as_str).unwrap_or(""),
                        "dur": s.get("duration").and_then(Value::as_u64).unwrap_or(0),
                    })
                })
                .collect();
            json!(mapped)
        }
        "lyric" => {
            let id_re = Regex::new(r"^\d{1,15}$").unwrap();
            if !id_re.is_match(arg.trim()) {
                return Value::Null;
            }
            let url = format!("{base}/api/song/lyric?id={}&lv=1&kv=1&tv=-1", arg.trim());
            let resp = match client
                .get(&url)
                .header(USER_AGENT, NETEASE_UA)
                .header(REFERER, "https://music.163.com/")
                .timeout(Duration::from_secs(10))
                .send()
                .await
            {
                Ok(r) => r,
                Err(e) => return json!({ "error": e.to_string() }),
            };
            let j: Value = match resp.json().await {
                Ok(v) => v,
                Err(e) => return json!({ "error": e.to_string() }),
            };
            let lrc = j
                .pointer("/lrc/lyric")
                .and_then(Value::as_str)
                .unwrap_or("");
            let pure = j.get("pureMusic").and_then(Value::as_bool).unwrap_or(false)
                || j.get("nolyric").and_then(Value::as_bool).unwrap_or(false);
            json!({ "lrc": lrc, "pure": pure })
        }
        _ => Value::Null,
    }
}

pub async fn limusic_lyrics(client: &reqwest::Client, base_url: &str, id: &str) -> Value {
    let id_re = Regex::new(r"^[\w-]{11}$").unwrap();
    if !id_re.is_match(id) {
        return Value::Null;
    }
    let url = format!("{}/v1/lyrics/{id}", base_url.trim_end_matches('/'));
    let Ok(resp) = client
        .get(&url)
        .header(USER_AGENT, SORANIX_UA)
        .timeout(Duration::from_secs(4))
        .send()
        .await
    else {
        return Value::Null;
    };
    if resp.status().as_u16() == 404 {
        return json!({ "none": true });
    }
    if !resp.status().is_success() {
        return Value::Null;
    }
    let Ok(j) = resp.json::<Value>().await else {
        return Value::Null;
    };
    let origin = j.get("origin").and_then(Value::as_str).unwrap_or("");
    let lines: Vec<Value> = j
        .get("lines")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter(|ln| ln.get("t").and_then(Value::as_f64).is_some_and(|t| t >= 0.0))
                .map(|ln| {
                    json!({
                        "t": ln.get("t").cloned().unwrap_or(json!(0)),
                        "end": ln.get("end").cloned().unwrap_or(json!(0)),
                        "text": ln.get("text").and_then(Value::as_str).unwrap_or(""),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({ "origin": origin, "lines": lines })
}

pub fn solve_lrclib_pow(prefix: &str, target_hex: &str, timeout: Duration) -> CoreResult<u64> {
    let target_bytes = hex::decode(target_hex)
        .map_err(|_| CoreError::validation("Invalid LRCLIB target"))?;
    if target_bytes.len() != 32 {
        return Err(CoreError::validation("Invalid LRCLIB target length"));
    }
    let mut target = [0u8; 32];
    target.copy_from_slice(&target_bytes);

    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    let n_workers = cpus.saturating_sub(1).clamp(1, 8);
    let found = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::channel::<u64>();
    let deadline = Instant::now() + timeout;

    let mut handles = Vec::with_capacity(n_workers);
    for worker_id in 0..n_workers {
        let prefix = prefix.to_string();
        let found_flag = Arc::clone(&found);
        let tx = tx.clone();
        handles.push(std::thread::spawn(move || {
            let mut base = Sha256::new();
            base.update(prefix.as_bytes());
            let mut nonce = worker_id as u64;
            let step = n_workers as u64;
            loop {
                if nonce % 1024 == worker_id as u64
                    && (found_flag.load(Ordering::Relaxed) || Instant::now() >= deadline)
                {
                    break;
                }
                let mut h = base.clone();
                h.update(nonce.to_string().as_bytes());
                let digest = h.finalize();
                let mut ok = true;
                for k in 0..32 {
                    if digest[k] > target[k] {
                        ok = false;
                        break;
                    }
                    if digest[k] < target[k] {
                        break;
                    }
                }
                if ok {
                    if !found_flag.swap(true, Ordering::SeqCst) {
                        let _ = tx.send(nonce);
                    }
                    break;
                }
                nonce += step;
            }
        }));
    }
    drop(tx);

    let res = rx.recv_timeout(timeout);
    found.store(true, Ordering::SeqCst);
    for h in handles {
        let _ = h.join();
    }
    res.map_err(|_| CoreError::upstream("LRCLIB's check took too long"))
}

pub async fn lrclib_publish(client: &reqwest::Client, base_url: &str, d: &Value) -> CoreResult<Value> {
    let track_name = d.get("trackName").and_then(Value::as_str).unwrap_or("").trim();
    let artist_name = d.get("artistName").and_then(Value::as_str).unwrap_or("").trim();
    let album_name = d.get("albumName").and_then(Value::as_str).unwrap_or("").trim();
    let duration = d.get("duration").and_then(Value::as_f64).unwrap_or(0.0).round() as i64;
    if track_name.is_empty() || artist_name.is_empty() || album_name.is_empty() || duration <= 0 {
        return Err(CoreError::validation(
            "trackName, artistName, albumName, and positive duration are required",
        ));
    }
    let plain = d.get("plainLyrics").and_then(Value::as_str).unwrap_or("");
    let synced = d.get("syncedLyrics").and_then(Value::as_str).unwrap_or("");
    if plain.trim().is_empty() && synced.trim().is_empty() {
        return Err(CoreError::validation(
            "Provide plainLyrics or syncedLyrics",
        ));
    }

    let base = base_url.trim_end_matches('/');
    let ch: Value = client
        .post(format!("{base}/api/request-challenge"))
        .header(USER_AGENT, SORANIX_UA)
        .timeout(Duration::from_secs(15))
        .send()
        .await?
        .json()
        .await?;
    let prefix = ch.get("prefix").and_then(Value::as_str).unwrap_or("");
    let target = ch.get("target").and_then(Value::as_str).unwrap_or("");
    let p_re = Regex::new(r"^[\w-]+$").unwrap();
    let t_re = Regex::new(r"^[0-9a-fA-F]{64}$").unwrap();
    if !p_re.is_match(prefix) || !t_re.is_match(target) {
        return Err(CoreError::upstream("Invalid LRCLIB challenge"));
    }

    let prefix_owned = prefix.to_string();
    let target_owned = target.to_string();
    let nonce = tokio::task::spawn_blocking(move || {
        solve_lrclib_pow(&prefix_owned, &target_owned, Duration::from_secs(180))
    })
    .await
    .map_err(|e| CoreError::internal(e.to_string()))??;

    let body = json!({
        "trackName": track_name,
        "artistName": artist_name,
        "albumName": album_name,
        "duration": duration,
        "plainLyrics": plain,
        "syncedLyrics": synced,
    });
    let resp = client
        .post(format!("{base}/api/publish"))
        .header(USER_AGENT, SORANIX_UA)
        .header(CONTENT_TYPE, "application/json")
        .header("x-publish-token", format!("{prefix}:{nonce}"))
        .body(body.to_string())
        .timeout(Duration::from_secs(30))
        .send()
        .await?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        let j: Value = resp.json().await.unwrap_or(Value::Null);
        let msg = j
            .get("message")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| format!("LRCLIB answered {status}"));
        return Err(CoreError::upstream(msg));
    }
    Ok(json!({ "ok": true }))
}
