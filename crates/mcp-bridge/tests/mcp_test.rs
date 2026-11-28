use serde_json::{json, Value};

const RECIPE: &str = r##"{
  "schemaVersion": 1,
  "match": "http://127.0.0.1:8787/*",
  "tools": [{
    "name": "search",
    "description": "search items",
    "input": { "q": { "type": "string", "required": true } },
    "steps": [
      { "op": "fill", "sel": "#q", "value": "${q}" },
      { "op": "click", "sel": "#search" }
    ],
    "result": { "items": "${items.items}" }
  }]
}"##;

fn recipes() -> Vec<recipe::Recipe> {
    vec![recipe::parse(RECIPE).expect("recipe")]
}

fn notify() -> Value {
    json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
}

#[test]
fn initialize_reports_tool_capability() {
    let req = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}
    }});
    let mut call = |_: &Value| -> Result<Value, String> { panic!("no page call expected") };
    let res = mcp_bridge::handle(&req, &recipes(), &mut call).expect("response");
    assert_eq!(res["id"], 1);
    assert_eq!(res["result"]["protocolVersion"], "2025-06-18");
    assert!(res["result"]["capabilities"]["tools"].is_object());
    assert_eq!(res["result"]["serverInfo"]["name"], "web-mcp-poc");
}

#[test]
fn notifications_produce_no_response() {
    let mut call = |_: &Value| -> Result<Value, String> { unreachable!() };
    assert!(mcp_bridge::handle(&notify(), &recipes(), &mut call).is_none());
}

#[test]
fn lists_tools_from_recipes() {
    let req = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" });
    let mut call = |_: &Value| -> Result<Value, String> { unreachable!() };
    let res = mcp_bridge::handle(&req, &recipes(), &mut call).unwrap();
    let tools = res["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "search");
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["q"]));
}

#[test]
fn unknown_methods_return_method_not_found() {
    let req = json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" });
    let mut call = |_: &Value| -> Result<Value, String> { unreachable!() };
    let res = mcp_bridge::handle(&req, &recipes(), &mut call).unwrap();
    assert_eq!(res["error"]["code"], -32601);
}

#[test]
fn tool_call_forwards_recipe_and_args_then_wraps_the_result() {
    let req = json!({
        "jsonrpc": "2.0", "id": 4, "method": "tools/call",
        "params": { "name": "search", "arguments": { "q": "ap" } }
    });
    let mut seen = Value::Null;
    let mut call = |payload: &Value| -> Result<Value, String> {
        seen = payload.clone();
        Ok(json!({ "ok": true, "result": { "items": ["apple", "apricot"] } }))
    };
    let res = mcp_bridge::handle(&req, &recipes(), &mut call).unwrap();

    assert_eq!(seen["args"]["q"], "ap");
    assert_eq!(seen["tool"]["match"], "http://127.0.0.1:8787/*");
    assert_eq!(seen["tool"]["steps"].as_array().unwrap().len(), 2);
    assert_eq!(res["result"]["isError"], false);
    let text = res["result"]["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(text).unwrap();
    assert_eq!(parsed["items"], json!(["apple", "apricot"]));
}

#[test]
fn page_failures_are_reported_as_tool_errors_not_protocol_errors() {
    let req = json!({
        "jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": { "name": "search", "arguments": { "q": "ap" } }
    });
    let mut call = |_: &Value| -> Result<Value, String> {
        Ok(json!({ "ok": false, "step": 2, "op": "waitFor", "message": "timeout waiting for .item" }))
    };
    let res = mcp_bridge::handle(&req, &recipes(), &mut call).unwrap();
    assert!(res.get("error").is_none(), "must not be a protocol error");
    assert_eq!(res["result"]["isError"], true);
    let text = res["result"]["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("waitFor"), "{text}");
    assert!(text.contains(".item"), "{text}");
}

#[test]
fn transport_failures_are_reported_as_tool_errors() {
    let req = json!({
        "jsonrpc": "2.0", "id": 6, "method": "tools/call",
        "params": { "name": "search", "arguments": { "q": "ap" } }
    });
    let mut call = |_: &Value| -> Result<Value, String> { Err("native host not connected".into()) };
    let res = mcp_bridge::handle(&req, &recipes(), &mut call).unwrap();
    assert_eq!(res["result"]["isError"], true);
    assert!(res["result"]["content"][0]["text"].as_str().unwrap().contains("native host"));
}

#[test]
fn unknown_tool_names_are_tool_errors() {
    let req = json!({
        "jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": { "name": "nope", "arguments": {} }
    });
    let mut call = |_: &Value| -> Result<Value, String> { unreachable!() };
    let res = mcp_bridge::handle(&req, &recipes(), &mut call).unwrap();
    assert_eq!(res["result"]["isError"], true);
    assert!(res["result"]["content"][0]["text"].as_str().unwrap().contains("nope"));
}
