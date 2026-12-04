//! Built-in MCP server (Model Context Protocol).
//!
//! Lets AI assistants (Claude Code, Claude Desktop, other MCP clients)
//! browse the library and operate CrateDeck: load tracks, transport, sync,
//! hot cues, loops, mixer, recording and harmonic track suggestions.
//!
//! * **Transport:** "Streamable HTTP" – JSON-RPC 2.0 via `POST /mcp` on
//!   `127.0.0.1` only (never reachable from the network). Requests with a
//!   foreign `Origin` header are rejected (DNS-rebinding protection).
//! * **stdio bridge:** `cratedeck --mcp-stdio` forwards stdin/stdout to the
//!   running app, for clients that can only start a local program.
//! * **Threading:** the HTTP thread never touches app state. Tool calls are
//!   sent to the GUI thread through a channel and executed there between
//!   frames (see `mcp_tools`); the answer comes back on a reply channel.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use serde_json::{json, Value};

use crate::config::{APP_ID, APP_NAME};

/// Default TCP port.
pub const DEFAULT_PORT: u16 = 7381;
const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// A tool call waiting to be executed on the GUI thread.
pub struct ToolCall {
    /// Tool name.
    pub name: String,
    /// Arguments object.
    pub args: Value,
    /// Where to send the result (`Ok` = JSON result, `Err` = error text).
    pub reply: Sender<Result<Value, String>>,
}

/// Handle of the running server.
pub struct McpServer {
    /// Port it listens on.
    pub port: u16,
    stop: Arc<AtomicBool>,
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wake the accept() call.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

/// Start the server. Tool calls arrive on the returned receiver.
pub fn start(
    port: u16,
    ctx: eframe::egui::Context,
) -> Result<(McpServer, Receiver<ToolCall>), String> {
    let listener = TcpListener::bind(("127.0.0.1", port))
        .map_err(|e| format!("Port {port} nicht verfügbar: {e}"))?;
    let (tx, rx) = crossbeam_channel::unbounded();
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    std::thread::Builder::new()
        .name("cratedeck-mcp".into())
        .spawn(move || {
            for stream in listener.incoming() {
                if stop2.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let tx = tx.clone();
                let ctx = ctx.clone();
                let _ = std::thread::Builder::new()
                    .name("cratedeck-mcp-conn".into())
                    .spawn(move || handle_connection(stream, &tx, &ctx));
            }
        })
        .map_err(|e| e.to_string())?;
    tracing::info!("MCP-Server läuft auf http://127.0.0.1:{port}/mcp");
    Ok((McpServer { port, stop }, rx))
}

struct HttpRequest {
    method: String,
    path: String,
    origin: Option<String>,
    body: Vec<u8>,
}

fn read_request(reader: &mut BufReader<TcpStream>) -> Option<HttpRequest> {
    let mut line = String::new();
    if reader.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    let mut len = 0usize;
    let mut origin = None;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).ok()? == 0 {
            return None;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            let k = k.trim().to_ascii_lowercase();
            let v = v.trim();
            if k == "content-length" {
                len = v.parse().unwrap_or(0);
            } else if k == "origin" {
                origin = Some(v.to_string());
            }
        }
    }
    if len > 4 << 20 {
        return None;
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).ok()?;
    Some(HttpRequest {
        method,
        path,
        origin,
        body,
    })
}

fn respond(stream: &mut TcpStream, status: &str, body: Option<&str>) {
    let b = body.unwrap_or("");
    let ctype = if body.is_some() {
        "Content-Type: application/json\r\n"
    } else {
        ""
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{ctype}Content-Length: {}\r\nConnection: keep-alive\r\n\r\n{b}",
        b.len()
    );
    let _ = stream.flush();
}

fn origin_allowed(origin: &Option<String>) -> bool {
    match origin {
        None => true,
        Some(o) => {
            let o = o.to_ascii_lowercase();
            o == "null"
                || o.starts_with("http://127.0.0.1")
                || o.starts_with("http://localhost")
                || o.starts_with("https://127.0.0.1")
                || o.starts_with("https://localhost")
        }
    }
}

fn handle_connection(stream: TcpStream, tx: &Sender<ToolCall>, ctx: &eframe::egui::Context) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(300)));
    let Ok(mut out) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    while let Some(req) = read_request(&mut reader) {
        if !origin_allowed(&req.origin) {
            respond(&mut out, "403 Forbidden", None);
            continue;
        }
        if req.path.split('?').next() != Some("/mcp") {
            respond(&mut out, "404 Not Found", None);
            continue;
        }
        match req.method.as_str() {
            "POST" => {
                let text = String::from_utf8_lossy(&req.body);
                match handle_message(&text, tx, ctx) {
                    Some(answer) => respond(&mut out, "200 OK", Some(&answer)),
                    None => respond(&mut out, "202 Accepted", None),
                }
            }
            "DELETE" => respond(&mut out, "200 OK", None),
            // No server-initiated stream (SSE) is offered.
            _ => respond(&mut out, "405 Method Not Allowed", None),
        }
    }
}

/// Handle one JSON-RPC message (or batch). `None` = nothing to answer.
pub fn handle_message(
    text: &str,
    tx: &Sender<ToolCall>,
    ctx: &eframe::egui::Context,
) -> Option<String> {
    let parsed: Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => {
            return Some(
                error_response(Value::Null, -32700, &format!("Parse error: {e}")).to_string(),
            )
        }
    };
    if let Value::Array(items) = parsed {
        let answers: Vec<Value> = items
            .into_iter()
            .filter_map(|m| handle_one(m, tx, ctx))
            .collect();
        if answers.is_empty() {
            None
        } else {
            Some(Value::Array(answers).to_string())
        }
    } else {
        handle_one(parsed, tx, ctx).map(|v| v.to_string())
    }
}

