#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Output;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::{Value, json};

fn session_instance() -> Value {
    json!({
        "name": "dev",
        "url": "https://dev.service-now.com",
        "g_ck": "secret-token",
        "scope": "global"
    })
}

fn fake_broker_response(request: &Value) -> Value {
    match request["kind"].as_str().unwrap() {
        "ping" | "send_banner" => json!({ "ok": true }),
        "wait_session" => json!({
            "ok": true,
            "instance": session_instance()
        }),
        "send_action" => {
            let payload = &request["payload"];
            let action = payload["action"].as_str().unwrap();
            let request_id = payload["agentRequestId"].as_str().unwrap();
            let message = match action {
                "agentQueryRecords" => json!({
                    "action": "agentQueryRecordsResponse",
                    "agentRequestId": request_id,
                    "success": true,
                    "tableName": payload["tableName"],
                    "count": 1,
                    "records": [
                        {"sys_id": "abc123", "number": "INC0010001"}
                    ]
                }),
                "requestTableStructure" => json!({
                    "action": "requestTableStructureResponse",
                    "agentRequestId": request_id,
                    "success": true,
                    "columns": ["sys_id", "number"]
                }),
                "takeScreenshot" => json!({
                    "action": "takeScreenshotResponse",
                    "agentRequestId": request_id,
                    "success": true,
                    "imageData": "iVBORw0KGgo=",
                    "fileName": "helper.png",
                    "url": "https://dev.service-now.com/nav_to.do",
                    "tabTitle": "ServiceNow"
                }),
                other => json!({
                    "action": format!("{other}Response"),
                    "agentRequestId": request_id,
                    "success": true
                }),
            };
            json!({ "ok": true, "message": message })
        }
        other => panic!("unexpected broker request kind: {other}"),
    }
}

fn run_snu_with_fake_broker(args: &[&str]) -> (Output, Vec<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    let server = thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            let response = fake_broker_response(&request);
            let is_send_action = request["kind"] == "send_action";
            tx.send(request).unwrap();
            writeln!(stream, "{response}").unwrap();
            if is_send_action {
                break;
            }
        }
    });

    let config_dir = tempfile::tempdir().unwrap();
    let output = cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_SNU_BROKER_ADDR", addr.to_string())
        // Never touch the real ~/.servicenow, even if a broker were started.
        .env("SNOW_CLI_CONFIG", config_dir.path().join("config.toml"))
        .args(args)
        .output()
        .unwrap();
    server.join().unwrap();
    let requests = rx.try_iter().collect();
    (output, requests)
}

