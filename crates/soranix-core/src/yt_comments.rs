use std::collections::{HashMap, HashSet};
use std::time::Duration;

use regex::Regex;
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT_LANGUAGE, CONTENT_TYPE, COOKIE, ORIGIN, REFERER, USER_AGENT};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};

use crate::error::{CoreError, CoreResult};

const GUEST_COOKIE: &str = "SOCS=CAESEwgDEgk2ODE4NTQ0MjQaAmVuIAEaBgiA_LyaBg";
const DEFAULT_CLIENT_VER: &str = "2.20250401.01.00";
const CHROME_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";

pub fn compute_sapisid_hash(sapisid: &str, origin: &str, ts_secs: i64) -> String {
    let mut hasher = Sha1::new();
    hasher.update(format!("{ts_secs} {sapisid} {origin}").as_bytes());
    let hex = hex::encode(hasher.finalize());
    format!("SAPISIDHASH {ts_secs}_{hex}")
}

fn extract_cookie<'a>(cookie_header: &'a str, name: &str) -> Option<&'a str> {
    for part in cookie_header.split(';') {
        if let Some((k, v)) = part.trim().split_once('=') {
            if k.trim() == name {
                let val = v.trim();
                if !val.is_empty() {
                    return Some(val);
                }
            }
        }
    }
    None
}

pub fn build_yt_headers(
    cookie_header: Option<&str>,
    referer: &str,
    client_version: &str,
    auth_only: bool,
) -> CoreResult<(bool, HeaderMap)> {
    let mut h = HeaderMap::new();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    h.insert(USER_AGENT, HeaderValue::from_static(CHROME_UA));
    h.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("en-US,en;q=0.9"));
    h.insert(ORIGIN, HeaderValue::from_static("https://www.youtube.com"));
    h.insert(
        REFERER,
        HeaderValue::from_str(referer).unwrap_or_else(|_| HeaderValue::from_static("https://www.youtube.com/")),
    );
    h.insert("X-YouTube-Client-Name", HeaderValue::from_static("1"));
    if let Ok(v) = HeaderValue::from_str(client_version) {
        h.insert("X-YouTube-Client-Version", v);
    }

    if let Some(ch) = cookie_header {
        let sapisid = extract_cookie(ch, "__Secure-3PAPISID")
            .or_else(|| extract_cookie(ch, "SAPISID"));
        if let Some(sap) = sapisid {
            let ts = chrono::Utc::now().timestamp();
            let auth = compute_sapisid_hash(sap, "https://www.youtube.com", ts);
            if let Ok(v) = HeaderValue::from_str(ch) {
                h.insert(COOKIE, v);
            }
            if let Ok(v) = HeaderValue::from_str(&auth) {
                h.insert("Authorization", v);
            }
            h.insert("X-Origin", HeaderValue::from_static("https://www.youtube.com"));
            h.insert("X-Goog-AuthUser", HeaderValue::from_static("0"));
            return Ok((true, h));
        }
    }

    if auth_only {
        return Err(CoreError::auth("Sign in to YouTube Music first"));
    }
    h.insert(COOKIE, HeaderValue::from_static(GUEST_COOKIE));
    Ok((false, h))
}

fn runs_text(o: Option<&Value>) -> String {
    let Some(v) = o else {
        return String::new();
    };
    if let Some(st) = v.get("simpleText").and_then(Value::as_str) {
        return st.to_string();
    }
    if let Some(runs) = v.get("runs").and_then(Value::as_array) {
        return runs
            .iter()
            .filter_map(|r| r.get("text").and_then(Value::as_str))
            .collect::<String>();
    }
    String::new()
}

fn find_action(node: &Value) -> Option<String> {
    match node {
        Value::Object(map) => {
            if let Some(act) = map
                .get("performCommentActionEndpoint")
                .and_then(|e| e.get("action"))
                .and_then(Value::as_str)
            {
                return Some(act.to_string());
            }
            for v in map.values() {
                if let Some(a) = find_action(v) {
                    return Some(a);
                }
            }
            None
        }
        Value::Array(arr) => {
            for x in arr {
                if let Some(a) = find_action(x) {
                    return Some(a);
                }
            }
            None
        }
        _ => None,
    }
}

