use recipe::{load_dir, parse};

const VALID: &str = r##"{
  "schemaVersion": 1,
  "match": "http://127.0.0.1:8787/*",
  "tools": [
    {
      "name": "search",
      "description": "search items",
      "input": {
        "q": { "type": "string", "required": true, "description": "query" },
        "limit": { "type": "number" }
      },
      "steps": [
        { "op": "fill", "sel": "#q", "value": "${q}" },
        { "op": "click", "sel": "#search" },
        { "op": "waitFor", "sel": ".item", "timeoutMs": 2000 },
        { "op": "extractAll", "sel": ".item", "limit": 20, "as": "items" }
      ],
      "result": { "items": "${items.items}", "total": "${items.total}" }
    }
  ]
}"##;

#[test]
fn parses_a_valid_recipe() {
    let r = parse(VALID).expect("valid recipe must parse");
    assert_eq!(r.schema_version, 1);
    assert_eq!(r.match_pattern, "http://127.0.0.1:8787/*");
    assert_eq!(r.tools.len(), 1);
    assert_eq!(r.tools[0].name, "search");
    assert!(r.tools[0].input["q"].required);
}

#[test]
fn rejects_unknown_top_level_keys() {
    let bad = r##"{ "schemaVersion": 1, "match": "*", "tools": [], "typo": 1 }"##;
    assert!(parse(bad).is_err());
}

#[test]
fn rejects_unknown_step_fields() {
    let bad = r##"{
      "schemaVersion": 1, "match": "*", "tools": [{
        "name": "t", "description": "d",
        "steps": [{ "op": "waitFor", "sel": "#a", "timeout": 1000 }]
      }]
    }"##;
    let r = parse(bad).expect("shape is valid, field validation happens later");
    assert!(
        r.errors().iter().any(|e| e.contains("timeout")),
        "unknown step field must be reported: {:?}",
        r.errors()
    );
}

#[test]
fn generates_mcp_tool_descriptors() {
    let r = parse(VALID).unwrap();
    let tools = r.mcp_tools();
    assert_eq!(tools.len(), 1);
    let t = &tools[0];
    assert_eq!(t["name"], "search");
    assert_eq!(t["description"], "search items");
    assert_eq!(t["inputSchema"]["type"], "object");
    assert_eq!(t["inputSchema"]["properties"]["q"]["type"], "string");
    assert_eq!(t["inputSchema"]["required"], serde_json::json!(["q"]));
}

#[test]
fn a_valid_recipe_has_no_errors() {
    assert_eq!(parse(VALID).unwrap().errors(), Vec::<String>::new());
}

#[test]
fn reports_unbound_template_variables() {
    let bad = r##"{
      "schemaVersion": 1, "match": "*", "tools": [{
        "name": "t", "description": "d",
        "steps": [{ "op": "fill", "sel": "#a", "value": "${nope}" }]
      }]
    }"##;
    let errs = parse(bad).unwrap().errors();
    assert!(errs.iter().any(|e| e.contains("${nope}")), "{errs:?}");
}

#[test]
fn reports_duplicate_tool_names() {
    let bad = r##"{
      "schemaVersion": 1, "match": "*", "tools": [
        { "name": "t", "description": "d", "steps": [] },
        { "name": "t", "description": "d", "steps": [] }
      ]
    }"##;
    let errs = parse(bad).unwrap().errors();
    assert!(errs.iter().any(|e| e.contains("duplicate")), "{errs:?}");
}

#[test]
fn reports_unsupported_schema_version() {
    let bad = r##"{ "schemaVersion": 2, "match": "*", "tools": [] }"##;
    let errs = parse(bad).unwrap().errors();
    assert!(errs.iter().any(|e| e.contains("schemaVersion")), "{errs:?}");
}

#[test]
fn reports_zero_limit_on_extract_all() {
    let bad = r##"{
      "schemaVersion": 1, "match": "*", "tools": [{
        "name": "t", "description": "d",
        "steps": [{ "op": "extractAll", "sel": ".x", "limit": 0, "as": "items" }]
      }]
    }"##;
    let errs = parse(bad).unwrap().errors();
    assert!(errs.iter().any(|e| e.contains("limit")), "{errs:?}");
}

#[test]
fn load_dir_rejects_cross_file_duplicate_tool_names() {
    let dir = std::env::temp_dir().join(format!("web-mcp-poc-recipe-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("a.json"),
        r##"{ "schemaVersion": 1, "match": "https://a/*", "tools": [
            { "name": "same", "description": "d", "steps": [] } ] }"##,
    )
    .unwrap();
    std::fs::write(
        dir.join("b.json"),
        r##"{ "schemaVersion": 1, "match": "https://b/*", "tools": [
            { "name": "same", "description": "d", "steps": [] } ] }"##,
    )
    .unwrap();

    let err = load_dir(&dir).expect_err("cross-file duplicate must fail");
    assert!(err.contains("same"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn load_dir_reads_all_json_files() {
    let dir = std::env::temp_dir().join(format!("web-mcp-poc-recipe-ok-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.json"), VALID).unwrap();
    std::fs::write(dir.join("notes.txt"), "ignored").unwrap();

    let recipes = load_dir(&dir).expect("valid dir must load");
    assert_eq!(recipes.len(), 1);
    assert_eq!(recipes[0].tools[0].name, "search");
    let _ = std::fs::remove_dir_all(&dir);
}