fn successful_json(output: Output) -> Value {
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn send_action_payload(requests: &[Value]) -> Value {
    requests
        .iter()
        .find(|request| request["kind"] == "send_action")
        .unwrap()["payload"]
        .clone()
}

fn assert_request_id_prefix(payload: &Value, prefix: &str) {
    let request_id = payload["agentRequestId"].as_str().unwrap();
    assert!(
        request_id.starts_with(&format!("snow_{prefix}_")),
        "agentRequestId {request_id:?} did not preserve prefix {prefix:?}"
    );
}

fn payload_without_request_id(mut payload: Value) -> Value {
    payload.as_object_mut().unwrap().remove("agentRequestId");
    payload
}

#[test]
fn snu_query_preserves_wire_payload_and_normalized_output() {
    let (output, requests) = run_snu_with_fake_broker(&[
        "snu",
        "query",
        "incident",
        "--query",
        "active=true",
        "--fields",
        "sys_id,number",
        "--limit",
        "3",
        "--order-by",
        "ORDERBYnumber",
        "--timeout-secs",
        "9",
    ]);
    let stdout = successful_json(output);
    assert_eq!(
        stdout,
        json!({
            "table": "incident",
            "count": 1,
            "records": [
                {"sys_id": "abc123", "number": "INC0010001"}
            ]
        })
    );

    let payload = send_action_payload(&requests);
    assert_request_id_prefix(&payload, "query");
    assert_eq!(
        payload_without_request_id(payload),
        json!({
            "action": "agentQueryRecords",
            "tableName": "incident",
            "queryString": "sysparm_fields=sys_id%2Cnumber&sysparm_limit=3&sysparm_query=active%3Dtrue%5EORDERBYnumber",
            "instance": session_instance(),
            "appName": "snow-cli"
        })
    );
}

#[test]
fn snu_schema_preserves_wire_payload_and_redacts_request_id_from_output() {
    let (output, requests) =
        run_snu_with_fake_broker(&["snu", "schema", "cmdb_ci", "--timeout-secs", "9"]);
    let stdout = successful_json(output);
    assert_eq!(stdout["action"], "requestTableStructureResponse");
    assert_eq!(stdout["success"], true);
    assert_eq!(stdout["columns"], json!(["sys_id", "number"]));
    assert!(stdout.get("agentRequestId").is_none());

    let payload = send_action_payload(&requests);
    assert_request_id_prefix(&payload, "schema");
    assert_eq!(
        payload_without_request_id(payload),
        json!({
            "action": "requestTableStructure",
            "tableName": "cmdb_ci",
            "instance": session_instance(),
            "appName": "snow-cli"
        })
    );
}

#[test]
fn snu_no_token_actions_preserve_banners_payloads_and_outputs() {
    let (slash_output, slash_requests) = run_snu_with_fake_broker(&[
        "snu",
        "slash",
        "/token",
        "--url",
        "https://dev.service-now.com/*",
        "--no-auto-run",
        "--timeout-secs",
        "9",
    ]);
    let slash_stdout = successful_json(slash_output);
    assert_eq!(slash_stdout["action"], "runSlashCommandResponse");
    assert!(slash_stdout.get("agentRequestId").is_none());
    assert_eq!(
        slash_requests
            .iter()
            .find(|request| request["kind"] == "send_banner")
            .unwrap()["message"],
        "snow-cli SN-Utils bridge connected. This command does not require /token."
    );
    let slash_payload = send_action_payload(&slash_requests);
    assert_request_id_prefix(&slash_payload, "slash");
    assert_eq!(
        payload_without_request_id(slash_payload),
        json!({
            "action": "runSlashCommand",
            "command": "/token",
            "url": "https://dev.service-now.com/*",
            "tabId": null,
            "autoRun": false,
            "appName": "snow-cli"
        })
    );

    let (tab_output, tab_requests) = run_snu_with_fake_broker(&[
        "snu",
        "tab",
        "activate",
        "https://dev.service-now.com/nav_to.do",
        "--reload",
        "--wait-for-load",
        "--open-if-not-found",
        "--timeout-secs",
        "9",
    ]);
    let tab_stdout = successful_json(tab_output);
    assert_eq!(tab_stdout["action"], "activateTabResponse");
    assert!(tab_stdout.get("agentRequestId").is_none());
    assert_eq!(
        tab_requests
            .iter()
            .find(|request| request["kind"] == "send_banner")
            .unwrap()["message"],
        "snow-cli SN-Utils bridge connected. This command does not require /token."
    );
    let tab_payload = send_action_payload(&tab_requests);
    assert_request_id_prefix(&tab_payload, "tab");
    assert_eq!(
        payload_without_request_id(tab_payload),
        json!({
            "action": "activateTab",
            "url": "https://dev.service-now.com/nav_to.do",
            "reload": true,
            "waitForLoad": true,
            "openIfNotFound": true,
            "appName": "snow-cli"
        })
    );
}

#[test]
fn snu_context_screenshot_and_attachment_preserve_wire_payloads_and_outputs() {
    let (context_get_output, context_get_requests) =
        run_snu_with_fake_broker(&["snu", "context", "get", "--timeout-secs", "9"]);
    let context_get_stdout = successful_json(context_get_output);
    assert_eq!(context_get_stdout["action"], "agentGetContextResponse");
    assert!(context_get_stdout.get("agentRequestId").is_none());
    let context_get_payload = send_action_payload(&context_get_requests);
    assert_request_id_prefix(&context_get_payload, "context_get");
    assert_eq!(
        payload_without_request_id(context_get_payload),
        json!({
            "action": "agentGetContext",
            "instance": session_instance(),
            "appName": "snow-cli"
        })
    );

    let (context_output, context_requests) = run_snu_with_fake_broker(&[
        "snu",
        "context",
        "switch",
        "application",
        "app123",
        "--no-reload-tab",
        "--tab-url",
        "https://dev.service-now.com/*",
        "--timeout-secs",
        "9",
    ]);
    let context_stdout = successful_json(context_output);
    assert_eq!(context_stdout["action"], "switchContextResponse");
    assert!(context_stdout.get("agentRequestId").is_none());
    let context_payload = send_action_payload(&context_requests);
    assert_request_id_prefix(&context_payload, "context");
    assert_eq!(
        payload_without_request_id(context_payload),
        json!({
            "action": "switchContext",
            "switchType": "application",
            "value": "app123",
            "reloadTab": false,
            "tabUrl": "https://dev.service-now.com/*",
            "instance": session_instance(),
            "appName": "snow-cli"
        })
    );

    let temp_dir = tempfile::tempdir().unwrap();
    let screenshot_path = temp_dir.path().join("screen.png");
    let screenshot_path_arg = screenshot_path.to_string_lossy().to_string();
    let (screenshot_output, screenshot_requests) = run_snu_with_fake_broker(&[
        "snu",
        "screenshot",
        "--tab-id",
        "42",
        "--out",
        &screenshot_path_arg,
        "--timeout-secs",
        "9",
    ]);
    let screenshot_stdout = successful_json(screenshot_output);
    assert_eq!(screenshot_stdout["saved"], true);
    assert_eq!(screenshot_stdout["file"], screenshot_path_arg);
    assert_eq!(
        std::fs::read(&screenshot_path).unwrap(),
        b"\x89PNG\r\n\x1a\n"
    );
    let screenshot_payload = send_action_payload(&screenshot_requests);
    assert_request_id_prefix(&screenshot_payload, "screenshot");
    assert_eq!(
        payload_without_request_id(screenshot_payload),
        json!({
            "action": "takeScreenshot",
            "url": null,
            "tabId": 42,
            "instance": session_instance(),
            "appName": "snow-cli"
        })
    );

    let attachment_path = temp_dir.path().join("note.txt");
    std::fs::write(&attachment_path, b"hello").unwrap();
    let attachment_path_arg = attachment_path.to_string_lossy().to_string();
    let (attachment_output, attachment_requests) = run_snu_with_fake_broker(&[
        "snu",
        "attachment-upload",
        "incident",
        "6816f79cc0a8016401c5a33be04be441",
        "--file",
        &attachment_path_arg,
        "--content-type",
        "text/custom",
        "--timeout-secs",
        "9",
    ]);
    let attachment_stdout = successful_json(attachment_output);
    assert_eq!(attachment_stdout["action"], "uploadAttachmentResponse");
    assert!(attachment_stdout.get("agentRequestId").is_none());
    let attachment_payload = send_action_payload(&attachment_requests);
    assert_request_id_prefix(&attachment_payload, "attachment");
    assert_eq!(
        payload_without_request_id(attachment_payload),
        json!({
            "action": "uploadAttachment",
            "tableName": "incident",
            "recordSysId": "6816f79cc0a8016401c5a33be04be441",
            "fileName": "note.txt",
            "imageData": "aGVsbG8=",
            "contentType": "text/custom",
            "instance": session_instance(),
            "appName": "snow-cli"
        })
    );
}

fn fake_broker_status_json(addr: &str, browser_connected: bool) -> Value {
    let instances = if browser_connected {
        json!([{
            "url": "https://dev.service-now.com",
            "origin": "https://dev.service-now.com",
            "has_g_ck": true,
            "scope": "global",
            "is_latest": true
        }])
    } else {
        json!([])
    };
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "ipc_addr": addr,
        "browser_connected": browser_connected,
        "helper": {
            "generation": if browser_connected { 1 } else { 0 },
            "security_gate_support": "unknown",
            "instance_gates": {}
        },
        "session_count": if browser_connected { 1 } else { 0 },
        "latest_instance_url": if browser_connected { json!("https://dev.service-now.com") } else { Value::Null },
        "instances": instances,
        "idle_timeout_secs": 1800
    })
}

