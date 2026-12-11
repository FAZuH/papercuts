use std::io::BufRead;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::Value;
use serde_json::json;

use crate::Severity;
use crate::cli::AddArgs;
use crate::cli::ListArgs;
use crate::cli::OutputFormat;
use crate::cli::ResolveArgs;
use crate::cli::SchemaTarget;
use crate::cli::StatusFilter;
use crate::commands::add;
use crate::commands::doctor;
use crate::commands::list;
use crate::commands::resolve;
use crate::commands::schema;
use crate::effective_now;
use crate::error::AppError;
use crate::error::AppResult;
use crate::output::ErrorBody;
use crate::output::ErrorEnvelope;
use crate::output::Meta;
use crate::output::SuccessEnvelope;
use crate::store;

const SUPPORTED_PROTOCOLS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

pub fn run(file: Option<PathBuf>) -> AppResult<i32> {
    let stdin = std::io::stdin();
    let mut stdout = std::io::BufWriter::new(std::io::stdout().lock());
    for line in stdin.lock().lines() {
        let line = line.map_err(|error| AppError::from_io(error, Path::new("stdin")))?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(response) = handle(&line, &file) {
            writeln!(stdout, "{response}")
                .map_err(|error| AppError::from_io(error, Path::new("stdout")))?;
            stdout
                .flush()
                .map_err(|error| AppError::from_io(error, Path::new("stdout")))?;
        }
    }
    Ok(0)
}

fn handle(line: &str, file: &Option<PathBuf>) -> Option<Value> {
    let request: Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(_) => return Some(rpc_error(Value::Null, -32700, "Parse error")),
    };
    let id = request.get("id").cloned().unwrap_or(Value::Null);
    let has_id = request.get("id").is_some();
    let Some(method) = request.get("method").and_then(Value::as_str) else {
        return Some(rpc_error(id, -32600, "Invalid Request: missing method"));
    };
    let params = request.get("params").cloned().unwrap_or_else(|| json!({}));
    match method {
        "initialize" => Some(ok(id, initialize_result(&params))),
        "ping" => Some(ok(id, json!({}))),
        "tools/list" => Some(ok(id, json!({ "tools": tools() }))),
        "tools/call" => Some(tools_call(id, &params, file)),
        "resources/list" => Some(ok(id, json!({ "resources": resources() }))),
        "resources/read" => Some(resources_read(id, &params, file)),
        "prompts/list" => Some(ok(id, json!({ "prompts": [] }))),
        "logging/setLevel" => Some(ok(id, json!({}))),
        _ if method.starts_with("notifications/") => None,
        _ if has_id => Some(rpc_error(id, -32601, "Method not found")),
        _ => None,
    }
}

