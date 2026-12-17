use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use http::{HeaderMap, HeaderValue};
use serde_json::{json, Value};
use soranix_core::api_server::{ChannelPageAsker, LocalApiManager};
use soranix_core::mcp::{self, AskFuture, McpAsker};

type HandlerFn = Arc<dyn Fn(&str, Option<Value>) -> Value + Send + Sync>;

struct MockAsker {
    handler: HandlerFn,
}

impl McpAsker for MockAsker {
    fn ask<'a>(&'a self, command: &'a str, value: Option<Value>) -> AskFuture<'a> {
        let res = (self.handler)(command, value);
        Box::pin(async move { res })
    }
}

#[tokio::test]
async fn test_rest_api_security_and_routes() {
    let dir = tempfile::tempdir().unwrap();
    let asker: Arc<dyn McpAsker> = Arc::new(MockAsker {
        handler: Arc::new(|cmd, val| match cmd {
            "status" => json!({ "status": { "playing": true, "title": "Song", "volume": 80 } }),
            "volume" => {
                assert!(val.is_some());
                json!({ "ok": true })
            }
            _ => json!({ "ok": true }),
        }),
    });
    let copied = Arc::new(Mutex::new(Vec::<String>::new()));
    let copied_c = Arc::clone(&copied);
    let mgr = LocalApiManager::new(
        dir.path().to_path_buf(),
        "1.0.349",
        0,
        asker,
        Arc::new(move |s| copied_c.lock().unwrap().push(s.to_string())),
    );

    let st0 = mgr.handle("get").await.unwrap();
    assert!(!st0.on);
    assert!(!st0.running);

    let st1 = mgr.handle("on").await.unwrap();
    assert!(st1.on);
    assert!(st1.running);
    assert!(st1.error.is_empty());

    let token = mgr.token();
    assert_eq!(token.len(), 64);

    // Copy token and MCP snippet
    mgr.handle("copy-token").await.unwrap();
    mgr.handle("copy-mcp:claude").await.unwrap();
    mgr.handle("copy-mcp:toString").await.unwrap();
    {
        let clips = copied.lock().unwrap();
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0], token);
        assert!(clips[1].contains("claude mcp add"));
    }

    let port: u16 = st1
        .url
        .trim_start_matches("http://127.0.0.1:")
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();

    let client = reqwest::Client::new();
    let base = format!("http://127.0.0.1:{port}");

    // Query token is rejected (401)
    let r_q = client
        .get(format!("{base}/api/v1/status?token={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(r_q.status().as_u16(), 401);
    assert_eq!(
        r_q.headers().get("www-authenticate").unwrap(),
        "Bearer"
    );

    // Origin header rejected (403)
    let r_orig = client
        .get(format!("{base}/api/v1/status"))
        .header("Origin", "http://127.0.0.1:8888")
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(r_orig.status().as_u16(), 403);
    assert!(r_orig.headers().get("access-control-allow-origin").is_none());

    // Valid Host localhost:<port> + Bearer token succeeds
    let r_ok = client
        .get(format!("http://localhost:{port}/api/v1/status"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(r_ok.status().as_u16(), 200);
    let body: Value = r_ok.json().await.unwrap();
    assert_eq!(body["title"], "Song");

    // Prototype/unknown route -> 404
    let r_404 = client
        .get(format!("{base}/api/v1/constructor"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(r_404.status().as_u16(), 404);

    // Wrong method -> 405 with Allow header
    let r_405 = client
        .post(format!("{base}/api/v1/status"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(r_405.status().as_u16(), 405);
    assert_eq!(r_405.headers().get("allow").unwrap(), "GET");

    // Volume validation and oversized body (413)
    let r_vol = client
        .post(format!("{base}/api/v1/volume"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({ "volume": 101 }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_vol.status().as_u16(), 400);

    let big = "a".repeat(5000);
    let r_413 = client
        .post(format!("{base}/api/v1/volume"))
        .header("Authorization", format!("Bearer {token}"))
        .body(big)
        .send()
        .await
        .unwrap();
    assert_eq!(r_413.status().as_u16(), 413);

    // Token rotation invalidates old token immediately
    mgr.handle("new-token").await.unwrap();
    let r_old = client
        .get(format!("{base}/api/v1/status"))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(r_old.status().as_u16(), 401);

    let st_off = mgr.handle("off").await.unwrap();
    assert!(!st_off.running);
}

#[tokio::test]
async fn test_channel_page_asker_timeout_and_out_of_order() {
    let asker = ChannelPageAsker::new(Duration::from_millis(80));
    // No sender -> page_not_ready
    let res0 = asker.ask("status", None).await;
    assert_eq!(res0["error"], "page_not_ready");

    let seen: Arc<Mutex<HashMap<String, u64>>> = Arc::new(Mutex::new(HashMap::new()));
    let seen_c = Arc::clone(&seen);
    asker.set_sender(Arc::new(move |id, cmd, _| {
        seen_c.lock().unwrap().insert(cmd, id);
    }));

    let a1 = tokio::spawn({
        let a = Arc::clone(&asker);
        async move { a.ask("play", None).await }
    });
    let a2 = tokio::spawn({
        let a = Arc::clone(&asker);
        async move { a.ask("pause", None).await }
    });
    tokio::time::sleep(Duration::from_millis(15)).await;
    let map = seen.lock().unwrap().clone();
    // Answer second request first (out of order)
    assert!(asker.answer(map["pause"], json!({ "ok": "paused" })));
    assert!(asker.answer(map["play"], json!({ "ok": "played" })));
    assert_eq!(a1.await.unwrap()["ok"], "played");
    assert_eq!(a2.await.unwrap()["ok"], "paused");

    // Timeout
    let timed = asker.ask("next", None).await;
    assert_eq!(timed["error"], "timeout");
}

#[tokio::test]
async fn test_mcp_modern_and_legacy_protocol() {
    let asker = MockAsker {
        handler: Arc::new(|cmd, val| match cmd {
            "status" => json!({ "status": { "playing": false, "volume": 50 } }),
            "volume" => json!({ "ok": true, "v": val }),
            _ => json!({ "ok": true }),
        }),
    };

    // Batch rejected (-32600)
    let r_batch = mcp::answer(json!([]), &HeaderMap::new(), &asker, "1.0.349").await;
    assert_eq!(r_batch.status, 400);
    assert_eq!(r_batch.body.unwrap()["error"]["code"], -32600);

    // Notification -> 202 empty
    let r_notif = mcp::answer(
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        &HeaderMap::new(),
        &asker,
        "1.0.349",
    )
    .await;
    assert_eq!(r_notif.status, 202);
    assert!(r_notif.body.is_none());

    // Legacy initialize
    let r_init = mcp::answer(
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-06-18" }
        }),
        &HeaderMap::new(),
        &asker,
        "1.0.349",
    )
    .await;
    assert_eq!(r_init.status, 200);
    assert_eq!(
        r_init.body.unwrap()["result"]["protocolVersion"],
        "2025-06-18"
    );

    // Unsupported version -> 400 -32022
    let mut bad_ver = HeaderMap::new();
    bad_ver.insert("mcp-protocol-version", HeaderValue::from_static("1999-01-01"));
    let r_bv = mcp::answer(
        json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" }),
        &bad_ver,
        &asker,
        "1.0.349",
    )
    .await;
    assert_eq!(r_bv.status, 400);
    assert_eq!(r_bv.body.unwrap()["error"]["code"], -32022);

    // Modern 2026-07-28 with RFC base64 Mcp-Name
    let b64_name = format!(
        "=?base64?{}?=",
        base64::engine::general_purpose::STANDARD.encode("set_volume")
    );
    let mut mod_hdr = HeaderMap::new();
    mod_hdr.insert("mcp-protocol-version", HeaderValue::from_static("2026-07-28"));
    mod_hdr.insert("mcp-method", HeaderValue::from_static("tools/call"));
    mod_hdr.insert("mcp-name", HeaderValue::from_str(&b64_name).unwrap());

    let r_vol = mcp::answer(
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "set_volume",
                "arguments": { "volume": 42 },
                "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" }
            }
        }),
        &mod_hdr,
        &asker,
        "1.0.349",
    )
    .await;
    assert_eq!(r_vol.status, 200);
    let body = r_vol.body.unwrap();
    assert_eq!(body["result"]["resultType"], "complete");
    assert_eq!(body["result"]["content"][0]["text"], "Volume set to 42.");

    // Non-integer volume (4.5) -> isError: true
    let r_float = mcp::answer(
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "set_volume",
                "arguments": { "volume": 4.5 },
                "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" }
            }
        }),
        &mod_hdr,
        &asker,
        "1.0.349",
    )
    .await;
    assert_eq!(r_float.body.unwrap()["result"]["isError"], true);

    // Setup snippets
    for c in ["claude", "copilot", "gemini", "codex", "json"] {
        assert!(!mcp::setup(c, "http://127.0.0.1:8889/mcp", "abc").is_empty());
    }
    assert!(mcp::setup("__proto__", "http://127.0.0.1:8889/mcp", "abc").is_empty());
}
