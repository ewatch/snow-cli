#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Wiremock-backed integration tests for `api` and `script` commands.
//!
//! Uses `assert_cmd` with wiremock `MockServer` and api_key auth
//! via `SNOW_CLI_API_TOKEN` env var (no OS keychain needed).

mod common;

use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use wiremock::matchers::{body_string_contains, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Create a temp config file for api_key auth.
fn api_key_config(instance: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    common::create_temp_config(&format!(
        r#"
default_profile = "default"

[profiles.default]
instance = "{instance}"
auth_method = "api_key"
"#
    ))
}

// =============================================================
// api get
// =============================================================

#[tokio::test]
async fn test_api_get_json_response() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/x_myapp/my_endpoint"))
        .and(header("Authorization", "Bearer test-api-token"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"result": "hello from scripted rest"})),
        )
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "get",
            "/api/x_myapp/my_endpoint",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("hello from scripted rest"));
}

#[tokio::test]
async fn test_api_get_with_custom_header() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/x_myapp/endpoint"))
        .and(header("X-Custom", "my-value"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"custom": true})))
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "get",
            "/api/x_myapp/endpoint",
            "-H",
            "X-Custom: my-value",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""custom":true"#));
}

// =============================================================
// api post
// =============================================================

#[tokio::test]
async fn test_api_post_with_data() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/api/x_myapp/create"))
        .and(body_string_contains("test_value"))
        .respond_with(
            ResponseTemplate::new(201)
                .set_body_json(serde_json::json!({"result": {"sys_id": "new123"}})),
        )
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "post",
            "/api/x_myapp/create",
            "--data",
            r#"{"key":"test_value"}"#,
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("new123"));
}

#[tokio::test]
async fn test_api_post_from_stdin() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/api/x_myapp/create"))
        .and(body_string_contains("stdin_value"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"ok": true})))
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "post",
            "/api/x_myapp/create",
        ])
        .write_stdin(r#"{"key":"stdin_value"}"#)
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""ok":true"#));
}

#[tokio::test]
async fn test_api_post_with_at_file_and_dash_stdin() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/api/sn_cicd/app/batch/install"))
        .and(body_string_contains("from_file_payload"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"ok": "file"})))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/api/sn_cicd/app/batch/install"))
        .and(body_string_contains("from_dash_stdin"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"ok": "dash"})))
        .expect(1)
        .mount(&server)
        .await;

    let (dir, config_path) = api_key_config(&server.uri());
    let payload_path = dir.path().join("batch.json");
    std::fs::write(&payload_path, r#"{"name":"from_file_payload"}"#).unwrap();

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "post",
            "/api/sn_cicd/app/batch/install",
            "--data",
            &format!("@{}", payload_path.display()),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""ok":"file""#));

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "post",
            "/api/sn_cicd/app/batch/install",
            "--data",
            "-",
        ])
        .write_stdin(r#"{"name":"from_dash_stdin"}"#)
        .assert()
        .success()
        .stdout(predicate::str::contains(r#""ok":"dash""#));
}

// =============================================================
// api put
// =============================================================

#[tokio::test]
async fn test_api_put_with_data() {
    let server = MockServer::start().await;

    Mock::given(method("PUT"))
        .and(path("/api/x_myapp/update/abc123"))
        .and(body_string_contains("updated"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"ok": true})))
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "put",
            "/api/x_myapp/update/abc123",
            "--data",
            r#"{"state":"updated"}"#,
        ])
        .assert()
        .success();
}

// =============================================================
// api delete
// =============================================================

#[tokio::test]
async fn test_api_delete() {
    let server = MockServer::start().await;

    Mock::given(method("DELETE"))
        .and(path("/api/x_myapp/record/del456"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    // 204 No Content — the response body is empty, output should still succeed
    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "delete",
            "/api/x_myapp/record/del456",
        ])
        .assert()
        .success();
}

// =============================================================
// api error handling
// =============================================================

#[tokio::test]
async fn test_api_get_404_returns_error() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/x_myapp/missing"))
        .respond_with(ResponseTemplate::new(404).set_body_string("Not found"))
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "get",
            "/api/x_myapp/missing",
        ])
        .assert()
        .failure();
}

// =============================================================
// api poll
// =============================================================

