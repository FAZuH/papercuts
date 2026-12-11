use std::io::BufRead;
use std::io::BufReader;
use std::io::Read;
use std::io::Write;
use std::net::SocketAddr;
use std::net::TcpStream;
use std::process::Child;
use std::process::Command;
use std::process::Output;
use std::process::Stdio;
use std::time::Duration;
use std::time::Instant;

use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;

const TOKEN: &str = "test-token-that-is-long-enough";

struct ServerGuard {
    child: Option<Child>,
    addr: SocketAddr,
    temp: TempDir,
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn spawn_http_server(
    temp: TempDir,
    extra_args: &[String],
    env_token_file: Option<&std::ffi::OsStr>,
) -> ServerGuard {
    let mut command = Command::new(assert_cmd::cargo::cargo_bin("papercuts"));
    command
        .arg("mcp")
        .arg("--http")
        .arg("--bind")
        .arg("127.0.0.1:0")
        .args(extra_args)
        .current_dir(temp.path())
        .env("PAPERCUTS_DATA_DIR", temp.path().join("data"))
        .env("PAPERCUTS_NOW", "2026-07-09T18:30:00.123456Z")
        .env_remove("PAPERCUTS_FILE")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PAPERCUTS_AUTH_TOKEN_FILE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    if let Some(path) = env_token_file {
        command.env("PAPERCUTS_AUTH_TOKEN_FILE", path);
    }
    let mut child = command.spawn().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(&mut stderr);
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) > 0 {
            let _ = sender.send(line);
        }
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
    });
    let line = match receiver.recv_timeout(Duration::from_secs(5)) {
        Ok(line) => line,
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            panic!("server did not print its bound address: {error}");
        }
    };
    let addr = parse_bound_addr(&line).unwrap_or_else(|| {
        let _ = child.kill();
        let _ = child.wait();
        panic!("bad bound address line: {line:?}");
    });
    match child.try_wait() {
        Ok(None) => {}
        other => panic!("server exited during startup: {other:?}"),
    }
    ServerGuard {
        child: Some(child),
        addr,
        temp,
    }
}

fn parse_bound_addr(line: &str) -> Option<SocketAddr> {
    let rest = line.split("http://").nth(1)?;
    rest.trim().trim_end_matches("/mcp").trim().parse().ok()
}

fn write_token_file(temp: &TempDir, contents: &str) -> std::path::PathBuf {
    let path = temp.path().join("token.txt");
    std::fs::write(&path, contents).unwrap();
    path
}

struct HttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl HttpResponse {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

fn write_http_request(
    stream: &mut TcpStream,
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, String)],
    body: &[u8],
    close: bool,
) {
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\n");
    if close {
        request.push_str("Connection: close\r\n");
    }
    request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    stream.write_all(body).unwrap();
}

fn read_http_response(reader: &mut BufReader<TcpStream>, method: &str) -> HttpResponse {
    let mut status_line = String::new();
    reader.read_line(&mut status_line).unwrap();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .unwrap_or_else(|| panic!("bad status line: {status_line:?}"))
        .parse()
        .unwrap();
    let mut resp_headers = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        resp_headers.push((name.trim().to_string(), value.trim().to_string()));
    }
    let content_length: usize = if method == "HEAD" {
        0
    } else {
        resp_headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
            .and_then(|(_, value)| value.parse().ok())
            .unwrap_or(0)
    };
    let mut resp_body = vec![0u8; content_length];
    reader.read_exact(&mut resp_body).unwrap();
    HttpResponse {
        status,
        headers: resp_headers,
        body: resp_body,
    }
}

fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, String)],
    body: &[u8],
) -> HttpResponse {
    let stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut writer = stream.try_clone().unwrap();
    write_http_request(&mut writer, addr, method, path, headers, body, true);
    let mut reader = BufReader::new(stream);
    read_http_response(&mut reader, method)
}

struct KeepAliveConn {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
    addr: SocketAddr,
}

impl KeepAliveConn {
    fn new(addr: SocketAddr) -> Self {
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let writer = stream.try_clone().unwrap();
        Self {
            reader: BufReader::new(stream),
            writer,
            addr,
        }
    }

    fn request(
        &mut self,
        method: &str,
        path: &str,
        headers: &[(&str, String)],
        body: &[u8],
    ) -> HttpResponse {
        write_http_request(
            &mut self.writer,
            self.addr,
            method,
            path,
            headers,
            body,
            false,
        );
        read_http_response(&mut self.reader, method)
    }