fn initialize_result(params: &Value) -> Value {
    let version = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .filter(|candidate| SUPPORTED_PROTOCOLS.contains(candidate))
        .unwrap_or("2025-06-18");
    json!({
        "protocolVersion": version,
        "capabilities": {
            "tools": { "listChanged": false },
            "resources": { "subscribe": false, "listChanged": false }
        },
        "serverInfo": { "name": "papercuts", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "File friction with papercuts_add, review with papercuts_list, close with papercuts_resolve. The full contract is in papercuts_schema and at papercuts://schema."
    })
}

fn ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn tool_success(id: Value, structured: Value, text: String) -> Value {
    ok(
        id,
        json!({
            "content": [{ "type": "text", "text": text }],
            "structuredContent": structured,
            "isError": false
        }),
    )
}

fn tool_failure(id: Value, error: &AppError) -> Value {
    let envelope = ErrorEnvelope {
        ok: false,
        error: ErrorBody {
            code: error.code.into(),
            message: error.message.clone(),
            details: error.details.clone(),
            retryable: error.retryable,
            suggested_fix: error.suggested_fix.clone(),
        },
        meta: Meta::new(),
    };
    let text = serde_json::to_string(&envelope).unwrap_or_else(|_| "{}".into());
    ok(
        id,
        json!({
            "content": [{ "type": "text", "text": text }],
            "isError": true
        }),
    )
}

fn envelope_text<T: Serialize>(data: &T, meta: Meta) -> String {
    serde_json::to_string(&SuccessEnvelope {
        ok: true,
        data,
        meta,
    })
    .unwrap_or_else(|_| "{}".into())
}

fn tools_call(id: Value, params: &Value, file: &Option<PathBuf>) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return rpc_error(id, -32602, "params.name must be a string");
    };
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !arguments.is_object() {
        return rpc_error(id, -32602, "params.arguments must be an object");
    }
    match name {
        "papercuts_add" => call_add(id, &arguments, file),
        "papercuts_list" => call_list(id, &arguments, file),
        "papercuts_resolve" => call_resolve(id, &arguments, file),
        "papercuts_doctor" => match doctor::execute(file.clone()) {
            Ok((data, meta)) => {
                let text = envelope_text(&data, meta);
                tool_success(id, json!(data), text)
            }
            Err(error) => tool_failure(id, &error),
        },
        "papercuts_schema" => {
            let target = match str_arg(&arguments, "target") {
                Ok(target) => target,
                Err(message) => return rpc_error(id, -32602, &message),
            };
            let target = match target.as_deref() {
                None | Some("all") => SchemaTarget::All,
                Some("record") => SchemaTarget::Record,
                Some("error") => SchemaTarget::Error,
                Some("exit-codes") => SchemaTarget::ExitCodes,
                Some(other) => {
                    return rpc_error(id, -32602, &format!("unknown schema target '{other}'"));
                }
            };
            let data = schema::contract(target);
            let text = envelope_text(&data, Meta::new());
            tool_success(id, data, text)
        }
        other => rpc_error(id, -32602, &format!("unknown tool '{other}'")),
    }
}

fn call_add(id: Value, arguments: &Value, file: &Option<PathBuf>) -> Value {
    let args = match build_add_args(arguments) {
        Ok(args) => args,
        Err(message) => return rpc_error(id, -32602, &message),
    };
    let now = match effective_now() {
        Ok(now) => now,
        Err(error) => return tool_failure(id, &error),
    };
    match add::execute(args, file.clone(), now) {
        Ok((data, meta)) => {
            let structured = serde_json::to_value(&data).unwrap_or_else(|_| json!({}));
            let text = envelope_text(&data, meta);
            tool_success(id, structured, text)
        }
        Err(error) => tool_failure(id, &error),
    }
}

fn build_add_args(arguments: &Value) -> Result<AddArgs, String> {
    let text = str_arg(arguments, "text")?
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "argument text is required and must be a non-empty string".to_string())?;
    let severity = match str_arg(arguments, "severity")? {
        None => Severity::Minor,
        Some(value) => parse_severity(&value)?,
    };
    Ok(AddArgs {
        text: Some(text),
        agent: str_arg(arguments, "agent")?,
        tags: string_array_arg(arguments, "tags")?.unwrap_or_default(),
        severity,
        cmd: str_arg(arguments, "cmd")?,
        exit_code: match i64_arg(arguments, "exit")? {
            None => None,
            Some(value) => Some(
                i32::try_from(value).map_err(|_| "argument exit is out of range".to_string())?,
            ),
        },
        stderr_file: str_arg(arguments, "stderr_file")?.map(PathBuf::from),
        evidence: str_arg(arguments, "evidence")?,
        dry_run: bool_arg(arguments, "dry_run")?.unwrap_or(false),
    })
}

fn call_list(id: Value, arguments: &Value, file: &Option<PathBuf>) -> Value {
    let args = match build_list_args(arguments) {
        Ok(args) => args,
        Err(message) => return rpc_error(id, -32602, &message),
    };
    let format = args.format;
    let now = match effective_now() {
        Ok(now) => now,
        Err(error) => return tool_failure(id, &error),
    };
    match list::execute(args, file.clone(), now) {
        Ok((data, meta)) => {
            let structured = serde_json::to_value(&data).unwrap_or_else(|_| json!({}));
            let text = match format {
                OutputFormat::Json => envelope_text(&data, meta),
                OutputFormat::Md => match list::render_markdown(&data.items, &meta.warnings) {
                    Ok(text) => text,
                    Err(error) => return tool_failure(id, &error),
                },
                OutputFormat::Table => match list::render_table(&data, &meta.warnings, now) {
                    Ok(text) => text,
                    Err(error) => return tool_failure(id, &error),
                },
            };
            tool_success(id, structured, text)
        }
        Err(error) => tool_failure(id, &error),
    }
}