struct SequenceResponder {
    responses: Vec<serde_json::Value>,
    calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl wiremock::Respond for SequenceResponder {
    fn respond(&self, _request: &wiremock::Request) -> ResponseTemplate {
        let idx = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let body = &self.responses[idx.min(self.responses.len() - 1)];
        ResponseTemplate::new(200).set_body_json(body.clone())
    }
}

#[tokio::test]
async fn test_api_poll_cicd_preset_succeeds_after_transitions_in_read_only_binary() {
    let server = MockServer::start().await;
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));

    Mock::given(method("GET"))
        .and(path("/api/sn_cicd/progress/job123"))
        .respond_with(SequenceResponder {
            responses: vec![
                serde_json::json!({"result": {"status": "0", "percent_complete": 0}}),
                serde_json::json!({"result": {"status": "1", "percent_complete": 50}}),
                serde_json::json!({"result": {"status": "2", "percent_complete": 100, "status_label": "Successful"}}),
            ],
            calls: calls.clone(),
        })
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    let assert = cargo_bin_cmd!("snow-cli-ro")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "poll",
            "/api/sn_cicd/progress/job123",
            "--preset",
            "cicd",
            "--interval-secs",
            "1",
            "--max-wait-secs",
            "10",
        ])
        .assert()
        .success();

    let stdout: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(stdout["result"]["status"], "2");
    assert_eq!(stdout["result"]["percent_complete"], 100);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);

    // Redirected stderr must receive progress updates on every value change, including terminal.
    let stderr_str = std::str::from_utf8(&assert.get_output().stderr).unwrap();
    let progress_values: Vec<String> = stderr_str
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter_map(|v| {
            v.get("progress")
                .and_then(|p| p.get("value"))
                .and_then(|val| val.as_str())
                .map(String::from)
        })
        .collect();
    assert_eq!(progress_values, vec!["0", "50", "100"]);
}

#[tokio::test]
async fn test_api_poll_fail_on_prints_final_body_and_exits_1_poll_failed() {
    let server = MockServer::start().await;
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));

    Mock::given(method("GET"))
        .and(path("/api/sn_cicd/progress/job-fail"))
        .respond_with(SequenceResponder {
            responses: vec![
                serde_json::json!({"result": {"status": "0", "percent_complete": 10}}),
                serde_json::json!({"result": {"status": "3", "percent_complete": 98, "error": "Missing app"}}),
            ],
            calls: calls.clone(),
        })
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    let assert = cargo_bin_cmd!("snow-cli-ro")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "poll",
            "/api/sn_cicd/progress/job-fail",
            "--preset",
            "cicd",
            "--interval-secs",
            "1",
            "--max-wait-secs",
            "10",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("\"code\":\"POLL_FAILED\""))
        .stderr(predicate::str::contains("\"class\":\"command\""))
        .stderr(predicate::str::contains("\"retry\":\"manual_review\""));

    let stdout: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(stdout["result"]["status"], "3");
    assert_eq!(stdout["result"]["error"], "Missing app");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn test_api_poll_timeout_exits_1_poll_timeout() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/sn_cicd/progress/job-slow"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"result": {"status": "1", "percent_complete": 25}}),
            ),
        )
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    let assert = cargo_bin_cmd!("snow-cli-ro")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "poll",
            "/api/sn_cicd/progress/job-slow",
            "--until",
            "result.status=2",
            "--interval-secs",
            "1",
            "--max-wait-secs",
            "1",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("\"code\":\"POLL_TIMEOUT\""))
        .stderr(predicate::str::contains("\"class\":\"command\""))
        .stderr(predicate::str::contains("\"retry\":\"safe_reads_only\""));

    assert!(assert.get_output().stdout.is_empty());
}

#[tokio::test]
async fn test_api_poll_delayed_terminal_response_past_deadline_exits_1_poll_timeout() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/sn_cicd/progress/job-delayed-terminal"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(std::time::Duration::from_millis(1500))
                .set_body_json(
                    serde_json::json!({"result": {"status": "2", "percent_complete": 100}}),
                ),
        )
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    let assert = cargo_bin_cmd!("snow-cli-ro")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "poll",
            "/api/sn_cicd/progress/job-delayed-terminal",
            "--until",
            "result.status=2",
            "--interval-secs",
            "1",
            "--max-wait-secs",
            "1",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("\"code\":\"POLL_TIMEOUT\""));

    assert!(assert.get_output().stdout.is_empty());
}

#[test]
fn test_api_poll_read_only_blocks_method_override_header() {
    let (_dir, config_path) = api_key_config("http://127.0.0.1:1");

    cargo_bin_cmd!("snow-cli-ro")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            "http://127.0.0.1:1",
            "api",
            "poll",
            "/api/sn_cicd/progress/job123",
            "--preset",
            "cicd",
            "-H",
            "X-HTTP-Method-Override: POST",
        ])
        .assert()
        .code(7)
        .stderr(predicate::str::contains("\"code\":\"POLICY_DENIED\""));
}

