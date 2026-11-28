//! Recipe schema: JSON adapter definitions -> MCP tool descriptors.

use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    #[serde(rename = "match")]
    pub match_pattern: String,
    #[serde(default)]
    pub tools: Vec<Tool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub input: BTreeMap<String, InputSpec>,
    pub steps: Vec<Value>,
    #[serde(default)]
    pub result: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputSpec {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub required: bool,
}

/// Mirrors the step vocabulary implemented by `extension/page-runner.js`.
/// Kept only for validation; the raw JSON is what travels to the page.
#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "camelCase", deny_unknown_fields)]
pub enum Step {
    Fill { sel: String, value: String },
    Click { sel: String },
    WaitFor {
        sel: String,
        #[serde(rename = "timeoutMs", default)]
        timeout_ms: Option<u64>,
        #[serde(rename = "pollMs", default)]
        poll_ms: Option<u64>,
        #[serde(default)]
        text: Option<String>,
    },
    Extract {
        sel: String,
        #[serde(default)]
        attr: Option<String>,
        #[serde(rename = "as")]
        as_var: String,
    },
    ExtractAll {
        sel: String,
        #[serde(default)]
        attr: Option<String>,
        limit: usize,
        #[serde(rename = "as")]
        as_var: String,
    },
    SelectOption { sel: String, value: String },
    Key { sel: String, keys: Vec<String> },
    Go { url: String },
    AssertText { sel: String, contains: String },
    Sleep { ms: u64 },
    FetchJson {
        url: String,
        #[serde(rename = "as", default)]
        as_var: Option<String>,
    },
}

pub fn parse(text: &str) -> Result<Recipe, String> {
    serde_json::from_str(text).map_err(|e| e.to_string())
}

impl Recipe {
    pub fn mcp_tools(&self) -> Vec<Value> {
        self.tools.iter().map(mcp_tool).collect()
    }

    pub fn errors(&self) -> Vec<String> {
        let mut out = Vec::new();

        if self.schema_version != SCHEMA_VERSION {
            out.push(format!(
                "unsupported schemaVersion {} (expected {})",
                self.schema_version, SCHEMA_VERSION
            ));
        }
        if self.match_pattern.trim().is_empty() {
            out.push("match must not be empty".to_string());
        }
        if self.tools.is_empty() {
            out.push("recipe defines no tools".to_string());
        }

        let mut seen = BTreeSet::new();
        for tool in &self.tools {
            if tool.name.trim().is_empty() {
                out.push("tool name must not be empty".to_string());
            }
            if !seen.insert(tool.name.clone()) {
                out.push(format!("duplicate tool name: {}", tool.name));
            }
            out.extend(check_tool(tool));
        }

        out
    }
}

fn mcp_tool(tool: &Tool) -> Value {
    let mut properties = Map::new();
    let mut required = Vec::new();

    for (key, spec) in &tool.input {
        let mut property = Map::new();
        property.insert("type".to_string(), json!(spec.kind));
        if let Some(description) = &spec.description {
            property.insert("description".to_string(), json!(description));
        }
        properties.insert(key.clone(), Value::Object(property));
        if spec.required {
            required.push(json!(key));
        }
    }

    let mut input_schema = Map::new();
    input_schema.insert("type".to_string(), json!("object"));
    input_schema.insert("properties".to_string(), Value::Object(properties));
    if !required.is_empty() {
        input_schema.insert("required".to_string(), Value::Array(required));
    }

    json!({
        "name": tool.name,
        "description": tool.description,
        "inputSchema": Value::Object(input_schema),
    })
}

fn check_tool(tool: &Tool) -> Vec<String> {
    let mut out = Vec::new();
    let mut defined: BTreeSet<String> = tool.input.keys().cloned().collect();

    for (index, raw) in tool.steps.iter().enumerate() {
        let step: Step = match serde_json::from_value(raw.clone()) {
            Ok(step) => step,
            Err(err) => {
                out.push(format!("tool {} step {}: {}", tool.name, index, err));
                continue;
            }
        };

        if let Step::ExtractAll { limit, .. } = &step {
            if *limit == 0 {
                out.push(format!("tool {} step {}: limit must be greater than 0", tool.name, index));
            }
        }

        for template in step_templates(&step) {
            for name in template_vars(&template) {
                if !defined.contains(&name) {
                    out.push(format!("tool {} step {}: unknown variable ${{{}}}", tool.name, index, name));
                }
            }
        }

        if let Some(name) = step_produces(&step) {
            defined.insert(name);
        }
    }

    if let Some(result) = &tool.result {
        for template in json_strings(result) {
            for name in template_vars(&template) {
                if !defined.contains(&name) {
                    out.push(format!("tool {} result: unknown variable ${{{}}}", tool.name, name));
                }
            }
        }
    }

    out
}

fn step_templates(step: &Step) -> Vec<String> {
    match step {
        Step::Fill { value, .. } => vec![value.clone()],
        Step::SelectOption { value, .. } => vec![value.clone()],
        Step::Go { url } => vec![url.clone()],
        Step::FetchJson { url, .. } => vec![url.clone()],
        _ => Vec::new(),
    }
}

fn step_produces(step: &Step) -> Option<String> {
    match step {
        Step::Extract { as_var, .. } | Step::ExtractAll { as_var, .. } => Some(as_var.clone()),
        Step::FetchJson { as_var, .. } => as_var.clone(),
        _ => None,
    }
}

fn json_strings(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => vec![text.clone()],
        Value::Array(items) => items.iter().flat_map(json_strings).collect(),
        Value::Object(map) => map.values().flat_map(json_strings).collect(),
        _ => Vec::new(),
    }
}

/// Extracts `${name}` / `${name.path}` / `${name[0]}` variable names.
pub fn template_vars(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;

    while let Some(start) = rest.find("${") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else { break };
        let expression = &after[..end];
        let name: String = expression
            .chars()
            .take_while(|c| *c != '.' && *c != '[')
            .collect();
        if !name.is_empty() {
            out.push(name);
        }
        rest = &after[end + 1..];
    }

    out
}

pub fn load_dir(dir: &Path) -> Result<Vec<Recipe>, String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;

    let mut files = files_in(entries);
    files.sort();

    let mut recipes = Vec::new();
    let mut owners: BTreeMap<String, PathBuf> = BTreeMap::new();

    for path in files {
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let recipe = parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;

        let errors = recipe.errors();
        if !errors.is_empty() {
            return Err(format!("{}: {}", path.display(), errors.join("; ")));
        }

        for tool in &recipe.tools {
            if let Some(previous) = owners.insert(tool.name.clone(), path.clone()) {
                return Err(format!(
                    "duplicate tool name `{}` in {} and {}",
                    tool.name,
                    previous.display(),
                    path.display()
                ));
            }
        }

        recipes.push(recipe);
    }

    Ok(recipes)
}

fn files_in(entries: std::fs::ReadDir) -> Vec<PathBuf> {
    entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().map(|ext| ext == "json").unwrap_or(false))
        .filter(|path| path.is_file())
        .collect()
}
