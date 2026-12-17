use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use md5::{Digest, Md5};
use regex::Regex;
use reqwest::header::USER_AGENT;
use serde_json::{json, Value};

const LFM_API: &str = "https://ws.audioscrobbler.com/2.0/";

pub fn sign_params(params: &BTreeMap<String, String>, secret: &str) -> String {
    let mut raw = String::new();
    for (k, v) in params {
        raw.push_str(k);
        raw.push_str(v);
    }
    raw.push_str(secret);
    hex::encode(Md5::digest(raw.as_bytes()))
}

pub struct LastFmClient {
    client: reqwest::Client,
    api_url: String,
    version: String,
    open_external: Arc<dyn Fn(&str) + Send + Sync>,
}

impl LastFmClient {
    pub fn new(
        client: reqwest::Client,
        version: impl Into<String>,
        open_external: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> Self {
        Self::with_url(client, LFM_API, version, open_external)
    }

    pub fn with_url(
        client: reqwest::Client,
        api_url: &str,
        version: impl Into<String>,
        open_external: Arc<dyn Fn(&str) + Send + Sync>,
    ) -> Self {
        Self {
            client,
            api_url: api_url.to_string(),
            version: version.into(),
            open_external,
        }
    }

    async fn call(
        &self,
        method: &str,
        key: &str,
        secret: &str,
        extra: BTreeMap<String, String>,
        post: bool,
    ) -> Value {
        let mut p = BTreeMap::new();
        for (k, v) in extra {
            if !v.is_empty() {
                p.insert(k, v);
            }
        }
        p.insert("method".to_string(), method.to_string());
        p.insert("api_key".to_string(), key.to_string());
        let sig = sign_params(&p, secret);
        p.insert("api_sig".to_string(), sig);
        p.insert("format".to_string(), "json".to_string());

        let ua = format!("Soranix/{}", self.version);
        let resp = if post {
            let form: Vec<(String, String)> = p.into_iter().collect();
            self.client
                .post(&self.api_url)
                .header(USER_AGENT, ua)
                .form(&form)
                .timeout(Duration::from_secs(15))
                .send()
                .await
        } else {
            let qs = {
                let mut ser = url::form_urlencoded::Serializer::new(String::new());
                for (k, v) in &p {
                    ser.append_pair(k, v);
                }
                ser.finish()
            };
            let sep = if self.api_url.contains('?') { '&' } else { '?' };
            let url = format!("{}{sep}{qs}", self.api_url);
            self.client
                .get(&url)
                .header(USER_AGENT, ua)
                .timeout(Duration::from_secs(15))
                .send()
                .await
        };

        let r = match resp {
            Ok(r) => r,
            Err(e) => return json!({ "error": "net", "message": e.to_string() }),
        };
        let status = r.status().as_u16();
        let Ok(j) = r.json::<Value>().await else {
            return json!({ "error": "net", "message": format!("HTTP {status}") });
        };
        if let Some(err) = j.get("error").filter(|v| !v.is_null()) {
            let msg = j.get("message").and_then(Value::as_str).unwrap_or("");
            return json!({ "error": err, "message": msg });
        }
        j
    }

    pub async fn handle(&self, fn_name: &str, a: &Value) -> Value {
        let key = a.get("key").and_then(Value::as_str).unwrap_or("").trim();
        let secret = a.get("secret").and_then(Value::as_str).unwrap_or("").trim();
        let hex32 = Regex::new(r"^[0-9a-fA-F]{32}$").unwrap();
        if !hex32.is_match(key) || !hex32.is_match(secret) {
            return json!({ "error": "bad-key" });
        }

        match fn_name {
            "start" => {
                let j = self.call("auth.getToken", key, secret, BTreeMap::new(), false).await;
                if j.get("error").is_some() {
                    return j;
                }
                let tok = j.get("token").and_then(Value::as_str).unwrap_or("");
                let auth_url = format!(
                    "https://www.last.fm/api/auth/?api_key={key}&token={}",
                    urlencoding::encode(tok)
                );
                (self.open_external)(&auth_url);
                json!({ "token": tok })
            }
            "finish" => {
                let mut p = BTreeMap::new();
                if let Some(tok) = a.get("token").and_then(Value::as_str) {
                    p.insert("token".to_string(), tok.to_string());
                }
                let j = self.call("auth.getSession", key, secret, p, false).await;
                if j.get("error").is_some() {
                    j
                } else {
                    json!({
                        "sk": j.pointer("/session/key").cloned().unwrap_or(Value::Null),
                        "user": j.pointer("/session/name").cloned().unwrap_or(Value::Null),
                    })
                }
            }
            "nowplaying" => {
                let sk = a.get("sk").and_then(Value::as_str).unwrap_or("");
                let s = a.get("song").unwrap_or(&Value::Null);
                let mut p = BTreeMap::new();
                p.insert("sk".to_string(), sk.to_string());
                for (dst, src) in [("artist", "artist"), ("track", "track"), ("album", "album")] {
                    if let Some(v) = s.get(src).and_then(Value::as_str) {
                        if !v.is_empty() {
                            p.insert(dst.to_string(), v.to_string());
                        }
                    }
                }
                if let Some(dur) = s.get("dur").and_then(Value::as_f64).filter(|&d| d > 0.0) {
                    p.insert(
                        "duration".to_string(),
                        (dur / 1000.0).round().to_string(),
                    );
                }
                self.call("track.updateNowPlaying", key, secret, p, true).await
            }
            "scrobble" => {
                let sk = a.get("sk").and_then(Value::as_str).unwrap_or("");
                let mut p = BTreeMap::new();
                p.insert("sk".to_string(), sk.to_string());
                if let Some(items) = a.get("items").and_then(Value::as_array) {
                    for (i, s) in items.iter().take(50).enumerate() {
                        for (dst, src) in [
                            ("artist", "artist"),
                            ("track", "track"),
                            ("album", "album"),
                        ] {
                            if let Some(v) = s.get(src).and_then(Value::as_str) {
                                if !v.is_empty() {
                                    p.insert(format!("{dst}[{i}]"), v.to_string());
                                }
                            }
                        }
                        if let Some(ts) = s.get("timestamp") {
                            if let Some(n) = ts.as_i64() {
                                p.insert(format!("timestamp[{i}]"), n.to_string());
                            } else if let Some(st) = ts.as_str() {
                                p.insert(format!("timestamp[{i}]"), st.to_string());
                            }
                        }
                        if let Some(dur) = s.get("dur").and_then(Value::as_f64).filter(|&d| d > 0.0) {
                            p.insert(
                                format!("duration[{i}]"),
                                (dur / 1000.0).round().to_string(),
                            );
                        }
                    }
                }
                self.call("track.scrobble", key, secret, p, true).await
            }
            _ => json!({ "error": "unknown" }),
        }
    }
}