    fn request_chunked(
        &mut self,
        path: &str,
        headers: &[(&str, String)],
        chunks: &[&[u8]],
    ) -> HttpResponse {
        let mut request = format!(
            "POST {path} HTTP/1.1\r\nHost: {}\r\nTransfer-Encoding: chunked\r\n",
            self.addr
        );
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str("\r\n");
        self.writer.write_all(request.as_bytes()).unwrap();
        for chunk in chunks {
            self.writer
                .write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
                .unwrap();
            self.writer.write_all(chunk).unwrap();
            self.writer.write_all(b"\r\n").unwrap();
        }
        self.writer.write_all(b"0\r\n\r\n").unwrap();
        read_http_response(&mut self.reader, "POST")
    }
}
fn post_json(addr: SocketAddr, path: &str, body: &Value, auth: Option<&str>) -> HttpResponse {
    post_raw(
        addr,
        path,
        "application/json",
        serde_json::to_string(body).unwrap().as_bytes(),
        auth,
    )
}

fn post_raw(
    addr: SocketAddr,
    path: &str,
    content_type: &str,
    body: &[u8],
    auth: Option<&str>,
) -> HttpResponse {
    let mut headers = vec![("Content-Type", content_type.to_string())];
    let auth_value;
    if let Some(auth) = auth {
        auth_value = auth.to_string();
        headers.push(("Authorization", auth_value));
    }
    http_request(addr, "POST", path, &headers, body)
}

fn store_path(server: &ServerGuard) -> std::path::PathBuf {
    server.temp.path().join("data/log.jsonl")
}

fn run_expecting_exit(
    temp: &TempDir,
    args: &[&str],
    env_token_file: Option<&std::path::Path>,
) -> Output {
    let mut command = Command::new(assert_cmd::cargo::cargo_bin("papercuts"));
    command
        .args(args)
        .current_dir(temp.path())
        .env("PAPERCUTS_DATA_DIR", temp.path().join("data"))
        .env("PAPERCUTS_NOW", "2026-07-09T18:30:00.123456Z")
        .env_remove("PAPERCUTS_FILE")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PAPERCUTS_AUTH_TOKEN_FILE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(path) = env_token_file {
        command.env("PAPERCUTS_AUTH_TOKEN_FILE", path);
    }
    let mut child = command.spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("process did not exit in time for args {args:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    child.wait_with_output().unwrap()
}

#[test]
fn http_initialize_and_tools_list_succeed_without_token() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);

    let init = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}),
        None,
    );
    assert_eq!(init.status, 200);
    assert_eq!(init.header("content-type"), Some("application/json"));
    assert_eq!(init.json()["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init.json()["result"]["serverInfo"]["name"], "papercuts");

    let tools = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        None,
    );
    assert_eq!(tools.status, 200);
    let tools_body = tools.json();
    let names: Vec<&str> = tools_body["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "papercuts_add",
            "papercuts_list",
            "papercuts_resolve",
            "papercuts_doctor",
            "papercuts_schema"
        ]
    );
}

#[test]
fn http_add_then_list_round_trip_over_post_mcp() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);

    let added = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"papercuts_add","arguments":{"text":"http round trip cut","agent":"tester","severity":"major","tags":["http"]}}}),
        None,
    );
    assert_eq!(added.status, 200);
    assert_eq!(added.json()["result"]["isError"], false);
    let record = added.json()["result"]["structuredContent"]["record"].clone();
    assert_eq!(record["text"], "http round trip cut");

    let listed = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"papercuts_list","arguments":{}}}),
        None,
    );
    assert_eq!(listed.status, 200);
    let data = listed.json()["result"]["structuredContent"].clone();
    assert_eq!(data["count"], 1);
    assert_eq!(data["items"][0]["id"], record["id"]);
    assert_eq!(data["items"][0]["text"], "http round trip cut");
    assert!(store_path(&server).exists());
}

#[test]
fn http_notification_without_id_returns_202_empty_and_leaves_store_absent() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);

    let response = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        None,
    );

    assert_eq!(response.status, 202);
    assert!(response.body.is_empty());
    assert!(!store_path(&server).exists());
}

#[test]
fn http_get_mcp_returns_405() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);

    let response = http_request(server.addr, "GET", "/mcp", &[], b"");

    assert_eq!(response.status, 405);
}

