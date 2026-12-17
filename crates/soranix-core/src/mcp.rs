use std::future::Future;
use std::pin::Pin;

use base64::Engine;
use http::HeaderMap;
use serde_json::{json, Value};

pub const MODERN: &[&str] = &["2026-07-28"];
pub const LEGACY: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];
pub const COMMANDS: &[&str] = &["play", "pause", "toggle", "stop", "next", "prev"];

const META_VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const META_SERVER_INFO_KEY: &str = "io.modelcontextprotocol/serverInfo";

const INSTRUCTIONS: &str = "Control Soranix playback and inspect what is currently playing. \
Use get_status for track info, playback state, position, volume, shuffle, and repeat. \
Use control with button play, pause, toggle, stop, next, or prev. \
Use set_volume with an integer from 0 to 100.";

pub type AskFuture<'a> = Pin<Box<dyn Future<Output = Value> + Send + 'a>>;

pub trait McpAsker: Send + Sync {
    fn ask<'a>(&'a self, command: &'a str, value: Option<Value>) -> AskFuture<'a>;
}

pub struct McpHttpResponse {
    pub status: u16,
    pub body: Option<Value>,
}

pub fn setup(client: &str, url: &str, token: &str) -> String {
    if token.is_empty() {
        return String::new();
    }
    match client {
        "claude" => format!(
            "claude mcp add --transport http soranix {url} --header \"Authorization: Bearer {token}\""
        ),
        "copilot" => format!(
            "copilot mcp add --transport http --header \"Authorization: Bearer {token}\" soranix {url}"
        ),
        "gemini" => format!(
            "gemini mcp add --scope user --transport http --header \"Authorization: Bearer {token}\" soranix {url}"
        ),
        "codex" => format!(
            "[mcp_servers.soranix]\nurl = \"{url}\"\nhttp_headers = {{ \"Authorization\" = \"Bearer {token}\" }}\n"
        ),
        "json" => format!(
            "\"soranix\": {{\n  \"type\": \"http\",\n  \"url\": \"{url}\",\n  \"headers\": {{ \"Authorization\": \"Bearer {token}\" }}\n}}"
        ),
        _ => String::new(),
    }
}

fn header_value(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(inner) = trimmed
        .strip_prefix("=?base64?")
        .and_then(|s| s.strip_suffix("?="))
    {
        if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(inner) {
            if let Ok(decoded) = String::from_utf8(bytes) {
                return decoded;
            }
        }
    }
    trimmed.to_string()
}

fn rpc_error(id: Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut err = json!({
        "code": code,
        "message": message,
    });
    if let Some(d) = data {
        err["data"] = d;
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": err,
    })
}

fn rpc_ok(id: Value, mut result: Value, modern: bool) -> Value {
    if modern {
        if let Some(obj) = result.as_object_mut() {
            obj.insert("resultType".to_string(), json!("complete"));
        }
    }
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn tools_list() -> Value {
    json!([
        {
            "name": "get_status",
            "title": "Get playback status",
            "description": "Get the currently playing track, position, playback state, volume, shuffle, and repeat.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": true,
                "openWorldHint": false
            }
        },
        {
            "name": "control",
            "title": "Control playback",
            "description": "Press one of the player's playback buttons.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "button": {
                        "type": "string",
                        "enum": COMMANDS
                    }
                },
                "required": ["button"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": false,
                "openWorldHint": false
            }
        },
        {
            "name": "set_volume",
            "title": "Set volume",
            "description": "Set the player volume from 0 to 100.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "volume": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 100
                    }
                },
                "required": ["volume"],
                "additionalProperties": false
            },
            "annotations": {
                "readOnlyHint": false,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            }
        }
    ])
}

fn reason_message(err_code: &str) -> &'static str {
    match err_code {
        "player_not_ready" => "The player is not ready yet.",
        "nothing_to_play" => "There is nothing loaded to play.",
        "page_not_ready" => "The Soranix window is not ready.",
        "timeout" => "Soranix timed out waiting for the player.",
        _ => "The player could not complete that command.",
    }
}