fn run_check_connection_with_fake_broker(
    args: &[&str],
    browser_connected: bool,
    verify_token_valid: Option<bool>,
) -> (Output, Vec<Value>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let addr_str = addr.to_string();
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_server = Arc::clone(&stop);
    let server = thread::spawn(move || {
        loop {
            let (mut stream, _) = listener.accept().unwrap();
            if stop_server.load(Ordering::SeqCst) {
                break;
            }
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            let bytes = BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            if bytes == 0 {
                if stop_server.load(Ordering::SeqCst) {
                    break;
                }
                continue;
            }
            let request: Value = serde_json::from_str(&line).unwrap();
            let response = match request["kind"].as_str().unwrap() {
                "ping" | "send_banner" => json!({ "ok": true }),
                "status" | "refresh_capabilities" => json!({
                    "ok": true,
                    "status": fake_broker_status_json(&addr_str, browser_connected)
                }),
                "verify_session" => match verify_token_valid {
                    Some(valid) => json!({ "ok": true, "token_valid": valid }),
                    None => json!({
                        "ok": false,
                        "error_code": "SNU_NO_SESSION",
                        "error": "no SN-Utils browser session to verify"
                    }),
                },
                other => panic!("unexpected broker request kind: {other}"),
            };
            tx.send(request).unwrap();
            writeln!(stream, "{response}").unwrap();
        }
    });

    let config_dir = tempfile::tempdir().unwrap();
    let output = cargo_bin_cmd!("snow-cli-ro")
        .env("SNOW_CLI_SNU_BROKER_ADDR", addr.to_string())
        .env("SNOW_CLI_CONFIG", config_dir.path().join("config.toml"))
        .args(args)
        .output()
        .unwrap();
    stop.store(true, Ordering::SeqCst);
    let _ = TcpStream::connect(addr);
    server.join().unwrap();
    let requests = rx.try_iter().collect();
    (output, requests)
}

