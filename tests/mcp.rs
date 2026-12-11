use std::io::Write;
use std::process::Command;
use std::process::Stdio;

use serde_json::Value;
use serde_json::json;
use tempfile::TempDir;

fn run_server(temp: &TempDir, requests: &[Value]) -> Vec<Value> {
    let binary = assert_cmd::cargo::cargo_bin("papercuts");
    let mut child = Command::new(binary)
        .arg("mcp")
        .current_dir(temp.path())
        .env("PAPERCUTS_DATA_DIR", temp.path().join("data"))
        .env("PAPERCUTS_NOW", "2026-07-09T18:30:00.123456Z")
        .env_remove("PAPERCUTS_FILE")
        .env_remove("XDG_DATA_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = Vec::new();
    for request in requests {
        input.extend_from_slice(serde_json::to_string(request).unwrap().as_bytes());
        input.push(b'\n');
    }
    child.stdin.take().unwrap().write_all(&input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "server exit {:?}", output.status);
    assert!(
        output.stderr.is_empty(),
        "stderr must stay empty in MCP mode"
    );
    output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).unwrap())
        .collect()
}

fn by_id(responses: &[Value], id: i64) -> Value {
    responses
        .iter()
        .find(|response| response["id"] == json!(id))
        .unwrap_or_else(|| panic!("no response for id {id}"))
        .clone()
}

#[test]
fn mcp_stdio_full_tool_surface() {
    let temp = TempDir::new().unwrap();
    let requests = vec![
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"0"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"papercuts_add","arguments":{"text":"mcp cut","agent":"tester","severity":"major","tags":["mcp"]}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"papercuts_list","arguments":{"format":"table"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"papercuts_schema","arguments":{"target":"record"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"resources/list"}),
        json!({"jsonrpc":"2.0","id":7,"method":"resources/read","params":{"uri":"papercuts://log"}}),
        json!({"jsonrpc":"2.0","id":8,"method":"ping"}),
        json!({"jsonrpc":"2.0","id":9,"method":"bogus/method"}),
        json!({"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"nope","arguments":{}}}),
        json!({"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"papercuts_add","arguments":{"text":42}}}),
    ];
    let responses = run_server(&temp, &requests);
    // notifications/initialized gets no response.
    assert_eq!(responses.len(), requests.len() - 1);

    let init = by_id(&responses, 1);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], "papercuts");

    let tools_response = by_id(&responses, 2);
    let tools = tools_response["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools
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
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["text"]));

    let added = by_id(&responses, 3);
    assert_eq!(added["result"]["isError"], false);
    let record = &added["result"]["structuredContent"]["record"];
    assert_eq!(record["text"], "mcp cut");
    assert_eq!(added["result"]["structuredContent"]["changed"], true);
    let cut_id = record["id"].as_str().unwrap().to_string();
    let envelope: Value =
        serde_json::from_str(added["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(envelope["ok"], true);
    assert_eq!(
        envelope["meta"]["file"],
        temp.path().join("data/log.jsonl").to_str().unwrap()
    );

    let table = by_id(&responses, 4);
    let table_text = table["result"]["content"][0]["text"].as_str().unwrap();
    assert!(
        table_text.contains("ID"),
        "table header missing: {table_text}"
    );
    assert!(
        table_text.contains("mcp cut"),
        "table row missing: {table_text}"
    );

    let schema = by_id(&responses, 5);
    assert!(schema["result"]["structuredContent"]["records"]["cut"].is_object());

    let resources_response = by_id(&responses, 6);
    let resources = resources_response["result"]["resources"]
        .as_array()
        .unwrap();
    let uris: Vec<&str> = resources
        .iter()
        .map(|resource| resource["uri"].as_str().unwrap())
        .collect();
    assert_eq!(uris, ["papercuts://schema", "papercuts://log"]);

    let log = by_id(&responses, 7);
    let log_text = log["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(
        log_text.contains(&cut_id),
        "log resource missing the cut: {log_text}"
    );

    assert_eq!(by_id(&responses, 8)["result"], json!({}));
    assert_eq!(by_id(&responses, 9)["error"]["code"], -32601);
    assert_eq!(by_id(&responses, 10)["error"]["code"], -32602);
    assert_eq!(by_id(&responses, 11)["error"]["code"], -32602);

    // Second session against the same store: resolve + doctor + bad JSON line.
    let requests2 = vec![
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"papercuts_resolve","arguments":{"ids":[cut_id],"note":"fixed","agent":"tester"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"papercuts_doctor","arguments":{}}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"papercuts_list","arguments":{"status":"all"}}}),
    ];
    let responses2 = run_server(&temp, &requests2);
    let resolved = by_id(&responses2, 1);
    assert_eq!(
        resolved["result"]["structuredContent"]["record"]["status"],
        "resolved"
    );
    assert_eq!(
        resolved["result"]["structuredContent"]["record"]["resolution"]["note"],
        "fixed"
    );
    let doctor = by_id(&responses2, 2);
    assert_eq!(doctor["result"]["structuredContent"]["healthy"], true);
    let listed = by_id(&responses2, 3);
    assert_eq!(listed["result"]["structuredContent"]["count"], 1);
    assert_eq!(
        listed["result"]["structuredContent"]["items"][0]["status"],
        "resolved"
    );

    assert!(temp.path().join("data/log.jsonl").exists());
    assert!(!temp.path().join(".papercuts.jsonl").exists());
}

