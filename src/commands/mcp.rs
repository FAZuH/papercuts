use std::io::BufRead;
use std::io::Read;
use std::io::Write;
use std::net::IpAddr;
use std::net::Ipv4Addr;
use std::net::SocketAddr;
use std::path::Path;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;

use crate::Severity;
use crate::cli::AddArgs;
use crate::cli::ListArgs;
use crate::cli::McpArgs;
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

pub fn run(file: Option<PathBuf>, args: McpArgs) -> AppResult<i32> {
    if !args.http {
        if args.bind.is_some() || args.auth_token_file.is_some() {
            return Err(AppError::config(
                "--bind and --auth-token-file require --http",
                "Pass --http with those flags, or remove them to use stdio.",
            ));
        }
        return run_stdio(file);
    }
    run_http(file, args)
}

fn run_stdio(file: Option<PathBuf>) -> AppResult<i32> {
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

const MAX_BODY_BYTES: usize = 1024 * 1024;

fn run_http(file: Option<PathBuf>, args: McpArgs) -> AppResult<i32> {
    let bind_addr = args
        .bind
        .unwrap_or_else(|| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8787));
    let token_path = args.auth_token_file.or_else(env_auth_token_path);
    let token = match token_path.as_deref() {
        Some(path) => Some(load_auth_token(path)?),
        None => None,
    };
    if token.is_none() && !bind_addr.ip().is_loopback() {
        return Err(AppError::config(
            format!("refusing non-loopback HTTP bind {bind_addr} without an auth token"),
            "Bind a loopback address, or pass --auth-token-file PATH or set PAPERCUTS_AUTH_TOKEN_FILE.",
        ));
    }
    let server =
        tiny_http::Server::http(bind_addr).map_err(|error| bind_error(error, &bind_addr))?;
    let bound = server.server_addr().to_ip().unwrap_or(bind_addr);
    eprintln!("papercuts mcp http listening on http://{bound}/mcp");
    for request in server.incoming_requests() {
        handle_http_request(request, &file, token.as_deref());
    }
    Ok(0)
}

fn bind_error(error: Box<dyn std::error::Error + Send + Sync>, addr: &SocketAddr) -> AppError {
    let addr_string = addr.to_string();
    let path = Path::new(&addr_string);
    match error.downcast::<std::io::Error>() {
        Ok(io_error) => AppError::from_io(*io_error, path),
        Err(error) => AppError::from_io(std::io::Error::other(error.to_string()), path),
    }
}

fn env_auth_token_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PAPERCUTS_AUTH_TOKEN_FILE")
        && !path.is_empty()
    {
        Some(PathBuf::from(path))
    } else {
        None
    }
}

fn load_auth_token(path: &Path) -> AppResult<String> {
    let contents = std::fs::read_to_string(path).map_err(|error| AppError::from_io(error, path))?;
    let token = contents.lines().next().unwrap_or("").trim();
    if token.chars().count() < 16 {
        return Err(AppError::config(
            format!(
                "auth token in {} is shorter than 16 characters",
                path.display()
            ),
            "Put a token of at least 16 characters on the first line of the auth token file.",
        ));
    }
    Ok(token.to_owned())
}

fn handle_http_request(
    mut request: tiny_http::Request,
    file: &Option<PathBuf>,
    token: Option<&str>,
) {
    let is_mcp_path = request.url().split('?').next() == Some("/mcp");
    if !is_mcp_path {
        drain_body(&mut request);
        respond_plain(request, 404, "not found", None);
        return;
    }
    if *request.method() != tiny_http::Method::Post {
        drain_body(&mut request);
        respond_plain(request, 405, "method not allowed", None);
        return;
    }
    if let Some(expected) = token
        && !is_authorized(&request, expected)
    {
        drain_body(&mut request);
        respond_plain(
            request,
            401,
            "unauthorized",
            Some((b"WWW-Authenticate", &b"Bearer"[..])),
        );
        return;
    }
    if !has_json_content_type(&request) {
        drain_body(&mut request);
        respond_plain(request, 415, "unsupported media type", None);
        return;
    }
    let mut body = Vec::new();
    let read_result = request
        .as_reader()
        .take(MAX_BODY_BYTES as u64 + 1)
        .read_to_end(&mut body);
    if read_result.is_err() {
        respond_plain(request, 500, "internal server error", None);
        return;
    }
    if body.len() > MAX_BODY_BYTES {
        drain_body(&mut request);
        respond_plain(request, 413, "payload too large", None);
        return;
    }
    let parsed: Option<Value> = serde_json::from_slice(&body).ok();
    if let Some(value) = &parsed
        && value.is_object()
        && value.get("id").is_none()
    {
        let _ = request.respond(tiny_http::Response::empty(202));
        return;
    }
    let body_text = String::from_utf8_lossy(&body);
    match handle(&body_text, file) {
        Some(response) => {
            let payload = tiny_http::Response::from_string(response.to_string())
                .with_status_code(200)
                .with_header(static_header(b"Content-Type", b"application/json"));
            let _ = request.respond(payload);
        }
        None => {
            let _ = request.respond(tiny_http::Response::empty(202));
        }
    }
}