#[test]
fn snu_check_connection_disconnected_fast_fails_and_exits_nonzero_with_verify() {
    // Expect only ping + status: never sends send_banner, verify_session, or refresh_capabilities.
    let started = std::time::Instant::now();
    let (output, requests) = run_check_connection_with_fake_broker(
        &["snu", "check-connection", "--verify", "--timeout-secs", "2"],
        false,
        None,
    );
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "disconnected check-connection --verify should fast-fail"
    );
    assert_eq!(output.status.code(), Some(1));
    let kinds: Vec<&str> = requests
        .iter()
        .map(|req| req["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["ping", "status"]);

    let stdout: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(stdout["connected"], false);
    assert_eq!(stdout["browser_connected"], false);
    assert_eq!(stdout["token_valid"], Value::Null);
    assert!(stdout["verify_error"].as_str().is_some());

    let stderr: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(stderr["error"]["code"], "SNU_NOT_CONNECTED");

    // Without --verify, check-connection still reports connected: false and exits 0.
    let (plain_output, plain_requests) =
        run_check_connection_with_fake_broker(&["snu", "check-connection"], false, None);
    assert!(plain_output.status.success());
    let plain_kinds: Vec<&str> = plain_requests
        .iter()
        .map(|req| req["kind"].as_str().unwrap())
        .collect();
    assert_eq!(plain_kinds, ["ping", "status"]);
    let plain_stdout: Value = serde_json::from_slice(&plain_output.stdout).unwrap();
    assert_eq!(plain_stdout["connected"], false);
    assert_eq!(plain_stdout["browser_connected"], false);
}

#[test]
fn snu_check_connection_verify_exits_based_on_token_validity() {
    let expected_verify_kinds = [
        "ping",
        "status",
        "send_banner",
        "verify_session",
        "refresh_capabilities",
        "status",
    ];

    // Connected + valid token -> exit 0.
    let (ok_output, ok_requests) = run_check_connection_with_fake_broker(
        &["snu", "check-connection", "--verify"],
        true,
        Some(true),
    );
    let ok_kinds: Vec<&str> = ok_requests
        .iter()
        .map(|req| req["kind"].as_str().unwrap())
        .collect();
    assert_eq!(ok_kinds, expected_verify_kinds);
    let ok_stdout = successful_json(ok_output);
    assert_eq!(ok_stdout["connected"], true);
    assert_eq!(ok_stdout["browser_connected"], true);
    assert_eq!(ok_stdout["token_valid"], true);

    // Connected + stale token -> prints JSON snapshot and exits 1 with SNU_VERIFY_FAILED.
    let (stale_output, stale_requests) = run_check_connection_with_fake_broker(
        &["snu", "check-connection", "--verify"],
        true,
        Some(false),
    );
    let stale_kinds: Vec<&str> = stale_requests
        .iter()
        .map(|req| req["kind"].as_str().unwrap())
        .collect();
    assert_eq!(stale_kinds, expected_verify_kinds);
    assert_eq!(stale_output.status.code(), Some(1));
    let stale_stdout: Value = serde_json::from_slice(&stale_output.stdout).unwrap();
    assert_eq!(stale_stdout["connected"], true);
    assert_eq!(stale_stdout["token_valid"], false);
    assert!(stale_stdout["hint"].as_str().unwrap().contains("/token"));
    let stale_stderr: Value = serde_json::from_slice(&stale_output.stderr).unwrap();
    assert_eq!(stale_stderr["error"]["code"], "SNU_VERIFY_FAILED");
}

#[test]
fn snu_rest_post_supports_at_file_data() {
    let temp_dir = tempfile::tempdir().unwrap();
    let payload_path = temp_dir.path().join("body.json");
    std::fs::write(&payload_path, r#"{"batch":"plugins"}"#).unwrap();
    let data_arg = format!("@{}", payload_path.display());

    let (output, requests) = run_snu_with_fake_broker(&[
        "snu",
        "rest",
        "post",
        "/api/sn_cicd/app/batch/install",
        "--data",
        &data_arg,
    ]);
    let _ = successful_json(output);
    let payload = send_action_payload(&requests);
    assert_eq!(payload["body"], json!({"batch": "plugins"}));
}

#[tokio::test]
async fn snu_check_connection_verify_waits_for_helper_reconnect_on_cold_start() {
    use futures_util::{SinkExt, StreamExt};
    use std::time::{SystemTime, UNIX_EPOCH};
    use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

    // Reserve two ephemeral loopback addresses for an isolated broker + WS bridge.
    let broker_addr = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap()
    };
    let ws_addr = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap()
    };

    let config_dir = tempfile::tempdir().unwrap();
    let config_path = config_dir.path().join("config.toml");
    let sessions_path = config_dir.path().join("snu-broker-sessions.json");
    let saved_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let persisted = json!({
        "saved_at": saved_at,
        "latest_origin": "https://dev.service-now.com:443",
        "sessions": {
            "https://dev.service-now.com:443": {
                "name": "dev",
                "url": "https://dev.service-now.com",
                "g_ck": "cold-start-g-ck",
                "scope": "global"
            }
        }
    });
    std::fs::write(&sessions_path, serde_json::to_string(&persisted).unwrap()).unwrap();

    struct StopBrokerGuard {
        broker_addr: String,
        config_path: std::path::PathBuf,
    }
    impl Drop for StopBrokerGuard {
        fn drop(&mut self) {
            let _ = cargo_bin_cmd!("snow-cli-ro")
                .env("SNOW_CLI_SNU_BROKER_ADDR", &self.broker_addr)
                .env("SNOW_CLI_CONFIG", &self.config_path)
                .args(["snu", "broker", "stop"])
                .output();
        }
    }
    let _stop_guard = StopBrokerGuard {
        broker_addr: broker_addr.to_string(),
        config_path: config_path.clone(),
    };

    // Simulate a browser helper tab that reconnects ~400ms after the broker's WS
    // listener comes up (well after broker IPC ping succeeds on cold start).
    let helper_task = tokio::spawn(async move {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::net::TcpStream::connect(ws_addr).await.is_err() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "spawned broker never bound ws listener"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        tokio::time::sleep(Duration::from_millis(400)).await;

        let mut request = format!("ws://{ws_addr}").into_client_request().unwrap();
        request.headers_mut().insert(
            "origin",
            "chrome-extension://jgaodbdddndbaijmcljdbglhpdhnjobg"
                .parse()
                .unwrap(),
        );
        let (mut ws, _) = tokio_tungstenite::connect_async(request).await.unwrap();

        while let Some(Ok(frame)) = ws.next().await {
            let Ok(text) = frame.into_text() else {
                continue;
            };
            let Ok(msg) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            match msg.get("action").and_then(Value::as_str) {
                Some("agentGetCapabilities") => {
                    let reply = json!({
                        "action": "agentGetCapabilitiesResponse",
                        "agentRequestId": msg["agentRequestId"],
                        "success": true,
                        "capabilities": {"protocolVersion": 1, "instanceSecurityGates": 1},
                        "instanceGates": {
                            "https://dev.service-now.com": {
                                "revision": 1,
                                "gates": {
                                    "backgroundScripts": "auto",
                                    "deleteRecords": "approve",
                                    "createArtifacts": "auto",
                                    "restRequest": "auto",
                                    "browserDebugger": "auto"
                                }
                            }
                        }
                    });
                    ws.send(Message::Text(reply.to_string().into()))
                        .await
                        .unwrap();
                }
                Some("agentQueryRecords") => {
                    let reply = json!({
                        "action": "agentQueryRecordsResponse",
                        "agentRequestId": msg["agentRequestId"],
                        "success": true,
                        "tableName": "sys_user",
                        "count": 1,
                        "records": [{"sys_id": "abc123"}]
                    });
                    ws.send(Message::Text(reply.to_string().into()))
                        .await
                        .unwrap();
                }
                _ => {}
            }
        }
    });

    let broker_addr_str = broker_addr.to_string();
    let ws_addr_str = ws_addr.to_string();
    let config_path_cli = config_path.clone();
    let output = tokio::task::spawn_blocking(move || {
        cargo_bin_cmd!("snow-cli-ro")
            .env("SNOW_CLI_SNU_BROKER_ADDR", broker_addr_str)
            .env("SNOW_CLI_SNU_WS_ADDR", ws_addr_str)
            .env("SNOW_CLI_CONFIG", config_path_cli)
            .env("SNOW_CLI_SNU_BROKER_IDLE_SECS", "30")
            .args(["snu", "check-connection", "--verify", "--timeout-secs", "5"])
            .output()
            .unwrap()
    })
    .await
    .unwrap();

    helper_task.abort();

    let stdout = successful_json(output);
    assert_eq!(stdout["connected"], true);
    assert_eq!(stdout["browser_connected"], true);
    assert_eq!(stdout["token_valid"], true);
}

