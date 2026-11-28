use nm_host::{
    browser_registry_keys, check_origin, extension_ids_from_args, manifest_json, resolve_state_dir,
};
use std::path::Path;

const ID_A: &str = "didffpegonkjgigpelhdicnngoopnljk";
const ID_B: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

#[test]
fn accepts_repeated_extension_ids() {
    let ids = extension_ids_from_args(&args(&["--extension-id", ID_A, "--extension-id", ID_B])).unwrap();
    assert_eq!(ids, vec![ID_A.to_string(), ID_B.to_string()]);
}

#[test]
fn accepts_comma_separated_extension_ids() {
    let joined = format!("{ID_A},{ID_B}");
    let ids = extension_ids_from_args(&args(&["--extension-id", &joined])).unwrap();
    assert_eq!(ids, vec![ID_A.to_string(), ID_B.to_string()]);
}

#[test]
fn deduplicates_extension_ids() {
    let ids = extension_ids_from_args(&args(&["--extension-id", ID_A, "--extension-id", ID_A])).unwrap();
    assert_eq!(ids, vec![ID_A.to_string()]);
}

#[test]
fn requires_at_least_one_extension_id() {
    assert!(extension_ids_from_args(&args(&[])).is_err());
    assert!(extension_ids_from_args(&args(&["--recipes", "recipes"])).is_err());
}

#[test]
fn rejects_ids_that_are_not_32_chars() {
    assert!(extension_ids_from_args(&args(&["--extension-id", "abc"])).is_err());
    assert!(extension_ids_from_args(&args(&["--extension-id", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"])).is_err());
}

#[test]
fn rejects_ids_outside_the_chrome_alphabet() {
    // Chrome extension IDs only use a-p.
    assert!(extension_ids_from_args(&args(&["--extension-id", "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"])).is_err());
    assert!(extension_ids_from_args(&args(&["--extension-id", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"])).is_err());
}

#[test]
fn rejects_an_extension_id_flag_without_a_value() {
    assert!(extension_ids_from_args(&args(&["--extension-id"])).is_err());
}

#[test]
fn registry_keys_cover_chrome_and_edge() {
    let keys = browser_registry_keys("com.example.host");
    assert!(keys.iter().any(|key| key.contains("Google\\Chrome")));
    assert!(keys.iter().any(|key| key.contains("Microsoft\\Edge")));
    assert!(keys.iter().all(|key| key.ends_with("com.example.host")));
}

#[test]
fn manifest_trusts_every_extension_id() {
    let manifest = manifest_json(
        "com.example.host",
        Path::new("C:\\apps\\nm-host.exe"),
        &[ID_A.to_string(), ID_B.to_string()],
    );

    assert_eq!(manifest["name"], "com.example.host");
    assert_eq!(manifest["type"], "stdio");
    assert_eq!(manifest["path"], "C:\\apps\\nm-host.exe");

    let origins = manifest["allowed_origins"].as_array().unwrap();
    assert_eq!(origins.len(), 2);
    assert_eq!(origins[0], format!("chrome-extension://{ID_A}/"));
    assert_eq!(origins[1], format!("chrome-extension://{ID_B}/"));
}

#[test]
fn state_dir_prefers_local_app_data() {
    let dir = resolve_state_dir(Some(Path::new("C:\\Users\\me\\AppData\\Local")), Path::new("C:\\Users\\me"));
    assert_eq!(dir, Path::new("C:\\Users\\me\\AppData\\Local").join("web-mcp-poc"));
}

#[test]
fn state_dir_falls_back_to_home() {
    let dir = resolve_state_dir(None, Path::new("/home/me"));
    assert_eq!(dir, Path::new("/home/me").join(".web-mcp-poc"));
}

#[test]
fn check_origin_accepts_any_trusted_id() {
    let ids = vec![ID_A.to_string(), ID_B.to_string()];

    assert!(check_origin(Some(&format!("chrome-extension://{ID_A}/")), &ids).is_ok());
    assert!(check_origin(Some(&format!("chrome-extension://{ID_B}/")), &ids).is_ok());
    assert!(check_origin(Some("chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/"), &ids).is_err());
    assert!(check_origin(Some("https://evil.example/"), &ids).is_err());
    assert!(check_origin(None, &ids).is_err());
}

#[test]
fn pipe_names_are_unique_per_process() {
    assert_eq!(nm_host::pipe_name_for("web-mcp-poc", 42), "web-mcp-poc-42");
    assert_ne!(
        nm_host::pipe_name_for("web-mcp-poc", 1),
        nm_host::pipe_name_for("web-mcp-poc", 2)
    );
}

#[test]
fn rendezvous_round_trips() {
    let dir = std::env::temp_dir().join(format!("web-mcp-poc-rendezvous-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("host.json");

    assert!(nm_host::Rendezvous::load_from(&path).unwrap().is_none());

    let value = nm_host::Rendezvous {
        pipe: "web-mcp-poc-1".to_string(),
        token: "abc".to_string(),
        pid: 1,
    };
    value.save_to(&path).unwrap();

    let loaded = nm_host::Rendezvous::load_from(&path).unwrap().unwrap();
    assert_eq!(loaded.pipe, "web-mcp-poc-1");
    assert_eq!(loaded.token, "abc");
    assert_eq!(loaded.pid, 1);

    let _ = std::fs::remove_dir_all(&dir);
}