#[test]
fn http_post_to_wrong_path_returns_404() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);

    let response = post_json(
        server.addr,
        "/not-mcp",
        &json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
        None,
    );

    assert_eq!(response.status, 404);
}

#[test]
fn http_wrong_content_type_returns_415() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);

    let response = post_raw(
        server.addr,
        "/mcp",
        "text/plain",
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}",
        None,
    );

    assert_eq!(response.status, 415);
}

#[test]
fn http_content_type_with_parameters_is_accepted() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);

    let response = http_request(
        server.addr,
        "POST",
        "/mcp",
        &[(
            "content-type",
            "Application/JSON; charset=utf-8".to_string(),
        )],
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}",
    );

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["id"], 1);
}

#[test]
fn http_oversized_body_returns_413() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);
    let ping = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}";
    let mut exact = ping.to_vec();
    exact.resize(1024 * 1024, b' ');
    let exact_response = post_raw(server.addr, "/mcp", "application/json", &exact, None);
    assert_eq!(exact_response.status, 200);

    let body = vec![b'a'; 1024 * 1024 + 8192];
    let response = post_raw(server.addr, "/mcp", "application/json", &body, None);

    assert_eq!(response.status, 413);

    let recovered = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":2,"method":"ping"}),
        None,
    );
    assert_eq!(recovered.status, 200);
    assert_eq!(recovered.json()["id"], 2);
}

#[test]
fn http_unparseable_and_non_object_bodies_delegate_to_handle_with_200() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);

    let unparseable = post_raw(server.addr, "/mcp", "application/json", b"not json", None);
    assert_eq!(unparseable.status, 200);
    assert_eq!(unparseable.json()["error"]["code"], -32700);

    let non_object = post_raw(server.addr, "/mcp", "application/json", b"[1,2,3]", None);
    assert_eq!(non_object.status, 200);
    assert_eq!(non_object.json()["error"]["code"], -32600);
}

#[test]
fn http_missing_and_wrong_token_return_401_and_leave_store_unchanged() {
    let temp = TempDir::new().unwrap();
    let token_path = write_token_file(&temp, &format!("  {TOKEN}  \nsecond line ignored\n"));
    let server = spawn_http_server(
        temp,
        &[
            "--auth-token-file".to_string(),
            token_path.to_string_lossy().into_owned(),
        ],
        None,
    );
    let add_body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"papercuts_add","arguments":{"text":"authorized cut","agent":"tester"}}});

    let authorized = post_json(
        server.addr,
        "/mcp",
        &add_body,
        Some(&format!("Bearer {TOKEN}")),
    );
    assert_eq!(authorized.status, 200);
    let before = std::fs::read(store_path(&server)).unwrap();
    assert!(!before.is_empty());

    let missing = post_json(server.addr, "/mcp", &add_body, None);
    assert_eq!(missing.status, 401);
    assert_eq!(missing.header("www-authenticate"), Some("Bearer"));
    assert_eq!(missing.body, b"unauthorized");

    let wrong = post_json(
        server.addr,
        "/mcp",
        &add_body,
        Some("Bearer wrong-token-that-is-long-enough"),
    );
    assert_eq!(wrong.status, 401);
    assert_eq!(wrong.header("www-authenticate"), Some("Bearer"));
    assert_eq!(wrong.body, b"unauthorized");

    assert_eq!(std::fs::read(store_path(&server)).unwrap(), before);
}

#[test]
fn http_bearer_scheme_is_case_insensitive() {
    let temp = TempDir::new().unwrap();
    let token_path = write_token_file(&temp, &format!("{TOKEN}\n"));
    let server = spawn_http_server(
        temp,
        &[
            "--auth-token-file".to_string(),
            token_path.to_string_lossy().into_owned(),
        ],
        None,
    );

    let response = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
        Some(&format!("bearer {TOKEN}")),
    );

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["id"], 1);
}

#[test]
fn http_token_from_env_var_is_enforced() {
    let temp = TempDir::new().unwrap();
    let token_path = write_token_file(&temp, &format!("{TOKEN}\n"));
    let server = spawn_http_server(temp, &[], Some(token_path.as_os_str()));

    let unauthenticated = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
        None,
    );
    assert_eq!(unauthenticated.status, 401);

    let authenticated = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
        Some(&format!("Bearer {TOKEN}")),
    );
    assert_eq!(authenticated.status, 200);
}