fn find_delete_action(node: &Value) -> Option<String> {
    match node {
        Value::Object(map) => {
            let icon_del = map
                .get("icon")
                .and_then(|i| i.get("iconType"))
                .and_then(Value::as_str)
                == Some("DELETE");
            let title_str = map
                .get("title")
                .and_then(|t| t.get("content"))
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_else(|| runs_text(map.get("text")));
            let title_del = title_str.trim().eq_ignore_ascii_case("delete");
            if icon_del || title_del {
                if let Some(a) = find_action(node) {
                    return Some(a);
                }
            }
            for v in map.values() {
                if let Some(a) = find_delete_action(v) {
                    return Some(a);
                }
            }
            None
        }
        Value::Array(arr) => {
            for x in arr {
                if let Some(a) = find_delete_action(x) {
                    return Some(a);
                }
            }
            None
        }
        _ => None,
    }
}

fn find_create_params(node: &Value) -> Option<String> {
    match node {
        Value::Object(map) => {
            if let Some(p) = map
                .get("createCommentEndpoint")
                .and_then(|e| e.get("createCommentParams"))
                .and_then(Value::as_str)
            {
                return Some(p.to_string());
            }
            for v in map.values() {
                if let Some(p) = find_create_params(v) {
                    return Some(p);
                }
            }
            None
        }
        Value::Array(arr) => {
            for x in arr {
                if let Some(p) = find_create_params(x) {
                    return Some(p);
                }
            }
            None
        }
        _ => None,
    }
}

pub struct ParsedCommentPage {
    pub items: Vec<Value>,
    pub next_token: String,
    pub total_text: String,
    pub disabled: bool,
    pub create_params: String,
}

