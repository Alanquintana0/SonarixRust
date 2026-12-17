use std::time::Duration;

use regex::Regex;
use reqwest::header::{ACCEPT_LANGUAGE, USER_AGENT};
use serde_json::{json, Value};

const EMBED_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";

pub async fn fetch_spotify_embed(client: &reqwest::Client, base_url: &str, id: &str) -> Value {
    let id_re = Regex::new(r"^[A-Za-z0-9]{22}$").unwrap();
    if !id_re.is_match(id) {
        return json!({ "error": "bad-id" });
    }
    let url = format!("{}/embed/playlist/{id}", base_url.trim_end_matches('/'));
    let resp = match client
        .get(&url)
        .header(USER_AGENT, EMBED_UA)
        .header(ACCEPT_LANGUAGE, "en")
        .timeout(Duration::from_secs(15))
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return json!({ "error": e.to_string() }),
    };

    if !resp.status().is_success() {
        return json!({ "error": format!("HTTP {}", resp.status().as_u16()) });
    }
    let html = match resp.text().await {
        Ok(t) => t,
        Err(e) => return json!({ "error": e.to_string() }),
    };
    parse_spotify_embed_html(&html)
}

pub fn parse_spotify_embed_html(html: &str) -> Value {
    let re = Regex::new(r#"(?s)<script id="__NEXT_DATA__" type="application/json">(.+?)</script>"#).unwrap();
    let Some(caps) = re.captures(html) else {
        return json!({ "error": "none" });
    };
    let parsed: Value = match serde_json::from_str(&caps[1]) {
        Ok(v) => v,
        Err(e) => return json!({ "error": e.to_string() }),
    };
    let entity = parsed
        .pointer("/props/pageProps/state/data/entity")
        .unwrap_or(&Value::Null);
    let Some(track_list) = entity.get("trackList").and_then(Value::as_array) else {
        return json!({ "error": "none" });
    };

    let uri_re = Regex::new(r"^spotify:track:[A-Za-z0-9]{22}$").unwrap();
    let tracks: Vec<Value> = track_list
        .iter()
        .filter(|t| {
            t.get("entityType").and_then(Value::as_str) == Some("track")
                && t.get("uri")
                    .and_then(Value::as_str)
                    .is_some_and(|u| uri_re.is_match(u))
        })
        .map(|t| {
            json!({
                "uri": t.get("uri").and_then(Value::as_str).unwrap_or(""),
                "name": t.get("title").and_then(Value::as_str).unwrap_or(""),
                "artist": t.get("subtitle").and_then(Value::as_str).unwrap_or(""),
                "dur": t.get("duration").and_then(Value::as_u64).unwrap_or(0),
                "playable": t.get("isPlayable").and_then(Value::as_bool).unwrap_or(true),
            })
        })
        .collect();

    let img = entity
        .pointer("/coverArt/sources/0/url")
        .and_then(Value::as_str)
        .unwrap_or("");
    let name = entity.get("name").and_then(Value::as_str).unwrap_or("");
    let owner = entity
        .get("subtitle")
        .and_then(Value::as_str)
        .unwrap_or("");

    json!({
        "name": name,
        "owner": owner,
        "img": img,
        "tracks": tracks,
    })
}
