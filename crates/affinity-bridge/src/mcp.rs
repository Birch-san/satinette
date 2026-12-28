//! A minimal Model Context Protocol client for the HTTP+SSE transport
//! (protocol revision 2024-11-05), which is what Affinity's built-in server
//! speaks: a long-lived `GET /sse` stream carries server→client messages, and
//! the first event on it names the URL to `POST` client→server messages to.
//!
//! Blocking by design: callers run it on a worker thread, never the UI thread.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum McpError {
    #[error("could not reach the MCP server at {url}: {reason}")]
    Connect { url: String, reason: String },
    #[error("the MCP server closed the connection")]
    Disconnected,
    #[error("timed out waiting for the MCP server ({0})")]
    Timeout(&'static str),
    #[error("MCP protocol error: {0}")]
    Protocol(String),
    #[error("MCP server error {code}: {message}")]
    Rpc { code: i64, message: String },
}

type Pending = Arc<Mutex<HashMap<u64, Sender<Result<Value, McpError>>>>>;

pub struct McpClient {
    agent: ureq::Agent,
    post_url: String,
    next_id: AtomicU64,
    pending: Pending,
    alive: Arc<AtomicBool>,
    pub server_info: Value,
}

/// The textual result of a tool call.
#[derive(Clone, Debug)]
pub struct ToolOutput {
    pub text: String,
    pub is_error: bool,
}

fn resolve(base: &str, endpoint: &str) -> String {
    if endpoint.starts_with("http://") || endpoint.starts_with("https://") {
        return endpoint.to_string();
    }
    // origin = scheme://host[:port]
    let after_scheme = base.find("://").map(|i| i + 3).unwrap_or(0);
    let origin_end = base[after_scheme..].find('/').map(|i| i + after_scheme).unwrap_or(base.len());
    let origin = &base[..origin_end];
    if endpoint.starts_with('/') {
        format!("{origin}{endpoint}")
    } else {
        format!("{origin}/{endpoint}")
    }
}

impl McpClient {
    /// `sse_url` e.g. `http://localhost:6767/sse`.
    pub fn connect(sse_url: &str, client_name: &str) -> Result<McpClient, McpError> {
        let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(2)).build();
        let response = agent
            .get(sse_url)
            .set("Accept", "text/event-stream")
            .call()
            .map_err(|e| McpError::Connect { url: sse_url.to_string(), reason: e.to_string() })?;

        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let (endpoint_tx, endpoint_rx): (Sender<String>, Receiver<String>) = mpsc::channel();

        {
            let pending = pending.clone();
            let alive = alive.clone();
            std::thread::Builder::new()
                .name("mcp-sse".into())
                .spawn(move || {
                    let reader = BufReader::new(response.into_reader());
                    let mut event = String::new();
                    let mut data = String::new();
                    for line in reader.lines() {
                        let Ok(line) = line else { break };
                        let line = line.trim_end_matches('\r');
                        if line.is_empty() {
                            if !data.is_empty() {
                                dispatch(&event, &data, &endpoint_tx, &pending);
                            }
                            event.clear();
                            data.clear();
                        } else if let Some(v) = line.strip_prefix("event:") {
                            event = v.trim().to_string();
                        } else if let Some(v) = line.strip_prefix("data:") {
                            if !data.is_empty() {
                                data.push('\n');
                            }
                            data.push_str(v.strip_prefix(' ').unwrap_or(v));
                        }
                    }
                    alive.store(false, Ordering::SeqCst);
                    // fail everything still waiting
                    if let Ok(mut p) = pending.lock() {
                        for (_, tx) in p.drain() {
                            let _ = tx.send(Err(McpError::Disconnected));
                        }
                    }
                })
                .map_err(|e| McpError::Protocol(e.to_string()))?;
        }