fn error_response(id: Value, code: i64, msg: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

fn handle_one(msg: Value, tx: &Sender<ToolCall>, ctx: &eframe::egui::Context) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    // Notifications and responses carry no id: acknowledge silently.
    let id = id?;
    let result = match method {
        "initialize" => {
            let wanted = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("");
            let version = if PROTOCOL_VERSIONS.contains(&wanted) {
                wanted
            } else {
                PROTOCOL_VERSIONS[0]
            };
            json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": APP_ID, "title": format!("{APP_NAME} DJ"), "version": env!("CARGO_PKG_VERSION")},
                "instructions": "CrateDeck ist eine DJ-Software mit zwei Decks (A, B). Nutze get_status für den aktuellen Zustand, search_library um Tracks zu finden (IDs), load_track zum Laden, deck_control für Play/Pause/Cue/Sync, suggest_next_tracks für harmonisch passende Tracks. Ein spielendes Deck kann nicht neu geladen werden."
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": crate::mcp_tools::definitions()}),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let (rtx, rrx) = crossbeam_channel::bounded(1);
            if tx
                .send(ToolCall {
                    name,
                    args,
                    reply: rtx,
                })
                .is_err()
            {
                return Some(error_response(
                    id,
                    -32603,
                    &format!("{APP_NAME} wird beendet"),
                ));
            }
            ctx.request_repaint();
            match rrx.recv_timeout(Duration::from_secs(10)) {
                Ok(Ok(v)) => json!({
                    "content": [{"type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default()}],
                    "structuredContent": v,
                    "isError": false
                }),
                Ok(Err(e)) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
                Err(_) => {
                    return Some(error_response(
                        id,
                        -32603,
                        &format!("Zeitüberschreitung: {APP_NAME} antwortet nicht"),
                    ))
                }
            }
        }
        "resources/list" => json!({"resources": []}),
        "prompts/list" => json!({"prompts": []}),
        _ => {
            return Some(error_response(
                id,
                -32601,
                &format!("Unbekannte Methode: {method}"),
            ))
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

// ---------------------------------------------------------------------------
// stdio bridge
// ---------------------------------------------------------------------------

fn post(port: u16, body: &str) -> Result<String, String> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
    write!(
        s,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(s);
    let mut status = String::new();
    reader.read_line(&mut status).map_err(|e| e.to_string())?;
    let mut len = 0usize;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).map_err(|e| e.to_string())? == 0 {
            break;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&body).to_string())
}

/// Run as stdio ↔ HTTP bridge to the running app (`cratedeck --mcp-stdio`).
pub fn run_stdio_bridge(port: u16) {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        match post(port, &line) {
            Ok(answer) => {
                if !answer.trim().is_empty() {
                    let _ = writeln!(stdout, "{}", answer.trim());
                    let _ = stdout.flush();
                }
            }
            Err(e) => {
                // Answer requests (not notifications) with an error.
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    if let Some(id) = v.get("id") {
                        let msg = format!(
                            "{APP_NAME} ist nicht erreichbar (läuft das Programm und ist der MCP-Server unter Einstellungen → MCP aktiviert? Port {port}): {e}"
                        );
                        let _ = writeln!(stdout, "{}", error_response(id.clone(), -32000, &msg));
                        let _ = stdout.flush();
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(msg: Value) -> Option<Value> {
        let (tx, _rx) = crossbeam_channel::unbounded();
        let ctx = eframe::egui::Context::default();
        handle_message(&msg.to_string(), &tx, &ctx).map(|s| serde_json::from_str(&s).unwrap())
    }

    #[test]
    fn initialize_and_list_tools() {
        let r = roundtrip(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}})).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(r["result"]["serverInfo"]["name"], "cratedeck");
        assert!(roundtrip(json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let t = roundtrip(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        let tools = t["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "load_track"));
        assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));
    }

    #[test]
    fn unknown_method_and_bad_json() {
        let r = roundtrip(json!({"jsonrpc":"2.0","id":3,"method":"foo"})).unwrap();
        assert_eq!(r["error"]["code"], -32601);
        let (tx, _rx) = crossbeam_channel::unbounded();
        let s = handle_message("{nope", &tx, &eframe::egui::Context::default()).unwrap();
        assert!(s.contains("-32700"));
    }

    #[test]
    fn origin_check() {
        assert!(origin_allowed(&None));
        assert!(origin_allowed(&Some("http://localhost:3000".into())));
        assert!(!origin_allowed(&Some("https://evil.example".into())));
    }

    #[test]
    fn http_end_to_end() {
        // Bind on an ephemeral port by trying a few.
        let ctx = eframe::egui::Context::default();
        let mut started = None;
        for p in 47_100..47_200u16 {
            if let Ok(s) = start(p, ctx.clone()) {
                started = Some(s);
                break;
            }
        }
        let (server, rx) = started.expect("free port");
        // Answer tool calls like the GUI thread would.
        std::thread::spawn(move || {
            while let Ok(call) = rx.recv() {
                let _ = call.reply.send(Ok(json!({"echo": call.name})));
            }
        });
        let a = post(server.port, &json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"get_status","arguments":{}}}).to_string()).unwrap();
        let v: Value = serde_json::from_str(&a).unwrap();
        assert_eq!(v["result"]["structuredContent"]["echo"], "get_status");
        assert_eq!(v["result"]["isError"], false);
    }
}
