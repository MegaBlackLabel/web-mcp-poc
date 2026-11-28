//! Chrome/Edge native-messaging framing and local state.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// Chrome -> host. Chrome allows up to 64 MiB here.
pub const MAX_FROM_CHROME: usize = 64 * 1024 * 1024;
/// Host -> Chrome. Chrome hard-caps this at 1 MiB.
pub const MAX_TO_CHROME: usize = 1024 * 1024;

pub const HOST_NAME: &str = "com.webmcp.poc";
pub const PIPE_NAME: &str = "web-mcp-poc";

/// Reads one length-prefixed frame (4-byte little-endian length + UTF-8 JSON).
/// Returns `Ok(None)` on clean EOF.
pub fn read_frame<R: Read>(reader: &mut R) -> io::Result<Option<Vec<u8>>> {
    let mut header = [0u8; 4];
    let mut filled = 0;

    while filled < 4 {
        match reader.read(&mut header[filled..]) {
            Ok(0) => {
                if filled == 0 {
                    return Ok(None);
                }
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "truncated frame header",
                ));
            }
            Ok(read) => filled += read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }

    let length = u32::from_le_bytes(header) as usize;
    if length > MAX_FROM_CHROME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame too large: {length} bytes"),
        ));
    }

    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    Ok(Some(body))
}

/// Writes one length-prefixed frame. Rejects bodies above [`MAX_TO_CHROME`].
pub fn write_frame<W: Write>(writer: &mut W, body: &[u8]) -> io::Result<()> {
    if body.len() > MAX_TO_CHROME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("body exceeds the 1 MiB host->Chrome limit: {} bytes", body.len()),
        ));
    }

    writer.write_all(&(body.len() as u32).to_le_bytes())?;
    writer.write_all(body)?;
    writer.flush()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub host_name: String,
    /// Every extension ID allowed to spawn this host: dev (manifest `key`),
    /// Chrome Web Store, Edge Add-ons.
    pub extension_ids: Vec<String>,
    pub recipes_dir: PathBuf,
    pub pipe_name: String,
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `%LOCALAPPDATA%\web-mcp-poc` on Windows, `~/.web-mcp-poc` elsewhere.
pub fn resolve_state_dir(local_app_data: Option<&Path>, home: &Path) -> PathBuf {
    match local_app_data {
        Some(dir) => dir.join("web-mcp-poc"),
        None => home.join(".web-mcp-poc"),
    }
}

pub fn state_dir() -> PathBuf {
    resolve_state_dir(
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).as_deref(),
        &home(),
    )
}

pub fn config_path() -> PathBuf {
    state_dir().join("config.json")
}

pub fn manifest_path() -> PathBuf {
    state_dir().join("nm-host.json")
}

/// Where a running host publishes the pipe name and token it is listening on.
/// Chrome and Edge can each spawn a host, so the pipe cannot be a fixed name.
pub fn rendezvous_path() -> PathBuf {
    state_dir().join("host.json")
}

pub fn pipe_name_for(base: &str, pid: u32) -> String {
    format!("{base}-{pid}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rendezvous {
    pub pipe: String,
    pub token: String,
    pub pid: u32,
}

impl Rendezvous {
    pub fn load() -> Result<Option<Rendezvous>, String> {
        Self::load_from(&rendezvous_path())
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&rendezvous_path())
    }

    pub fn load_from(path: &Path) -> Result<Option<Rendezvous>, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|e| format!("{}: {e}", path.display())),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(format!("{}: {err}", path.display())),
        }
    }

    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }

        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, text).map_err(|e| format!("{}: {e}", temporary.display()))?;
        std::fs::rename(&temporary, path).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Removes the file only when it still points at this host.
    pub fn clear_if_ours(&self) {
        if let Ok(Some(current)) = Self::load() {
            if current.pipe == self.pipe {
                let _ = std::fs::remove_file(rendezvous_path());
            }
        }
    }
}

impl Config {
    pub fn load() -> Result<Config, String> {
        let path = config_path();
        let text = std::fs::read_to_string(&path).map_err(|e| {
            format!(
                "cannot read {}: {e}. Run `nm-host install --extension-id <ID> --recipes <DIR>` first.",
                path.display()
            )
        })?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn save(&self) -> Result<(), String> {
        save_json(&config_path(), &serde_json::to_value(self).map_err(|e| e.to_string())?)
    }
}

pub fn save_json(path: &Path, value: &Value) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Registry keys every Chromium browser reads native messaging hosts from.
pub fn browser_registry_keys(host_name: &str) -> Vec<String> {
    ["Google\\Chrome", "Microsoft\\Edge"]
        .iter()
        .map(|vendor| format!("HKCU\\Software\\{vendor}\\NativeMessagingHosts\\{host_name}"))
        .collect()
}

pub fn manifest_json(host_name: &str, exe: &Path, extension_ids: &[String]) -> Value {
    json!({
        "name": host_name,
        "description": "web-mcp-poc native messaging host",
        "path": exe.to_string_lossy(),
        "type": "stdio",
        "allowed_origins": extension_ids
            .iter()
            .map(|id| format!("chrome-extension://{id}/"))
            .collect::<Vec<_>>(),
    })
}

/// Collects `--extension-id A --extension-id B` and `--extension-id A,B`.
pub fn extension_ids_from_args(args: &[String]) -> Result<Vec<String>, String> {
    let mut ids: Vec<String> = Vec::new();

    for (index, arg) in args.iter().enumerate() {
        if arg != "--extension-id" {
            continue;
        }

        let value = args.get(index + 1).ok_or("--extension-id needs a value")?;
        if value.starts_with("--") {
            return Err(format!("--extension-id needs a value, got {value}"));
        }

        for candidate in value.split(',') {
            let id = candidate.trim();
            validate_extension_id(id)?;
            if !ids.iter().any(|existing| existing == id) {
                ids.push(id.to_string());
            }
        }
    }

    if ids.is_empty() {
        return Err("at least one --extension-id is required".to_string());
    }

    Ok(ids)
}

fn validate_extension_id(id: &str) -> Result<(), String> {
    if id.len() != 32 {
        return Err(format!("extension id must be 32 characters, got {}: {id}", id.len()));
    }
    if !id.bytes().all(|byte| (b'a'..=b'p').contains(&byte)) {
        return Err(format!("extension id may only use the characters a-p: {id}"));
    }
    Ok(())
}

/// Chrome passes the caller origin as an argument to the host process.
pub fn check_origin(origin: Option<&str>, extension_ids: &[String]) -> Result<(), String> {
    let Some(actual) = origin else {
        return Err("missing caller origin".to_string());
    };

    let trusted = extension_ids
        .iter()
        .any(|id| actual == format!("chrome-extension://{id}/"));

    if trusted {
        Ok(())
    } else {
        Err(format!(
            "unexpected caller origin: {actual} (trusted: {})",
            extension_ids.join(", ")
        ))
    }
}