#[test]
fn test_api_poll_rejects_invalid_options_before_network() {
    let (_dir, config_path) = api_key_config("http://127.0.0.1:1");

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            "http://127.0.0.1:1",
            "api",
            "poll",
            "/api/sn_cicd/progress/job123",
            "--preset",
            "cicd",
            "--interval-secs",
            "0",
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("\"code\":\"VALIDATION_ERROR\""));

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            "http://127.0.0.1:1",
            "api",
            "poll",
            "/api/sn_cicd/progress/job123",
            "--until",
            "bad-condition-no-equals",
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("\"code\":\"VALIDATION_ERROR\""));

    for flag in ["--interval-secs", "--max-wait-secs"] {
        cargo_bin_cmd!("snow-cli")
            .env("SNOW_CLI_CONFIG", &config_path)
            .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
            .env("SNOW_CLI_API_TOKEN", "test-api-token")
            .args([
                "--instance",
                "http://127.0.0.1:1",
                "api",
                "poll",
                "/api/sn_cicd/progress/job123",
                "--preset",
                "cicd",
                flag,
                &u64::MAX.to_string(),
            ])
            .assert()
            .code(2)
            .stderr(predicate::str::contains("\"code\":\"VALIDATION_ERROR\""));
    }
}

#[tokio::test]
async fn test_api_poll_honors_deadline_when_interval_exceeds_max_wait() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/sn_cicd/progress/job-interval-gt-budget"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"result": {"status": "1", "percent_complete": 10}}),
            ),
        )
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());
    let started = std::time::Instant::now();

    let assert = cargo_bin_cmd!("snow-cli-ro")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "api",
            "poll",
            "/api/sn_cicd/progress/job-interval-gt-budget",
            "--until",
            "result.status=2",
            "--interval-secs",
            "5",
            "--max-wait-secs",
            "1",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("\"code\":\"POLL_TIMEOUT\""));

    let elapsed = started.elapsed();
    assert!(
        elapsed >= std::time::Duration::from_millis(900),
        "expected api poll to honor 1s deadline before timing out, finished in {elapsed:?}"
    );
    assert!(assert.get_output().stdout.is_empty());
}

// =============================================================
// api help
// =============================================================

#[test]
fn test_api_help() {
    cargo_bin_cmd!("snow-cli")
        .args(["api", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("get"))
        .stdout(predicate::str::contains("post"))
        .stdout(predicate::str::contains("put"))
        .stdout(predicate::str::contains("delete"));
}

// =============================================================
// script run
// =============================================================

#[tokio::test]
async fn test_script_run_with_inline_code() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/sys.scripts.modern.do"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Set-Cookie", "JSESSIONID=inline-session; Path=/; HttpOnly")
                .set_body_string("<script>window.g_ck = 'inline-gck';</script>"),
        )
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/sys.scripts.do"))
        .and(header("Cookie", "JSESSIONID=inline-session"))
        .and(header("X-UserToken", "inline-gck"))
        .and(body_string_contains("gs.info"))
        .and(body_string_contains("sys_scope=global"))
        .and(body_string_contains("runscript=Run+script"))
        .and(body_string_contains("sysparm_ck=inline-gck"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("<HTML><BODY>script output here</BODY></HTML>"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "script",
            "run",
            "--code",
            "gs.info('hello world')",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("script output here"));
}

#[tokio::test]
async fn test_script_run_with_custom_scope() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/api/now/table/sys_scope"))
        .and(query_param("sysparm_query", "scope=x_myapp"))
        .and(query_param("sysparm_fields", "sys_id"))
        .and(query_param("sysparm_limit", "2"))
        .and(query_param("sysparm_offset", "0"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "result": [{"sys_id": "842da4135c5748b288874edfa209f7de"}]
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/sys.scripts.modern.do"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Set-Cookie", "JSESSIONID=scope-session; Path=/; HttpOnly")
                .set_body_string("<script>window.g_ck = 'scope-gck';</script>"),
        )
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/sys.scripts.do"))
        .and(header("Cookie", "JSESSIONID=scope-session"))
        .and(header("X-UserToken", "scope-gck"))
        .and(body_string_contains(
            "sys_scope=842da4135c5748b288874edfa209f7de",
        ))
        .and(body_string_contains("sysparm_ck=scope-gck"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string("<HTML><BODY>scoped</BODY></HTML>"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "script",
            "run",
            "--code",
            "gs.info('test')",
            "--scope",
            "x_myapp",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("scoped"));
}

#[tokio::test]
async fn test_script_run_with_form_execution_flags() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/sys.scripts.modern.do"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Set-Cookie", "JSESSIONID=flags-session; Path=/; HttpOnly")
                .set_body_string("<script>window.g_ck = 'flags-gck';</script>"),
        )
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/sys.scripts.do"))
        .and(header("Cookie", "JSESSIONID=flags-session"))
        .and(header("X-UserToken", "flags-gck"))
        .and(body_string_contains("record_for_rollback=on"))
        .and(body_string_contains("sandbox=on"))
        .and(body_string_contains("scriptlet=on"))
        .and(body_string_contains("quota_managed_transaction=on"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string("<HTML><BODY>flags ok</BODY></HTML>"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "script",
            "run",
            "--code",
            "gs.info('flags')",
            "--rollback",
            "--sandbox",
            "--scriptlet",
            "--quota-managed-transaction",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("flags ok"));
}

#[tokio::test]
async fn test_script_run_with_custom_endpoint_json_payload() {
    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path("/api/x_myapp/script/run"))
        .and(header("Content-Type", "application/json"))
        .and(body_string_contains("gs.info('custom endpoint')"))
        .and(body_string_contains("\"scope\":\"global\""))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"result": "ok"})))
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "script",
            "run",
            "--code",
            "gs.info('custom endpoint')",
            "--endpoint",
            "/api/x_myapp/script/run",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("ok"));
}

