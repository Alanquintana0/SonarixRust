use std::sync::Mutex;
use std::time::Duration;

use regex::Regex;
use reqwest::header::USER_AGENT;
use url::Url;

use crate::error::{CoreError, CoreResult};

const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";

pub fn is_music_link(raw: &str) -> bool {
    let re = Regex::new(
        r"(?i)(spotify\.com/|spotify(\.app)?\.link/|youtube\.com/|youtu\.be/|soundcloud\.com/|^spotify:)",
    )
    .unwrap();
    re.is_match(raw)
}

pub fn extract_link_arg(argv: &[String]) -> Option<String> {
    let re = Regex::new(
        r"(?i)^(?:spotify:|https?://(?:open\.spotify\.com|music\.youtube\.com|(?:www\.)?soundcloud\.com)/)",
    )
    .unwrap();
    argv.iter().find(|a| re.is_match(a)).cloned()
}

pub struct LinkWatcher {
    state: Mutex<WatcherState>,
}

struct WatcherState {
    enabled: bool,
    last: Option<String>,
    busy: bool,
}

impl LinkWatcher {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(WatcherState {
                enabled: false,
                last: None,
                busy: false,
            }),
        }
    }

    pub fn set_enabled(&self, on: bool) -> bool {
        let mut g = self.state.lock().unwrap();
        g.enabled = on;
        if !on {
            g.last = None;
            g.busy = false;
        }
        on
    }

    pub fn is_enabled(&self) -> bool {
        self.state.lock().unwrap().enabled
    }

    /// Evaluates one clipboard read. Returns `Some(link)` only when enabled,
    /// non-empty, <= 500 chars, matches MUSIC regex, differs from baseline `last`,
    /// and `last` was already initialized.
    pub fn step(&self, text: Option<&str>) -> Option<String> {
        let mut g = self.state.lock().unwrap();
        if !g.enabled || g.busy {
            return None;
        }
        g.busy = true;
        let out = {
            let trimmed = text.unwrap_or("").trim();
            if trimmed.is_empty() {
                None
            } else {
                let prev = g.last.clone();
                g.last = Some(trimmed.to_string());
                if prev.as_deref() == Some(trimmed) || prev.is_none() {
                    None
                } else if trimmed.len() <= 500 && is_music_link(trimmed) {
                    Some(trimmed.to_string())
                } else {
                    None
                }
            }
        };
        g.busy = false;
        out
    }
}

impl Default for LinkWatcher {
    fn default() -> Self {
        Self::new()
    }
}

pub async fn resolve_short_link(client: &reqwest::Client, raw_url: &str) -> CoreResult<String> {
    let parsed = Url::parse(raw_url.trim())
        .map_err(|_| CoreError::validation("not a short link"))?;
    let host = parsed.host_str().unwrap_or("");
    let short_re = Regex::new(r"(?i)^(spotify\.link|spotify\.app\.link|on\.soundcloud\.com)$").unwrap();
    if !short_re.is_match(host) {
        return Err(CoreError::validation("not a short link"));
    }
    let resp = client
        .get(parsed.as_str())
        .header(USER_AGENT, CHROME_UA)
        .timeout(Duration::from_secs(15))
        .send()
        .await?;
    let final_url = resp.url().to_string();
    let spot_re = Regex::new(r"(?i)^https?://spotify(?:\.app)?\.link/").unwrap();
    if spot_re.is_match(&final_url) {
        let body = resp.text().await.unwrap_or_default();
        let open_re = Regex::new(r#"https://open\.spotify\.com/[^"'\s<>\\?]+"#).unwrap();
        if let Some(m) = open_re.find(&body) {
            return Ok(m.as_str().to_string());
        }
    }
    Ok(final_url)
}