pub fn parse_comment_page(j: &Value) -> ParsedCommentPage {
    let mut entities: HashMap<String, Value> = HashMap::new();
    let mut tb_states: HashMap<String, Value> = HashMap::new();
    let mut tb_surfaces: HashMap<String, Value> = HashMap::new();
    let mut cmt_surfaces: HashMap<String, Value> = HashMap::new();

    if let Some(muts) = j
        .pointer("/frameworkUpdates/entityBatchUpdate/mutations")
        .and_then(Value::as_array)
    {
        for m in muts {
            let Some(key) = m.get("entityKey").and_then(Value::as_str) else {
                continue;
            };
            let Some(p) = m.get("payload") else {
                continue;
            };
            if let Some(v) = p.get("commentEntityPayload") {
                entities.insert(key.to_string(), v.clone());
            }
            if let Some(v) = p.get("engagementToolbarStateEntityPayload") {
                tb_states.insert(key.to_string(), v.clone());
            }
            if let Some(v) = p.get("engagementToolbarSurfaceEntityPayload") {
                tb_surfaces.insert(key.to_string(), v.clone());
            }
            if let Some(v) = p.get("commentSurfaceEntityPayload") {
                cmt_surfaces.insert(key.to_string(), v.clone());
            }
        }
    }

    let mut seen = HashSet::new();
    let mut items = Vec::new();
    let mut next_token = String::new();
    let mut total_text = String::new();
    let mut disabled = false;
    let mut create_params = String::new();

    let mut read_one = |cvm: Option<&Value>,
                        cr: Option<&Value>,
                        rep_txt: &str,
                        reply_token: &str,
                        cvm_wrap: Option<&Value>| {
        if let Some(ck) = cvm.and_then(|c| c.get("commentKey")).and_then(Value::as_str) {
            if let Some(ent) = entities.get(ck) {
                let cid = ent
                    .pointer("/properties/commentId")
                    .and_then(Value::as_str)
                    .unwrap_or(ck)
                    .to_string();
                let text = ent
                    .pointer("/properties/content/content")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let user = ent
                    .pointer("/author/displayName")
                    .and_then(Value::as_str)
                    .unwrap_or("viewer")
                    .trim()
                    .to_string();
                let user = if user.is_empty() {
                    "viewer".to_string()
                } else {
                    user
                };
                let avatar = ent
                    .pointer("/author/avatarThumbnailUrl")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let time = ent
                    .pointer("/properties/publishedTime")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let likes = ent
                    .pointer("/toolbar/likeCountNotliked")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let likes_liked = ent
                    .pointer("/toolbar/likeCountLiked")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let replies_raw = ent
                    .pointer("/toolbar/replyCount")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let replies = if replies_raw.is_empty() {
                    rep_txt
                } else {
                    replies_raw
                };
                let st = cvm
                    .and_then(|c| c.get("toolbarStateKey"))
                    .and_then(Value::as_str)
                    .and_then(|k| tb_states.get(k));
                let sf = cvm
                    .and_then(|c| c.get("toolbarSurfaceKey"))
                    .and_then(Value::as_str)
                    .and_then(|k| tb_surfaces.get(k));
                let csf = cvm
                    .and_then(|c| c.get("commentSurfaceKey"))
                    .and_then(Value::as_str)
                    .and_then(|k| cmt_surfaces.get(k));
                let liked = st.and_then(|s| s.get("likeState")).and_then(Value::as_str)
                    == Some("TOOLBAR_LIKE_STATE_LIKED");
                let like_action = sf
                    .and_then(|s| s.get("likeCommand"))
                    .and_then(find_action)
                    .unwrap_or_default();
                let unlike_action = sf
                    .and_then(|s| s.get("unlikeCommand"))
                    .and_then(find_action)
                    .unwrap_or_default();
                let delete_action = cvm_wrap
                    .and_then(find_delete_action)
                    .or_else(|| csf.and_then(find_delete_action))
                    .or_else(|| sf.and_then(find_delete_action))
                    .or_else(|| find_delete_action(ent))
                    .unwrap_or_default();
                let mine = !delete_action.is_empty();
                if !text.is_empty() && seen.insert(cid.clone()) {
                    items.push(json!({
                        "id": cid,
                        "ts": Value::Null,
                        "user": user,
                        "text": text,
                        "avatar": avatar,
                        "time": time,
                        "likes": likes,
                        "likesLiked": likes_liked,
                        "liked": liked,
                        "likeAction": like_action,
                        "unlikeAction": unlike_action,
                        "deleteAction": delete_action,
                        "mine": mine,
                        "replies": replies,
                        "replyToken": reply_token,
                    }));
                }
                return;
            }
        }

        if let Some(cr) = cr {
            let cid = cr
                .get("commentId")
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_else(|| items.len().to_string());
            let text = runs_text(cr.get("contentText")).trim().to_string();
            let user_raw = runs_text(cr.get("authorText")).trim().to_string();
            let user = if user_raw.is_empty() {
                "viewer".to_string()
            } else {
                user_raw
            };
            let avatar = cr
                .pointer("/authorThumbnail/thumbnails/0/url")
                .and_then(Value::as_str)
                .unwrap_or("");
            let time = runs_text(cr.get("publishedTimeText"));
            let likes = runs_text(cr.get("voteCount")).trim().to_string();
            let lb = cr.pointer("/actionButtons/commentActionButtonsRenderer/likeButton/toggleButtonRenderer");
            let liked = lb
                .and_then(|l| l.get("isToggled"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let like_action = lb
                .and_then(|l| l.get("defaultServiceEndpoint"))
                .and_then(find_action)
                .unwrap_or_default();
            let unlike_action = lb
                .and_then(|l| l.get("toggledServiceEndpoint"))
                .and_then(find_action)
                .unwrap_or_default();
            let delete_action = cr
                .get("actionMenu")
                .and_then(find_delete_action)
                .unwrap_or_default();
            let mine = !delete_action.is_empty();
            if !text.is_empty() && seen.insert(cid.clone()) {
                items.push(json!({
                    "id": cid,
                    "ts": Value::Null,
                    "user": user,
                    "text": text,
                    "avatar": avatar,
                    "time": time,
                    "likes": likes,
                    "likesLiked": likes,
                    "liked": liked,
                    "likeAction": like_action,
                    "unlikeAction": unlike_action,
                    "deleteAction": delete_action,
                    "mine": mine,
                    "replies": rep_txt,
                    "replyToken": reply_token,
                }));
            }
        }
    };

    if let Some(eps) = j.get("onResponseReceivedEndpoints").and_then(Value::as_array) {
        let off_re = Regex::new(r"(?i)comments are turned off").unwrap();
        for ep in eps {
            let list = ep
                .pointer("/reloadContinuationItemsCommand/continuationItems")
                .or_else(|| ep.pointer("/appendContinuationItemsAction/continuationItems"))
                .and_then(Value::as_array);
            let Some(entries) = list else { continue };
            for entry in entries {
                if let Some(hdr) = entry.get("commentsHeaderRenderer") {
                    if total_text.is_empty() {
                        let t1 = runs_text(hdr.get("countText"));
                        total_text = if t1.is_empty() {
                            runs_text(hdr.get("commentsCount"))
                        } else {
                            t1
                        };
                    }
                    if create_params.is_empty() {
                        if let Some(cp) = find_create_params(hdr) {
                            create_params = cp;
                        }
                    }
                }
                if let Some(msg) = entry.get("messageRenderer") {
                    if off_re.is_match(&runs_text(msg.get("text"))) {
                        disabled = true;
                        break;
                    }
                }
                if let Some(ct) = entry.get("commentThreadRenderer") {
                    let rep_r = ct.pointer("/replies/commentRepliesRenderer");
                    let rep_txt = rep_r
                        .map(|r| {
                            let b = runs_text(r.pointer("/viewReplies/buttonRenderer/text"));
                            if !b.is_empty() {
                                b
                            } else {
                                r.pointer("/viewReplies/buttonViewModel/title")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string()
                            }
                        })
                        .unwrap_or_default();
                    let mut reply_token = String::new();
                    if let Some(rcs) = rep_r.and_then(|r| r.get("contents")).and_then(Value::as_array) {
                        for rc in rcs {
                            if let Some(rt) = rc
                                .pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token")
                                .and_then(Value::as_str)
                            {
                                reply_token = rt.to_string();
                                break;
                            }
                        }
                    }
                    read_one(
                        ct.pointer("/commentViewModel/commentViewModel"),
                        ct.pointer("/comment/commentRenderer"),
                        &rep_txt,
                        &reply_token,
                        ct.get("commentViewModel"),
                    );
                } else if entry.get("commentViewModel").is_some()
                    || entry.get("commentRenderer").is_some()
                {
                    read_one(
                        entry.get("commentViewModel"),
                        entry.get("commentRenderer"),
                        "",
                        "",
                        entry.get("commentViewModel"),
                    );
                }
                if let Some(tok) = entry
                    .pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token")
                    .or_else(|| {
                        entry.pointer(
                            "/continuationItemRenderer/button/buttonRenderer/command/continuationCommand/token",
                        )
                    })
                    .and_then(Value::as_str)
                {
                    next_token = tok.to_string();
                }
            }
        }
    }

    ParsedCommentPage {
        items,
        next_token,
        total_text,
        disabled,
        create_params,
    }
}

fn find_comments_section(node: &Value) -> Option<(Option<String>, bool)> {
    match node {
        Value::Object(map) => {
            if let Some(sec) = map.get("itemSectionRenderer") {
                let sid = sec.get("sectionIdentifier").and_then(Value::as_str);
                let tid = sec.get("targetId").and_then(Value::as_str);
                if sid == Some("comment-item-section") || tid == Some("comments-section") {
                    let off_re = Regex::new(r"(?i)comments are turned off").unwrap();
                    if let Some(contents) = sec.get("contents").and_then(Value::as_array) {
                        for c in contents {
                            let msg = runs_text(c.pointer("/messageRenderer/text"));
                            if off_re.is_match(&msg) {
                                return Some((None, true));
                            }
                            if let Some(tok) = c
                                .pointer("/continuationItemRenderer/continuationEndpoint/continuationCommand/token")
                                .and_then(Value::as_str)
                            {
                                return Some((Some(tok.to_string()), false));
                            }
                        }
                    }
                    return Some((None, false));
                }
            }
            for v in map.values() {
                if let Some(res) = find_comments_section(v) {
                    return Some(res);
                }
            }
            None
        }
        Value::Array(arr) => {
            for x in arr {
                if let Some(res) = find_comments_section(x) {
                    return Some(res);
                }
            }
            None
        }
        _ => None,
    }
}

fn find_channel_info(node: &Value) -> Option<Value> {
    match node {
        Value::Object(map) => {
            if let Some(sec) = map.get("videoSecondaryInfoRenderer") {
                let own = sec.pointer("/owner/videoOwnerRenderer");
                let cid = own
                    .and_then(|o| o.pointer("/navigationEndpoint/browseEndpoint/browseId"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let cname = runs_text(own.and_then(|o| o.get("title")));
                let sub = sec
                    .pointer("/subscribeButton/subscribeButtonRenderer/subscribed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !cid.is_empty() && !cname.is_empty() {
                    return Some(json!({ "id": cid, "name": cname, "subscribed": sub }));
                }
            }
            if let Some(own) = map.get("videoOwnerRenderer") {
                let cid = own
                    .pointer("/navigationEndpoint/browseEndpoint/browseId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let cname = runs_text(own.get("title"));
                if !cid.is_empty() && !cname.is_empty() {
                    return Some(json!({ "id": cid, "name": cname, "subscribed": false }));
                }
            }
            for v in map.values() {
                if let Some(ch) = find_channel_info(v) {
                    return Some(ch);
                }
            }
            None
        }
        Value::Array(arr) => {
            for x in arr {
                if let Some(ch) = find_channel_info(x) {
                    return Some(ch);
                }
            }
            None
        }
        _ => None,
    }
}

pub struct YtCommentsClient {
    client: reqwest::Client,
    base_url: String,
}

impl YtCommentsClient {
    pub fn new(client: reqwest::Client) -> Self {
        Self::with_base(client, "https://www.youtube.com")
    }

    pub fn with_base(client: reqwest::Client, base_url: &str) -> Self {
        Self {
            client,
            base_url: base_url.trim_end_matches('/').to_string(),
        }
    }

    async fn call_innertube(
        &self,
        endpoint: &str,
        body: &Value,
        cookie_header: Option<&str>,
        referer: &str,
        client_version: &str,
        retry_guest: bool,
    ) -> CoreResult<Option<Value>> {
        let (authed, headers) = build_yt_headers(cookie_header, referer, client_version, false)?;
        let url = format!("{}/youtubei/v1/{endpoint}?prettyPrint=false", self.base_url);
        let mut resp = self
            .client
            .post(&url)
            .headers(headers)
            .body(body.to_string())
            .timeout(Duration::from_secs(12))
            .send()
            .await?;
        if !resp.status().is_success() && authed && retry_guest {
            let (_, guest_headers) = build_yt_headers(None, referer, client_version, false)?;
            resp = self
                .client
                .post(&url)
                .headers(guest_headers)
                .body(body.to_string())
                .timeout(Duration::from_secs(12))
                .send()
                .await?;
        }
        if !resp.status().is_success() {
            return Ok(None);
        }
        Ok(resp.json::<Value>().await.ok())
    }

    pub async fn yt_comments(&self, id: &str, cookie_header: Option<&str>) -> Value {
        let vid = id.trim();
        let id_re = Regex::new(r"^[\w-]{11}$").unwrap();
        if !id_re.is_match(vid) {
            return json!({ "disabled": false, "timed": false, "items": [] });
        }
        let client_ver = DEFAULT_CLIENT_VER;
        let watch_url = format!("https://www.youtube.com/watch?v={vid}");
        let ctx = json!({ "client": { "clientName": "WEB", "clientVersion": client_ver, "hl": "en", "gl": "US" } });
        let Ok(Some(init)) = self
            .call_innertube(
                "next",
                &json!({ "context": ctx, "videoId": vid }),
                cookie_header,
                &watch_url,
                client_ver,
                true,
            )
            .await
        else {
            return Value::Null;
        };

        let channel = find_channel_info(&init);
        let (tok_opt, disabled) = find_comments_section(&init).unwrap_or((None, false));
        if disabled {
            return json!({ "disabled": true, "timed": false, "channel": channel, "items": [] });
        }
        let Some(token) = tok_opt else {
            return json!({ "disabled": false, "timed": false, "channel": channel, "items": [] });
        };

        let Ok(Some(page1)) = self
            .call_innertube(
                "next",
                &json!({ "context": ctx, "continuation": token }),
                cookie_header,
                &watch_url,
                client_ver,
                true,
            )
            .await
        else {
            return Value::Null;
        };
        let parsed = parse_comment_page(&page1);
        if parsed.disabled {
            return json!({ "disabled": true, "timed": false, "channel": channel, "items": [] });
        }
        let next_tok = if !parsed.next_token.is_empty() && parsed.next_token != token {
            parsed.next_token
        } else {
            String::new()
        };
        json!({
            "disabled": false,
            "timed": false,
            "total": parsed.total_text,
            "channel": channel,
            "items": parsed.items,
            "nextToken": next_tok,
            "ctx": {
                "clientVersion": client_ver,
                "watchUrl": watch_url,
                "createParams": parsed.create_params,
            }
        })
    }

    pub async fn yt_comments_more(
        &self,
        ctx: &Value,
        token: &str,
        cookie_header: Option<&str>,
    ) -> Value {
        if token.is_empty() {
            return json!({ "items": [], "nextToken": "" });
        }
        let client_ver = ctx
            .get("clientVersion")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_CLIENT_VER);
        let watch_url = ctx
            .get("watchUrl")
            .and_then(Value::as_str)
            .unwrap_or("https://www.youtube.com/");
        let body = json!({
            "context": { "client": { "clientName": "WEB", "clientVersion": client_ver, "hl": "en", "gl": "US" } },
            "continuation": token,
        });
        let Ok(Some(page)) = self
            .call_innertube("next", &body, cookie_header, watch_url, client_ver, true)
            .await
        else {
            return json!({ "items": [], "nextToken": "" });
        };
        let parsed = parse_comment_page(&page);
        let next_tok = if !parsed.next_token.is_empty() && parsed.next_token != token {
            parsed.next_token
        } else {
            String::new()
        };
        json!({ "items": parsed.items, "nextToken": next_tok })
    }

    pub async fn yt_like_comment(
        &self,
        action: &str,
        ctx: &Value,
        cookie_header: Option<&str>,
    ) -> CoreResult<Value> {
        let act = action.trim();
        if act.is_empty() {
            return Err(CoreError::validation("missing like action"));
        }
        let client_ver = ctx
            .get("clientVersion")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_CLIENT_VER);
        let watch_url = ctx
            .get("watchUrl")
            .and_then(Value::as_str)
            .unwrap_or("https://www.youtube.com/");
        let (_, headers) = build_yt_headers(cookie_header, watch_url, client_ver, true)?;
        let url = format!("{}/youtubei/v1/comment/perform_comment_action?prettyPrint=false", self.base_url);
        let resp = self
            .client
            .post(&url)
            .headers(headers)
            .body(
                json!({
                    "context": { "client": { "clientName": "WEB", "clientVersion": client_ver, "hl": "en", "gl": "US" } },
                    "actions": [act],
                })
                .to_string(),
            )
            .timeout(Duration::from_secs(12))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(CoreError::upstream(format!(
                "YouTube answered {}",
                resp.status().as_u16()
            )));
        }
        Ok(json!({ "ok": true }))
    }

    pub async fn yt_subscribe(
        &self,
        channel_id: &str,
        on: bool,
        ctx: &Value,
        cookie_header: Option<&str>,
    ) -> CoreResult<Value> {
        let cid = channel_id.trim();
        let ch_re = Regex::new(r"^UC[\w-]{10,40}$").unwrap();
        if !ch_re.is_match(cid) {
            return Err(CoreError::validation("bad channel id"));
        }
        let client_ver = ctx
            .get("clientVersion")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_CLIENT_VER);
        let watch_url = ctx
            .get("watchUrl")
            .and_then(Value::as_str)
            .unwrap_or("https://www.youtube.com/");
        let (_, headers) = build_yt_headers(cookie_header, watch_url, client_ver, true)?;
        let ep = if on { "subscribe" } else { "unsubscribe" };
        let url = format!("{}/youtubei/v1/subscription/{ep}?prettyPrint=false", self.base_url);
        let resp = self
            .client
            .post(&url)
            .headers(headers)
            .body(
                json!({
                    "context": { "client": { "clientName": "WEB", "clientVersion": client_ver, "hl": "en", "gl": "US" } },
                    "channelIds": [cid],
                })
                .to_string(),
            )
            .timeout(Duration::from_secs(12))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(CoreError::upstream(format!(
                "YouTube answered {}",
                resp.status().as_u16()
            )));
        }
        Ok(json!({ "ok": true, "subscribed": on }))
    }

    pub async fn yt_post_comment(
        &self,
        id: &str,
        body: &str,
        ctx: &Value,
        cookie_header: Option<&str>,
    ) -> CoreResult<Value> {
        let vid = id.trim();
        let raw_text: String = body.trim().chars().take(500).collect();
        if !Regex::new(r"^[\w-]{11}$").unwrap().is_match(vid) {
            return Err(CoreError::validation("bad video id"));
        }
        if raw_text.is_empty() {
            return Err(CoreError::validation("empty comment"));
        }
        let client_ver = ctx
            .get("clientVersion")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_CLIENT_VER);
        let default_watch = format!("https://www.youtube.com/watch?v={vid}");
        let watch_url = ctx
            .get("watchUrl")
            .and_then(Value::as_str)
            .unwrap_or(&default_watch);
        let (_, headers) = build_yt_headers(cookie_header, watch_url, client_ver, true)?;
        let client_ctx = json!({ "client": { "clientName": "WEB", "clientVersion": client_ver, "hl": "en", "gl": "US" } });

        let mut params = ctx
            .get("createParams")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if params.is_empty() {
            let r1 = self
                .client
                .post(format!("{}/youtubei/v1/next?prettyPrint=false", self.base_url))
                .headers(headers.clone())
                .body(json!({ "context": client_ctx, "videoId": vid }).to_string())
                .timeout(Duration::from_secs(12))
                .send()
                .await?;
            if !r1.status().is_success() {
                return Err(CoreError::upstream(format!(
                    "YouTube answered {}",
                    r1.status().as_u16()
                )));
            }
            let j1: Value = r1.json().await?;
            let (tok_opt, _) = find_comments_section(&j1).unwrap_or((None, false));
            let tok = tok_opt
                .ok_or_else(|| CoreError::validation("Comments are turned off on this video"))?;
            let r2 = self
                .client
                .post(format!("{}/youtubei/v1/next?prettyPrint=false", self.base_url))
                .headers(headers.clone())
                .body(json!({ "context": client_ctx, "continuation": tok }).to_string())
                .timeout(Duration::from_secs(12))
                .send()
                .await?;
            if !r2.status().is_success() {
                return Err(CoreError::upstream(format!(
                    "YouTube answered {}",
                    r2.status().as_u16()
                )));
            }
            let j2: Value = r2.json().await?;
            params = parse_comment_page(&j2).create_params;
        }
        if params.is_empty() {
            return Err(CoreError::validation(
                "Could not find YouTube comment form (make sure you have a YouTube channel)",
            ));
        }

        let pr = self
            .client
            .post(format!(
                "{}/youtubei/v1/comment/create_comment?prettyPrint=false",
                self.base_url
            ))
            .headers(headers)
            .body(
                json!({
                    "context": client_ctx,
                    "createCommentParams": params,
                    "commentText": raw_text,
                })
                .to_string(),
            )
            .timeout(Duration::from_secs(12))
            .send()
            .await?;
        if !pr.status().is_success() {
            return Err(CoreError::upstream(format!(
                "YouTube refused the comment ({})",
                pr.status().as_u16()
            )));
        }
        let pj: Value = pr.json().await.unwrap_or_else(|_| json!({}));
        if pj.pointer("/actionResults/0/status").and_then(Value::as_str) == Some("STATUS_FAILED") {
            return Err(CoreError::upstream("YouTube refused the comment"));
        }

        let mut user = String::new();
        let mut avatar = String::new();
        let mut cid = String::new();
        if let Some(muts) = pj
            .pointer("/frameworkUpdates/entityBatchUpdate/mutations")
            .and_then(Value::as_array)
        {
            for m in muts {
                if let Some(ent) = m.pointer("/payload/commentEntityPayload") {
                    if user.is_empty() {
                        user = ent
                            .pointer("/author/displayName")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                    }
                    if avatar.is_empty() {
                        avatar = ent
                            .pointer("/author/avatarThumbnailUrl")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                    }
                    if cid.is_empty() {
                        cid = ent
                            .pointer("/properties/commentId")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                    }
                }
            }
        }
        if user.is_empty() {
            if let Some(actions) = pj.get("actions").and_then(Value::as_array) {
                for a in actions {
                    if let Some(cr) = a.pointer("/createCommentAction/contents/commentThreadRenderer/comment/commentRenderer") {
                        user = runs_text(cr.get("authorText")).trim().to_string();
                        avatar = cr
                            .pointer("/authorThumbnail/thumbnails/0/url")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        cid = cr
                            .get("commentId")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        break;
                    }
                }
            }
        }
        let delete_action = find_delete_action(&pj).unwrap_or_default();
        Ok(json!({
            "ok": true,
            "id": cid,
            "user": user,
            "avatar": avatar,
            "deleteAction": delete_action,
            "commentText": raw_text,
        }))
    }
}