/// Serve one broker response per request until `last_kind` was answered.
fn run_with_broker(
    args: &[&str],
    dir: &std::path::Path,
    last_kind: &'static str,
    respond: impl Fn(&Value) -> Value + Send + 'static,
) -> (Output, Vec<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = mpsc::channel();
    // Detached on purpose: a command that gives up early never sends
    // `last_kind`, and the assertions then report what it did send.
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            BufReader::new(stream.try_clone().unwrap())
                .read_line(&mut line)
                .unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            let kind = request["kind"].as_str().unwrap().to_string();
            tx.send(kind.clone()).unwrap();
            writeln!(stream, "{}", respond(&request)).unwrap();
            if kind == last_kind {
                break;
            }
        }
    });
    let output = cargo_bin_cmd!("snow-cli")
        .current_dir(dir)
        .env("SNOW_CLI_SNU_BROKER_ADDR", addr.to_string())
        .env("SNOW_CLI_CONFIG", dir.join("config.toml"))
        .args(args)
        .output()
        .unwrap();
    (output, rx.try_iter().collect())
}

#[test]
fn broker_lifecycle_commands_work_against_a_broker_of_another_version() {
    fn old_broker(request: &Value) -> Value {
        match request["kind"].as_str().unwrap() {
            "ping" => json!({ "ok": true, "version": "0.0.1" }),
            "clear_sessions" => json!({ "ok": true, "cleared": ["https://dev.service-now.com"] }),
            _ => json!({ "ok": true }),
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let (output, kinds) =
        run_with_broker(&["snu", "broker", "stop"], dir.path(), "stop", old_broker);
    assert_eq!(successful_json(output)["stopped"], true);
    assert_eq!(kinds, ["ping", "stop"]);

    let (output, kinds) = run_with_broker(
        &["snu", "broker", "clear"],
        dir.path(),
        "clear_sessions",
        old_broker,
    );
    assert_eq!(successful_json(output)["cleared_count"], 1);
    assert_eq!(kinds, ["ping", "clear_sessions"]);

    // Everything else still refuses to talk to a mismatched broker.
    let (output, kinds) = run_with_broker(
        &["snu", "query", "incident"],
        dir.path(),
        "never",
        old_broker,
    );
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("version mismatch"));
    assert_eq!(kinds, ["ping"]);
}

#[test]
fn broker_clear_fails_when_a_live_broker_rejects_it() {
    let dir = tempfile::tempdir().unwrap();
    let (output, _) = run_with_broker(
        &["snu", "broker", "clear"],
        dir.path(),
        "never",
        |_| json!({ "ok": false, "error": "invalid or missing authentication token" }),
    );
    assert!(!output.status.success());
}

#[test]
fn screenshot_without_out_stays_in_the_directory_and_never_overwrites() {
    fn hostile_helper(request: &Value) -> Value {
        let mut response = fake_broker_response(request);
        if request["kind"] == "send_action" {
            response["message"]["fileName"] = json!("../escaped.png");
        }
        response
    }

    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("work");
    std::fs::create_dir(&dir).unwrap();
    let args = [
        "snu",
        "screenshot",
        "--url",
        "https://dev.service-now.com/*",
    ];

    let (output, _) = run_with_broker(&args, &dir, "send_action", hostile_helper);
    assert_eq!(successful_json(output)["file"], "escaped.png");
    assert!(!root.path().join("escaped.png").exists());

    std::fs::write(dir.join("escaped.png"), "mine").unwrap();
    let (output, _) = run_with_broker(&args, &dir, "send_action", hostile_helper);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        std::fs::read_to_string(dir.join("escaped.png")).unwrap(),
        "mine"
    );
}
