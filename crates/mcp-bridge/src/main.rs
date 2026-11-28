//! MCP server over stdio, relaying tool calls to the native host pipe.

use interprocess::local_socket::{prelude::*, GenericNamespaced};
use interprocess::TryClone;
use nm_host::Config;
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};

fn main() {
    if let Err(err) = run() {
        eprintln!("[mcp-bridge] {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = Config::load()?;
    let recipes = recipe::load_dir(&config.recipes_dir)?;

    if args.iter().any(|arg| arg == "--check") {
        println!(
            "ok: {} recipe(s) loaded from {}",
            recipes.len(),
            config.recipes_dir.display()
        );
        return Ok(());
    }

    let mut client = PipeClient::new();

    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }

        let request: Value = match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(err) => {
                eprintln!("[mcp-bridge] bad request: {err}");
                continue;
            }
        };

        let mut call_page = |payload: &Value| client.call(payload);
        if let Some(response) = mcp_bridge::handle(&request, &recipes, &mut call_page) {
            let text = serde_json::to_string(&response).map_err(|e| e.to_string())?;
            println!("{text}");
            io::stdout().flush().map_err(|e| e.to_string())?;
        }
    }

    Ok(())
}

struct PipeClient {
    stream: Option<LocalSocketStream>,
    reader: Option<BufReader<LocalSocketStream>>,
    sequence: u64,
}

impl PipeClient {
    fn new() -> Self {
        Self {
            stream: None,
            reader: None,
            sequence: 0,
        }
    }

    fn call(&mut self, payload: &Value) -> Result<Value, String> {
        match self.try_call(payload) {
            Ok(value) => Ok(value),
            Err(err) => {
                self.stream = None;
                self.reader = None;
                Err(err)
            }
        }
    }

    fn try_call(&mut self, payload: &Value) -> Result<Value, String> {
        self.ensure_connected()?;

        self.sequence += 1;
        let id = format!("b{}", self.sequence);

        let message = json!({
            "type": "call",
            "id": id,
            "tool": payload.get("tool").cloned().unwrap_or(Value::Null),
            "args": payload.get("args").cloned().unwrap_or_else(|| json!({})),
        });

        {
            let stream = self.stream.as_mut().ok_or("not connected")?;
            let line = serde_json::to_string(&message).map_err(|e| e.to_string())?;
            stream.write_all(line.as_bytes()).map_err(|e| format!("native host pipe write failed: {e}"))?;
            stream.write_all(b"\n").map_err(|e| format!("native host pipe write failed: {e}"))?;
            stream.flush().map_err(|e| format!("native host pipe write failed: {e}"))?;
        }

        let reader = self.reader.as_mut().ok_or("not connected")?;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).map_err(|e| format!("native host pipe read failed: {e}"))? == 0 {
                return Err("native host closed the pipe".to_string());
            }

            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }

            let message: Value = match serde_json::from_str(trimmed) {
                Ok(value) => value,
                Err(err) => {
                    eprintln!("[mcp-bridge] dropping malformed host line: {err}");
                    continue;
                }
            };

            if message.get("id") != Some(&Value::String(id.clone())) {
                continue;
            }

            if message.get("type").and_then(Value::as_str) == Some("error") {
                let text = message
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("native host error");
                return Err(text.to_string());
            }

            return Ok(message.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    fn ensure_connected(&mut self) -> Result<(), String> {
        if self.stream.is_some() {
            return Ok(());
        }

        let rendezvous = nm_host::Rendezvous::load()?.ok_or_else(|| {
            format!(
                "no native host is running ({} missing). Open Chrome or Edge with the extension enabled.",
                nm_host::rendezvous_path().display()
            )
        })?;

        let name = rendezvous
            .pipe
            .as_str()
            .to_ns_name::<GenericNamespaced>()
            .map_err(|e| format!("invalid pipe name: {e}"))?;

        let mut stream = LocalSocketStream::connect(name).map_err(|e| {
            format!("native host not connected ({e}). Open Chrome or Edge with the extension enabled.")
        })?;

        let reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);

        let auth = json!({ "type": "auth", "token": rendezvous.token });
        let line = serde_json::to_string(&auth).map_err(|e| e.to_string())?;
        stream.write_all(line.as_bytes()).map_err(|e| format!("native host pipe write failed: {e}"))?;
        stream.write_all(b"\n").map_err(|e| format!("native host pipe write failed: {e}"))?;
        stream.flush().map_err(|e| format!("native host pipe write failed: {e}"))?;

        self.stream = Some(stream);
        self.reader = Some(reader);
        Ok(())
    }
}
