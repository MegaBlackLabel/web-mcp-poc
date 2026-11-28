//! Chrome/Edge native messaging host + installer.

use interprocess::local_socket::{prelude::*, GenericNamespaced, ListenerOptions};
use interprocess::TryClone;
use nm_host::{
    browser_registry_keys, check_origin, extension_ids_from_args, manifest_json, read_frame,
    write_frame, Config, HOST_NAME, PIPE_NAME,
};
use serde_json::Value;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

fn main() {
    if let Err(err) = run() {
        eprintln!("[nm-host] {err}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    match args.first().map(String::as_str) {
        Some("install") => install(&args),
        Some("uninstall") => uninstall(),
        Some("register") => register(&args),
        Some("--help") | Some("-h") | Some("help") => {
            print_help();
            Ok(())
        }
        _ => serve(),
    }
}

fn print_help() {
    println!(
        "\
web-mcp-poc native host

  nm-host install   --extension-id <ID> [--extension-id <ID2>] [--recipes <DIR>]
      Copy the binaries and recipes into the install directory, register the
      native messaging host for Chrome and Edge, and print the MCP client snippet.

  nm-host uninstall
      Remove the registry entries and the install directory.

  nm-host register  --extension-id <ID> [--extension-id <ID2>] [--recipes <DIR>] [--offline]
      Register binaries in place (development). --offline skips registry writes.

  nm-host
      Run as a native messaging host. Chrome starts this; do not run it by hand."
    );
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

// ---------------------------------------------------------------- install

fn install(args: &[String]) -> Result<(), String> {
    let ids = extension_ids_from_args(args)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let source = exe
        .parent()
        .ok_or("cannot locate the running binary's directory")?
        .to_path_buf();

    let recipes_source = match flag(args, "--recipes") {
        Some(path) => PathBuf::from(path),
        None => source.join("recipes"),
    };
    if !recipes_source.is_dir() {
        return Err(format!(
            "no recipes directory at {}; pass --recipes <DIR>",
            recipes_source.display()
        ));
    }

    let target = nm_host::state_dir();
    std::fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;

    install_binary(&source.join(exe_name("nm-host")), &target.join(exe_name("nm-host")))?;
    install_binary(
        &source.join(exe_name("mcp-bridge")),
        &target.join(exe_name("mcp-bridge")),
    )?;
    copy_recipes(&recipes_source, &target.join("recipes"))?;

    let config = Config {
        host_name: HOST_NAME.to_string(),
        extension_ids: ids.clone(),
        recipes_dir: target.join("recipes"),
        pipe_name: PIPE_NAME.to_string(),
    };
    config.save()?;

    let host_exe = target.join(exe_name("nm-host"));
    nm_host::save_json(&nm_host::manifest_path(), &manifest_json(HOST_NAME, &host_exe, &ids))?;
    install_manifest()?;

    let bridge = target.join(exe_name("mcp-bridge"));
    println!("installed: {}", target.display());
    println!("host:      {}", host_exe.display());
    println!("bridge:    {}", bridge.display());
    println!("trusted:   {}", ids.join(", "));

    if let Some(extension) = find_extension_dir(&source) {
        println!("extension: {}", extension.display());
    }

    println!();
    println!("next:");
    println!("  1. chrome://extensions (or edge://extensions) -> Developer mode -> Load unpacked");
    println!("  2. add this to your MCP client config:");
    println!("{}", mcp_config_snippet(&bridge));

    Ok(())
}

fn install_binary(source: &Path, target: &Path) -> Result<(), String> {
    if !source.is_file() {
        return Err(format!("missing {}", source.display()));
    }
    if same_file(source, target) {
        return Ok(());
    }

    match std::fs::copy(source, target) {
        Ok(_) => Ok(()),
        Err(first) => {
            // A running host keeps the .exe open on Windows.
            stop_running_host();
            std::thread::sleep(std::time::Duration::from_millis(400));
            std::fs::copy(source, target)
                .map(|_| ())
                .map_err(|second| format!("cannot install {}: {second} (first: {first})", target.display()))
        }
    }
}

fn same_file(left: &Path, right: &Path) -> bool {
    match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn copy_recipes(source: &Path, target: &Path) -> Result<(), String> {
    std::fs::create_dir_all(target).map_err(|e| format!("{}: {e}", target.display()))?;

    let mut copied = 0;
    for entry in std::fs::read_dir(source)
        .map_err(|e| format!("{}: {e}", source.display()))?
        .flatten()
    {
        let path = entry.path();
        if !path.extension().map(|ext| ext == "json").unwrap_or(false) || !path.is_file() {
            continue;
        }
        let name = path.file_name().ok_or("unnamed recipe file")?;
        std::fs::copy(&path, target.join(name)).map_err(|e| format!("{}: {e}", path.display()))?;
        copied += 1;
    }

    if copied == 0 {
        return Err(format!("no *.json recipes in {}", source.display()));
    }
    Ok(())
}

fn find_extension_dir(source: &Path) -> Option<PathBuf> {
    let mut current = Some(source);
    for _ in 0..5 {
        let dir = current?;
        if dir.join("extension").join("manifest.json").is_file() {
            return Some(dir.join("extension"));
        }
        current = dir.parent();
    }
    None
}

fn mcp_config_snippet(bridge: &Path) -> String {
    let escaped = bridge.to_string_lossy().replace('\\', "\\\\");
    format!("  {{ \"mcpServers\": {{ \"web-mcp-poc\": {{ \"command\": \"{escaped}\" }} }} }}")
}

// ---------------------------------------------------------------- register

fn register(args: &[String]) -> Result<(), String> {
    let ids = extension_ids_from_args(args)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;

    let recipes = match flag(args, "--recipes") {
        Some(path) => std::fs::canonicalize(&path).map_err(|e| format!("{path}: {e}"))?,
        None => exe
            .parent()
            .ok_or("cannot locate the running binary's directory")?
            .join("recipes"),
    };

    let config = Config {
        host_name: HOST_NAME.to_string(),
        extension_ids: ids.clone(),
        recipes_dir: recipes,
        pipe_name: PIPE_NAME.to_string(),
    };
    config.save()?;

    nm_host::save_json(&nm_host::manifest_path(), &manifest_json(HOST_NAME, &exe, &ids))?;

    if !args.iter().any(|arg| arg == "--offline") {
        install_manifest()?;
    }

    println!("config:   {}", nm_host::config_path().display());
    println!("manifest: {}", nm_host::manifest_path().display());
    println!("trusted:  {}", ids.join(", "));
    Ok(())
}

// --------------------------------------------------------------- uninstall

fn uninstall() -> Result<(), String> {
    let dir = nm_host::state_dir();

    remove_registry_entries();
    stop_running_host();

    if !dir.exists() {
        println!("nothing to remove at {}", dir.display());
        return Ok(());
    }

    remove_install_dir(&dir)?;
    println!("removed {}", dir.display());
    Ok(())
}

fn remove_install_dir(dir: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => return Ok(()),
        Err(first) => {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            if !exe.starts_with(dir) {
                return Err(format!("{}: {first}", dir.display()));
            }

            // Windows keeps a running image locked and cannot move it across volumes,
            // so park it beside the install directory (same volume) before deleting.
            let parent = dir.parent().ok_or("install directory has no parent")?;
            let parked = parent.join(format!("nm-host-uninstalled-{}.exe", std::process::id()));

            std::fs::rename(&exe, &parked)
                .map_err(|e| format!("cannot move {} aside: {e}", exe.display()))?;

            std::fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            delete_later(&parked);
            Ok(())
        }
    }
}

/// The parked binary is still the running image, so removal has to wait for exit.
#[cfg(windows)]
fn delete_later(path: &Path) {
    // Relative name + current_dir keeps the command free of nested quotes, which
    // cmd.exe mangles when they are passed through CreateProcess.
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return;
    };

    let _ = std::process::Command::new("cmd")
        .args(["/C", &format!("ping -n 3 127.0.0.1 >nul & del /f /q {name}")])
        .current_dir(path.parent().unwrap_or_else(|| Path::new(".")))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}

#[cfg(not(windows))]
fn delete_later(path: &Path) {
    let _ = std::fs::remove_file(path);
}

// ------------------------------------------------------------ browser glue

#[cfg(windows)]
fn install_manifest() -> Result<(), String> {
    let manifest = nm_host::manifest_path();

    for key in browser_registry_keys(HOST_NAME) {
        let status = std::process::Command::new("reg")
            .args(["add", &key, "/ve", "/t", "REG_SZ", "/d"])
            .arg(&manifest)
            .arg("/f")
            .status()
            .map_err(|e| format!("reg add failed: {e}"))?;

        if !status.success() {
            return Err(format!("reg add failed for {key}"));
        }
    }

    Ok(())
}

#[cfg(not(windows))]
fn native_messaging_dirs() -> Result<Vec<PathBuf>, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("HOME is not set")?;

    Ok(if cfg!(target_os = "macos") {
        vec![
            home.join("Library/Application Support/Google/Chrome/NativeMessagingHosts"),
            home.join("Library/Application Support/Microsoft Edge/NativeMessagingHosts"),
        ]
    } else {
        vec![
            home.join(".config/google-chrome/NativeMessagingHosts"),
            home.join(".config/chromium/NativeMessagingHosts"),
            home.join(".config/microsoft-edge/NativeMessagingHosts"),
        ]
    })
}