fn build_list_args(arguments: &Value) -> Result<ListArgs, String> {
    let status = match str_arg(arguments, "status")?.as_deref() {
        None | Some("open") => StatusFilter::Open,
        Some("resolved") => StatusFilter::Resolved,
        Some("all") => StatusFilter::All,
        Some(other) => return Err(format!("unknown status '{other}'")),
    };
    let severity = match str_arg(arguments, "severity")? {
        None => None,
        Some(value) => Some(parse_severity(&value)?),
    };
    let format = match str_arg(arguments, "format")?.as_deref() {
        None | Some("json") => OutputFormat::Json,
        Some("md") => OutputFormat::Md,
        Some("table") => OutputFormat::Table,
        Some(other) => return Err(format!("unknown format '{other}'")),
    };
    let limit = match u64_arg(arguments, "limit")? {
        None => 50,
        Some(value) => {
            usize::try_from(value).map_err(|_| "argument limit is out of range".to_string())?
        }
    };
    Ok(ListArgs {
        status,
        agent: str_arg(arguments, "agent")?,
        tag: str_arg(arguments, "tag")?,
        severity,
        since: str_arg(arguments, "since")?,
        limit,
        format,
    })
}

fn call_resolve(id: Value, arguments: &Value, file: &Option<PathBuf>) -> Value {
    let args = match build_resolve_args(arguments) {
        Ok(args) => args,
        Err(message) => return rpc_error(id, -32602, &message),
    };
    let now = match effective_now() {
        Ok(now) => now,
        Err(error) => return tool_failure(id, &error),
    };
    match resolve::execute(args, file.clone(), now) {
        Ok((output, meta)) => match output {
            resolve::ResolveOutput::One(data) => {
                let structured = serde_json::to_value(&data).unwrap_or_else(|_| json!({}));
                let text = envelope_text(&data, meta);
                tool_success(id, structured, text)
            }
            resolve::ResolveOutput::Many(data) => {
                let structured = serde_json::to_value(&data).unwrap_or_else(|_| json!({}));
                let text = envelope_text(&data, meta);
                tool_success(id, structured, text)
            }
        },
        Err(error) => tool_failure(id, &error),
    }
}

fn build_resolve_args(arguments: &Value) -> Result<ResolveArgs, String> {
    let ids = string_array_arg(arguments, "ids")?
        .filter(|ids| !ids.is_empty())
        .ok_or_else(|| {
            "argument ids is required and must be a non-empty array of strings".to_string()
        })?;
    Ok(ResolveArgs {
        ids,
        note: str_arg(arguments, "note")?,
        agent: str_arg(arguments, "agent")?,
        dry_run: bool_arg(arguments, "dry_run")?.unwrap_or(false),
    })
}

fn resources() -> Value {
    json!([
        {
            "uri": "papercuts://schema",
            "name": "papercuts contract",
            "description": "Machine contract: commands, flags, env vars, records, errors, exit codes.",
            "mimeType": "application/json"
        },
        {
            "uri": "papercuts://log",
            "name": "papercuts log",
            "description": "Raw append-only JSONL log for the resolved store file (empty until the first add).",
            "mimeType": "application/x-ndjson"
        }
    ])
}

fn resources_read(id: Value, params: &Value, file: &Option<PathBuf>) -> Value {
    let Some(uri) = params.get("uri").and_then(Value::as_str) else {
        return rpc_error(id, -32602, "params.uri must be a string");
    };
    match uri {
        "papercuts://schema" => {
            let text = serde_json::to_string(&schema::contract(SchemaTarget::All))
                .unwrap_or_else(|_| "{}".into());
            ok(
                id,
                json!({ "contents": [{ "uri": uri, "mimeType": "application/json", "text": text }] }),
            )
        }
        "papercuts://log" => {
            let resolved = match store::discover(file.clone()) {
                Ok(resolved) => resolved,
                Err(error) => return rpc_error(id, -32603, &error.message),
            };
            let text = match std::fs::read_to_string(&resolved.path) {
                Ok(text) => text,
                Err(error)
                    if error.kind() == std::io::ErrorKind::NotFound && !resolved.explicit =>
                {
                    String::new()
                }
                Err(error) => return rpc_error(id, -32603, &error.to_string()),
            };
            ok(
                id,
                json!({ "contents": [{ "uri": uri, "mimeType": "application/x-ndjson", "text": text }] }),
            )
        }
        other => rpc_error(id, -32602, &format!("unknown resource '{other}'")),
    }
}

