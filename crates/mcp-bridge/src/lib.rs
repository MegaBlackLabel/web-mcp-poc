//! MCP (stdio) <-> native host relay, plus MCP method dispatch.

use recipe::Recipe;
use serde_json::{json, Value};

pub const PROTOCOL_VERSION: &str = "2025-06-18";

/// Handles one MCP request. Returns `None` for notifications.
///
/// `call_page` receives `{"tool": <tool descriptor>, "args": <args>}` and returns
/// whatever the page reported.
pub fn handle(
    request: &Value,
    recipes: &[Recipe],
    call_page: &mut dyn FnMut(&Value) -> Result<Value, String>,
) -> Option<Value> {
    let id = request.get("id")?.clone();
    let method = request.get("method").and_then(Value::as_str).unwrap_or_default();

    let outcome: Result<Value, (i64, String)> = match method {
        "initialize" => Ok(initialize(request)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools_of(recipes) })),
        "tools/call" => Ok(call_tool(request, recipes, call_page)),
        other => Err((-32601, format!("method not found: {other}"))),
    };

    Some(match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message },
        }),
    })
}

fn initialize(request: &Value) -> Value {
    let protocol_version = request
        .pointer("/params/protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or(PROTOCOL_VERSION);

    json!({
        "protocolVersion": protocol_version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "web-mcp-poc", "version": env!("CARGO_PKG_VERSION") },
    })
}

fn tools_of(recipes: &[Recipe]) -> Vec<Value> {
    recipes.iter().flat_map(Recipe::mcp_tools).collect()
}

fn call_tool(
    request: &Value,
    recipes: &[Recipe],
    call_page: &mut dyn FnMut(&Value) -> Result<Value, String>,
) -> Value {
    let name = request
        .pointer("/params/name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let args = request
        .pointer("/params/arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let Some((recipe, tool)) = find_tool(recipes, name) else {
        return tool_error(format!("unknown tool: {name}"));
    };

    let payload = json!({
        "tool": {
            "match": recipe.match_pattern,
            "steps": tool.steps,
            "result": tool.result,
        },
        "args": args,
    });

    let page = match call_page(&payload) {
        Ok(value) => value,
        Err(err) => return tool_error(err),
    };

    if page.get("ok").and_then(Value::as_bool) == Some(false) {
        return tool_error(describe_failure(&page));
    }

    let result = page.get("result").cloned().unwrap_or(Value::Null);
    let text = serde_json::to_string(&result).unwrap_or_else(|_| "null".to_string());

    json!({
        "content": [{ "type": "text", "text": text }],
        "isError": false,
    })
}

fn find_tool<'a>(recipes: &'a [Recipe], name: &str) -> Option<(&'a Recipe, &'a recipe::Tool)> {
    recipes
        .iter()
        .find_map(|recipe| recipe.tools.iter().find(|tool| tool.name == name).map(|tool| (recipe, tool)))
}

fn describe_failure(page: &Value) -> String {
    let message = page
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("page step failed");
    let op = page.get("op").and_then(Value::as_str).unwrap_or("step");

    match page.get("step").and_then(Value::as_u64) {
        Some(step) => format!("step {step} ({op}) failed: {message}"),
        None => format!("{op} failed: {message}"),
    }
}

fn tool_error(message: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true,
    })
}