#[cfg(not(windows))]
fn install_manifest() -> Result<(), String> {
    let manifest = std::fs::read(nm_host::manifest_path()).map_err(|e| e.to_string())?;

    for dir in native_messaging_dirs()? {
        std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let target = dir.join(format!("{HOST_NAME}.json"));
        std::fs::write(&target, &manifest).map_err(|e| format!("{}: {e}", target.display()))?;
    }

    Ok(())
}

#[cfg(windows)]
fn remove_registry_entries() {
    for key in browser_registry_keys(HOST_NAME) {
        let _ = std::process::Command::new("reg")
            .args(["delete", &key, "/f"])
            .status();
    }
}

#[cfg(not(windows))]
fn remove_registry_entries() {
    if let Ok(dirs) = native_messaging_dirs() {
        for dir in dirs {
            let _ = std::fs::remove_file(dir.join(format!("{HOST_NAME}.json")));
        }
    }
}

#[cfg(windows)]
fn stop_running_host() {
    let me = std::process::id();
    let _ = std::process::Command::new("taskkill")
        .args(["/F", "/IM", "nm-host.exe", "/FI", &format!("PID ne {me}")])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(not(windows))]
fn stop_running_host() {}

// ------------------------------------------------------------------ serve

fn serve() -> Result<(), String> {
    let config = Config::load()?;

    let origin = std::env::args()
        .find(|arg| arg.starts_with("chrome-extension://") || arg.starts_with("moz-extension://"));
    check_origin(origin.as_deref(), &config.extension_ids)?;

    std::fs::create_dir_all(nm_host::state_dir()).map_err(|e| e.to_string())?;

    // One pipe per host process: Chrome and Edge each spawn their own host, so a
    // fixed name would make the second one fail to bind.
    let pid = std::process::id();
    let pipe = nm_host::pipe_name_for(&config.pipe_name, pid);
    let token = new_token();

    let rendezvous = nm_host::Rendezvous {
        pipe: pipe.clone(),
        token: token.clone(),
        pid,
    };
    rendezvous.save()?;

    let outbox: Arc<Mutex<Option<Sender<String>>>> = Arc::new(Mutex::new(None));
    let stdout = Arc::new(Mutex::new(io::stdout()));

    spawn_pipe_server(pipe, token, outbox.clone(), stdout.clone());

    let stdin = io::stdin();
    let mut handle = stdin.lock();

    loop {
        let frame = match read_frame(&mut handle) {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(err) => return Err(format!("stdin: {err}")),
        };

        let message: Value = match serde_json::from_slice(&frame) {
            Ok(value) => value,
            Err(err) => {
                eprintln!("[nm-host] dropping malformed frame: {err}");
                continue;
            }
        };

        let line = serde_json::to_string(&message).map_err(|e| e.to_string())?;

        match outbox.lock().unwrap().clone() {
            Some(sender) => {
                if sender.send(line).is_err() {
                    eprintln!("[nm-host] bridge disconnected; dropping request");
                }
            }
            None => eprintln!("[nm-host] no bridge connected; dropping request"),
        }
    }

    rendezvous.clear_if_ours();
    Ok(())
}