pub async fn answer(
    msg: Value,
    headers: &HeaderMap,
    asker: &dyn McpAsker,
    version: &str,
) -> McpHttpResponse {
    let Some(obj) = msg.as_object() else {
        return McpHttpResponse {
            status: 400,
            body: Some(rpc_error(Value::Null, -32600, "Invalid request", None)),
        };
    };

    let jsonrpc = obj.get("jsonrpc").and_then(Value::as_str);
    let method = obj.get("method").and_then(Value::as_str);
    if jsonrpc != Some("2.0") || method.is_none() {
        return McpHttpResponse {
            status: 400,
            body: Some(rpc_error(Value::Null, -32600, "Invalid request", None)),
        };
    }
    let method = method.unwrap();

    let Some(id) = obj.get("id").cloned() else {
        return McpHttpResponse {
            status: 202,
            body: None,
        };
    };

    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    if method == "initialize" {
        let req_ver = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or("");
        let picked = if LEGACY.contains(&req_ver) {
            req_ver
        } else {
            "2025-11-25"
        };
        return McpHttpResponse {
            status: 200,
            body: Some(rpc_ok(
                id,
                json!({
                    "protocolVersion": picked,
                    "capabilities": { "tools": {} },
                    "serverInfo": {
                        "name": "soranix",
                        "title": "Soranix",
                        "version": version,
                    },
                    "instructions": INSTRUCTIONS,
                }),
                false,
            )),
        };
    }

    let asked = headers
        .get("mcp-protocol-version")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let modern = if let Some(v) = asked {
        if MODERN.contains(&v) {
            true
        } else if LEGACY.contains(&v) {
            false
        } else {
            let mut supported: Vec<&str> = Vec::with_capacity(MODERN.len() + LEGACY.len());
            supported.extend_from_slice(MODERN);
            supported.extend_from_slice(LEGACY);
            return McpHttpResponse {
                status: 400,
                body: Some(rpc_error(
                    id,
                    -32022,
                    "Unsupported protocol version",
                    Some(json!({
                        "supported": supported,
                        "requested": v,
                    })),
                )),
            };
        }
    } else {
        false
    };

    if modern {
        let asked_ver = asked.unwrap();
        let hdr_method = headers
            .get("mcp-method")
            .and_then(|v| v.to_str().ok())
            .map(str::trim);
        let meta_ver = params
            .get("_meta")
            .and_then(|m| m.get(META_VERSION_KEY))
            .and_then(Value::as_str);

        let mut header_ok = hdr_method == Some(method) && meta_ver == Some(asked_ver);
        if header_ok && method == "tools/call" {
            let hdr_name = headers
                .get("mcp-name")
                .and_then(|v| v.to_str().ok())
                .map(header_value);
            let param_name = params.get("name").and_then(Value::as_str).map(String::from);
            if hdr_name != param_name || param_name.is_none() {
                header_ok = false;
            }
        }
        if !header_ok {
            return McpHttpResponse {
                status: 400,
                body: Some(rpc_error(id, -32020, "Header mismatch", None)),
            };
        }
    }

    match method {
        "ping" => McpHttpResponse {
            status: 200,
            body: Some(rpc_ok(id, json!({}), modern)),
        },
        "server/discover" => {
            let mut supported: Vec<&str> = Vec::with_capacity(MODERN.len() + LEGACY.len());
            supported.extend_from_slice(MODERN);
            supported.extend_from_slice(LEGACY);
            McpHttpResponse {
                status: 200,
                body: Some(rpc_ok(
                    id,
                    json!({
                        "supportedVersions": supported,
                        "capabilities": { "tools": {} },
                        "instructions": INSTRUCTIONS,
                        "ttlMs": 3600000,
                        "cacheScope": "private",
                        "_meta": {
                            META_SERVER_INFO_KEY: {
                                "name": "soranix",
                                "title": "Soranix",
                                "version": version,
                            }
                        }
                    }),
                    modern,
                )),
            }
        }
        "tools/list" => {
            let mut res = json!({ "tools": tools_list() });
            if modern {
                res["ttlMs"] = json!(3600000);
                res["cacheScope"] = json!("private");
            }
            McpHttpResponse {
                status: 200,
                body: Some(rpc_ok(id, res, modern)),
            }
        }
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));

            match name {
                "get_status" => {
                    let ans = asker.ask("status", None).await;
                    if let Some(err) = ans.get("error").and_then(Value::as_str) {
                        return McpHttpResponse {
                            status: 200,
                            body: Some(rpc_ok(
                                id,
                                json!({
                                    "content": [{ "type": "text", "text": reason_message(err) }],
                                    "isError": true,
                                }),
                                modern,
                            )),
                        };
                    }
                    let st = ans.get("status").cloned().unwrap_or(Value::Null);
                    McpHttpResponse {
                        status: 200,
                        body: Some(rpc_ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": st.to_string() }],
                                "structuredContent": st,
                            }),
                            modern,
                        )),
                    }
                }
                "control" => {
                    let button = args.get("button").and_then(Value::as_str).unwrap_or("");
                    if !COMMANDS.contains(&button) {
                        return McpHttpResponse {
                            status: 200,
                            body: Some(rpc_ok(
                                id,
                                json!({
                                    "content": [{
                                        "type": "text",
                                        "text": format!("button must be one of: {}", COMMANDS.join(", ")),
                                    }],
                                    "isError": true,
                                }),
                                modern,
                            )),
                        };
                    }
                    let ans = asker.ask(button, None).await;
                    if let Some(err) = ans.get("error").and_then(Value::as_str) {
                        return McpHttpResponse {
                            status: 200,
                            body: Some(rpc_ok(
                                id,
                                json!({
                                    "content": [{ "type": "text", "text": reason_message(err) }],
                                    "isError": true,
                                }),
                                modern,
                            )),
                        };
                    }
                    McpHttpResponse {
                        status: 200,
                        body: Some(rpc_ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": format!("Pressed {button}.") }],
                            }),
                            modern,
                        )),
                    }
                }
                "set_volume" => {
                    let valid_int = args
                        .get("volume")
                        .and_then(|v| v.as_i64().filter(|_| v.is_i64() || v.is_u64()))
                        .filter(|&n| (0..=100).contains(&n));
                    let Some(vol) = valid_int else {
                        return McpHttpResponse {
                            status: 200,
                            body: Some(rpc_ok(
                                id,
                                json!({
                                    "content": [{ "type": "text", "text": "volume must be an integer from 0 to 100." }],
                                    "isError": true,
                                }),
                                modern,
                            )),
                        };
                    };
                    let ans = asker.ask("volume", Some(json!(vol))).await;
                    if let Some(err) = ans.get("error").and_then(Value::as_str) {
                        return McpHttpResponse {
                            status: 200,
                            body: Some(rpc_ok(
                                id,
                                json!({
                                    "content": [{ "type": "text", "text": reason_message(err) }],
                                    "isError": true,
                                }),
                                modern,
                            )),
                        };
                    }
                    McpHttpResponse {
                        status: 200,
                        body: Some(rpc_ok(
                            id,
                            json!({
                                "content": [{ "type": "text", "text": format!("Volume set to {vol}.") }],
                            }),
                            modern,
                        )),
                    }
                }
                _ => McpHttpResponse {
                    status: 200,
                    body: Some(rpc_error(
                        id,
                        -32602,
                        &format!("Unknown tool: {name}"),
                        None,
                    )),
                },
            }
        }
        _ => McpHttpResponse {
            status: if modern { 404 } else { 200 },
            body: Some(rpc_error(
                id,
                -32601,
                &format!("Method not found: {method}"),
                None,
            )),
        },
    }
}