#[test]
fn http_nonloopback_bind_without_token_fails_startup_before_listening() {
    let temp = TempDir::new().unwrap();

    let output = run_expecting_exit(&temp, &["mcp", "--http", "--bind", "0.0.0.0:0"], None);

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(78));
    assert!(String::from_utf8_lossy(&output.stderr).contains("loopback"));
}

#[test]
fn http_missing_token_file_fails_startup() {
    let temp = TempDir::new().unwrap();
    let missing = temp.path().join("no-such-token.txt");
    let missing_string = missing.to_string_lossy().into_owned();

    let output = run_expecting_exit(
        &temp,
        &[
            "mcp",
            "--http",
            "--bind",
            "127.0.0.1:0",
            "--auth-token-file",
            &missing_string,
        ],
        None,
    );

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(74));
}

#[test]
fn http_short_token_file_fails_startup_without_leaking_token() {
    let temp = TempDir::new().unwrap();
    let token_path = write_token_file(&temp, "abc123xyz\n");
    let token_string = token_path.to_string_lossy().into_owned();

    let output = run_expecting_exit(
        &temp,
        &[
            "mcp",
            "--http",
            "--bind",
            "127.0.0.1:0",
            "--auth-token-file",
            &token_string,
        ],
        None,
    );

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(78));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("abc123xyz"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains("abc123xyz"));
}

#[test]
fn http_bind_and_auth_token_flags_without_http_fail_startup() {
    let temp = TempDir::new().unwrap();
    let token_path = write_token_file(&temp, &format!("{TOKEN}\n"));
    let token_string = token_path.to_string_lossy().into_owned();

    let bind_output = run_expecting_exit(&temp, &["mcp", "--bind", "127.0.0.1:8787"], None);
    assert!(!bind_output.status.success());
    assert_eq!(bind_output.status.code(), Some(78));

    let token_output =
        run_expecting_exit(&temp, &["mcp", "--auth-token-file", &token_string], None);
    assert!(!token_output.status.success());
    assert_eq!(token_output.status.code(), Some(78));
}

#[test]
fn stdio_mcp_ignores_auth_token_env_without_http() {
    let temp = TempDir::new().unwrap();
    let missing = temp.path().join("no-such-token.txt");

    let output = run_expecting_exit(&temp, &["mcp"], Some(&missing));

    assert!(output.status.success(), "stderr: {output:?}");
    assert!(output.stdout.is_empty());
}

#[test]
fn http_check_order_path_then_method_then_auth_then_content_type() {
    let temp = TempDir::new().unwrap();
    let token_path = write_token_file(&temp, &format!("{TOKEN}\n"));
    let server = spawn_http_server(
        temp,
        &[
            "--auth-token-file".to_string(),
            token_path.to_string_lossy().into_owned(),
        ],
        None,
    );

    let wrong_path = http_request(server.addr, "GET", "/not-mcp", &[], b"");
    assert_eq!(wrong_path.status, 404);

    let wrong_method = http_request(server.addr, "GET", "/mcp", &[], b"");
    assert_eq!(wrong_method.status, 405);

    let unauthenticated = post_raw(server.addr, "/mcp", "text/plain", b"{}", None);
    assert_eq!(unauthenticated.status, 401);

    let wrong_content_type = post_raw(
        server.addr,
        "/mcp",
        "text/plain",
        b"{}",
        Some(&format!("Bearer {TOKEN}")),
    );
    assert_eq!(wrong_content_type.status, 415);
}

#[test]
fn http_empty_auth_token_env_is_ignored() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], Some(std::ffi::OsStr::new("")));

    let response = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
        None,
    );

    assert_eq!(response.status, 200);
}

#[test]
fn http_token_flag_takes_precedence_over_env() {
    let temp = TempDir::new().unwrap();
    let flag_token_path = temp.path().join("flag-token.txt");
    std::fs::write(&flag_token_path, "flag-token-that-is-long-enough\n").unwrap();
    let env_token_path = write_token_file(&temp, "env-token-that-is-long-enough\n");
    let server = spawn_http_server(
        temp,
        &[
            "--auth-token-file".to_string(),
            flag_token_path.to_string_lossy().into_owned(),
        ],
        Some(env_token_path.as_os_str()),
    );

    let env_token = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
        Some("Bearer env-token-that-is-long-enough"),
    );
    assert_eq!(env_token.status, 401);

    let flag_token = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
        Some("Bearer flag-token-that-is-long-enough"),
    );
    assert_eq!(flag_token.status, 200);
}