fn spawn_pipe_server(
    pipe_name: String,
    token: String,
    outbox: Arc<Mutex<Option<Sender<String>>>>,
    stdout: Arc<Mutex<io::Stdout>>,
) {
    std::thread::spawn(move || {
        let name = match pipe_name.as_str().to_ns_name::<GenericNamespaced>() {
            Ok(name) => name,
            Err(err) => {
                eprintln!("[nm-host] invalid pipe name: {err}");
                return;
            }
        };

        let listener = match ListenerOptions::new().name(name).create_sync() {
            Ok(listener) => listener,
            Err(err) => {
                eprintln!("[nm-host] cannot bind pipe `{pipe_name}`: {err}");
                return;
            }
        };

        eprintln!("[nm-host] listening on `{pipe_name}`");

        for incoming in listener.incoming() {
            let stream = match incoming {
                Ok(stream) => stream,
                Err(err) => {
                    eprintln!("[nm-host] accept: {err}");
                    continue;
                }
            };

            if let Err(err) = handle_client(stream, &token, &outbox, &stdout) {
                eprintln!("[nm-host] client dropped: {err}");
            }
        }
    });
}

fn handle_client(
    stream: interprocess::local_socket::Stream,
    token: &str,
    outbox: &Arc<Mutex<Option<Sender<String>>>>,
    stdout: &Arc<Mutex<io::Stdout>>,
) -> Result<(), String> {
    let writer = stream.try_clone().map_err(|e| e.to_string())?;
    let mut reader = BufReader::new(stream);

    let mut hello = String::new();
    if reader.read_line(&mut hello).map_err(|e| e.to_string())? == 0 {
        return Err("client sent nothing".to_string());
    }

    let auth: Value = serde_json::from_str(hello.trim()).map_err(|e| e.to_string())?;
    if auth.get("type").and_then(Value::as_str) != Some("auth")
        || auth.get("token").and_then(Value::as_str) != Some(token)
    {
        return Err("authentication failed".to_string());
    }

    let (sender, receiver) = std::sync::mpsc::channel::<String>();
    *outbox.lock().unwrap() = Some(sender);

    let mut writer = writer;
    let writer_thread = std::thread::spawn(move || {
        for line in receiver {
            if writer.write_all(line.as_bytes()).is_err() {
                break;
            }
            if writer.write_all(b"\n").is_err() {
                break;
            }
            if writer.flush().is_err() {
                break;
            }
        }
    });

    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let message: Value = match serde_json::from_str(trimmed) {
            Ok(value) => value,
            Err(err) => {
                eprintln!("[nm-host] dropping malformed bridge line: {err}");
                continue;
            }
        };

        let body = match serde_json::to_vec(&message) {
            Ok(body) => body,
            Err(err) => {
                eprintln!("[nm-host] {err}");
                continue;
            }
        };

        let mut out = stdout.lock().unwrap();
        if let Err(err) = write_frame(&mut *out, &body) {
            eprintln!("[nm-host] cannot write to Chrome: {err}");
            *outbox.lock().unwrap() = None;
            drop(out);
            drop(reader);
            let _ = writer_thread.join();
            return Ok(());
        }
    }

    *outbox.lock().unwrap() = None;
    drop(reader);
    let _ = writer_thread.join();
    Ok(())
}

fn new_token() -> String {
    use rand::RngCore;

    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