fn drain_body(request: &mut tiny_http::Request) {
    let mut buffer = [0u8; 8192];
    loop {
        match request.as_reader().read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

fn respond_plain(
    request: tiny_http::Request,
    status: u16,
    body: &str,
    extra_header: Option<(&[u8], &[u8])>,
) {
    let mut response = tiny_http::Response::from_string(body.to_owned()).with_status_code(status);
    if let Some((name, value)) = extra_header {
        response = response.with_header(static_header(name, value));
    }
    let _ = request.respond(response);
}

fn static_header(name: &[u8], value: &[u8]) -> tiny_http::Header {
    tiny_http::Header::from_bytes(name, value).unwrap()
}

fn is_authorized(request: &tiny_http::Request, expected: &str) -> bool {
    let Some(header) = request
        .headers()
        .iter()
        .find(|header| header.field.equiv("Authorization"))
    else {
        return false;
    };
    bearer_credential(header.value.as_str()).is_some_and(|token| tokens_equal(token, expected))
}

fn bearer_credential(value: &str) -> Option<&str> {
    let value = value.trim();
    let separator = value.find(|c: char| c.is_whitespace())?;
    let (scheme, token) = value.split_at(separator);
    if scheme.eq_ignore_ascii_case("Bearer") {
        Some(token.trim())
    } else {
        None
    }
}

fn tokens_equal(left: &str, right: &str) -> bool {
    let left_digest = Sha256::digest(left.as_bytes());
    let right_digest = Sha256::digest(right.as_bytes());
    let mut diff = 0u8;
    for index in 0..left_digest.len() {
        diff |= left_digest[index] ^ right_digest[index];
    }
    diff == 0
}

fn has_json_content_type(request: &tiny_http::Request) -> bool {
    request
        .headers()
        .iter()
        .find(|header| header.field.equiv("Content-Type"))
        .is_some_and(|header| {
            let media_type = header.value.as_str().split(';').next().unwrap_or("").trim();
            media_type.eq_ignore_ascii_case("application/json")
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bind_error_preserves_io_kind() {
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8787);
        let denied: Box<dyn std::error::Error + Send + Sync> = Box::new(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "denied",
        ));
        let mapped = bind_error(denied, &addr);
        assert_eq!(mapped.code, "permission_denied");
        assert_eq!(mapped.exit_code, 77);

        let plain: Box<dyn std::error::Error + Send + Sync> = "boom".into();
        let mapped = bind_error(plain, &addr);
        assert_eq!(mapped.code, "io_error");
        assert_eq!(mapped.exit_code, 74);
    }

    #[tear_pbt::test(runs = 200)]
    fn tokens_equal_holds_iff_tokens_identical() {
        use tear_pbt::prelude::*;

        let alphabet = ['a', 'b', '0', '1'];
        let token = r#gen::vec(r#gen::constant_from(alphabet), 0..=20)
            .map(|chars| chars.into_iter().collect::<String>());
        let pair = r#gen::tuple((
            token,
            r#gen::u32_range(0..=3),
            r#gen::u32_range(0..=20),
            r#gen::constant_from(alphabet),
        ))
        .map(|(a, kind, position, replacement)| {
            let different = |c: char| if c == 'a' { 'b' } else { 'a' };
            let b = match kind {
                0 => a.clone(),
                1 => {
                    let mut b = a.clone();
                    if b.is_empty() {
                        b.push(replacement);
                    } else {
                        let index = (position as usize) % b.len();
                        let original = b.chars().nth(index).unwrap();
                        let changed = if original == replacement {
                            different(replacement)
                        } else {
                            replacement
                        };
                        b.replace_range(index..index + 1, &changed.to_string());
                    }
                    b
                }
                2 => {
                    let mut b = a.clone();
                    while b.len() < 9 {
                        b.push('a');
                    }
                    let last = b.len() - 1;
                    let original = b.chars().nth(last).unwrap();
                    b.replace_range(last..last + 1, &different(original).to_string());
                    b
                }
                _ => {
                    let mut b = a.clone();
                    while b.len() < 8 {
                        b.push('a');
                    }
                    b.push(replacement);
                    b
                }
            };
            (a, b)
        });
        property(pair, |_cx, (a, b)| {
            prop_assert_eq!(tokens_equal(&a, &b), a == b, "a={a:?} b={b:?}");
        })
        .check();
    }

    #[tear_pbt::test(runs = 200)]
    fn authorization_accepted_iff_bearer_scheme_separator_and_exact_token() {
        use tear_pbt::prelude::*;

        let alphabet = ['a', 'b', '0', '1'];
        let expected_token = r#gen::vec(r#gen::constant_from(alphabet), 1..=8)
            .map(|chars| chars.into_iter().collect::<String>());
        let header_case = r#gen::tuple((
            expected_token,
            r#gen::constant_from(["Bearer", "bearer", "BEARER", "Basic", "Bear", ""]),
            r#gen::constant_from([" ", "  ", "\t", ""]),
            r#gen::u32_range(0..=6),
            r#gen::u32_range(0..=8),
        ))
        .map(|(expected, scheme, separator, kind, position)| {
            let credential = match kind {
                0 => expected.clone(),
                1 => "wrong-token".to_string(),
                2 => format!("{expected}x"),
                3 => expected.chars().take(expected.len() - 1).collect(),
                4 => format!("{expected} "),
                5 => String::new(),
                _ => {
                    let index = (position as usize) % expected.len();
                    let original = expected.chars().nth(index).unwrap();
                    let changed = if original == 'a' { 'b' } else { 'a' };
                    let mut credential = expected.clone();
                    credential.replace_range(index..index + 1, &changed.to_string());
                    credential
                }
            };
            let header = format!("{scheme}{separator}{credential}");
            let want = scheme.eq_ignore_ascii_case("Bearer")
                && !separator.is_empty()
                && credential.trim() == expected.as_str();
            (expected, header, want)
        });
        property(header_case, |_cx, (expected, header, want)| {
            let accepted =
                bearer_credential(&header).is_some_and(|token| tokens_equal(token, &expected));
            prop_assert_eq!(accepted, want, "expected={expected:?} header={header:?}");
        })
        .check();
    }

    #[tear_pbt::test(runs = 200)]
    fn load_auth_token_ok_iff_first_line_trimmed_at_least_16_chars() {
        use tear_pbt::prelude::*;

        let token_alphabet = ['a', 'b', '0', '1', '\u{e9}', '\u{fc}'];
        let token_pool = r#gen::vec(r#gen::constant_from(token_alphabet), 0..=20);
        let second_line_pool =
            r#gen::vec(r#gen::constant_from(['z', '9', '\u{e9}', '\u{fc}']), 0..=24);
        let file_case = r#gen::tuple((
            token_pool,
            r#gen::constant_from([0, 1, 8, 14, 15, 15, 16, 16, 17, 17, 20]),
            r#gen::constant_from(["", " ", "  ", "\t", " \t "]),
            r#gen::constant_from(["", " ", "  ", "\t"]),
            r#gen::u32_range(0..=3),
            second_line_pool,
            r#gen::u32_range(0..=9),
        ))
        .map(
            |(pool, length, leading, trailing, ending, second, invalid)| {
                let token: String = pool.iter().take(length).collect();
                let second_line: String = second.into_iter().collect();
                let mut content = format!("{leading}{token}{trailing}").into_bytes();
                match ending {
                    0 => {
                        content.push(b'\n');
                        content.extend(second_line.as_bytes());
                    }
                    1 => {
                        content.extend(b"\r\n");
                        content.extend(second_line.as_bytes());
                    }
                    2 => {}
                    _ => content.push(b'\n'),
                }
                match invalid {
                    1 => content.extend([0xFF, 0xFE]),
                    2 => content.insert(0, 0xFF),
                    _ => {}
                }
                let trimmed_first = std::str::from_utf8(&content)
                    .ok()
                    .map(|text| text.lines().next().unwrap_or("").trim().to_owned());
                let expected_ok = trimmed_first
                    .clone()
                    .filter(|trimmed| trimmed.chars().count() >= 16);
                let leak_token = trimmed_first.filter(|trimmed| trimmed.chars().count() >= 8);
                (content, expected_ok, leak_token)
            },
        );
        property(file_case, |_cx, (content, expected_ok, leak_token)| {
            let temp = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(temp.path(), &content).unwrap();
            let result = load_auth_token(temp.path());
            let actual_ok = result.as_ref().ok().cloned();
            prop_assert_eq!(
                actual_ok.as_ref(),
                expected_ok.as_ref(),
                "content={content:?}"
            );
            if let Err(error) = &result
                && let Some(leak) = &leak_token
            {
                let rendered = format!("{} {} {:?}", error.message, error.details, error);
                prop_assert!(
                    !rendered.contains(leak.as_str()),
                    "trimmed token leaked into error rendering for content={content:?}: {rendered:?}"
                );
            }
        })
        .check();
    }
}