fn tools() -> Value {
    json!([
        {
            "name": "papercuts_add",
            "description": "File a papercut (friction log entry) in the global store. Returns the stored record; duplicate-safe.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "What went wrong and what would have prevented it." },
                    "agent": { "type": "string" },
                    "tags": { "type": "array", "items": { "type": "string" } },
                    "severity": { "type": "string", "enum": ["minor", "major", "blocker"], "default": "minor" },
                    "cmd": { "type": "string", "description": "Command that failed (evidence)." },
                    "exit": { "type": "integer", "description": "Evidence exit status." },
                    "stderr_file": { "type": "string", "description": "Path to a regular UTF-8 stderr file used as evidence." },
                    "evidence": { "type": "string", "description": "Additional evidence note." },
                    "dry_run": { "type": "boolean", "default": false }
                },
                "required": ["text"],
                "additionalProperties": false
            }
        },
        {
            "name": "papercuts_list",
            "description": "List papercuts from the global store, severity-first then newest. Defaults to open only.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "status": { "type": "string", "enum": ["open", "resolved", "all"], "default": "open" },
                    "agent": { "type": "string" },
                    "tag": { "type": "string" },
                    "severity": { "type": "string", "enum": ["minor", "major", "blocker"] },
                    "since": { "type": "string", "description": "Full RFC3339 timestamp, Nd, or Nh." },
                    "limit": { "type": "integer", "minimum": 0, "default": 50 },
                    "format": { "type": "string", "enum": ["json", "md", "table"], "default": "json" }
                },
                "additionalProperties": false
            }
        },
        {
            "name": "papercuts_resolve",
            "description": "Mark one or more papercuts resolved (full IDs or unique hex prefixes, optional pc_ prefix). Atomic for batches.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ids": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                    "note": { "type": "string" },
                    "agent": { "type": "string" },
                    "dry_run": { "type": "boolean", "default": false }
                },
                "required": ["ids"],
                "additionalProperties": false
            }
        },
        {
            "name": "papercuts_doctor",
            "description": "Validate the log file (diagnose-only). structuredContent carries healthy, findings, checked_lines.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "papercuts_schema",
            "description": "Print the machine contract slice for self-orientation.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "enum": ["all", "record", "error", "exit-codes"], "default": "all" }
                },
                "additionalProperties": false
            }
        }
    ])
}

fn parse_severity(value: &str) -> Result<Severity, String> {
    match value {
        "minor" => Ok(Severity::Minor),
        "major" => Ok(Severity::Major),
        "blocker" => Ok(Severity::Blocker),
        other => Err(format!("unknown severity '{other}'")),
    }
}

fn str_arg(args: &Value, key: &str) -> Result<Option<String>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(format!("argument {key} must be a string")),
    }
}

fn bool_arg(args: &Value, key: &str) -> Result<Option<bool>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(format!("argument {key} must be a boolean")),
    }
}

fn i64_arg(args: &Value, key: &str) -> Result<Option<i64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(value)) => value
            .as_i64()
            .map(Some)
            .ok_or_else(|| format!("argument {key} must be an integer")),
        Some(_) => Err(format!("argument {key} must be an integer")),
    }
}

fn u64_arg(args: &Value, key: &str) -> Result<Option<u64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(value)) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("argument {key} must be a non-negative integer")),
        Some(_) => Err(format!("argument {key} must be a non-negative integer")),
    }
}

fn string_array_arg(args: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::String(value) => out.push(value.clone()),
                    _ => return Err(format!("argument {key} must be an array of strings")),
                }
            }
            Ok(Some(out))
        }
        Some(_) => Err(format!("argument {key} must be an array of strings")),
    }
}