#[test]
fn http_authorization_header_name_is_case_insensitive() {
    let temp = TempDir::new().unwrap();
    let token_path = write_token_file(&temp, &format!("{TOKEN}\n"));
    let server = spawn_http_server(
        temp,
        &[
            "--auth-token-file".to_string(),
            token_path.to_string_lossy().into_owned(),
        ],
        None,
    );

    let response = http_request(
        server.addr,
        "POST",
        "/mcp",
        &[
            ("content-type", "application/json".to_string()),
            ("authorization", format!("Bearer {TOKEN}")),
        ],
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}",
    );

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["id"], 1);
}

#[test]
fn http_no_id_tools_call_returns_202_and_leaves_store_absent() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);

    let response = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","method":"tools/call","params":{"name":"papercuts_add","arguments":{"text":"no id cut","agent":"tester"}}}),
        None,
    );

    assert_eq!(response.status, 202);
    assert!(response.body.is_empty());
    assert!(!store_path(&server).exists());
}

#[test]
fn http_head_mcp_returns_405() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);

    let response = http_request(server.addr, "HEAD", "/mcp", &[], b"");

    assert_eq!(response.status, 405);
    assert!(response.body.is_empty());
}

#[test]
fn http_keep_alive_two_requests_on_one_connection() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);
    let mut conn = KeepAliveConn::new(server.addr);

    let first = conn.request(
        "POST",
        "/mcp",
        &[("Content-Type", "application/json".to_string())],
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}",
    );
    assert_eq!(first.status, 200);
    assert_eq!(first.json()["id"], 1);

    let second = conn.request(
        "POST",
        "/mcp",
        &[("Content-Type", "application/json".to_string())],
        b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}",
    );
    assert_eq!(second.status, 200);
    assert_eq!(second.json()["id"], 2);
}

#[test]
fn http_keep_alive_after_chunked_early_error() {
    let server = spawn_http_server(TempDir::new().unwrap(), &[], None);
    let mut conn = KeepAliveConn::new(server.addr);

    let rejected = conn.request_chunked(
        "/mcp",
        &[("Content-Type", "text/plain".to_string())],
        &[b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}"],
    );
    assert_eq!(rejected.status, 415);

    let recovered = conn.request(
        "POST",
        "/mcp",
        &[("Content-Type", "application/json".to_string())],
        b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}",
    );
    assert_eq!(recovered.status, 200);
    assert_eq!(recovered.json()["id"], 2);
}

#[test]
fn http_oversized_body_on_401_path_completes_and_server_recovers() {
    let temp = TempDir::new().unwrap();
    let token_path = write_token_file(&temp, &format!("{TOKEN}\n"));
    let server = spawn_http_server(
        temp,
        &[
            "--auth-token-file".to_string(),
            token_path.to_string_lossy().into_owned(),
        ],
        None,
    );
    let body = vec![b'a'; 1024 * 1024 + 8192];

    let rejected = post_raw(server.addr, "/mcp", "application/json", &body, None);
    assert_eq!(rejected.status, 401);

    let recovered = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":2,"method":"ping"}),
        Some(&format!("Bearer {TOKEN}")),
    );
    assert_eq!(recovered.status, 200);
    assert_eq!(recovered.json()["id"], 2);
    assert!(!store_path(&server).exists());
}

#[test]
fn http_exactly_16_char_token_is_accepted() {
    let temp = TempDir::new().unwrap();
    let token_path = write_token_file(&temp, "0123456789abcdef\n");
    let server = spawn_http_server(
        temp,
        &[
            "--auth-token-file".to_string(),
            token_path.to_string_lossy().into_owned(),
        ],
        None,
    );

    let response = post_json(
        server.addr,
        "/mcp",
        &json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
        Some("Bearer 0123456789abcdef"),
    );

    assert_eq!(response.status, 200);
    assert_eq!(response.json()["id"], 1);
}

#[test]
fn http_token_file_directory_fails_startup() {
    let temp = TempDir::new().unwrap();
    let dir_string = temp.path().to_string_lossy().into_owned();

    let output = run_expecting_exit(
        &temp,
        &[
            "mcp",
            "--http",
            "--bind",
            "127.0.0.1:0",
            "--auth-token-file",
            &dir_string,
        ],
        None,
    );

    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(74));
}