        let endpoint = endpoint_rx.recv_timeout(Duration::from_secs(5)).map_err(|_| McpError::Timeout("no endpoint event"))?;
        let mut client = McpClient {
            agent,
            post_url: resolve(sse_url, &endpoint),
            next_id: AtomicU64::new(1),
            pending,
            alive,
            server_info: Value::Null,
        };
        // Servers differ in which protocol revisions they accept; offer the
        // ones we can speak, newest first.
        let mut init = Err(McpError::Protocol("no protocol version accepted".into()));
        for version in ["2025-06-18", "2025-03-26", "2024-11-05", "2025-11-25"] {
            init = client.request(
                "initialize",
                json!({
                    "protocolVersion": version,
                    "capabilities": {},
                    "clientInfo": { "name": client_name, "version": env!("CARGO_PKG_VERSION") }
                }),
                Duration::from_secs(10),
            );
            match &init {
                Err(McpError::Rpc { message, .. }) if message.to_lowercase().contains("version") => continue,
                _ => break,
            }
        }
        let init = init?;
        client.server_info = init;
        client.notify("notifications/initialized", json!({}))?;
        Ok(client)
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    fn post(&self, body: &Value) -> Result<(), McpError> {
        let text = body.to_string();
        self.agent
            .post(&self.post_url)
            .set("Content-Type", "application/json")
            .timeout(Duration::from_secs(30))
            .send_string(&text)
            .map(|_| ())
            .map_err(|e| match e {
                ureq::Error::Status(code, _) => McpError::Protocol(format!("HTTP {code} from message endpoint")),
                other => McpError::Connect { url: self.post_url.clone(), reason: other.to_string() },
            })
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), McpError> {
        self.post(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    pub fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, McpError> {
        if !self.is_alive() {
            return Err(McpError::Disconnected);
        }
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        self.pending.lock().map_err(|_| McpError::Protocol("poisoned".into()))?.insert(id, tx);
        if let Err(e) = self.post(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })) {
            if let Ok(mut p) = self.pending.lock() {
                p.remove(&id);
            }
            return Err(e);
        }
        match rx.recv_timeout(timeout) {
            Ok(r) => r,
            Err(_) => {
                if let Ok(mut p) = self.pending.lock() {
                    p.remove(&id);
                }
                Err(if self.is_alive() { McpError::Timeout("no response") } else { McpError::Disconnected })
            }
        }
    }

    pub fn list_tools(&self) -> Result<Vec<Value>, McpError> {
        let r = self.request("tools/list", json!({}), Duration::from_secs(10))?;
        Ok(r.get("tools").and_then(Value::as_array).cloned().unwrap_or_default())
    }

    pub fn call_tool(&self, name: &str, arguments: Value, timeout: Duration) -> Result<ToolOutput, McpError> {
        let r = self.request("tools/call", json!({ "name": name, "arguments": arguments }), timeout)?;
        let mut text = String::new();
        if let Some(items) = r.get("content").and_then(Value::as_array) {
            for item in items {
                if let Some(t) = item.get("text").and_then(Value::as_str) {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(t);
                }
            }
        }
        Ok(ToolOutput { text, is_error: r.get("isError").and_then(Value::as_bool).unwrap_or(false) })
    }
}

fn dispatch(event: &str, data: &str, endpoint_tx: &Sender<String>, pending: &Pending) {
    if event == "endpoint" {
        let _ = endpoint_tx.send(data.trim().to_string());
        return;
    }
    let Ok(msg) = serde_json::from_str::<Value>(data) else {
        return;
    };
    let Some(id) = msg.get("id").and_then(Value::as_u64) else {
        return; // a server notification or request; nothing we need
    };
    let Some(tx) = pending.lock().ok().and_then(|mut p| p.remove(&id)) else {
        return;
    };
    let result = if let Some(err) = msg.get("error") {
        Err(McpError::Rpc {
            code: err.get("code").and_then(Value::as_i64).unwrap_or(0),
            message: err.get("message").and_then(Value::as_str).unwrap_or("unknown error").to_string(),
        })
    } else {
        Ok(msg.get("result").cloned().unwrap_or(Value::Null))
    };
    let _ = tx.send(result);
}

#[cfg(test)]
mod tests {
    use super::resolve;

    #[test]
    fn resolves_endpoints() {
        assert_eq!(resolve("http://localhost:6767/sse", "/message?session_id=1"), "http://localhost:6767/message?session_id=1");
        assert_eq!(resolve("http://[::1]:6767/sse", "message?x"), "http://[::1]:6767/message?x");
        assert_eq!(resolve("http://localhost:6767/sse", "http://a/b"), "http://a/b");
    }
}