#[test]
fn mcp_malformed_line_is_a_parse_error_not_a_crash() {
    let temp = TempDir::new().unwrap();
    let binary = assert_cmd::cargo::cargo_bin("papercuts");
    let mut child = Command::new(binary)
        .arg("mcp")
        .env("PAPERCUTS_DATA_DIR", temp.path().join("data"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"not json\n{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let responses: Vec<Value> = output
        .stdout
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_slice(line).unwrap())
        .collect();
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[0]["error"]["code"], -32700);
    assert_eq!(responses[0]["id"], Value::Null);
    assert_eq!(responses[1]["id"], 7);
}

#[tear_pbt::test(runs = 60)]
fn mcp_generated_sequences_answer_exactly_the_request_ids() {
    use tear_pbt::prelude::*;
    let codes = r#gen::vec(r#gen::u8_range(0..=4), 0..=8);
    property(codes, |_cx, codes| {
        let mut requests: Vec<Value> = Vec::new();
        let mut expected_ids: Vec<i64> = Vec::new();
        for (index, code) in codes.iter().enumerate() {
            let id = (index + 1) as i64;
            match code {
                0 => {
                    requests.push(
                        json!({"jsonrpc":"2.0","id":id,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
                    );
                    expected_ids.push(id);
                }
                1 => {
                    requests.push(json!({"jsonrpc":"2.0","id":id,"method":"tools/list"}));
                    expected_ids.push(id);
                }
                2 => {
                    requests.push(json!({"jsonrpc":"2.0","id":id,"method":"ping"}));
                    expected_ids.push(id);
                }
                3 => {
                    requests.push(json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"papercuts_list","arguments":{}}}));
                    expected_ids.push(id);
                }
                _ => {
                    requests.push(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
                }
            }
        }
        let temp = TempDir::new().unwrap();
        let responses = run_server(&temp, &requests);
        prop_assert_eq!(
            responses.len(),
            expected_ids.len(),
            "codes {codes:?} produced {} responses, want {}",
            responses.len(),
            expected_ids.len()
        );
        let mut got_ids: Vec<i64> = responses
            .iter()
            .map(|response| response["id"].as_i64().unwrap())
            .collect();
        got_ids.sort();
        let mut want_ids = expected_ids.clone();
        want_ids.sort();
        prop_assert_eq!(got_ids, want_ids, "codes {codes:?}");
        for response in &responses {
            prop_assert_eq!(
                response["jsonrpc"],
                json!("2.0"),
                "response for codes {codes:?}"
            );
        }
    })
    .check();
}