#[tokio::test]
async fn test_script_run_from_file() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/sys.scripts.modern.do"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Set-Cookie", "JSESSIONID=file-session; Path=/; HttpOnly")
                .set_body_string("<script>window.g_ck = 'file-gck';</script>"),
        )
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/sys.scripts.do"))
        .and(header("Cookie", "JSESSIONID=file-session"))
        .and(header("X-UserToken", "file-gck"))
        .and(body_string_contains("from_file_script"))
        .and(body_string_contains("sysparm_ck=file-gck"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string("<HTML><BODY>file executed</BODY></HTML>"),
        )
        .expect(1)
        .mount(&server)
        .await;

    // Create a temp script file
    let dir = tempfile::tempdir().unwrap();
    let script_path = dir.path().join("test_script.js");
    std::fs::write(&script_path, "gs.info('from_file_script')").unwrap();

    let (_config_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "script",
            "run",
            "--file",
            &script_path.to_string_lossy(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("file executed"));
}

#[tokio::test]
async fn test_script_run_from_stdin() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/sys.scripts.modern.do"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Set-Cookie", "JSESSIONID=stdin-session; Path=/; HttpOnly")
                .set_body_string("<script>window.g_ck = 'stdin-gck';</script>"),
        )
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/sys.scripts.do"))
        .and(header("Cookie", "JSESSIONID=stdin-session"))
        .and(header("X-UserToken", "stdin-gck"))
        .and(body_string_contains("stdin_script"))
        .and(body_string_contains("sysparm_ck=stdin-gck"))
        .respond_with(
            ResponseTemplate::new(200).set_body_string("<HTML><BODY>stdin executed</BODY></HTML>"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args(["--instance", &server.uri(), "script", "run"])
        .write_stdin("gs.info('stdin_script')")
        .assert()
        .success()
        .stdout(predicate::str::contains("stdin executed"));
}

#[tokio::test]
async fn test_script_run_fails_when_bootstrap_has_no_g_ck() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/sys.scripts.modern.do"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header(
                    "Set-Cookie",
                    "JSESSIONID=missing-gck-session; Path=/; HttpOnly",
                )
                .set_body_string("<html><body>No token present</body></html>"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let (_dir, config_path) = api_key_config(&server.uri());

    cargo_bin_cmd!("snow-cli")
        .env("SNOW_CLI_CONFIG", &config_path)
        .env("SNOW_CLI_INSTANCE", common::config_instance(&config_path))
        .env("SNOW_CLI_API_TOKEN", "test-api-token")
        .args([
            "--instance",
            &server.uri(),
            "script",
            "run",
            "--code",
            "gs.info('missing gck')",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Could not extract g_ck token"));
}

#[test]
fn test_script_help() {
    cargo_bin_cmd!("snow-cli")
        .args(["script", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("run"))
        .stdout(predicate::str::contains("Execute"));
}

#[test]
fn test_script_run_help() {
    cargo_bin_cmd!("snow-cli")
        .args(["script", "run", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--file"))
        .stdout(predicate::str::contains("--code"))
        .stdout(predicate::str::contains("--scope"))
        .stdout(predicate::str::contains("--endpoint"))
        .stdout(predicate::str::contains("--rollback"))
        .stdout(predicate::str::contains("--sandbox"))
        .stdout(predicate::str::contains("--scriptlet"))
        .stdout(predicate::str::contains("--quota-managed-transaction"));
}
